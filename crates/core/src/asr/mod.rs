pub mod cloud;
pub mod ggml;
pub mod lid;
pub mod local;
pub mod resolve;
pub mod trait_def;

pub use cloud::CloudAsrClient;
pub use ggml::{infer_official_tier, inspect_ggml_header, GgmlHeaderInfo};
pub use lid::{
    plan_probe_windows, run_multi_point_pre_lid, select_probe_model, slice_wav_probe_windows,
    PreLidReport, ProbeWindow,
};
pub use local::LocalWhisperEngine;
pub use resolve::{
    effective_models_dir, effective_probe_dir, effective_whisper_cli_dir, fallback_model_ref,
    find_model_by_name,
    infer_model_name_from_file, local_engine_available, normalize_route_lang_key,
    probe_candidate_models, resolve_active_cloud_provider, resolve_asr_for_step,
    resolve_whisper_assets, resolve_whisper_assets_with_settings, EffectiveAsrSelection,
    PreLidOutcome, ResolvedWhisperAssets,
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

/// Parsed PCM layout of a RIFF/WAVE file, including the real `data` chunk offset.
///
/// FFmpeg output may carry `LIST`/`fact` metadata before `data`, so the 44-byte header assumption
/// is unsafe; callers must use `data_offset` when slicing PCM windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WavPcmLayout {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
    pub data_offset: u64,
    pub data_len: u64,
}

impl WavPcmLayout {
    /// `true` when the file is exactly the 16 kHz / 16-bit / mono PCM the probe expects.
    pub(crate) fn is_probe_compatible(&self) -> bool {
        self.sample_rate == 16_000 && self.channels == 1 && self.bits_per_sample == 16
    }

    pub(crate) fn bytes_per_ms(&self) -> f64 {
        let bytes_per_sample = (self.bits_per_sample as f64 / 8.0).max(1.0);
        f64::from(self.sample_rate) * f64::from(self.channels) * bytes_per_sample / 1000.0
    }
}

/// Walks the RIFF chunk list and returns the PCM layout plus the true `data` payload bounds.
pub(crate) fn read_wav_pcm_layout(path: &Path) -> Option<WavPcmLayout> {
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

    let mut layout: Option<(u32, u16, u16)> = None;
    let mut data: Option<(u64, u64)> = None;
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
            let audio_format = u16::from_le_bytes(fmt_buf[0..2].try_into().ok()?);
            // 1 = PCM, 0xFFFE = WAVE_FORMAT_EXTENSIBLE (PCM payload with an extended header).
            if audio_format != 1 && audio_format != 0xFFFE {
                return None;
            }
            let channels = u16::from_le_bytes(fmt_buf[2..4].try_into().ok()?);
            let sample_rate = u32::from_le_bytes(fmt_buf[4..8].try_into().ok()?);
            let bits_per_sample = u16::from_le_bytes(fmt_buf[14..16].try_into().ok()?);
            layout = Some((sample_rate, channels, bits_per_sample));
        } else if chunk_id == b"data" {
            let remaining = file_len.saturating_sub(payload_start);
            let effective = if chunk_len == 0 || chunk_len == u32::MAX as u64 {
                remaining
            } else {
                chunk_len.min(remaining)
            };
            data = Some((payload_start, effective));
            if layout.is_some() {
                break;
            }
        }

        let padded_len = chunk_len + (chunk_len & 1);
        pos = match payload_start.checked_add(padded_len) {
            Some(next) if next > pos => next,
            _ => break,
        };
    }

    let (sample_rate, channels, bits_per_sample) = layout?;
    let (data_offset, data_len) = data?;
    Some(WavPcmLayout {
        sample_rate,
        channels,
        bits_per_sample,
        data_offset,
        data_len,
    })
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
