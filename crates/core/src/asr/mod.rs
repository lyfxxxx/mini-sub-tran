pub mod cloud;
pub mod local;
pub mod resolve;
pub mod trait_def;

pub use cloud::CloudAsrClient;
pub use local::LocalWhisperEngine;
pub use resolve::{
    find_model_by_name, infer_model_name_from_file, resolve_active_cloud_provider,
    resolve_asr_for_node, resolve_whisper_assets, EffectiveAsrSelection, ResolvedWhisperAssets,
};
pub use trait_def::{noop_progress, AsrEngine, AsrOutput, ProgressCallback, TimestampGranularity};

use crate::error::{CoreError, CoreResult};
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const TEMP_DIR_REMOVE_RETRIES: usize = 5;

#[derive(Debug)]
pub(crate) struct TempWorkDir {
    path: PathBuf,
    armed: bool,
}

impl TempWorkDir {
    pub(crate) fn create(prefix: &str) -> CoreResult<Self> {
        let dir_name = format!("{prefix}-{}", uuid::Uuid::new_v4().simple());
        let path = std::env::temp_dir().join(dir_name);
        std::fs::create_dir_all(&path)?;
        Ok(Self { path, armed: true })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn cleanup_now(&mut self) {
        if !self.armed {
            return;
        }
        self.armed = false;
        remove_dir_with_retry(&self.path);
    }
}

impl Drop for TempWorkDir {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        remove_dir_with_retry(&self.path);
    }
}

pub(crate) fn remove_dir_with_retry(dir: &Path) {
    for attempt in 0..TEMP_DIR_REMOVE_RETRIES {
        match std::fs::remove_dir_all(dir) {
            Ok(()) => return,
            Err(err) if err.kind() == ErrorKind::NotFound => return,
            Err(_) if attempt + 1 < TEMP_DIR_REMOVE_RETRIES => {
                std::thread::sleep(std::time::Duration::from_millis(15 * (attempt as u64 + 1)));
            }
            Err(_) => return,
        }
    }
}

/// Parses exact duration in milliseconds from a standard RIFF/WAVE header without loading audio into RAM.
pub(crate) fn parse_wav_duration_ms(path: &Path) -> Option<u64> {
    let mut file = std::fs::File::open(path).ok()?;
    let file_len = file.metadata().ok()?.len();
    if file_len < 44 {
        return None;
    }

    let mut riff_hdr = [0u8; 12];
    file.read_exact(&mut riff_hdr).ok()?;
    if &riff_hdr[0..4] != b"RIFF" || &riff_hdr[8..12] != b"WAVE" {
        return None;
    }

    let mut byte_rate: Option<u32> = None;
    let mut data_bytes: Option<u64> = None;
    let mut pos = 12u64;

    while pos + 8 <= file_len {
        file.seek(SeekFrom::Start(pos)).ok()?;
        let mut chunk_hdr = [0u8; 8];
        if file.read_exact(&mut chunk_hdr).is_err() {
            break;
        }
        let chunk_id = &chunk_hdr[0..4];
        let chunk_len = u32::from_le_bytes(chunk_hdr[4..8].try_into().ok()?) as u64;
        let payload_start = pos + 8;

        if chunk_id == b"fmt " && chunk_len >= 16 {
            let mut fmt_buf = [0u8; 16];
            file.read_exact(&mut fmt_buf).ok()?;
            let avg_bytes_per_sec = u32::from_le_bytes(fmt_buf[8..12].try_into().ok()?);
            if avg_bytes_per_sec > 0 {
                byte_rate = Some(avg_bytes_per_sec);
            }
        } else if chunk_id == b"data" {
            let remaining = file_len.saturating_sub(payload_start);
            let effective_data = if chunk_len == 0 || chunk_len == u32::MAX as u64 {
                remaining
            } else {
                chunk_len.min(remaining)
            };
            data_bytes = Some(effective_data);
            if byte_rate.is_some() {
                break;
            }
        }

        // RIFF chunks are word-aligned (padded to even byte boundary).
        let padded_len = chunk_len + (chunk_len & 1);
        pos = match payload_start.checked_add(padded_len) {
            Some(next) if next > pos => next,
            _ => break,
        };
    }

    let rate = byte_rate? as u64;
    let data = data_bytes?;
    if rate == 0 {
        return None;
    }
    Some(((data as u128 * 1000) / rate as u128) as u64)
}

pub(crate) fn normalize_whisper_lang(source_lang: Option<&str>) -> String {
    let Some(raw) = source_lang.map(str::trim).filter(|s| !s.is_empty()) else {
        return "auto".to_string();
    };
    if raw.eq_ignore_ascii_case("auto") {
        return "auto".to_string();
    }
    let normalized = raw.replace('_', "-");
    let lower = normalized.to_ascii_lowercase();
    if let Some((base, _region)) = lower.split_once('-') {
        if (2..=3).contains(&base.len()) && base.bytes().all(|b| b.is_ascii_alphabetic()) {
            return base.to_string();
        }
    }
    lower
}

pub(crate) fn validate_existing_file(path: &Path, label: &str) -> CoreResult<()> {
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => Ok(()),
        Ok(_) => Err(CoreError::Storage(format!(
            "{label} path is not a regular file: {}",
            path.display()
        ))),
        Err(err) => Err(CoreError::Storage(format!(
            "cannot access {label} file '{}': {err}",
            path.display()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_whisper_lang_strips_regional_subtags_and_preserves_auto() {
        assert_eq!(normalize_whisper_lang(None), "auto");
        assert_eq!(normalize_whisper_lang(Some("")), "auto");
        assert_eq!(normalize_whisper_lang(Some("  auto  ")), "auto");
        assert_eq!(normalize_whisper_lang(Some("zh-CN")), "zh");
        assert_eq!(normalize_whisper_lang(Some("zh_TW")), "zh");
        assert_eq!(normalize_whisper_lang(Some("en-US")), "en");
        assert_eq!(normalize_whisper_lang(Some("ja")), "ja");
    }
}
