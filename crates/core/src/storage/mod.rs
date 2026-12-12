pub mod cache;
pub mod db;
pub mod secrets;

pub use cache::TaskCacheStore;
pub use db::{migrate_legacy_asr_settings_if_needed, AppDatabase, TaskHistoryItem};
pub use secrets::{FileSecretStore, InMemorySecretStore, SecretStore};

use crate::error::{sanitize_secret_text, CoreError, CoreResult};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path};

pub(crate) fn storage_err(err: impl std::fmt::Display) -> CoreError {
    CoreError::Storage(sanitize_secret_text(&err.to_string()))
}

/// Validates that `value` is a single safe path segment without traversal, separators, or Windows reserved names.
pub fn validate_path_segment(label: &str, value: &str) -> CoreResult<()> {
    if value.is_empty() || value.trim() != value || value.trim().is_empty() {
        return Err(CoreError::Storage(format!(
            "invalid {label}: must not be empty or have surrounding whitespace"
        )));
    }
    if value == "." || value == ".." || value.contains("..") || value.ends_with('.') {
        return Err(CoreError::Storage(format!(
            "invalid {label}: path traversal or trailing dot is not allowed"
        )));
    }
    if value
        .chars()
        .any(|c| c == '/' || c == '\\' || c == ':' || c == '\0' || c.is_control())
    {
        return Err(CoreError::Storage(format!(
            "invalid {label}: contains forbidden path characters"
        )));
    }

    let mut components = Path::new(value).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => {}
        _ => {
            return Err(CoreError::Storage(format!(
                "invalid {label}: must be a single path segment"
            )));
        }
    }

    let stem = value.split('.').next().unwrap_or(value);
    if is_windows_reserved_name(stem) {
        return Err(CoreError::Storage(format!(
            "invalid {label}: reserved filesystem name"
        )));
    }

    Ok(())
}

fn is_windows_reserved_name(stem: &str) -> bool {
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

pub(crate) fn validate_secret_key(key: &str) -> CoreResult<()> {
    if key.is_empty() || key.trim() != key || key.trim().is_empty() {
        return Err(CoreError::Storage(
            "invalid secret key: must not be empty or have surrounding whitespace".to_string(),
        ));
    }
    if key == "."
        || key == ".."
        || key.contains("..")
        || key
            .chars()
            .any(|c| c == '/' || c == '\\' || c == '\0' || c.is_control())
    {
        return Err(CoreError::Storage(
            "invalid secret key: contains forbidden path characters".to_string(),
        ));
    }
    Ok(())
}

pub(crate) fn read_json_if_exists<T: DeserializeOwned>(path: &Path) -> CoreResult<Option<T>> {
    match fs::read(path) {
        Ok(bytes) => {
            let value = serde_json::from_slice(&bytes).map_err(storage_err)?;
            Ok(Some(value))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err.into()),
    }
}

pub(crate) fn write_json_atomic<T: Serialize>(
    path: &Path,
    value: &T,
    restrict_permissions: bool,
) -> CoreResult<()> {
    let bytes = serde_json::to_vec_pretty(value).map_err(storage_err)?;
    atomic_write_bytes(path, &bytes, restrict_permissions)
}

pub fn atomic_write_bytes(dest: &Path, bytes: &[u8], restrict_permissions: bool) -> CoreResult<()> {
    let parent = dest.parent().ok_or_else(|| {
        CoreError::Storage(format!(
            "destination path has no parent: {}",
            dest.display()
        ))
    })?;

    if !parent.as_os_str().is_empty() {
        let existed = parent.exists();
        fs::create_dir_all(parent)?;
        #[cfg(unix)]
        if restrict_permissions && !existed {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
        }
        #[cfg(not(unix))]
        let _ = existed;
    }

    let dest_name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("payload");
    let tmp_path = parent.join(format!(".{dest_name}.{}.tmp", uuid::Uuid::new_v4()));

    let write_res = (|| -> std::io::Result<()> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        if restrict_permissions {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err.into());
    }

    replace_file_atomically(&tmp_path, dest, restrict_permissions)
}

#[cfg(not(windows))]
pub(crate) fn replace_file_atomically(
    tmp_path: &Path,
    dest: &Path,
    restrict_permissions: bool,
) -> CoreResult<()> {
    if let Err(err) = fs::rename(tmp_path, dest) {
        let _ = fs::remove_file(tmp_path);
        return Err(err.into());
    }
    #[cfg(unix)]
    if restrict_permissions {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dest, fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    let _ = restrict_permissions;
    Ok(())
}

#[cfg(windows)]
pub(crate) fn replace_file_atomically(
    tmp_path: &Path,
    dest: &Path,
    _restrict_permissions: bool,
) -> CoreResult<()> {
    use std::thread;
    use std::time::Duration;

    let mut last_err = match fs::rename(tmp_path, dest) {
        Ok(()) => return Ok(()),
        Err(err) => err,
    };

    // Retry briefly for transient Windows file-indexer / defender sharing locks.
    for attempt in 0..5 {
        thread::sleep(Duration::from_millis(10 * (attempt + 1)));
        match fs::rename(tmp_path, dest) {
            Ok(()) => return Ok(()),
            Err(err) => last_err = err,
        }
    }

    // Fallback replacement if an existing destination still blocks direct rename.
    if dest.exists() {
        match fs::remove_file(dest) {
            Ok(()) => match fs::rename(tmp_path, dest) {
                Ok(()) => return Ok(()),
                Err(err) => last_err = err,
            },
            Err(err) => last_err = err,
        }
    }

    let _ = fs::remove_file(tmp_path);
    Err(storage_err(last_err))
}
