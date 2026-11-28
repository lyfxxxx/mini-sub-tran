use super::{atomic_write_bytes, validate_secret_key};
use crate::error::{CoreError, CoreResult};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, RwLock};

/// Abstraction for secure storage of API keys and sensitive credentials.
pub trait SecretStore: Send + Sync {
    fn set_secret(&self, key: &str, val: &str) -> CoreResult<()>;
    fn get_secret(&self, key: &str) -> CoreResult<Option<String>>;
    fn delete_secret(&self, key: &str) -> CoreResult<()>;
}

/// Ephemeral in-memory credential store for tests and isolated runs.
#[derive(Default)]
pub struct InMemorySecretStore {
    entries: RwLock<HashMap<String, String>>,
}

impl InMemorySecretStore {
    /// Creates an empty in-memory secret store.
    pub fn new() -> Self {
        Self::default()
    }
}

impl fmt::Debug for InMemorySecretStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = self.entries.read().map(|guard| guard.len()).unwrap_or(0);
        f.debug_struct("InMemorySecretStore")
            .field("entry_count", &count)
            .finish()
    }
}

impl SecretStore for InMemorySecretStore {
    fn set_secret(&self, key: &str, val: &str) -> CoreResult<()> {
        validate_secret_key(key)?;
        let mut guard = self
            .entries
            .write()
            .map_err(|_| CoreError::Storage("in-memory secret store lock poisoned".to_string()))?;
        guard.insert(key.to_string(), val.to_string());
        Ok(())
    }

    fn get_secret(&self, key: &str) -> CoreResult<Option<String>> {
        validate_secret_key(key)?;
        let guard = self
            .entries
            .read()
            .map_err(|_| CoreError::Storage("in-memory secret store lock poisoned".to_string()))?;
        Ok(guard.get(key).cloned())
    }

    fn delete_secret(&self, key: &str) -> CoreResult<()> {
        validate_secret_key(key)?;
        let mut guard = self
            .entries
            .write()
            .map_err(|_| CoreError::Storage("in-memory secret store lock poisoned".to_string()))?;
        guard.remove(key);
        Ok(())
    }
}

/// File-backed credential store using atomic replacement and Unix `0600` permissions fallback.
pub struct FileSecretStore {
    path: PathBuf,
    lock: Mutex<()>,
}

impl FileSecretStore {
    /// Creates a file-backed secret store targeting `path`.
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            lock: Mutex::new(()),
        }
    }

    fn read_map(&self) -> CoreResult<BTreeMap<String, String>> {
        if self.path.is_dir() {
            return Err(CoreError::Storage(
                "secret store path must be a file, not a directory".to_string(),
            ));
        }
        match fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|_| CoreError::Storage("failed to decode secret store file".to_string())),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(err) => Err(err.into()),
        }
    }

    fn write_map(&self, map: &BTreeMap<String, String>) -> CoreResult<()> {
        let bytes = serde_json::to_vec_pretty(map)
            .map_err(|_| CoreError::Storage("failed to encode secret store file".to_string()))?;
        atomic_write_bytes(&self.path, &bytes, true)
    }
}

impl fmt::Debug for FileSecretStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileSecretStore")
            .field("path", &self.path)
            .finish()
    }
}

impl SecretStore for FileSecretStore {
    fn set_secret(&self, key: &str, val: &str) -> CoreResult<()> {
        validate_secret_key(key)?;
        let _guard = self
            .lock
            .lock()
            .map_err(|_| CoreError::Storage("file secret store lock poisoned".to_string()))?;
        let mut map = self.read_map()?;
        map.insert(key.to_string(), val.to_string());
        self.write_map(&map)
    }

    fn get_secret(&self, key: &str) -> CoreResult<Option<String>> {
        validate_secret_key(key)?;
        let _guard = self
            .lock
            .lock()
            .map_err(|_| CoreError::Storage("file secret store lock poisoned".to_string()))?;
        let map = self.read_map()?;
        Ok(map.get(key).cloned())
    }

    fn delete_secret(&self, key: &str) -> CoreResult<()> {
        validate_secret_key(key)?;
        let _guard = self
            .lock
            .lock()
            .map_err(|_| CoreError::Storage("file secret store lock poisoned".to_string()))?;
        if !self.path.exists() {
            return Ok(());
        }
        let mut map = self.read_map()?;
        if map.remove(key).is_some() {
            self.write_map(&map)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::CoreError;

    #[test]
    fn in_memory_secret_store_roundtrips_and_overwrites() {
        let store = InMemorySecretStore::new();
        assert_eq!(store.get_secret("llm:openai").unwrap(), None);

        store
            .set_secret("llm:openai", "sk-first-secret-123456")
            .unwrap();
        assert_eq!(
            store.get_secret("llm:openai").unwrap().as_deref(),
            Some("sk-first-secret-123456")
        );

        store
            .set_secret("llm:openai", "sk-second-secret-654321")
            .unwrap();
        assert_eq!(
            store.get_secret("llm:openai").unwrap().as_deref(),
            Some("sk-second-secret-654321")
        );

        store.delete_secret("llm:openai").unwrap();
        assert_eq!(store.get_secret("llm:openai").unwrap(), None);
        store.delete_secret("llm:openai").unwrap();
    }

    #[test]
    fn file_secret_store_roundtrips_overwrites_atomically_and_persists() {
        let tmp = tempfile::tempdir().unwrap();
        let secret_file = tmp.path().join("creds").join("secrets.json");

        {
            let store = FileSecretStore::new(secret_file.clone());
            assert_eq!(store.get_secret("llm:openai").unwrap(), None);
            store.delete_secret("llm:openai").unwrap();

            store.set_secret("llm:openai", "sk-alpha-11111111").unwrap();
            store.set_secret("asr:groq", "gsk_beta_22222222").unwrap();
            // Overwrite existing file cleanly (tests Windows atomic replacement)
            store
                .set_secret("llm:openai", "sk-alpha-updated-3333")
                .unwrap();
        }

        let reopened = FileSecretStore::new(secret_file.clone());
        assert_eq!(
            reopened.get_secret("llm:openai").unwrap().as_deref(),
            Some("sk-alpha-updated-3333")
        );
        assert_eq!(
            reopened.get_secret("asr:groq").unwrap().as_deref(),
            Some("gsk_beta_22222222")
        );

        reopened.delete_secret("asr:groq").unwrap();
        assert_eq!(reopened.get_secret("asr:groq").unwrap(), None);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&secret_file)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[test]
    fn secret_stores_reject_invalid_keys_and_never_leak_secrets_in_debug() {
        let tmp = tempfile::tempdir().unwrap();
        let mem = InMemorySecretStore::new();
        let file = FileSecretStore::new(tmp.path().join("secrets.json"));
        let stores: Vec<&dyn SecretStore> = vec![&mem, &file];

        for store in stores {
            for bad_key in ["", "  ", "../escape", "a/b", "a\\b"] {
                assert!(matches!(
                    store.set_secret(bad_key, "val"),
                    Err(CoreError::Storage(_))
                ));
                assert!(matches!(
                    store.get_secret(bad_key),
                    Err(CoreError::Storage(_))
                ));
                assert!(matches!(
                    store.delete_secret(bad_key),
                    Err(CoreError::Storage(_))
                ));
            }
        }

        mem.set_secret("k1", "sk-super-secret-value-123456")
            .unwrap();
        file.set_secret("k1", "sk-super-secret-value-123456")
            .unwrap();
        let mem_dbg = format!("{mem:?}");
        let file_dbg = format!("{file:?}");
        assert!(!mem_dbg.contains("sk-super-secret-value-123456"));
        assert!(!file_dbg.contains("sk-super-secret-value-123456"));

        // Corrupted secret store JSON must not leak file contents in errors.
        let corrupt_path = tmp.path().join("corrupt_secrets.json");
        std::fs::write(&corrupt_path, "{ \"k1\": \"sk-raw-corrupt-99999999\"").unwrap();
        let corrupt_store = FileSecretStore::new(corrupt_path);
        let err = corrupt_store.get_secret("k1").unwrap_err();
        assert!(!err.to_string().contains("sk-raw-corrupt-99999999"));
        assert!(!format!("{err:?}").contains("sk-raw-corrupt-99999999"));
    }
}
