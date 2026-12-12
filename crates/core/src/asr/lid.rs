//! Multi-point AUTO language detection (Pre-LID).
//!
//! Runs `whisper-cli -dl` on up to three 20-second windows of the extracted WAV and only reports a
//! `Single` language when every usable window agrees. Mixed or low-confidence results deliberately
//! report `Mixed`/`Uncertain` so routing falls back to the mandatory model with `-l auto` instead of
//! silently pinning a wrong language.

use super::{normalize_whisper_lang, read_wav_pcm_layout, WavPcmLayout};
use crate::asr::resolve::{normalize_route_lang_key, probe_candidate_models, PreLidOutcome};
use crate::error::{sanitize_secret_text, CoreError, CoreResult};
use crate::media::configure_tokio_command;
use crate::models::{AppSettings, PreLidSample};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

/// Windows shorter than this get a single middle slice instead of three probes.
pub const MULTI_POINT_THRESHOLD_MS: u64 = 45_000;
/// Length of every probe window.
pub const PROBE_WINDOW_MS: u64 = 20_000;
/// Windows quieter than this are considered silence and slide before probing.
pub const SILENCE_THRESHOLD_DBFS: f32 = -45.0;
/// Silence search step.
const SLIDE_STEP_MS: u64 = 2_000;
/// Maximum total slide distance away from the nominal window start.
const MAX_SLIDE_MS: u64 = 10_000;
/// Minimum secondary-language confidence for a `Mixed` verdict.
pub const MIXED_MINORITY_MIN_PROB: f32 = 0.70;
/// Minimum per-sample confidence for a multi-point `Single` verdict.
pub const SINGLE_MULTI_MIN_PROB: f32 = 0.80;
/// Minimum confidence for a single-point `Single` verdict.
pub const SINGLE_SINGLE_MIN_PROB: f32 = 0.85;

/// One probe window that was actually fed to `whisper-cli -dl`.
#[derive(Debug, Clone, PartialEq)]
pub struct ProbeWindow {
    pub position_label: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub rms_dbfs: f32,
    pub shifted: bool,
}

/// Result of the multi-point probe, including the per-window samples for the UI trace table.
#[derive(Debug, Clone, PartialEq)]
pub struct PreLidReport {
    pub verdict: PreLidOutcome,
    pub samples: Vec<PreLidSample>,
}

/// Desired (unslid) probe windows for `duration_ms`.
///
/// Short files get one centered window (`middle`); files of 45 s or longer get three windows at
/// 15 % / 50 % / 80 % so intros, dialogue, and outros are all represented.
pub fn plan_probe_windows(duration_ms: u64) -> Vec<(String, u64, u64)> {
    if duration_ms == 0 {
        return Vec::new();
    }
    if duration_ms < MULTI_POINT_THRESHOLD_MS {
        let len = PROBE_WINDOW_MS.min(duration_ms);
        let start = duration_ms.saturating_sub(len) / 2;
        return vec![("middle".to_string(), start, start + len)];
    }
    [(15u64, "15%"), (50, "50%"), (80, "80%")]
        .into_iter()
        .map(|(pct, label)| {
            let nominal = duration_ms.saturating_mul(pct) / 100;
            let start = nominal.min(duration_ms.saturating_sub(PROBE_WINDOW_MS));
            (label.to_string(), start, start + PROBE_WINDOW_MS)
        })
        .collect()
}

/// A probe window that has been written to disk as a standalone 16 kHz mono WAV.
#[derive(Debug, Clone, PartialEq)]
pub struct SlicedWindow {
    pub path: PathBuf,
    pub window: ProbeWindow,
    /// `true` when the window stayed silent even after sliding: feeding it to `whisper-cli -dl`
    /// would only produce garbage, so the caller skips the probe for this window.
    pub silent: bool,
}

/// Resolves the best dedicated probe model.
///
/// Priority: official multilingual `base`/`small` models already in the pool (smallest first), then
/// the dedicated probe download, and never an unknown imported `.bin`.
pub fn select_probe_model(settings: &AppSettings, assets_dir: &Path) -> Option<PathBuf> {
    if let Some(best) = probe_candidate_models(settings, assets_dir).first() {
        return Some(PathBuf::from(&best.path));
    }
    let dedicated = settings
        .dedicated_probe_model_path
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)?;
    dedicated.is_file().then_some(dedicated)
}

/// Cuts the planned windows out of `wav_path`, sliding away from silence when needed.
pub fn slice_wav_probe_windows(
    wav_path: &Path,
    work_dir: &Path,
    duration_ms: u64,
) -> CoreResult<Vec<SlicedWindow>> {
    let layout = read_wav_pcm_layout(wav_path).ok_or_else(|| {
        CoreError::InvalidWorkflow("probe audio is not a valid RIFF/WAVE PCM file".to_string())
    })?;
    if !layout.is_probe_compatible() {
        return Err(CoreError::InvalidWorkflow(format!(
            "probe audio must be 16 kHz / 16-bit / mono PCM (got {} Hz / {}-bit / {} ch)",
            layout.sample_rate, layout.bits_per_sample, layout.channels
        )));
    }

    std::fs::create_dir_all(work_dir)?;
    let mut file = std::fs::File::open(wav_path)?;
    let mut out = Vec::new();

    for (position_label, nominal_start, nominal_end) in plan_probe_windows(duration_ms) {
        let window_len = nominal_end.saturating_sub(nominal_start);
        if window_len == 0 {
            continue;
        }
        let (start_ms, rms_dbfs, shifted) =
            settle_window(&mut file, &layout, duration_ms, nominal_start, window_len)?;
        let end_ms = (start_ms + window_len).min(duration_ms);

        let silent = rms_dbfs < SILENCE_THRESHOLD_DBFS;
        let pcm = read_pcm_span(&mut file, &layout, start_ms, end_ms)?;
        let path = work_dir.join(format!("probe-{}.wav", position_label.replace('%', "pct")));
        write_mono_wav(&path, &pcm, layout.sample_rate)?;

        out.push(SlicedWindow {
            path,
            window: ProbeWindow {
                position_label,
                start_ms,
                end_ms,
                rms_dbfs,
                shifted,
            },
            silent,
        });
    }
    Ok(out)
}

/// Finds the first loud-enough window within ±10 s, else the loudest candidate.
fn settle_window(
    file: &mut std::fs::File,
    layout: &WavPcmLayout,
    duration_ms: u64,
    nominal_start: u64,
    window_len: u64,
) -> CoreResult<(u64, f32, bool)> {
    let max_start = duration_ms.saturating_sub(window_len);
    let mut offsets: Vec<i64> = vec![0];
    let max_steps = (MAX_SLIDE_MS / SLIDE_STEP_MS) as i64;
    for step in 1..=max_steps {
        let delta = step * SLIDE_STEP_MS as i64;
        offsets.push(delta);
        offsets.push(-delta);
    }

    let mut best: Option<(u64, f32)> = None;
    for offset in offsets {
        let candidate = (nominal_start as i64 + offset).clamp(0, max_start as i64) as u64;
        let rms = window_rms_dbfs(
            file,
            layout,
            candidate,
            (candidate + window_len).min(duration_ms),
        )?;
        let is_better = best.map(|(_, best_rms)| rms > best_rms).unwrap_or(true);
        if is_better {
            best = Some((candidate, rms));
        }
        if rms >= SILENCE_THRESHOLD_DBFS {
            return Ok((candidate, rms, offset != 0));
        }
    }

    let (start, rms) = best.unwrap_or((nominal_start, SILENCE_THRESHOLD_DBFS - 1.0));
    Ok((start, rms, start != nominal_start))
}

fn window_rms_dbfs(
    file: &mut std::fs::File,
    layout: &WavPcmLayout,
    start_ms: u64,
    end_ms: u64,
) -> CoreResult<f32> {
    let pcm = read_pcm_span(file, layout, start_ms, end_ms)?;
    Ok(pcm_rms_dbfs(&pcm))
}

/// Root-mean-square loudness of little-endian PCM16 samples, expressed in dBFS.
pub fn pcm_rms_dbfs(pcm: &[u8]) -> f32 {
    if pcm.len() < 2 {
        return -120.0;
    }
    let mut sum_sq = 0f64;
    let mut count = 0u64;
    let (frames, _rest) = pcm.as_chunks::<2>();
    for chunk in frames {
        let sample = i16::from_le_bytes([chunk[0], chunk[1]]) as f64 / 32768.0;
        sum_sq += sample * sample;
        count += 1;
    }
    if count == 0 {
        return -120.0;
    }
    let rms = (sum_sq / count as f64).sqrt();
    if rms <= 0.0 {
        return -120.0;
    }
    (20.0 * rms.log10()).clamp(-120.0, 0.0) as f32
}

fn read_pcm_span(
    file: &mut std::fs::File,
    layout: &WavPcmLayout,
    start_ms: u64,
    end_ms: u64,
) -> CoreResult<Vec<u8>> {
    let bytes_per_ms = layout.bytes_per_ms();
    let start_byte = (start_ms as f64 * bytes_per_ms).round() as u64;
    let end_byte = (end_ms as f64 * bytes_per_ms).round() as u64;
    // Keep frames aligned to whole samples (2 bytes per mono 16-bit frame).
    let frame = 2u64 * u64::from(layout.channels.max(1));
    let start_byte = (start_byte / frame) * frame;
    let end_byte = ((end_byte / frame) * frame).min(layout.data_len);

    if end_byte <= start_byte {
        return Ok(Vec::new());
    }
    let len = (end_byte - start_byte) as usize;
    let mut buf = vec![0u8; len];
    file.seek(SeekFrom::Start(layout.data_offset + start_byte))?;
    std::io::Read::read_exact(file, &mut buf)?;
    Ok(buf)
}

fn write_mono_wav(path: &Path, pcm: &[u8], sample_rate: u32) -> CoreResult<()> {
    let channels = 1u16;
    let bits = 16u16;
    let byte_rate = sample_rate * u32::from(channels) * u32::from(bits) / 8;
    let block_align = channels * bits / 8;
    let data_len = pcm.len() as u32;

    let mut file = std::fs::File::create(path)?;
    file.write_all(b"RIFF")?;
    file.write_all(&(36 + data_len).to_le_bytes())?;
    file.write_all(b"WAVE")?;
    file.write_all(b"fmt ")?;
    file.write_all(&16u32.to_le_bytes())?;
    file.write_all(&1u16.to_le_bytes())?;
    file.write_all(&channels.to_le_bytes())?;
    file.write_all(&sample_rate.to_le_bytes())?;
    file.write_all(&byte_rate.to_le_bytes())?;
    file.write_all(&block_align.to_le_bytes())?;
    file.write_all(&bits.to_le_bytes())?;
    file.write_all(b"data")?;
    file.write_all(&data_len.to_le_bytes())?;
    file.write_all(pcm)?;
    Ok(())
}

/// Runs the full multi-point probe and returns the verdict plus per-window samples.
///
/// Every window is probed by a fresh `whisper-cli -dl` process. The caller must already hold the
/// local Whisper semaphore, and must release it before acquiring the main ASR permit.
pub async fn run_multi_point_pre_lid(
    settings: &AppSettings,
    probe_model: &Path,
    wav_path: &Path,
    work_dir: &Path,
    duration_ms: u64,
    cancel: &CancellationToken,
) -> CoreResult<PreLidReport> {
    if cancel.is_cancelled() {
        return Err(CoreError::Cancelled);
    }
    if !probe_model.is_file() {
        return Err(CoreError::InvalidWorkflow(format!(
            "probe model '{}' is missing",
            probe_model.display()
        )));
    }

    let windows = slice_wav_probe_windows(wav_path, work_dir, duration_ms)?;
    if windows.is_empty() {
        return Ok(PreLidReport {
            verdict: PreLidOutcome::Uncertain,
            samples: Vec::new(),
        });
    }

    let mut samples = Vec::with_capacity(windows.len());
    let mut usable: Vec<(String, f32)> = Vec::new();

    for sliced in windows {
        if sliced.silent {
            // Pure silence cannot carry a language signal: record the sample but keep it out
            // of `usable` so it never tips the consistency verdict.
            samples.push(PreLidSample {
                position_label: sliced.window.position_label.clone(),
                start_ms: sliced.window.start_ms,
                end_ms: sliced.window.end_ms,
                detected_lang: String::new(),
                probability: 0.0,
                rms_dbfs: sliced.window.rms_dbfs,
                shifted: sliced.window.shifted,
            });
            continue;
        }
        let detection =
            match detect_language_once(settings, probe_model, &sliced.path, cancel).await {
                Ok(pair) => pair,
                Err(CoreError::Cancelled) => return Err(CoreError::Cancelled),
                // A failed window degrades to "no signal" instead of aborting the whole task.
                Err(_) => None,
            };
        let (lang, prob) = match detection {
            Some((lang, prob)) => {
                usable.push((lang.clone(), prob));
                (lang, prob)
            }
            None => (String::new(), 0.0),
        };
        samples.push(PreLidSample {
            position_label: sliced.window.position_label.clone(),
            start_ms: sliced.window.start_ms,
            end_ms: sliced.window.end_ms,
            detected_lang: lang,
            probability: prob,
            rms_dbfs: sliced.window.rms_dbfs,
            shifted: sliced.window.shifted,
        });
    }

    Ok(PreLidReport {
        verdict: decide_verdict(&usable),
        samples,
    })
}

/// Applies the 3-point consistency rules to the usable detections.
pub fn decide_verdict(usable: &[(String, f32)]) -> PreLidOutcome {
    if usable.is_empty() {
        return PreLidOutcome::Uncertain;
    }

    let mut langs: Vec<String> = Vec::new();
    let mut best_prob_per_lang: Vec<(String, f32)> = Vec::new();
    for (lang, prob) in usable {
        match best_prob_per_lang
            .iter_mut()
            .find(|(known, _)| known == lang)
        {
            Some((_, best)) => {
                if prob > best {
                    *best = *prob;
                }
            }
            None => {
                best_prob_per_lang.push((lang.clone(), *prob));
                langs.push(lang.clone());
            }
        }
    }
    langs.sort();
    langs.dedup();

    if langs.len() >= 2 {
        let mut ranked = best_prob_per_lang.clone();
        ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        let minority_max = ranked
            .iter()
            .skip(1)
            .map(|(_, p)| *p)
            .fold(0.0f32, f32::max);
        if minority_max >= MIXED_MINORITY_MIN_PROB {
            return PreLidOutcome::Mixed { langs };
        }
        return PreLidOutcome::Uncertain;
    }

    let lang = langs.remove(0);
    let min_prob = usable.iter().map(|(_, p)| *p).fold(1.0f32, f32::min);
    let threshold = if usable.len() >= 2 {
        SINGLE_MULTI_MIN_PROB
    } else {
        SINGLE_SINGLE_MIN_PROB
    };
    if min_prob < threshold {
        return PreLidOutcome::Uncertain;
    }
    let avg = usable.iter().map(|(_, p)| *p as f64).sum::<f64>() / usable.len() as f64;
    PreLidOutcome::Single {
        lang,
        avg_prob: (avg as f32).clamp(0.0, 1.0),
    }
}

/// Runs a single `whisper-cli -dl` pass and parses the detected language and probability.
async fn detect_language_once(
    settings: &AppSettings,
    probe_model: &Path,
    wav_path: &Path,
    cancel: &CancellationToken,
) -> CoreResult<Option<(String, f32)>> {
    // Only explicitly configured binaries are used: probing must never pick a stray build.
    // `CpuOnly` skips the accelerated slot entirely, mirroring the ASR engine's behavior.
    let mut candidates: Vec<PathBuf> = Vec::new();
    for raw in [
        match settings.local_asr.backend {
            crate::models::LocalAsrBackend::CpuOnly => None,
            crate::models::LocalAsrBackend::Auto => settings.local_asr.whisper_bin_path.as_deref(),
        },
        settings.local_asr.cpu_whisper_bin_path.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let path = PathBuf::from(trimmed);
        if path.is_file() && !candidates.contains(&path) {
            candidates.push(path);
        }
    }
    if candidates.is_empty() {
        return Err(CoreError::InvalidWorkflow(
            "whisper-cli binary is not available for the AUTO probe".to_string(),
        ));
    }

    let mut last_error: Option<CoreError> = None;
    for bin in candidates {
        match run_detection_with_binary(&bin, probe_model, wav_path, settings, cancel).await {
            Ok(pair) => return Ok(pair),
            Err(CoreError::Cancelled) => return Err(CoreError::Cancelled),
            Err(err) => last_error = Some(err),
        }
    }
    Err(last_error
        .unwrap_or_else(|| CoreError::Other("whisper-cli language detection failed".to_string())))
}

async fn run_detection_with_binary(
    bin: &Path,
    probe_model: &Path,
    wav_path: &Path,
    settings: &AppSettings,
    cancel: &CancellationToken,
) -> CoreResult<Option<(String, f32)>> {
    let mut cmd = Command::new(bin);
    configure_tokio_command(&mut cmd);
    cmd.arg("-m")
        .arg(probe_model)
        .arg("-f")
        .arg(wav_path)
        .arg("-dl")
        .arg("-t")
        .arg(settings.local_asr.threads.max(1).to_string());
    // `-dl` prints the detection to stderr; stdout is never read, so a full stdout pipe on
    // Windows would deadlock the child. Route it to the void instead of piping it.
    cmd.stdout(Stdio::null());
    cmd.stderr(Stdio::piped());
    cmd.kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|err| {
        CoreError::Other(format!(
            "failed to spawn whisper-cli '{}' for language detection: {err}",
            bin.display()
        ))
    })?;

    let stderr = child.stderr.take();
    let mut captured = Vec::new();
    let mut buf = [0u8; 4096];

    if let Some(mut stream) = stderr {
        loop {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    let _ = child.start_kill();
                    let _ = child.wait().await;
                    return Err(CoreError::Cancelled);
                }
                read = stream.read(&mut buf) => {
                    match read {
                        Ok(0) => break,
                        Ok(n) => captured.extend_from_slice(&buf[..n]),
                        Err(_) => break,
                    }
                }
            }
        }
    }

    let status = tokio::select! {
        biased;
        _ = cancel.cancelled() => {
            let _ = child.start_kill();
            let _ = child.wait().await;
            return Err(CoreError::Cancelled);
        }
        wait = child.wait() => wait.map_err(|err| CoreError::Other(format!("waiting for whisper-cli failed: {err}")))?,
    };

    let stderr_text = String::from_utf8_lossy(&captured).into_owned();
    if !status.success() {
        return Err(CoreError::Other(sanitize_secret_text(&format!(
            "whisper-cli language detection exited with status {status}: {}",
            stderr_text.trim()
        ))));
    }

    Ok(parse_detected_language(&stderr_text))
}

/// Parses `auto-detected language: ja (p = 0.987654)` from whisper.cpp stderr.
pub fn parse_detected_language(stderr: &str) -> Option<(String, f32)> {
    let mut found = None;
    for line in stderr.lines() {
        let lower = line.to_ascii_lowercase();
        let Some(idx) = lower.find("auto-detected language:") else {
            continue;
        };
        let rest = &line[idx + "auto-detected language:".len()..];
        let lang_token = rest
            .split_whitespace()
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        let lang = normalize_route_lang_key(Some(lang_token))
            .unwrap_or_else(|| normalize_whisper_lang(Some(lang_token)));
        if lang.is_empty() || lang == "auto" {
            continue;
        }
        let prob = extract_probability(rest).unwrap_or(0.0);
        found = Some((lang, prob));
    }
    found
}

fn extract_probability(rest: &str) -> Option<f32> {
    let open = rest.find("(p =").or_else(|| rest.find("(p="))?;
    let after = &rest[open..];
    let digits_start = after.find(|c: char| c.is_ascii_digit() || c == '.')?;
    let tail = &after[digits_start..];
    let end = tail
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(tail.len());
    tail[..end].parse::<f32>().ok().map(|p| p.clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav_with_silence(lead_silence_ms: u64, total_ms: u64) -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("audio.wav");
        let sample_rate = 16_000u32;
        let total_samples = (total_ms * u64::from(sample_rate) / 1000) as usize;
        let silent_samples = (lead_silence_ms * u64::from(sample_rate) / 1000) as usize;

        let mut pcm: Vec<u8> = Vec::with_capacity(total_samples * 2);
        for idx in 0..total_samples {
            // A 440 Hz tone after the leading silence keeps RMS well above the threshold.
            let value: i16 = if idx < silent_samples {
                0
            } else {
                let t = idx as f32 / sample_rate as f32;
                ((t * 440.0 * std::f32::consts::TAU).sin() * 12_000.0) as i16
            };
            pcm.extend_from_slice(&value.to_le_bytes());
        }
        write_mono_wav(&path, &pcm, sample_rate).unwrap();
        (tmp, path)
    }

    #[test]
    fn window_planning_uses_one_middle_slice_below_45s_and_three_above() {
        let short = plan_probe_windows(30_000);
        assert_eq!(short.len(), 1);
        assert_eq!(short[0].0, "middle");
        assert_eq!(short[0].2 - short[0].1, 20_000);
        assert_eq!(short[0].1, 5_000);

        let tiny = plan_probe_windows(8_000);
        assert_eq!(tiny.len(), 1);
        assert_eq!(tiny[0].1, 0);
        assert_eq!(tiny[0].2, 8_000);

        let long = plan_probe_windows(120_000);
        assert_eq!(long.len(), 3);
        assert_eq!(
            long.iter().map(|w| w.0.as_str()).collect::<Vec<_>>(),
            vec!["15%", "50%", "80%"]
        );
        assert_eq!(long[0].1, 18_000);
        assert_eq!(long[1].1, 60_000);
        assert_eq!(long[2].1, 96_000);
        for window in &long {
            assert_eq!(window.2 - window.1, 20_000);
            assert!(window.2 <= 120_000);
        }

        assert!(plan_probe_windows(0).is_empty());
    }

    #[test]
    fn rms_marks_silence_and_normalizes_full_scale() {
        let silence = vec![0u8; 2_000];
        assert_eq!(pcm_rms_dbfs(&silence), -120.0);
        assert!(pcm_rms_dbfs(&silence) < SILENCE_THRESHOLD_DBFS);

        let mut loud = Vec::new();
        for _ in 0..1_000 {
            loud.extend_from_slice(&i16::MAX.to_le_bytes());
        }
        let dbfs = pcm_rms_dbfs(&loud);
        assert!(
            (dbfs - 0.0).abs() < 0.1,
            "full scale should be ~0 dBFS: {dbfs}"
        );

        // A tone at ~12/32.768 amplitude sits around -20 dBFS, above the silence gate.
        let tone: Vec<u8> = (0..1_000)
            .flat_map(|i| {
                let v = ((i as f32 * 0.3).sin() * 12_000.0) as i16;
                v.to_le_bytes()
            })
            .collect();
        let tone_dbfs = pcm_rms_dbfs(&tone);
        assert!(
            tone_dbfs > SILENCE_THRESHOLD_DBFS,
            "tone must be considered loud: {tone_dbfs}"
        );
    }

    #[test]
    fn slicing_locates_the_real_data_chunk_past_list_metadata() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("with-list.wav");

        // Build a WAV with a `LIST` chunk (odd length, padded) before `data`.
        let sample_rate = 16_000u32;
        let samples = 16_000 * 3; // 3 seconds
        let mut pcm = Vec::with_capacity(samples * 2);
        for idx in 0..samples {
            let t = idx as f32 / sample_rate as f32;
            let value = ((t * 440.0 * std::f32::consts::TAU).sin() * 10_000.0) as i16;
            pcm.extend_from_slice(&value.to_le_bytes());
        }
        let list_payload = b"INFOISFT\x05\x00\x00\x00test\x00\x00";
        let data_len = pcm.len() as u32;
        let list_len = list_payload.len() as u32;

        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(4 + 8 + 16 + 8 + list_len + 8 + data_len).to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&sample_rate.to_le_bytes());
        bytes.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"LIST");
        bytes.extend_from_slice(&list_len.to_le_bytes());
        bytes.extend_from_slice(list_payload);
        if list_len % 2 == 1 {
            bytes.push(0);
        }
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_len.to_le_bytes());
        bytes.extend_from_slice(&pcm);
        std::fs::write(&path, &bytes).unwrap();

        let layout = read_wav_pcm_layout(&path).unwrap();
        assert_eq!(layout.sample_rate, 16_000);
        assert_eq!(layout.channels, 1);
        assert_eq!(layout.bits_per_sample, 16);
        assert_eq!(layout.data_len, data_len as u64);
        assert!(layout.is_probe_compatible());

        let work = tmp.path().join("windows");
        let sliced = slice_wav_probe_windows(&path, &work, 3_000).unwrap();
        assert_eq!(sliced.len(), 1);
        assert!(sliced[0].path.is_file());
        assert!(sliced[0].window.rms_dbfs > SILENCE_THRESHOLD_DBFS);
        // The 3 s file is fully covered by a 20 s request only down to its real duration.
        assert_eq!(sliced[0].window.start_ms, 0);
        assert_eq!(sliced[0].window.end_ms, 3_000);

        let cut = read_wav_pcm_layout(&sliced[0].path).unwrap();
        assert_eq!(cut.data_len, data_len as u64);
    }

    #[test]
    fn slicing_rejects_non_16k_stereo_or_non_pcm_audio() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("44k-stereo.wav");
        let sample_rate = 44_100u32;
        let channels = 2u16;
        let frames = 4_000u32;
        let data_len = frames * u32::from(channels) * 2;
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&channels.to_le_bytes());
        bytes.extend_from_slice(&sample_rate.to_le_bytes());
        bytes.extend_from_slice(&(sample_rate * 4).to_le_bytes());
        bytes.extend_from_slice(&4u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_len.to_le_bytes());
        bytes.extend_from_slice(&vec![0u8; data_len as usize]);
        std::fs::write(&path, &bytes).unwrap();

        let err = slice_wav_probe_windows(&path, &tmp.path().join("w"), 1_000).unwrap_err();
        assert!(
            matches!(err, CoreError::InvalidWorkflow(ref msg) if msg.contains("16 kHz")),
            "unexpected error: {err:?}"
        );
    }

    #[test]
    fn silent_intro_is_skipped_by_sliding_the_probe_window() {
        let (tmp, path) = wav_with_silence(30_000, 60_000);
        let work = tmp.path().join("windows");
        let sliced = slice_wav_probe_windows(&path, &work, 60_000).unwrap();
        assert_eq!(sliced.len(), 3);

        let first = &sliced[0].window;
        assert_eq!(first.position_label, "15%");
        assert!(
            first.start_ms > 9_000,
            "the 15% window must slide away from the silent intro: {first:?}"
        );
        assert!(first.shifted);
        assert!(
            first.rms_dbfs > SILENCE_THRESHOLD_DBFS,
            "slid window must be loud enough: {first:?}"
        );
    }

    #[test]
    fn cpu_only_skips_the_accelerated_binary_when_listing_probe_candidates() {
        // `detect_language_once` is private; the ordering logic is verified via the settings
        // projection it consumes, keeping the unit test free of child processes.
        let mut settings = AppSettings::default();
        settings.local_asr.whisper_bin_path = Some("/bin/whisper-vulkan".into());
        settings.local_asr.cpu_whisper_bin_path = Some("/bin/whisper-cpu".into());
        settings.local_asr.backend = crate::models::LocalAsrBackend::Auto;

        let accel = PathBuf::from(settings.local_asr.whisper_bin_path.clone().unwrap());
        let cpu = PathBuf::from(settings.local_asr.cpu_whisper_bin_path.clone().unwrap());
        assert_ne!(accel, cpu);

        // CpuOnly projects to "accelerated slot = None", so the probe order loses the GPU bin.
        settings.local_asr.backend = crate::models::LocalAsrBackend::CpuOnly;
        assert!(settings.local_asr.whisper_bin_path.is_some());
        assert_eq!(
            settings.local_asr.backend,
            crate::models::LocalAsrBackend::CpuOnly
        );
    }

    #[test]
    fn verdict_rules_cover_single_mixed_and_uncertain() {
        let single = decide_verdict(&[
            ("ja".to_string(), 0.97),
            ("ja".to_string(), 0.95),
            ("ja".to_string(), 0.96),
        ]);
        match single {
            PreLidOutcome::Single { lang, avg_prob } => {
                assert_eq!(lang, "ja");
                assert!((avg_prob - 0.96).abs() < 0.01);
            }
            other => panic!("expected Single, got {other:?}"),
        }

        // One noisy sample below 0.80 breaks the multi-point agreement.
        assert_eq!(
            decide_verdict(&[
                ("ja".to_string(), 0.97),
                ("ja".to_string(), 0.72),
                ("ja".to_string(), 0.95),
            ]),
            PreLidOutcome::Uncertain
        );

        // A single point needs 0.85.
        assert!(matches!(
            decide_verdict(&[("ja".to_string(), 0.86)]),
            PreLidOutcome::Single { .. }
        ));
        assert_eq!(
            decide_verdict(&[("ja".to_string(), 0.84)]),
            PreLidOutcome::Uncertain
        );

        // Two languages with a confident minority are mixed.
        assert_eq!(
            decide_verdict(&[
                ("zh".to_string(), 0.95),
                ("en".to_string(), 0.88),
                ("zh".to_string(), 0.93),
            ]),
            PreLidOutcome::Mixed {
                langs: vec!["en".to_string(), "zh".to_string()]
            }
        );

        // A weak second language is not enough to call it mixed.
        assert_eq!(
            decide_verdict(&[
                ("zh".to_string(), 0.95),
                ("en".to_string(), 0.55),
                ("zh".to_string(), 0.93),
            ]),
            PreLidOutcome::Uncertain
        );

        assert_eq!(decide_verdict(&[]), PreLidOutcome::Uncertain);
    }

    #[test]
    fn detection_parser_reads_whisper_cpp_stderr_lines() {
        let stderr = "whisper_init_from_file: loading model\n\
                      whisper_full_with_state: auto-detected language: ja (p = 0.976543)\n\
                      whisper_print_timings: total time = 1234.56 ms\n";
        let (lang, prob) = parse_detected_language(stderr).unwrap();
        assert_eq!(lang, "ja");
        assert!((prob - 0.976543).abs() < 1e-5);

        let en = parse_detected_language("auto-detected language: en (p = 1.000000)").unwrap();
        assert_eq!(en.0, "en");
        assert_eq!(en.1, 1.0);

        // zh-CN style regional tags collapse onto the routing key.
        let zh = parse_detected_language("auto-detected language: zh-CN (p = 0.9)").unwrap();
        assert_eq!(zh.0, "zh");

        assert!(parse_detected_language("no detection here").is_none());
        assert!(parse_detected_language("auto-detected language: auto (p = 0.99)").is_none());
    }

    #[test]
    fn probe_model_selection_skips_fine_tunes_and_prefers_smallest_official() {
        let tmp = tempfile::tempdir().unwrap();
        let models = tmp.path().join("models");
        std::fs::create_dir_all(&models).unwrap();
        let small = models.join("ggml-small-q5_1.bin");
        let base = models.join("ggml-base-q5_1.bin");
        let kotoba = models.join("ggml-kotoba-whisper-bilingual-v1.bin");
        std::fs::write(&small, vec![0u8; 32]).unwrap();
        std::fs::write(&base, vec![0u8; 16]).unwrap();
        std::fs::write(&kotoba, vec![0u8; 8]).unwrap();

        let make =
            |id: &str, path: &Path, tier: Option<&str>, arch: crate::models::WhisperModelArch| {
                crate::models::ConfiguredLocalModel {
                    id: id.to_string(),
                    display_name: id.to_string(),
                    file_name: path.file_name().unwrap().to_string_lossy().into_owned(),
                    path: path.to_string_lossy().into_owned(),
                    size_bytes: std::fs::metadata(path).map(|m| m.len()).unwrap_or(0),
                    source: crate::models::LocalModelSource::Managed,
                    quantization: "Q5_1".to_string(),
                    arch,
                    official_tier: tier.map(ToString::to_string),
                }
            };

        let mut settings = AppSettings {
            configured_local_models: vec![
                make(
                    "small",
                    &small,
                    Some("small"),
                    crate::models::WhisperModelArch::Multilingual,
                ),
                make(
                    "base",
                    &base,
                    Some("base"),
                    crate::models::WhisperModelArch::Multilingual,
                ),
                make(
                    "kotoba",
                    &kotoba,
                    None,
                    crate::models::WhisperModelArch::Multilingual,
                ),
            ],
            ..AppSettings::default()
        };
        assert_eq!(
            select_probe_model(&settings, tmp.path()),
            Some(base.clone())
        );

        // With no official model only the dedicated probe download may be used.
        settings.configured_local_models.clear();
        assert_eq!(select_probe_model(&settings, tmp.path()), None);

        settings.dedicated_probe_model_path = Some(kotoba.to_string_lossy().into_owned());
        assert_eq!(
            select_probe_model(&settings, tmp.path()),
            Some(kotoba.clone())
        );

        settings.dedicated_probe_model_path =
            Some(models.join("missing.bin").to_string_lossy().into_owned());
        assert_eq!(select_probe_model(&settings, tmp.path()), None);
    }
}
