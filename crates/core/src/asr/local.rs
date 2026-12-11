use super::trait_def::{AsrEngine, AsrOutput, ProgressCallback, TimestampGranularity};
use super::{normalize_whisper_lang, parse_wav_duration_ms, validate_existing_file, TempWorkDir};
use crate::error::{sanitize_secret_text, CoreError, CoreResult};
use crate::media::configure_tokio_command;
use crate::models::{
    LocalAsrBackend, LocalAsrConfig, SubtitleCue, SubtitleDocument, WordTimestamp,
};
use serde_json::Value;
use std::ffi::OsString;
use std::future::Future;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

const MAX_CAPTURED_OUTPUT_BYTES: usize = 64 * 1024;
const MAX_IN_PROGRESS_RATIO: f32 = 0.99;

/// Local `whisper.cpp` (`whisper-cli`) ASR engine with GPU/Vulkan-to-CPU fallback,
/// `-ojf` word-level JSON parsing, stderr progress tracking, and cancellation cleanup.
#[derive(Debug, Clone)]
pub struct LocalWhisperEngine {
    vulkan_bin: Option<PathBuf>,
    cpu_bin: PathBuf,
    model_path: PathBuf,
    threads: u32,
    backend_label: Option<String>,
}

impl LocalWhisperEngine {
    /// Creates a `LocalWhisperEngine` with optional accelerated binary (`vulkan`/`metal`)
    /// and mandatory CPU fallback binary.
    pub fn new(
        vulkan_bin: Option<PathBuf>,
        cpu_bin: PathBuf,
        model_path: PathBuf,
        threads: u32,
        backend_label: Option<String>,
    ) -> Self {
        Self {
            vulkan_bin,
            cpu_bin,
            model_path,
            threads: threads.max(1),
            backend_label,
        }
    }

    /// Constructs a `LocalWhisperEngine` from persisted `LocalAsrConfig`.
    pub fn from_config(config: &LocalAsrConfig) -> CoreResult<Self> {
        let model_raw = config
            .model_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                CoreError::InvalidWorkflow("local whisper model_path is not configured".to_string())
            })?;

        let primary = config
            .whisper_bin_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let cpu = config
            .cpu_whisper_bin_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);

        let (vulkan_bin, cpu_bin, backend_label) = match config.backend {
            LocalAsrBackend::CpuOnly => {
                let selected_cpu = cpu.or(primary).ok_or_else(|| {
                    CoreError::InvalidWorkflow(
                        "local whisper CPU binary path is not configured".to_string(),
                    )
                })?;
                (None, selected_cpu, Some("cpu".to_string()))
            }
            LocalAsrBackend::Auto => match (primary, cpu) {
                (Some(accel), Some(fallback_cpu)) => {
                    let label = infer_backend_label(&accel);
                    (Some(accel), fallback_cpu, Some(label))
                }
                (Some(single), None) | (None, Some(single)) => {
                    let label = infer_backend_label(&single);
                    if label == "cpu" {
                        // Explicitly a CPU build: never try it on the accelerated path.
                        (None, single, Some(label))
                    } else {
                        // A GPU-capable build (CUDA / Vulkan / Metal) selects its device at
                        // runtime, so a single binary must be tried as the accelerated one.
                        (Some(single.clone()), single, Some(label))
                    }
                }
                (None, None) => {
                    return Err(CoreError::InvalidWorkflow(
                        "local whisper binary path is not configured".to_string(),
                    ));
                }
            },
        };

        Ok(Self::new(
            vulkan_bin,
            cpu_bin,
            PathBuf::from(model_raw),
            config.threads,
            backend_label,
        ))
    }

    async fn transcribe_impl(
        &self,
        audio_wav: &Path,
        source_lang: Option<&str>,
        cancel: CancellationToken,
        on_progress: ProgressCallback,
    ) -> CoreResult<AsrOutput> {
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        validate_existing_file(audio_wav, "audio")?;
        validate_existing_file(&self.model_path, "whisper model")?;

        let wav_duration_ms = parse_wav_duration_ms(audio_wav);
        let mut gpu_fallback_to_cpu = false;

        let (doc, granularity, detected_language, backend_used) =
            if let Some(ref accel_bin) = self.vulkan_bin {
                match self
                    .run_single_binary(accel_bin, audio_wav, source_lang, &cancel, &on_progress)
                    .await
                {
                    Ok((doc, gran, lang)) => {
                        let label = self
                            .backend_label
                            .clone()
                            .unwrap_or_else(|| infer_backend_label(accel_bin));
                        (doc, gran, lang, label)
                    }
                    Err(CoreError::Cancelled) => return Err(CoreError::Cancelled),
                    Err(accel_err) => {
                        if cancel.is_cancelled() {
                            return Err(CoreError::Cancelled);
                        }
                        // Nothing to fall back to when both slots point at the same binary.
                        if self.cpu_bin == *accel_bin {
                            return Err(accel_err);
                        }
                        let (doc, gran, lang) = self
                            .run_single_binary(
                                &self.cpu_bin,
                                audio_wav,
                                source_lang,
                                &cancel,
                                &on_progress,
                            )
                            .await?;
                        gpu_fallback_to_cpu = true;
                        (doc, gran, lang, "cpu".to_string())
                    }
                }
            } else {
                let (doc, gran, lang) = self
                    .run_single_binary(&self.cpu_bin, audio_wav, source_lang, &cancel, &on_progress)
                    .await?;
                let label = self
                    .backend_label
                    .clone()
                    .unwrap_or_else(|| "cpu".to_string());
                (doc, gran, lang, label)
            };

        let cue_end_ms = doc.cues.last().map(|c| c.end_ms).unwrap_or(0);
        let duration_ms = wav_duration_ms.unwrap_or(cue_end_ms);
        on_progress(1.0);

        Ok(AsrOutput {
            document: doc,
            detected_language,
            granularity,
            backend_used,
            duration_ms,
            gpu_fallback_to_cpu,
        })
    }

    async fn run_single_binary(
        &self,
        bin_path: &Path,
        audio_wav: &Path,
        source_lang: Option<&str>,
        cancel: &CancellationToken,
        on_progress: &ProgressCallback,
    ) -> CoreResult<(SubtitleDocument, TimestampGranularity, Option<String>)> {
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }

        let mut work_dir = TempWorkDir::create("mini-sub-whisper")?;
        let out_prefix = work_dir.path().join("transcript");
        let mut json_os = out_prefix.as_os_str().to_os_string();
        json_os.push(".json");
        let json_path = PathBuf::from(json_os);

        let args = build_whisper_args(
            &self.model_path,
            audio_wav,
            &out_prefix,
            self.threads,
            source_lang,
        );

        let mut cmd = Command::new(bin_path);
        configure_tokio_command(&mut cmd);
        cmd.args(&args);
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());
        cmd.kill_on_drop(true);

        let mut child = cmd.spawn().map_err(|err| {
            if err.kind() == ErrorKind::NotFound {
                CoreError::Other(format!(
                    "whisper-cli binary not found at '{}'",
                    bin_path.display()
                ))
            } else {
                CoreError::Other(format!(
                    "failed to spawn whisper-cli '{}': {err}",
                    bin_path.display()
                ))
            }
        })?;

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let stdout_task = tokio::spawn(async move {
            let Some(mut stream) = stdout else {
                return Vec::new();
            };
            let mut captured = Vec::new();
            let mut buf = [0u8; 4096];
            while let Ok(n) = stream.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                if captured.len() < MAX_CAPTURED_OUTPUT_BYTES {
                    let rem = MAX_CAPTURED_OUTPUT_BYTES - captured.len();
                    captured.extend_from_slice(&buf[..n.min(rem)]);
                }
            }
            captured
        });

        let mut captured_stderr = Vec::new();
        let mut line_buf = Vec::new();
        let mut last_progress = -1.0_f32;
        let mut read_buf = [0u8; 4096];

        if let Some(mut stderr_stream) = stderr {
            loop {
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => {
                        let _ = child.start_kill();
                        let _ = child.wait().await;
                        stdout_task.abort();
                        let _ = stdout_task.await;
                        work_dir.cleanup_now();
                        return Err(CoreError::Cancelled);
                    }
                    read_res = stderr_stream.read(&mut read_buf) => {
                        match read_res {
                            Ok(0) => {
                                if !line_buf.is_empty() {
                                    let line = String::from_utf8_lossy(&line_buf);
                                    maybe_emit_progress(&line, &mut last_progress, on_progress);
                                    line_buf.clear();
                                }
                                break;
                            }
                            Ok(n) => {
                                let chunk = &read_buf[..n];
                                append_capped(&mut captured_stderr, chunk, MAX_CAPTURED_OUTPUT_BYTES);
                                for &b in chunk {
                                    if b == b'\n' || b == b'\r' {
                                        if !line_buf.is_empty() {
                                            let line = String::from_utf8_lossy(&line_buf);
                                            maybe_emit_progress(&line, &mut last_progress, on_progress);
                                            line_buf.clear();
                                        }
                                    } else {
                                        line_buf.push(b);
                                    }
                                }
                            }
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
                stdout_task.abort();
                let _ = stdout_task.await;
                work_dir.cleanup_now();
                return Err(CoreError::Cancelled);
            }
            wait_res = child.wait() => {
                wait_res.map_err(|err| {
                    CoreError::Other(format!("failed waiting for whisper-cli: {err}"))
                })?
            }
        };

        if cancel.is_cancelled() {
            stdout_task.abort();
            let _ = stdout_task.await;
            work_dir.cleanup_now();
            return Err(CoreError::Cancelled);
        }

        let _ = stdout_task.await;

        if !status.success() {
            let stderr_text =
                sanitize_secret_text(String::from_utf8_lossy(&captured_stderr).trim());
            work_dir.cleanup_now();
            let detail = if stderr_text.is_empty() {
                format!("whisper-cli exited with status {status}")
            } else {
                format!("whisper-cli exited with status {status}: {stderr_text}")
            };
            return Err(CoreError::Other(detail));
        }

        let raw_json = tokio::fs::read_to_string(&json_path).await.map_err(|err| {
            CoreError::Other(format!(
                "whisper-cli succeeded without producing JSON '{}': {err}",
                json_path.display()
            ))
        })?;
        work_dir.cleanup_now();

        parse_whisper_ojf_json(&raw_json)
    }
}

impl AsrEngine for LocalWhisperEngine {
    fn transcribe<'a>(
        &'a self,
        audio_wav: &'a Path,
        source_lang: Option<&'a str>,
        cancel: CancellationToken,
        on_progress: ProgressCallback,
    ) -> Pin<Box<dyn Future<Output = CoreResult<AsrOutput>> + Send + 'a>> {
        Box::pin(async move {
            self.transcribe_impl(audio_wav, source_lang, cancel, on_progress)
                .await
        })
    }
}

fn append_capped(dst: &mut Vec<u8>, src: &[u8], cap: usize) {
    if src.len() >= cap {
        dst.clear();
        dst.extend_from_slice(&src[src.len() - cap..]);
        return;
    }
    let overflow = (dst.len() + src.len()).saturating_sub(cap);
    if overflow > 0 {
        dst.drain(0..overflow);
    }
    dst.extend_from_slice(src);
}

fn maybe_emit_progress(line: &str, last_progress: &mut f32, on_progress: &ProgressCallback) {
    if let Some(ratio) = parse_whisper_progress_line(line) {
        let capped = ratio.min(MAX_IN_PROGRESS_RATIO);
        if capped > *last_progress {
            *last_progress = capped;
            on_progress(capped);
        }
    }
}

fn infer_backend_label(bin_path: &Path) -> String {
    // `bin\cuda\whisper-cli.exe` and `bin\cpu\whisper-cli.exe` share a file name,
    // so inspect the immediate parent directory as well.
    let mut name = bin_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if let Some(parent) = bin_path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
    {
        name.push('/');
        name.push_str(&parent.to_ascii_lowercase());
    }

    if name.contains("cuda") {
        "cuda".to_string()
    } else if name.contains("vulkan") {
        "vulkan".to_string()
    } else if name.contains("metal") {
        "metal".to_string()
    } else if name.contains("cpu") {
        "cpu".to_string()
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "metal".to_string()
    } else {
        "gpu".to_string()
    }
}

pub(crate) fn build_whisper_args(
    model_path: &Path,
    audio_wav: &Path,
    out_prefix: &Path,
    threads: u32,
    source_lang: Option<&str>,
) -> Vec<OsString> {
    let lang = normalize_whisper_lang(source_lang);
    vec![
        OsString::from("-m"),
        model_path.as_os_str().to_os_string(),
        OsString::from("-f"),
        audio_wav.as_os_str().to_os_string(),
        OsString::from("-ojf"),
        OsString::from("-of"),
        out_prefix.as_os_str().to_os_string(),
        OsString::from("-pp"),
        OsString::from("-t"),
        OsString::from(threads.max(1).to_string()),
        OsString::from("-l"),
        OsString::from(lang),
    ]
}

pub(crate) fn parse_whisper_progress_line(line: &str) -> Option<f32> {
    let lower = line.to_ascii_lowercase();
    let idx = lower.find("progress")?;
    let after_kw = &lower[idx + "progress".len()..];
    let (_, rhs) = after_kw.split_once('=')?;
    let pct_str = rhs.trim().split('%').next()?.trim();
    let pct: f32 = pct_str.parse().ok()?;
    if !pct.is_finite() {
        return None;
    }
    Some((pct / 100.0).clamp(0.0, 1.0))
}

pub(crate) fn parse_whisper_ojf_json(
    raw_json: &str,
) -> CoreResult<(SubtitleDocument, TimestampGranularity, Option<String>)> {
    let root: Value = serde_json::from_str(raw_json)
        .map_err(|err| CoreError::Other(format!("invalid whisper-cli JSON output: {err}")))?;
    let obj = root
        .as_object()
        .ok_or_else(|| CoreError::Other("whisper-cli JSON root is not an object".to_string()))?;

    let detected_language = obj
        .get("result")
        .and_then(|r| r.get("language"))
        .and_then(Value::as_str)
        .or_else(|| {
            obj.get("params")
                .and_then(|p| p.get("language"))
                .and_then(Value::as_str)
        })
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))
        .map(ToString::to_string);

    let transcription = obj
        .get("transcription")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            CoreError::Other("whisper-cli JSON missing 'transcription' array".to_string())
        })?;

    let mut cues = Vec::with_capacity(transcription.len());
    for seg in transcription {
        let Some(seg_obj) = seg.as_object() else {
            continue;
        };
        let text = seg_obj
            .get("text")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        if text.is_empty() {
            continue;
        }

        let (start_ms, end_ms) = parse_whisper_span_ms(seg_obj).ok_or_else(|| {
            CoreError::Other("whisper-cli segment missing timestamps/offsets".to_string())
        })?;

        let words = extract_whisper_tokens(seg_obj);
        let id = (cues.len() + 1) as u32;
        cues.push(SubtitleCue {
            id,
            start_ms,
            end_ms: end_ms.max(start_ms),
            source_text: text,
            target_text: None,
            words,
        });
    }

    let has_word_timestamps = cues
        .iter()
        .any(|c| c.words.as_ref().is_some_and(|w| !w.is_empty()));
    let granularity = if has_word_timestamps {
        TimestampGranularity::Word
    } else {
        TimestampGranularity::Segment
    };

    Ok((
        SubtitleDocument {
            cues,
            language: detected_language.clone(),
            has_word_timestamps,
        },
        granularity,
        detected_language,
    ))
}

fn extract_whisper_tokens(seg_obj: &serde_json::Map<String, Value>) -> Option<Vec<WordTimestamp>> {
    let raw_tokens = seg_obj
        .get("tokens")
        .and_then(Value::as_array)
        .or_else(|| seg_obj.get("words").and_then(Value::as_array))?;

    let mut words: Vec<WordTimestamp> = Vec::new();
    for tok in raw_tokens {
        let Some(tok_obj) = tok.as_object() else {
            continue;
        };
        let raw_text = tok_obj
            .get("text")
            .or_else(|| tok_obj.get("word"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let trimmed = raw_text.trim();
        if trimmed.is_empty() || is_whisper_special_token(trimmed) {
            continue;
        }

        let Some((start_ms, end_ms)) = parse_whisper_span_ms(tok_obj) else {
            continue;
        };
        let end_ms = end_ms.max(start_ms);

        let starts_with_ws = raw_text.chars().next().is_some_and(char::is_whitespace);
        if let Some(prev) = words.last_mut() {
            if !starts_with_ws && should_attach_to_previous_word(&prev.word, trimmed) {
                prev.word.push_str(trimmed);
                prev.end_ms = prev.end_ms.max(end_ms);
                continue;
            }
        }

        words.push(WordTimestamp {
            word: trimmed.to_string(),
            start_ms,
            end_ms,
        });
    }

    if words.is_empty() {
        None
    } else {
        Some(words)
    }
}

fn is_whisper_special_token(trimmed: &str) -> bool {
    (trimmed.starts_with("[_") && trimmed.ends_with(']'))
        || (trimmed.starts_with("<|") && trimmed.ends_with("|>"))
}

fn should_attach_to_previous_word(prev_word: &str, cur_trimmed: &str) -> bool {
    let all_punct = cur_trimmed.chars().all(is_subtitle_punctuation);
    if all_punct {
        return true;
    }
    let prev_ends_ascii_word = prev_word.chars().last().is_some_and(is_ascii_word_char);
    let cur_first = cur_trimmed.chars().next();
    matches!(
        cur_first,
        Some(ch) if prev_ends_ascii_word && (is_ascii_word_char(ch) || ch == '\'' || ch == '-')
    )
}

fn is_ascii_word_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric()
}

fn is_subtitle_punctuation(ch: char) -> bool {
    ch.is_ascii_punctuation()
        || matches!(
            ch,
            '。' | '，'
                | '！'
                | '？'
                | '、'
                | '；'
                | '：'
                | '”'
                | '“'
                | '’'
                | '‘'
                | '（'
                | '）'
        )
}

fn parse_whisper_span_ms(obj: &serde_json::Map<String, Value>) -> Option<(u64, u64)> {
    if let Some(offsets) = obj.get("offsets").and_then(Value::as_object) {
        if let (Some(from_ms), Some(to_ms)) = (
            offsets.get("from").and_then(parse_json_u64),
            offsets.get("to").and_then(parse_json_u64),
        ) {
            return Some((from_ms, to_ms));
        }
    }
    if let Some(ts) = obj.get("timestamps").and_then(Value::as_object) {
        if let (Some(from_str), Some(to_str)) = (
            ts.get("from").and_then(Value::as_str),
            ts.get("to").and_then(Value::as_str),
        ) {
            return Some((parse_hms_ms(from_str)?, parse_hms_ms(to_str)?));
        }
    }
    if let (Some(start_sec), Some(end_sec)) = (
        obj.get("start").and_then(Value::as_f64),
        obj.get("end").and_then(Value::as_f64),
    ) {
        if start_sec.is_finite() && end_sec.is_finite() {
            return Some((
                (start_sec * 1000.0).round().max(0.0) as u64,
                (end_sec * 1000.0).round().max(0.0) as u64,
            ));
        }
    }
    None
}

fn parse_json_u64(val: &Value) -> Option<u64> {
    if let Some(u) = val.as_u64() {
        Some(u)
    } else if let Some(i) = val.as_i64() {
        Some(i.max(0) as u64)
    } else {
        val.as_f64()
            .filter(|f| f.is_finite())
            .map(|f| f.round().max(0.0) as u64)
    }
}

pub(crate) fn parse_hms_ms(raw: &str) -> Option<u64> {
    let parts: Vec<&str> = raw.trim().split(':').collect();
    let (hours, minutes, secs_ms_str) = match parts.as_slice() {
        [hh, mm, ss_ms] => (hh.parse::<u64>().ok()?, mm.parse::<u64>().ok()?, *ss_ms),
        [mm, ss_ms] => (0u64, mm.parse::<u64>().ok()?, *ss_ms),
        _ => return None,
    };
    let (ss_str, frac_str) = secs_ms_str
        .split_once(',')
        .or_else(|| secs_ms_str.split_once('.'))
        .unwrap_or((secs_ms_str, "0"));
    let seconds = ss_str.trim().parse::<u64>().ok()?;
    let millis = parse_millis_fraction(frac_str)?;
    Some((hours * 3_600 + minutes * 60 + seconds) * 1_000 + millis)
}

fn parse_millis_fraction(frac: &str) -> Option<u64> {
    let digits: String = frac.trim().chars().take(3).collect();
    if digits.is_empty() {
        return Some(0);
    }
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let val = digits.parse::<u64>().ok()?;
    match digits.len() {
        1 => Some(val * 100),
        2 => Some(val * 10),
        _ => Some(val),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asr::noop_progress;
    use crate::models::LocalAsrBackend;

    #[test]
    fn parse_whisper_progress_line_parses_whisper_cpp_stderr() {
        assert_eq!(
            parse_whisper_progress_line("whisper_print_progress_callback: progress =   0%"),
            Some(0.0)
        );
        let p42 = parse_whisper_progress_line("whisper_print_progress_callback: progress =  42%")
            .unwrap();
        assert!((p42 - 0.42).abs() < 1e-5);
        assert_eq!(
            parse_whisper_progress_line("whisper_print_progress_callback: progress = 100%"),
            Some(1.0)
        );
        assert_eq!(parse_whisper_progress_line("progress = 150%"), Some(1.0));
        assert_eq!(
            parse_whisper_progress_line("whisper_init_from_file: loading model"),
            None
        );
    }

    #[test]
    fn parse_whisper_ojf_json_extracts_words_skips_special_tokens_and_handles_bpe_subwords() {
        let json = r#"{
            "result": { "language": "en" },
            "transcription": [
                {
                    "timestamps": { "from": "00:00:00,000", "to": "00:00:02,400" },
                    "offsets": { "from": 0, "to": 2400 },
                    "text": " Hello subtitle.",
                    "tokens": [
                        { "text": "[_BEG_]", "offsets": { "from": 0, "to": 0 }, "id": 50364 },
                        { "text": " Hello", "offsets": { "from": 100, "to": 700 }, "id": 2425 },
                        { "text": " sub", "offsets": { "from": 750, "to": 1200 }, "id": 1422 },
                        { "text": "title", "offsets": { "from": 1200, "to": 1950 }, "id": 7839 },
                        { "text": ".", "offsets": { "from": 1950, "to": 2200 }, "id": 13 },
                        { "text": "[_TT_120]", "offsets": { "from": 2200, "to": 2400 }, "id": 50484 }
                    ]
                }
            ]
        }"#;

        let (doc, gran, lang) = parse_whisper_ojf_json(json).unwrap();
        assert_eq!(gran, TimestampGranularity::Word);
        assert!(doc.has_word_timestamps);
        assert_eq!(lang.as_deref(), Some("en"));
        assert_eq!(doc.cues.len(), 1);
        assert_eq!(doc.cues[0].source_text, "Hello subtitle.");
        let words = doc.cues[0].words.as_ref().unwrap();
        assert_eq!(words.len(), 2);
        assert_eq!(words[0].word, "Hello");
        assert_eq!((words[0].start_ms, words[0].end_ms), (100, 700));
        assert_eq!(words[1].word, "subtitle.");
        assert_eq!((words[1].start_ms, words[1].end_ms), (750, 2200));

        // Segment-only JSON (no tokens)
        let seg_only = r#"{
            "result": { "language": "ja" },
            "transcription": [
                {
                    "offsets": { "from": 500, "to": 3000 },
                    "text": " テストです。"
                }
            ]
        }"#;
        let (seg_doc, seg_gran, seg_lang) = parse_whisper_ojf_json(seg_only).unwrap();
        assert_eq!(seg_gran, TimestampGranularity::Segment);
        assert!(!seg_doc.has_word_timestamps);
        assert_eq!(seg_lang.as_deref(), Some("ja"));
        assert_eq!(seg_doc.cues[0].source_text, "テストです。");
    }

    #[test]
    fn build_whisper_args_passes_expected_flags_and_normalizes_language() {
        let model = Path::new("/models/ggml-small.bin");
        let wav = Path::new("/tmp/audio.wav");
        let prefix = Path::new("/tmp/out");

        let auto_args = build_whisper_args(model, wav, prefix, 4, None);
        let auto_strs: Vec<String> = auto_args
            .iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert!(auto_strs
            .windows(2)
            .any(|w| w == ["-m", "/models/ggml-small.bin"]));
        assert!(auto_strs.windows(2).any(|w| w == ["-f", "/tmp/audio.wav"]));
        assert!(auto_strs.windows(2).any(|w| w == ["-of", "/tmp/out"]));
        assert!(auto_strs.windows(2).any(|w| w == ["-t", "4"]));
        assert!(auto_strs.windows(2).any(|w| w == ["-l", "auto"]));
        assert!(auto_strs.contains(&"-ojf".to_string()));
        assert!(auto_strs.contains(&"-pp".to_string()));

        let zh_args = build_whisper_args(model, wav, prefix, 8, Some("zh-CN"));
        let zh_strs: Vec<String> = zh_args
            .iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert!(zh_strs.windows(2).any(|w| w == ["-l", "zh"]));
    }

    #[tokio::test]
    async fn local_whisper_returns_cancelled_immediately_when_pre_cancelled() {
        let engine = LocalWhisperEngine::new(
            None,
            PathBuf::from("nonexistent-whisper"),
            PathBuf::from("nonexistent-model.bin"),
            4,
            None,
        );
        let cancel = CancellationToken::new();
        cancel.cancel();

        let err = engine
            .transcribe(Path::new("nonexistent.wav"), None, cancel, noop_progress())
            .await
            .unwrap_err();
        assert_eq!(err, CoreError::Cancelled);
    }

    #[test]
    fn local_whisper_from_config_respects_cpu_only_and_auto_modes() {
        let cfg = LocalAsrConfig {
            whisper_bin_path: Some("/bin/whisper-vulkan".into()),
            cpu_whisper_bin_path: Some("/bin/whisper-cpu".into()),
            model_path: Some("/models/ggml-small.bin".into()),
            model_name: "small".into(),
            backend: LocalAsrBackend::CpuOnly,
            threads: 6,
        };
        let cpu_engine = LocalWhisperEngine::from_config(&cfg).unwrap();
        assert_eq!(cpu_engine.vulkan_bin, None);
        assert_eq!(cpu_engine.cpu_bin, PathBuf::from("/bin/whisper-cpu"));
        assert_eq!(cpu_engine.threads, 6);

        let mut auto_cfg = cfg.clone();
        auto_cfg.backend = LocalAsrBackend::Auto;
        let auto_engine = LocalWhisperEngine::from_config(&auto_cfg).unwrap();
        assert_eq!(
            auto_engine.vulkan_bin,
            Some(PathBuf::from("/bin/whisper-vulkan"))
        );
        assert_eq!(auto_engine.cpu_bin, PathBuf::from("/bin/whisper-cpu"));
    }

    #[test]
    fn single_gpu_binary_is_tried_on_the_accelerated_path() {
        let mut cfg = LocalAsrConfig {
            whisper_bin_path: Some("/opt/whisper/bin/cuda/whisper-cli.exe".into()),
            cpu_whisper_bin_path: None,
            model_path: Some("/models/ggml-large-v3.bin".into()),
            model_name: "large-v3".into(),
            backend: LocalAsrBackend::Auto,
            threads: 4,
        };

        let engine = LocalWhisperEngine::from_config(&cfg).unwrap();
        assert_eq!(
            engine.vulkan_bin,
            Some(PathBuf::from("/opt/whisper/bin/cuda/whisper-cli.exe"))
        );
        assert_eq!(
            engine.cpu_bin,
            PathBuf::from("/opt/whisper/bin/cuda/whisper-cli.exe")
        );
        assert_eq!(engine.backend_label.as_deref(), Some("cuda"));

        // A binary that lives under a `cpu` directory must not be treated as accelerated.
        cfg.whisper_bin_path = Some("/opt/whisper/bin/cpu/whisper-cli.exe".into());
        let cpu_engine = LocalWhisperEngine::from_config(&cfg).unwrap();
        assert_eq!(cpu_engine.vulkan_bin, None);
        assert_eq!(cpu_engine.backend_label.as_deref(), Some("cpu"));
    }

    #[test]
    fn infer_backend_label_reads_file_name_and_parent_directory() {
        assert_eq!(
            infer_backend_label(Path::new("/w/bin/cuda/whisper-cli.exe")),
            "cuda"
        );
        assert_eq!(
            infer_backend_label(Path::new("/w/bin/cpu/whisper-cli.exe")),
            "cpu"
        );
        assert_eq!(
            infer_backend_label(Path::new("/w/bin/whisper-cli-vulkan")),
            "vulkan"
        );
        assert_eq!(infer_backend_label(Path::new("/w/bin/whisper-cli")), {
            if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
                "metal".to_string()
            } else {
                "gpu".to_string()
            }
        });
    }
}
