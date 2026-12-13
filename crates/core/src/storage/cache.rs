use super::{read_json_if_exists, validate_path_segment, write_json_atomic};
use crate::error::CoreResult;
use crate::models::SubtitleDocument;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default)]
struct ProofreadMeta {
    is_manual: bool,
}

/// Disk-backed per-task cache manager isolating automatic pipeline steps (`cache[0..N]`) from `proofread.json`.
#[derive(Debug, Clone)]
pub struct TaskCacheStore {
    cache_root: PathBuf,
}

impl TaskCacheStore {
    /// Creates a cache store rooted at `cache_root`.
    pub fn new(cache_root: PathBuf) -> Self {
        Self { cache_root }
    }

    /// Returns the per-task cache directory path, keeping invalid IDs confined under `cache_root`.
    pub fn task_dir(&self, task_id: &str) -> PathBuf {
        if validate_path_segment("task_id", task_id).is_ok() {
            self.cache_root.join(task_id)
        } else {
            self.cache_root.join("_invalid_task_id")
        }
    }

    /// Atomically writes a pipeline step subtitle document to `<task_dir>/steps/<step_id>.json`.
    pub fn write_step_doc(
        &self,
        task_id: &str,
        step_id: &str,
        doc: &SubtitleDocument,
    ) -> CoreResult<PathBuf> {
        let path = self.step_file_path(task_id, step_id)?;
        write_json_atomic(&path, doc, false)?;
        Ok(path)
    }

    /// Reads a cached pipeline step subtitle document if it exists.
    pub fn read_step_doc(
        &self,
        task_id: &str,
        step_id: &str,
    ) -> CoreResult<Option<SubtitleDocument>> {
        let path = self.step_file_path(task_id, step_id)?;
        read_json_if_exists(&path)
    }

    /// Removes cached step documents for `step_ids` without touching earlier steps or `proofread.json`.
    pub fn delete_step_caches_from(&self, task_id: &str, step_ids: &[&str]) -> CoreResult<()> {
        let mut paths = Vec::with_capacity(step_ids.len());
        for step_id in step_ids {
            paths.push(self.step_file_path(task_id, step_id)?);
        }
        for path in paths {
            remove_file_if_exists(&path)?;
        }
        Ok(())
    }

    /// Atomically writes `<task_dir>/proofread.json` and records whether it reflects manual user edits.
    pub fn write_proofread(
        &self,
        task_id: &str,
        doc: &SubtitleDocument,
        is_manual: bool,
    ) -> CoreResult<PathBuf> {
        let dir = self.validated_task_dir(task_id)?;
        let proofread_path = dir.join("proofread.json");
        let meta_path = dir.join("proofread.meta.json");
        write_json_atomic(&proofread_path, doc, false)?;
        write_json_atomic(&meta_path, &ProofreadMeta { is_manual }, false)?;
        Ok(proofread_path)
    }

    /// Reads `<task_dir>/proofread.json` if it exists.
    pub fn read_proofread(&self, task_id: &str) -> CoreResult<Option<SubtitleDocument>> {
        let dir = self.validated_task_dir(task_id)?;
        read_json_if_exists(&dir.join("proofread.json"))
    }

    /// Returns `true` when `proofread.json` exists and was written with `is_manual = true`.
    pub fn has_manual_proofread_edits(&self, task_id: &str) -> CoreResult<bool> {
        let dir = self.validated_task_dir(task_id)?;
        if !dir.join("proofread.json").exists() {
            return Ok(false);
        }
        let meta: Option<ProofreadMeta> = read_json_if_exists(&dir.join("proofread.meta.json"))?;
        Ok(meta.is_some_and(|m| m.is_manual))
    }

    /// Deletes all cached artifacts for a single task.
    pub fn clear_task(&self, task_id: &str) -> CoreResult<()> {
        let dir = self.validated_task_dir(task_id)?;
        match fs::remove_dir_all(&dir) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err.into()),
        }
    }

    /// Recursively computes total cached byte size across all tasks under `cache_root`.
    pub fn total_cache_bytes(&self) -> CoreResult<u64> {
        dir_size_bytes(&self.cache_root)
    }

    /// Returns the byte size of one validated per-task cache directory (`0` when absent).
    pub fn task_cache_bytes(&self, task_id: &str) -> CoreResult<u64> {
        let dir = self.validated_task_dir(task_id)?;
        dir_size_bytes(&dir)
    }

    /// Removes all cached task directories and files inside `cache_root`.
    pub fn clear_all(&self) -> CoreResult<()> {
        let entries = match fs::read_dir(&self.cache_root) {
            Ok(entries) => entries,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(err.into()),
        };

        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                fs::remove_dir_all(path)?;
            } else {
                fs::remove_file(path)?;
            }
        }
        Ok(())
    }

    fn validated_task_dir(&self, task_id: &str) -> CoreResult<PathBuf> {
        validate_path_segment("task_id", task_id)?;
        Ok(self.cache_root.join(task_id))
    }

    fn step_file_path(&self, task_id: &str, step_id: &str) -> CoreResult<PathBuf> {
        let dir = self.validated_task_dir(task_id)?;
        validate_path_segment("step_id", step_id)?;
        Ok(dir.join("steps").join(format!("{step_id}.json")))
    }
}

fn remove_file_if_exists(path: &Path) -> CoreResult<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.into()),
    }
}

fn dir_size_bytes(dir: &Path) -> CoreResult<u64> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(err) => return Err(err.into()),
    };

    let mut total = 0u64;
    for entry in entries {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            total = total.saturating_add(dir_size_bytes(&entry.path())?);
        } else if file_type.is_file() {
            total = total.saturating_add(entry.metadata()?.len());
        }
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::CoreError;
    use crate::models::SubtitleDocument;

    #[test]
    fn cache_store_isolates_step_caches_from_proofread_and_tracks_bytes() {
        let tmp = tempfile::tempdir().unwrap();
        let store = TaskCacheStore::new(tmp.path().to_path_buf());
        let doc = SubtitleDocument::sample_two_cues();
        store.write_step_doc("t1", "step_asr", &doc).unwrap();
        assert!(!store.has_manual_proofread_edits("t1").unwrap());
        store.write_proofread("t1", &doc, true).unwrap();
        assert!(store.has_manual_proofread_edits("t1").unwrap());
        assert!(store.total_cache_bytes().unwrap() > 0);
        store.clear_task("t1").unwrap();
        assert_eq!(store.total_cache_bytes().unwrap(), 0);
    }

    #[test]
    fn step_doc_roundtrips_and_overwrites_existing_file_atomically() {
        let tmp = tempfile::tempdir().unwrap();
        let store = TaskCacheStore::new(tmp.path().to_path_buf());
        assert!(store.read_step_doc("t1", "step_asr").unwrap().is_none());

        let mut doc1 = SubtitleDocument::sample_two_cues();
        let path1 = store.write_step_doc("t1", "step_asr", &doc1).unwrap();
        assert!(path1.exists());
        assert_eq!(
            store.read_step_doc("t1", "step_asr").unwrap(),
            Some(doc1.clone())
        );

        // Overwrite existing file (verifies Windows safe replacement when dest exists)
        doc1.cues[0].source_text = "Updated first cue".to_string();
        let path2 = store.write_step_doc("t1", "step_asr", &doc1).unwrap();
        assert_eq!(path1, path2);
        assert_eq!(store.read_step_doc("t1", "step_asr").unwrap(), Some(doc1));
    }

    #[test]
    fn delete_step_caches_from_removes_only_target_steps_and_preserves_proofread() {
        let tmp = tempfile::tempdir().unwrap();
        let store = TaskCacheStore::new(tmp.path().to_path_buf());
        let doc = SubtitleDocument::sample_two_cues();

        store.write_step_doc("t1", "step_0", &doc).unwrap();
        store.write_step_doc("t1", "step_1", &doc).unwrap();
        store.write_step_doc("t1", "step_2", &doc).unwrap();
        store.write_proofread("t1", &doc, true).unwrap();

        store
            .delete_step_caches_from("t1", &["step_1", "step_2", "missing_step"])
            .unwrap();

        assert!(store.read_step_doc("t1", "step_0").unwrap().is_some());
        assert!(store.read_step_doc("t1", "step_1").unwrap().is_none());
        assert!(store.read_step_doc("t1", "step_2").unwrap().is_none());
        assert_eq!(store.read_proofread("t1").unwrap(), Some(doc));
        assert!(store.has_manual_proofread_edits("t1").unwrap());
    }

    #[test]
    fn write_proofread_non_manual_resets_manual_edits_flag_and_overwrites() {
        let tmp = tempfile::tempdir().unwrap();
        let store = TaskCacheStore::new(tmp.path().to_path_buf());
        let mut doc = SubtitleDocument::sample_two_cues();

        assert!(store.read_proofread("t1").unwrap().is_none());
        store.write_proofread("t1", &doc, true).unwrap();
        assert!(store.has_manual_proofread_edits("t1").unwrap());

        doc.cues[0].target_text = Some("新的自动译文".to_string());
        store.write_proofread("t1", &doc, false).unwrap();
        assert!(!store.has_manual_proofread_edits("t1").unwrap());
        assert_eq!(store.read_proofread("t1").unwrap(), Some(doc));
    }

    #[test]
    fn cache_store_rejects_path_traversal_and_invalid_ids() {
        let tmp = tempfile::tempdir().unwrap();
        let store = TaskCacheStore::new(tmp.path().to_path_buf());
        let doc = SubtitleDocument::sample_two_cues();

        for bad_id in [
            "",
            "   ",
            ".",
            "..",
            "../escape",
            "a/b",
            "a\\b",
            "C:evil",
            "CON",
        ] {
            assert!(matches!(
                store.write_step_doc(bad_id, "step_0", &doc),
                Err(CoreError::Storage(_))
            ));
            assert!(matches!(
                store.read_step_doc(bad_id, "step_0"),
                Err(CoreError::Storage(_))
            ));
            assert!(matches!(
                store.write_proofread(bad_id, &doc, false),
                Err(CoreError::Storage(_))
            ));
            assert!(matches!(
                store.read_proofread(bad_id),
                Err(CoreError::Storage(_))
            ));
            assert!(matches!(
                store.has_manual_proofread_edits(bad_id),
                Err(CoreError::Storage(_))
            ));
            assert!(matches!(
                store.clear_task(bad_id),
                Err(CoreError::Storage(_))
            ));
        }

        // Invalid step_id must also reject without touching valid earlier steps in same slice
        store.write_step_doc("t1", "step_0", &doc).unwrap();
        assert!(matches!(
            store.delete_step_caches_from("t1", &["step_0", "../proofread"]),
            Err(CoreError::Storage(_))
        ));
        assert!(store.read_step_doc("t1", "step_0").unwrap().is_some());

        // `task_dir` for valid id joins cleanly, and invalid id stays confined under cache_root
        assert_eq!(store.task_dir("t1"), tmp.path().join("t1"));
        assert!(store.task_dir("../escape").starts_with(tmp.path()));
    }

    #[test]
    fn task_cache_bytes_tracks_one_task_and_resets_after_clear_task() {
        let tmp = tempfile::tempdir().unwrap();
        let store = TaskCacheStore::new(tmp.path().to_path_buf());
        let doc = SubtitleDocument::sample_two_cues();

        assert_eq!(store.task_cache_bytes("t1").unwrap(), 0);

        store.write_step_doc("t1", "step_asr", &doc).unwrap();
        store.write_proofread("t1", &doc, true).unwrap();
        store.write_step_doc("t2", "step_asr", &doc).unwrap();

        let t1_bytes = store.task_cache_bytes("t1").unwrap();
        assert!(t1_bytes > 0);
        assert!(t1_bytes < store.total_cache_bytes().unwrap());

        store.clear_task("t1").unwrap();
        assert_eq!(store.task_cache_bytes("t1").unwrap(), 0);
        assert!(store.task_cache_bytes("t2").unwrap() > 0);
    }

    #[test]
    fn clear_all_clears_multiple_tasks_and_resets_total_bytes() {
        let tmp = tempfile::tempdir().unwrap();
        let store = TaskCacheStore::new(tmp.path().to_path_buf());
        let doc = SubtitleDocument::sample_two_cues();

        store.write_step_doc("t1", "step_asr", &doc).unwrap();
        store.write_proofread("t2", &doc, true).unwrap();
        assert!(store.total_cache_bytes().unwrap() > 0);

        store.clear_all().unwrap();
        assert_eq!(store.total_cache_bytes().unwrap(), 0);
        assert!(store.read_step_doc("t1", "step_asr").unwrap().is_none());
        assert!(store.read_proofread("t2").unwrap().is_none());
    }
}
