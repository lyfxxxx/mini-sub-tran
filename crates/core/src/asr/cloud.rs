use super::local::parse_hms_ms;
use super::trait_def::{AsrEngine, AsrOutput, ProgressCallback, TimestampGranularity};
use super::{normalize_whisper_lang, parse_wav_duration_ms, validate_existing_file, TempWorkDir};
use crate::error::{sanitize_secret_text, CoreError, CoreResult};
use crate::media::{compress_audio_for_cloud, configure_tokio_command, resolve_system_ffprobe};
use crate::models::{AsrProviderConfig, SubtitleCue, SubtitleDocument, WordTimestamp};
use crate::subtitle::parse_srt;
use reqwest::multipart::{Form, Part};
use reqwest::{Body, Client, Proxy, StatusCode};
use serde_json::Value;
use std::error::Error as StdError;
use std::ffi::OsString;
use std::future::Future;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

const DEFAULT_CHUNK_LIMIT_BYTES: u64 = 24 * 1024 * 1024;
const DEFAULT_OVERLAP_MS: u64 = 1_000;
const CLOUD_BITRATE_KBPS: u32 = 48;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const READ_TIMEOUT: Duration = Duration::from_secs(300);
const UPLOAD_STREAM_CHUNK_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AudioChunkWindow {
    pub start_ms: u64,
    pub end_ms: u64,
}

#[derive(Debug, Clone)]
struct AudioChunkFile {
    window: AudioChunkWindow,
    path: PathBuf,
}

#[derive(Debug, Clone, Copy)]
enum UploadMode {
    VerboseJsonWithWords,
    VerboseJson,
    Srt,
}

/// OpenAI Audio Transcriptions compatible Cloud ASR client with compression,
/// size-threshold overlapping chunk splitting, streaming multipart upload, and
/// mandatory timestamp validation.
#[derive(Debug, Clone)]
pub struct CloudAsrClient {
    config: AsrProviderConfig,
    api_key: String,
    ffmpeg_bin: PathBuf,
    proxy_url: Option<String>,
    chunk_limit_bytes: u64,
    overlap_ms: u64,
    client: Client,
}

impl CloudAsrClient {
    /// Creates a configured Cloud ASR client.
    pub fn new(
        config: AsrProviderConfig,
        api_key: String,
        ffmpeg_bin: PathBuf,
        proxy_url: Option<String>,
    ) -> CoreResult<Self> {
        if config.base_url.trim().is_empty() {
            return Err(CoreError::InvalidWorkflow(
                "cloud ASR base_url cannot be empty".to_string(),
            ));
        }
        if config.model.trim().is_empty() {
            return Err(CoreError::InvalidWorkflow(
                "cloud ASR model cannot be empty".to_string(),
            ));
        }

        let clean_proxy = proxy_url
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let client =
            build_asr_http_client(&config.base_url, clean_proxy.as_deref(), api_key.as_str())?;

        let chunk_limit_bytes = if config.max_file_size_bytes > 0 {
            config.max_file_size_bytes
        } else {
            DEFAULT_CHUNK_LIMIT_BYTES
        };

        Ok(Self {
            config,
            api_key,
            ffmpeg_bin,
            proxy_url: clean_proxy,
            chunk_limit_bytes,
            overlap_ms: DEFAULT_OVERLAP_MS,
            client,
        })
    }

    /// Overrides the per-upload file size threshold before FFmpeg chunk splitting triggers.
    pub fn with_chunk_limit_bytes(mut self, limit: u64) -> Self {
        self.chunk_limit_bytes = limit.max(1);
        self
    }

    /// Overrides the overlap window duration (in milliseconds) between adjacent audio chunks.
    pub fn with_overlap_ms(mut self, overlap_ms: u64) -> Self {
        self.overlap_ms = overlap_ms;
        self
    }

    /// Sends a tiny valid 16kHz silent WAV probe to `/audio/transcriptions` verifying connectivity
    /// and rejecting text-only endpoints with `CoreError::UnsupportedAsrNoTimestamps`.
    pub async fn test_connectivity(&self) -> CoreResult<TimestampGranularity> {
        let wav_bytes = build_silent_wav_bytes(500);
        let cancel = CancellationToken::new();
        let (_doc, gran, _lang) = self
            .upload_bytes_for_transcription(
                wav_bytes,
                "probe.wav".to_string(),
                "audio/wav",
                None,
                &cancel,
            )
            .await?;
        Ok(gran)
    }

    fn endpoint_url(&self) -> String {
        let trimmed = self.config.base_url.trim().trim_end_matches('/');
        if trimmed
            .to_ascii_lowercase()
            .ends_with("/audio/transcriptions")
        {
            trimmed.to_string()
        } else {
            format!("{trimmed}/audio/transcriptions")
        }
    }

    fn sanitize_error(&self, raw: &str) -> String {
        redact_asr_secrets(raw, self.proxy_url.as_deref(), &self.api_key)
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

        let mut work_dir = TempWorkDir::create("mini-sub-cloud-asr")?;
        let compressed_mp3 = work_dir.path().join("compressed.mp3");
        let total_duration_ms =
            resolve_audio_duration_ms(&self.ffmpeg_bin, audio_wav, &cancel).await?;

        compress_audio_for_cloud(
            &self.ffmpeg_bin,
            audio_wav,
            &compressed_mp3,
            CLOUD_BITRATE_KBPS,
            cancel.clone(),
        )
        .await?;
        on_progress(0.15);

        if cancel.is_cancelled() {
            work_dir.cleanup_now();
            return Err(CoreError::Cancelled);
        }

        let compressed_size = tokio::fs::metadata(&compressed_mp3).await?.len();
        let chunks = if compressed_size <= self.chunk_limit_bytes {
            vec![AudioChunkFile {
                window: AudioChunkWindow {
                    start_ms: 0,
                    end_ms: total_duration_ms,
                },
                path: compressed_mp3,
            }]
        } else {
            let _ = tokio::fs::remove_file(&compressed_mp3).await;
            self.split_audio_into_chunks(
                audio_wav,
                work_dir.path(),
                total_duration_ms,
                compressed_size,
                &cancel,
            )
            .await?
        };

        on_progress(0.25);
        let total_chunks = chunks.len().max(1);
        let mut chunk_results: Vec<(AudioChunkWindow, Vec<SubtitleCue>)> =
            Vec::with_capacity(total_chunks);
        let mut detected_language: Option<String> = None;

        for (idx, chunk) in chunks.iter().enumerate() {
            if cancel.is_cancelled() {
                work_dir.cleanup_now();
                return Err(CoreError::Cancelled);
            }

            let file_name = format!("chunk_{idx}.mp3");
            let (doc, _gran, lang) = self
                .upload_file_for_transcription(
                    &chunk.path,
                    file_name,
                    "audio/mpeg",
                    source_lang,
                    &cancel,
                )
                .await?;

            if detected_language.is_none() {
                detected_language = lang;
            }
            chunk_results.push((chunk.window, doc.cues));

            let ratio = 0.25 + 0.70 * ((idx + 1) as f32 / total_chunks as f32);
            on_progress(ratio.min(0.95));
        }

        let merged_cues = merge_chunk_cues(&chunk_results);
        let has_word_timestamps = merged_cues
            .iter()
            .any(|c| c.words.as_ref().is_some_and(|w| !w.is_empty()));
        let granularity = if has_word_timestamps {
            TimestampGranularity::Word
        } else {
            TimestampGranularity::Segment
        };

        let cue_end_ms = merged_cues.last().map(|c| c.end_ms).unwrap_or(0);
        let duration_ms = if total_duration_ms > 0 {
            total_duration_ms
        } else {
            cue_end_ms
        };

        work_dir.cleanup_now();
        on_progress(1.0);

        Ok(AsrOutput {
            document: SubtitleDocument {
                cues: merged_cues,
                language: detected_language.clone(),
                has_word_timestamps,
            },
            detected_language,
            granularity,
            backend_used: "cloud".to_string(),
            duration_ms,
            gpu_fallback_to_cpu: false,
        })
    }

    async fn split_audio_into_chunks(
        &self,
        audio_wav: &Path,
        work_dir: &Path,
        total_duration_ms: u64,
        compressed_size: u64,
        cancel: &CancellationToken,
    ) -> CoreResult<Vec<AudioChunkFile>> {
        if total_duration_ms == 0 {
            return Err(CoreError::CorruptedMedia(
                "cannot split audio with zero duration".to_string(),
            ));
        }

        let safe_target_bytes = ((self.chunk_limit_bytes as f64) * 0.85).max(1.0);
        let mut num_chunks = ((compressed_size as f64) / safe_target_bytes)
            .ceil()
            .max(2.0) as usize;

        for attempt in 0..4 {
            let windows = plan_overlapping_windows(total_duration_ms, num_chunks, self.overlap_ms);
            let mut produced = Vec::with_capacity(windows.len());
            let mut max_chunk_size = 0u64;

            for (idx, window) in windows.iter().enumerate() {
                if cancel.is_cancelled() {
                    return Err(CoreError::Cancelled);
                }
                let out_path = work_dir.join(format!("chunk_{attempt}_{idx}.mp3"));
                encode_audio_slice_mp3(
                    &self.ffmpeg_bin,
                    audio_wav,
                    window.start_ms,
                    window.end_ms.saturating_sub(window.start_ms),
                    &out_path,
                    cancel,
                )
                .await?;
                let size = tokio::fs::metadata(&out_path).await?.len();
                max_chunk_size = max_chunk_size.max(size);
                produced.push(AudioChunkFile {
                    window: *window,
                    path: out_path,
                });
            }

            if max_chunk_size <= self.chunk_limit_bytes {
                return Ok(produced);
            }

            for chunk in &produced {
                let _ = tokio::fs::remove_file(&chunk.path).await;
            }
            let ratio = ((max_chunk_size as f64) / safe_target_bytes)
                .ceil()
                .max(1.2);
            let next_chunks = ((num_chunks as f64) * ratio).ceil() as usize;
            num_chunks = next_chunks.max(num_chunks + 1);
        }

        Err(CoreError::InvalidWorkflow(format!(
            "cannot fit audio chunks under max_file_size_bytes={}",
            self.chunk_limit_bytes
        )))
    }

    async fn upload_bytes_for_transcription(
        &self,
        bytes: Vec<u8>,
        file_name: String,
        mime_str: &'static str,
        source_lang: Option<&str>,
        cancel: &CancellationToken,
    ) -> CoreResult<(SubtitleDocument, TimestampGranularity, Option<String>)> {
        self.send_with_format_fallback(
            UploadSource::Bytes(&bytes, &file_name, mime_str),
            source_lang,
            cancel,
        )
        .await
    }

    async fn upload_file_for_transcription(
        &self,
        file_path: &Path,
        file_name: String,
        mime_str: &'static str,
        source_lang: Option<&str>,
        cancel: &CancellationToken,
    ) -> CoreResult<(SubtitleDocument, TimestampGranularity, Option<String>)> {
        self.send_with_format_fallback(
            UploadSource::File(file_path, &file_name, mime_str),
            source_lang,
            cancel,
        )
        .await
    }

    async fn send_with_format_fallback(
        &self,
        source: UploadSource<'_>,
        source_lang: Option<&str>,
        cancel: &CancellationToken,
    ) -> CoreResult<(SubtitleDocument, TimestampGranularity, Option<String>)> {
        let mut mode = UploadMode::VerboseJsonWithWords;
        loop {
            let part = source.build_part().await?;
            match self
                .execute_single_upload(part, mode, source_lang, cancel)
                .await
            {
                Ok(parsed) => return Ok(parsed),
                Err(UploadOutcome::RetryWith(next_mode)) => {
                    mode = next_mode;
                }
                Err(UploadOutcome::Fatal(err)) => return Err(err),
            }
        }
    }

    async fn execute_single_upload(
        &self,
        file_part: Part,
        mode: UploadMode,
        source_lang: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<(SubtitleDocument, TimestampGranularity, Option<String>), UploadOutcome> {
        if cancel.is_cancelled() {
            return Err(UploadOutcome::Fatal(CoreError::Cancelled));
        }

        let mut form = Form::new()
            .text("model", self.config.model.clone())
            .part("file", file_part);

        match mode {
            UploadMode::VerboseJsonWithWords => {
                form = form
                    .text("response_format", "verbose_json")
                    .text("timestamp_granularities[]", "word");
            }
            UploadMode::VerboseJson => {
                form = form.text("response_format", "verbose_json");
            }
            UploadMode::Srt => {
                form = form.text("response_format", "srt");
            }
        }

        let normalized_lang = normalize_whisper_lang(source_lang);
        if normalized_lang != "auto" {
            form = form.text("language", normalized_lang);
        }

        let url = self.endpoint_url();
        let mut request = self.client.post(&url).multipart(form);
        if !self.api_key.trim().is_empty() {
            request = request.bearer_auth(self.api_key.trim());
        }

        let response = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(UploadOutcome::Fatal(CoreError::Cancelled)),
            res = request.send() => res.map_err(|err| {
                UploadOutcome::Fatal(CoreError::Other(self.sanitize_error(&format!(
                    "cloud ASR request failed: {}",
                    format_error_chain(&err)
                ))))
            })?,
        };

        let status = response.status();
        let body = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(UploadOutcome::Fatal(CoreError::Cancelled)),
            res = response.text() => res.map_err(|err| {
                UploadOutcome::Fatal(CoreError::Other(self.sanitize_error(&format!(
                    "failed to read cloud ASR response: {}",
                    format_error_chain(&err)
                ))))
            })?,
        };

        if !status.is_success() {
            if let Some(next_mode) = classify_format_rejection(status, &body, mode) {
                return Err(UploadOutcome::RetryWith(next_mode));
            }
            if is_unsupported_timestamp_error(status, &body) {
                return Err(UploadOutcome::Fatal(CoreError::UnsupportedAsrNoTimestamps));
            }
            let snippet = body.trim();
            let detail = if snippet.is_empty() {
                format!("cloud ASR failed with HTTP status {status}")
            } else {
                format!("cloud ASR failed with HTTP status {status}: {snippet}")
            };
            return Err(UploadOutcome::Fatal(CoreError::Other(
                self.sanitize_error(&detail),
            )));
        }

        if matches!(mode, UploadMode::Srt) && body.trim().is_empty() {
            return Ok((
                SubtitleDocument {
                    cues: Vec::new(),
                    language: None,
                    has_word_timestamps: false,
                },
                TimestampGranularity::Segment,
                None,
            ));
        }

        parse_cloud_asr_response(&body).map_err(UploadOutcome::Fatal)
    }
}

enum UploadSource<'a> {
    Bytes(&'a [u8], &'a str, &'static str),
    File(&'a Path, &'a str, &'static str),
}

impl<'a> UploadSource<'a> {
    async fn build_part(&self) -> CoreResult<Part> {
        match self {
            Self::Bytes(bytes, file_name, mime_str) => Part::bytes(bytes.to_vec())
                .file_name((*file_name).to_string())
                .mime_str(mime_str)
                .map_err(|err| CoreError::Other(format!("invalid multipart mime: {err}"))),
            Self::File(file_path, file_name, mime_str) => {
                build_streaming_file_part(file_path, (*file_name).to_string(), mime_str).await
            }
        }
    }
}

enum UploadOutcome {
    RetryWith(UploadMode),
    Fatal(CoreError),
}

impl AsrEngine for CloudAsrClient {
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

fn classify_format_rejection(
    status: StatusCode,
    body: &str,
    mode: UploadMode,
) -> Option<UploadMode> {
    if status != StatusCode::BAD_REQUEST && status != StatusCode::UNPROCESSABLE_ENTITY {
        return None;
    }
    let lower = body.to_ascii_lowercase();
    match mode {
        UploadMode::VerboseJsonWithWords => {
            if lower.contains("timestamp_granularities") || lower.contains("granularit") {
                Some(UploadMode::VerboseJson)
            } else if lower.contains("verbose_json") || lower.contains("response_format") {
                Some(UploadMode::Srt)
            } else {
                None
            }
        }
        UploadMode::VerboseJson => {
            if lower.contains("verbose_json") || lower.contains("response_format") {
                Some(UploadMode::Srt)
            } else {
                None
            }
        }
        UploadMode::Srt => None,
    }
}

fn is_unsupported_timestamp_error(status: StatusCode, body: &str) -> bool {
    if status != StatusCode::BAD_REQUEST && status != StatusCode::UNPROCESSABLE_ENTITY {
        return false;
    }
    let lower = body.to_ascii_lowercase();
    lower.contains("response_format")
        || lower.contains("verbose_json")
        || lower.contains("srt")
        || lower.contains("timestamp")
}

async fn build_streaming_file_part(
    path: &Path,
    file_name: String,
    mime_str: &'static str,
) -> CoreResult<Part> {
    let file = tokio::fs::File::open(path).await?;
    let stream = futures_util::stream::try_unfold(file, |mut f| async move {
        let mut buf = vec![0u8; UPLOAD_STREAM_CHUNK_BYTES];
        let n = f.read(&mut buf).await?;
        if n == 0 {
            Ok::<Option<(Vec<u8>, tokio::fs::File)>, std::io::Error>(None)
        } else {
            buf.truncate(n);
            Ok(Some((buf, f)))
        }
    });
    let body = Body::wrap_stream(stream);
    Part::stream(body)
        .file_name(file_name)
        .mime_str(mime_str)
        .map_err(|err| CoreError::Other(format!("invalid multipart mime: {err}")))
}

fn build_asr_http_client(
    base_url: &str,
    clean_proxy: Option<&str>,
    api_key: &str,
) -> CoreResult<Client> {
    let mut builder = Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT);

    if let Some(proxy_url) = clean_proxy {
        let parsed = Proxy::all(proxy_url).map_err(|err| {
            CoreError::Other(redact_asr_secrets(
                &format!("invalid proxy URL: {}", format_error_chain(&err)),
                clean_proxy,
                api_key,
            ))
        })?;
        builder = builder.proxy(parsed);
    } else if is_loopback_http_url(base_url) {
        builder = builder.no_proxy();
    }

    builder.build().map_err(|err| {
        CoreError::Other(redact_asr_secrets(
            &format!("failed to build HTTP client: {}", format_error_chain(&err)),
            clean_proxy,
            api_key,
        ))
    })
}

fn build_silent_wav_bytes(duration_ms: u32) -> Vec<u8> {
    let sample_rate: u32 = 16_000;
    let channels: u16 = 1;
    let bits_per_sample: u16 = 16;
    let byte_rate: u32 = sample_rate * channels as u32 * (bits_per_sample as u32 / 8);
    let block_align: u16 = channels * (bits_per_sample / 8);
    let num_samples = (sample_rate as u64 * duration_ms as u64) / 1000;
    let data_bytes = (num_samples * block_align as u64) as u32;
    let riff_size = 36u32 + data_bytes;

    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&bits_per_sample.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    out.resize(44 + data_bytes as usize, 0);
    out
}

async fn resolve_audio_duration_ms(
    ffmpeg_bin: &Path,
    audio_path: &Path,
    cancel: &CancellationToken,
) -> CoreResult<u64> {
    if let Some(ms) = parse_wav_duration_ms(audio_path) {
        if ms > 0 {
            return Ok(ms);
        }
    }

    let ffprobe_bin = resolve_sibling_ffprobe(ffmpeg_bin)
        .or_else(|| resolve_system_ffprobe().ok())
        .ok_or_else(|| {
            CoreError::Other("cannot determine audio duration: ffprobe missing".to_string())
        })?;

    let mut cmd = Command::new(ffprobe_bin);
    configure_tokio_command(&mut cmd);
    cmd.kill_on_drop(true);
    cmd.args([
        "-v",
        "error",
        "-show_entries",
        "format=duration",
        "-of",
        "default=noprint_wrappers=1:nokey=1",
    ])
    .arg(audio_path)
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|err| {
        if err.kind() == ErrorKind::NotFound {
            CoreError::FfmpegMissing
        } else {
            CoreError::FfmpegFailed(format!("failed to spawn ffprobe: {err}"))
        }
    })?;

    let stdout = child.stdout.take();
    let stdout_task = tokio::spawn(async move {
        let Some(mut s) = stdout else {
            return Vec::new();
        };
        let mut buf = Vec::new();
        let _ = s.read_to_end(&mut buf).await;
        buf
    });

    let status = tokio::select! {
        biased;
        _ = cancel.cancelled() => {
            let _ = child.start_kill();
            let _ = child.wait().await;
            stdout_task.abort();
            let _ = stdout_task.await;
            return Err(CoreError::Cancelled);
        }
        res = child.wait() => res.map_err(|err| {
            CoreError::FfmpegFailed(format!("failed waiting for ffprobe: {err}"))
        })?,
    };

    let bytes = stdout_task.await.unwrap_or_default();
    if !status.success() {
        return Err(CoreError::CorruptedMedia(
            "failed to probe audio duration".to_string(),
        ));
    }
    let text = String::from_utf8_lossy(&bytes).trim().to_string();
    let secs = text
        .parse::<f64>()
        .ok()
        .filter(|s| s.is_finite() && *s > 0.0);
    secs.map(|s| (s * 1000.0).round() as u64).ok_or_else(|| {
        CoreError::CorruptedMedia(format!("invalid ffprobe audio duration: '{text}'"))
    })
}

fn resolve_sibling_ffprobe(ffmpeg_bin: &Path) -> Option<PathBuf> {
    let dir = ffmpeg_bin.parent()?;
    if dir.as_os_str().is_empty() {
        return None;
    }
    let mut names = Vec::new();
    if let Some(ext) = ffmpeg_bin.extension().and_then(|e| e.to_str()) {
        names.push(format!("ffprobe.{ext}"));
    }
    #[cfg(windows)]
    names.push("ffprobe.exe".to_string());
    names.push("ffprobe".to_string());

    names
        .into_iter()
        .map(|name| dir.join(name))
        .find(|p| p.is_file())
}

async fn encode_audio_slice_mp3(
    ffmpeg_bin: &Path,
    input_wav: &Path,
    start_ms: u64,
    duration_ms: u64,
    output_mp3: &Path,
    cancel: &CancellationToken,
) -> CoreResult<()> {
    if cancel.is_cancelled() {
        return Err(CoreError::Cancelled);
    }

    let start_arg = format_ffmpeg_sec(start_ms);
    let dur_arg = format_ffmpeg_sec(duration_ms.max(1));
    let bitrate_arg = format!("{CLOUD_BITRATE_KBPS}k");

    let args = vec![
        OsString::from("-hide_banner"),
        OsString::from("-loglevel"),
        OsString::from("error"),
        OsString::from("-y"),
        OsString::from("-ss"),
        OsString::from(start_arg),
        OsString::from("-t"),
        OsString::from(dur_arg),
        OsString::from("-i"),
        input_wav.as_os_str().to_os_string(),
        OsString::from("-vn"),
        OsString::from("-sn"),
        OsString::from("-dn"),
        OsString::from("-ac"),
        OsString::from("1"),
        OsString::from("-c:a"),
        OsString::from("libmp3lame"),
        OsString::from("-b:a"),
        OsString::from(bitrate_arg),
        OsString::from("-f"),
        OsString::from("mp3"),
        OsString::from("-nostats"),
        output_mp3.as_os_str().to_os_string(),
    ];

    let mut cmd = Command::new(ffmpeg_bin);
    configure_tokio_command(&mut cmd);
    cmd.args(&args)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|err| {
        if err.kind() == ErrorKind::NotFound {
            CoreError::FfmpegMissing
        } else {
            CoreError::FfmpegFailed(format!("failed to execute ffmpeg chunker: {err}"))
        }
    })?;

    let stderr = child.stderr.take();
    let stderr_task = tokio::spawn(async move {
        let Some(mut s) = stderr else {
            return Vec::new();
        };
        let mut buf = Vec::new();
        let _ = s.read_to_end(&mut buf).await;
        buf
    });

    let status = tokio::select! {
        biased;
        _ = cancel.cancelled() => {
            let _ = child.start_kill();
            let _ = child.wait().await;
            stderr_task.abort();
            let _ = stderr_task.await;
            let _ = tokio::fs::remove_file(output_mp3).await;
            return Err(CoreError::Cancelled);
        }
        res = child.wait() => res.map_err(|err| {
            CoreError::FfmpegFailed(format!("failed waiting for ffmpeg chunker: {err}"))
        })?,
    };

    let stderr_bytes = stderr_task.await.unwrap_or_default();
    if cancel.is_cancelled() {
        let _ = tokio::fs::remove_file(output_mp3).await;
        return Err(CoreError::Cancelled);
    }
    if !status.success() {
        let _ = tokio::fs::remove_file(output_mp3).await;
        let msg = sanitize_secret_text(String::from_utf8_lossy(&stderr_bytes).trim());
        return Err(CoreError::FfmpegFailed(format!(
            "ffmpeg audio chunk split failed ({status}): {msg}"
        )));
    }

    Ok(())
}

fn format_ffmpeg_sec(ms: u64) -> String {
    let secs = ms / 1000;
    let millis = ms % 1000;
    format!("{secs}.{millis:03}")
}

fn plan_overlapping_windows(
    total_duration_ms: u64,
    num_chunks: usize,
    requested_overlap_ms: u64,
) -> Vec<AudioChunkWindow> {
    let n = num_chunks.max(1) as u64;
    let step_ms = (total_duration_ms / n).max(1);
    let effective_overlap = requested_overlap_ms.min(step_ms / 2);
    let half_before = effective_overlap / 2;
    let half_after = effective_overlap - half_before;

    let mut windows = Vec::with_capacity(n as usize);
    for idx in 0..n {
        let nom_start = (idx * total_duration_ms) / n;
        let nom_end = ((idx + 1) * total_duration_ms) / n;
        let start_ms = if idx == 0 {
            0
        } else {
            nom_start.saturating_sub(half_before)
        };
        let end_ms = if idx + 1 == n {
            total_duration_ms
        } else {
            (nom_end + half_after).min(total_duration_ms)
        };
        windows.push(AudioChunkWindow {
            start_ms,
            end_ms: end_ms.max(start_ms),
        });
    }
    windows
}

pub(crate) fn parse_cloud_asr_response(
    body: &str,
) -> CoreResult<(SubtitleDocument, TimestampGranularity, Option<String>)> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Err(CoreError::UnsupportedAsrNoTimestamps);
    }

    if let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(trimmed) {
        return parse_verbose_json_object(&obj);
    }

    if trimmed.starts_with("WEBVTT") {
        let cues = parse_vtt_cues(trimmed)?;
        return Ok((
            SubtitleDocument {
                cues,
                language: None,
                has_word_timestamps: false,
            },
            TimestampGranularity::Segment,
            None,
        ));
    }

    if trimmed.contains("-->") {
        let mut doc = parse_srt(trimmed).map_err(|_| CoreError::UnsupportedAsrNoTimestamps)?;
        doc.has_word_timestamps = false;
        return Ok((doc, TimestampGranularity::Segment, None));
    }

    Err(CoreError::UnsupportedAsrNoTimestamps)
}

fn parse_verbose_json_object(
    obj: &serde_json::Map<String, Value>,
) -> CoreResult<(SubtitleDocument, TimestampGranularity, Option<String>)> {
    let has_segments_key = obj.get("segments").and_then(Value::as_array).is_some();
    let has_words_key = obj.get("words").and_then(Value::as_array).is_some();

    if !has_segments_key && !has_words_key {
        return Err(CoreError::UnsupportedAsrNoTimestamps);
    }

    let language = obj
        .get("language")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let top_words = obj
        .get("words")
        .and_then(Value::as_array)
        .map(|arr| parse_json_words_array(arr))
        .unwrap_or_default();

    let raw_segments = obj
        .get("segments")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let mut cues = Vec::new();
    let mut any_seg_had_words = false;

    for seg in raw_segments {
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
        let Some(start_ms) = seg_obj.get("start").and_then(parse_seconds_ms) else {
            continue;
        };
        let Some(end_ms) = seg_obj.get("end").and_then(parse_seconds_ms) else {
            continue;
        };
        let seg_words = seg_obj
            .get("words")
            .and_then(Value::as_array)
            .map(|arr| parse_json_words_array(arr))
            .filter(|w| !w.is_empty());
        if seg_words.is_some() {
            any_seg_had_words = true;
        }
        let id = (cues.len() + 1) as u32;
        cues.push(SubtitleCue {
            id,
            start_ms,
            end_ms: end_ms.max(start_ms),
            source_text: text,
            target_text: None,
            words: seg_words,
        });
    }

    if !cues.is_empty() && !any_seg_had_words && !top_words.is_empty() {
        assign_top_level_words_to_cues(&mut cues, &top_words);
    } else if cues.is_empty() && !top_words.is_empty() {
        cues = group_words_into_cues(&top_words);
    }

    if cues.is_empty() {
        let plain_text = obj
            .get("text")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if !plain_text.is_empty() {
            return Err(CoreError::UnsupportedAsrNoTimestamps);
        }
        let gran = if has_words_key {
            TimestampGranularity::Word
        } else {
            TimestampGranularity::Segment
        };
        return Ok((
            SubtitleDocument {
                cues: Vec::new(),
                language: language.clone(),
                has_word_timestamps: has_words_key,
            },
            gran,
            language,
        ));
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
            language: language.clone(),
            has_word_timestamps,
        },
        granularity,
        language,
    ))
}

fn parse_json_words_array(arr: &[Value]) -> Vec<WordTimestamp> {
    let mut words = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let text = obj
            .get("word")
            .or_else(|| obj.get("text"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if text.is_empty() {
            continue;
        }
        let Some(start_ms) = obj.get("start").and_then(parse_seconds_ms) else {
            continue;
        };
        let Some(end_ms) = obj.get("end").and_then(parse_seconds_ms) else {
            continue;
        };
        words.push(WordTimestamp {
            word: text.to_string(),
            start_ms,
            end_ms: end_ms.max(start_ms),
        });
    }
    words
}

fn assign_top_level_words_to_cues(cues: &mut [SubtitleCue], words: &[WordTimestamp]) {
    if cues.is_empty() || words.is_empty() {
        return;
    }
    let mut buckets: Vec<Vec<WordTimestamp>> = vec![Vec::new(); cues.len()];
    let mut cue_idx = 0usize;

    for word in words {
        let mid = (word.start_ms + word.end_ms) / 2;
        while cue_idx + 1 < cues.len() {
            let cur_end = cues[cue_idx].end_ms;
            let next_start = cues[cue_idx + 1].start_ms;
            let boundary = (cur_end + next_start) / 2;
            if mid > cur_end && mid >= boundary {
                cue_idx += 1;
            } else {
                break;
            }
        }
        buckets[cue_idx].push(word.clone());
    }

    for (cue, bucket) in cues.iter_mut().zip(buckets) {
        if !bucket.is_empty() {
            cue.words = Some(bucket);
        }
    }
}

fn group_words_into_cues(words: &[WordTimestamp]) -> Vec<SubtitleCue> {
    let mut cues = Vec::new();
    let mut current: Vec<WordTimestamp> = Vec::new();

    for word in words {
        let gap_break = current
            .last()
            .is_some_and(|prev| word.start_ms.saturating_sub(prev.end_ms) > 650);
        if gap_break && !current.is_empty() {
            flush_word_group(&mut cues, &mut current);
        }
        let ends_sentence = word
            .word
            .chars()
            .last()
            .is_some_and(|c| matches!(c, '.' | '!' | '?' | '。' | '！' | '？'));
        current.push(word.clone());
        if ends_sentence || current.len() >= 14 {
            flush_word_group(&mut cues, &mut current);
        }
    }
    if !current.is_empty() {
        flush_word_group(&mut cues, &mut current);
    }
    cues
}

fn flush_word_group(cues: &mut Vec<SubtitleCue>, current: &mut Vec<WordTimestamp>) {
    let start_ms = current.first().map(|w| w.start_ms).unwrap_or(0);
    let end_ms = current.last().map(|w| w.end_ms).unwrap_or(start_ms);
    let source_text = current
        .iter()
        .map(|w| w.word.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let id = (cues.len() + 1) as u32;
    cues.push(SubtitleCue {
        id,
        start_ms,
        end_ms: end_ms.max(start_ms),
        source_text,
        target_text: None,
        words: Some(std::mem::take(current)),
    });
}

fn parse_seconds_ms(val: &Value) -> Option<u64> {
    let secs = val.as_f64()?;
    if secs.is_finite() && secs >= 0.0 {
        Some((secs * 1000.0).round() as u64)
    } else {
        None
    }
}

fn parse_vtt_cues(raw: &str) -> CoreResult<Vec<SubtitleCue>> {
    let normalized = raw
        .trim_start_matches('\u{FEFF}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");

    let mut cues = Vec::new();
    let mut block: Vec<&str> = Vec::new();
    for line in normalized.lines() {
        if line.trim().is_empty() {
            if !block.is_empty() {
                if let Some(cue) = parse_vtt_block(&block, (cues.len() + 1) as u32)? {
                    cues.push(cue);
                }
                block.clear();
            }
        } else {
            block.push(line);
        }
    }
    if !block.is_empty() {
        if let Some(cue) = parse_vtt_block(&block, (cues.len() + 1) as u32)? {
            cues.push(cue);
        }
    }
    Ok(cues)
}

fn parse_vtt_block(lines: &[&str], next_id: u32) -> CoreResult<Option<SubtitleCue>> {
    let first = lines[0].trim();
    if first.starts_with("WEBVTT") || first.starts_with("NOTE") || first.starts_with("STYLE") {
        return Ok(None);
    }
    let ts_idx = lines
        .iter()
        .position(|l| l.contains("-->"))
        .ok_or(CoreError::UnsupportedAsrNoTimestamps)?;
    let (start_raw, end_rest) = lines[ts_idx]
        .split_once("-->")
        .ok_or(CoreError::UnsupportedAsrNoTimestamps)?;
    let end_raw = end_rest.split_whitespace().next().unwrap_or("");
    let start_ms = parse_hms_ms(start_raw).ok_or(CoreError::UnsupportedAsrNoTimestamps)?;
    let end_ms = parse_hms_ms(end_raw).ok_or(CoreError::UnsupportedAsrNoTimestamps)?;
    let text = lines[ts_idx + 1..].join("\n").trim().to_string();
    if text.is_empty() {
        return Ok(None);
    }
    Ok(Some(SubtitleCue {
        id: next_id,
        start_ms,
        end_ms: end_ms.max(start_ms),
        source_text: text,
        target_text: None,
        words: None,
    }))
}

pub(crate) fn merge_chunk_cues(
    chunk_results: &[(AudioChunkWindow, Vec<SubtitleCue>)],
) -> Vec<SubtitleCue> {
    let mut merged: Vec<SubtitleCue> = Vec::new();

    for (chunk_idx, (window, raw_cues)) in chunk_results.iter().enumerate() {
        let shifted: Vec<SubtitleCue> = raw_cues
            .iter()
            .filter(|c| !c.source_text.trim().is_empty())
            .map(|c| shift_cue(c, window.start_ms))
            .collect();

        if chunk_idx == 0 || merged.is_empty() {
            merged.extend(shifted);
            continue;
        }

        let prev_window = chunk_results[chunk_idx - 1].0;
        let overlap_start = window.start_ms;
        let overlap_end = prev_window.end_ms.max(overlap_start);

        for curr in shifted {
            merge_single_boundary_cue(&mut merged, curr, overlap_start, overlap_end);
        }
    }

    enforce_strict_monotonic_timeline(&mut merged);
    for (idx, cue) in merged.iter_mut().enumerate() {
        cue.id = (idx + 1) as u32;
    }
    merged
}

fn shift_cue(cue: &SubtitleCue, offset_ms: u64) -> SubtitleCue {
    let start_ms = cue.start_ms.saturating_add(offset_ms);
    let end_ms = cue.end_ms.saturating_add(offset_ms).max(start_ms);
    let words = cue.words.as_ref().map(|ws| {
        ws.iter()
            .map(|w| {
                let ws_start = w.start_ms.saturating_add(offset_ms);
                let ws_end = w.end_ms.saturating_add(offset_ms).max(ws_start);
                WordTimestamp {
                    word: w.word.clone(),
                    start_ms: ws_start,
                    end_ms: ws_end,
                }
            })
            .collect()
    });
    SubtitleCue {
        id: cue.id,
        start_ms,
        end_ms,
        source_text: cue.source_text.trim().to_string(),
        target_text: cue.target_text.clone(),
        words,
    }
}

fn merge_single_boundary_cue(
    merged: &mut Vec<SubtitleCue>,
    curr: SubtitleCue,
    overlap_start: u64,
    overlap_end: u64,
) {
    let search_start = overlap_start.saturating_sub(300);
    let mut candidate_indices = Vec::new();
    for (idx, existing) in merged.iter().enumerate().rev() {
        if existing.end_ms < search_start {
            break;
        }
        candidate_indices.push(idx);
    }
    candidate_indices.reverse();

    for idx in candidate_indices {
        let existing = &merged[idx];
        if is_exact_or_containment_duplicate(existing, &curr, overlap_start, overlap_end) {
            let winner = select_preferred_cue(existing, &curr, overlap_start, overlap_end);
            merged[idx] = winner;
            return;
        }
        if let Some(stitched) =
            try_stitch_straddling_cues(existing, &curr, overlap_start, overlap_end)
        {
            merged[idx] = stitched;
            return;
        }
        if is_fuzzy_token_duplicate(existing, &curr, overlap_start, overlap_end) {
            let winner = select_preferred_cue(existing, &curr, overlap_start, overlap_end);
            merged[idx] = winner;
            return;
        }
    }

    merged.push(curr);
}

fn boundary_windows_overlap(
    a: &SubtitleCue,
    b: &SubtitleCue,
    overlap_start: u64,
    overlap_end: u64,
) -> Option<bool> {
    if a.end_ms + 250 < overlap_start || b.start_ms > overlap_end + 250 {
        return None;
    }
    let time_overlap = a.end_ms.min(b.end_ms) > a.start_ms.max(b.start_ms);
    let close_in_time = b.start_ms <= a.end_ms + 250 && a.start_ms <= b.end_ms + 250;
    if time_overlap || close_in_time {
        Some(time_overlap)
    } else {
        None
    }
}

fn is_exact_or_containment_duplicate(
    a: &SubtitleCue,
    b: &SubtitleCue,
    overlap_start: u64,
    overlap_end: u64,
) -> bool {
    let Some(time_overlap) = boundary_windows_overlap(a, b, overlap_start, overlap_end) else {
        return false;
    };
    let norm_a = normalize_cmp_text(&a.source_text);
    let norm_b = normalize_cmp_text(&b.source_text);
    if norm_a.is_empty() || norm_b.is_empty() {
        return false;
    }
    if norm_a == norm_b {
        return true;
    }
    if time_overlap && (norm_a.contains(&norm_b) || norm_b.contains(&norm_a)) {
        let min_len = norm_a.len().min(norm_b.len());
        let max_len = norm_a.len().max(norm_b.len());
        return min_len >= 4 || min_len * 2 >= max_len;
    }
    false
}

fn is_fuzzy_token_duplicate(
    a: &SubtitleCue,
    b: &SubtitleCue,
    overlap_start: u64,
    overlap_end: u64,
) -> bool {
    let Some(true) = boundary_windows_overlap(a, b, overlap_start, overlap_end) else {
        return false;
    };
    let norm_a = normalize_cmp_text(&a.source_text);
    let norm_b = normalize_cmp_text(&b.source_text);
    let tokens_a: Vec<&str> = norm_a.split_whitespace().collect();
    let tokens_b: Vec<&str> = norm_b.split_whitespace().collect();
    if tokens_a.is_empty() || tokens_b.is_empty() {
        return false;
    }
    let common = tokens_a.iter().filter(|t| tokens_b.contains(t)).count();
    let max_tokens = tokens_a.len().max(tokens_b.len());
    common >= 2 && common * 2 >= max_tokens
}

fn select_preferred_cue(
    a: &SubtitleCue,
    b: &SubtitleCue,
    overlap_start: u64,
    overlap_end: u64,
) -> SubtitleCue {
    let a_truncated_at_end = a.end_ms + 200 >= overlap_end && b.end_ms > a.end_ms + 100;
    let b_truncated_at_start = b.start_ms <= overlap_start + 200 && a.start_ms + 100 < b.start_ms;

    if b_truncated_at_start && !a_truncated_at_end {
        return a.clone();
    }
    if a_truncated_at_end && !b_truncated_at_start {
        return b.clone();
    }

    let norm_a_len = normalize_cmp_text(&a.source_text).len();
    let norm_b_len = normalize_cmp_text(&b.source_text).len();
    if norm_b_len > norm_a_len {
        b.clone()
    } else {
        a.clone()
    }
}

fn try_stitch_straddling_cues(
    a: &SubtitleCue,
    b: &SubtitleCue,
    _overlap_start: u64,
    overlap_end: u64,
) -> Option<SubtitleCue> {
    if a.end_ms + 300 < overlap_end || b.start_ms > overlap_end + 250 {
        return None;
    }
    if a.end_ms.min(b.end_ms) <= a.start_ms.max(b.start_ms) {
        return None;
    }

    let a_tokens: Vec<&str> = a.source_text.split_whitespace().collect();
    let b_tokens: Vec<&str> = b.source_text.split_whitespace().collect();
    if a_tokens.is_empty() || b_tokens.is_empty() {
        return None;
    }

    let max_k = a_tokens.len().min(b_tokens.len());
    let mut best_k = 0usize;
    for k in (1..=max_k).rev() {
        let suffix_matches = a_tokens[a_tokens.len() - k..]
            .iter()
            .zip(&b_tokens[..k])
            .all(|(x, y)| normalize_cmp_text(x) == normalize_cmp_text(y));
        if suffix_matches {
            best_k = k;
            break;
        }
    }
    if best_k == 0 {
        return None;
    }

    let mut combined_tokens = a_tokens.clone();
    combined_tokens.extend_from_slice(&b_tokens[best_k..]);
    let combined_text = combined_tokens.join(" ");

    let merged_words = match (&a.words, &b.words) {
        (Some(aw), Some(bw)) => {
            let mut out = aw.clone();
            let cutoff = aw.last().map(|w| w.end_ms).unwrap_or(a.end_ms);
            for w in bw.iter().skip(best_k) {
                if w.end_ms > cutoff || w.start_ms >= a.end_ms {
                    out.push(w.clone());
                }
            }
            Some(out)
        }
        (Some(aw), None) => Some(aw.clone()),
        (None, Some(bw)) => Some(bw.clone()),
        (None, None) => None,
    };

    Some(SubtitleCue {
        id: a.id,
        start_ms: a.start_ms,
        end_ms: b.end_ms.max(a.end_ms),
        source_text: combined_text,
        target_text: a.target_text.clone(),
        words: merged_words,
    })
}

fn normalize_cmp_text(raw: &str) -> String {
    raw.trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|c| !c.is_ascii_punctuation() || *c == '\'' || *c == '-')
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn enforce_strict_monotonic_timeline(cues: &mut [SubtitleCue]) {
    for i in 1..cues.len() {
        let prev_start = cues[i - 1].start_ms;
        let prev_end = cues[i - 1].end_ms;
        if cues[i].start_ms < prev_end {
            if cues[i].start_ms > prev_start && prev_end > cues[i].start_ms {
                let midpoint = (prev_end + cues[i].start_ms) / 2;
                if midpoint > prev_start && midpoint < cues[i].end_ms {
                    cues[i - 1].end_ms = midpoint;
                    cues[i].start_ms = midpoint;
                } else {
                    cues[i].start_ms = prev_end;
                }
            } else {
                cues[i].start_ms = prev_end;
            }
            cues[i].end_ms = cues[i].end_ms.max(cues[i].start_ms);
        }
        clamp_words_to_cue(&mut cues[i - 1]);
    }
    if let Some(last) = cues.last_mut() {
        clamp_words_to_cue(last);
    }
}

fn clamp_words_to_cue(cue: &mut SubtitleCue) {
    let Some(words) = cue.words.as_mut() else {
        return;
    };
    let mut cursor = cue.start_ms;
    for w in words.iter_mut() {
        w.start_ms = w.start_ms.clamp(cursor, cue.end_ms);
        w.end_ms = w.end_ms.clamp(w.start_ms, cue.end_ms);
        cursor = w.end_ms;
    }
}

fn is_loopback_http_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    let Some(rest) = lower
        .strip_prefix("http://")
        .or_else(|| lower.strip_prefix("https://"))
    else {
        return false;
    };
    let host_port = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = if let Some(after_bracket) = host_port.strip_prefix('[') {
        after_bracket.split(']').next().unwrap_or("")
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

fn format_error_chain(err: &dyn StdError) -> String {
    let mut out = err.to_string();
    let mut current = err.source();
    while let Some(source) = current {
        let msg = source.to_string();
        if !out.contains(&msg) {
            out.push_str(": ");
            out.push_str(&msg);
        }
        current = source.source();
    }
    out
}

fn redact_asr_secrets(raw: &str, proxy: Option<&str>, api_key: &str) -> String {
    let mut sanitized = sanitize_secret_text(raw);
    let trimmed_key = api_key.trim();
    if !trimmed_key.is_empty() {
        sanitized = sanitized.replace(trimmed_key, "[REDACTED]");
    }
    if let Some(proxy_url) = proxy {
        if let Some((user, pass)) = extract_proxy_userinfo(proxy_url) {
            if !pass.is_empty() {
                sanitized = sanitized.replace(pass, "[REDACTED]");
            }
            if !user.is_empty() && !matches!(user, "http" | "https" | "socks" | "socks5") {
                sanitized = sanitized.replace(user, "[REDACTED]");
            }
        }
    }
    sanitized
}

fn extract_proxy_userinfo(proxy_url: &str) -> Option<(&str, &str)> {
    let after_scheme = proxy_url.split_once("://")?.1;
    let authority = after_scheme.split(['/', '?', '#']).next()?;
    let userinfo = authority.rsplit_once('@')?.0;
    match userinfo.split_once(':') {
        Some((user, pass)) => Some((user, pass)),
        None => Some((userinfo, "")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::sanitize_secret_text;
    use crate::models::{Currency, WordTimestamp};

    fn test_config(base_url: &str) -> AsrProviderConfig {
        AsrProviderConfig {
            id: "asr-test".to_string(),
            name: "Test Cloud ASR".to_string(),
            base_url: base_url.to_string(),
            model: "whisper-1".to_string(),
            api_key_secret_ref: "asr_key".to_string(),
            max_file_size_bytes: 24 * 1024 * 1024,
            price_per_minute: Some(0.006),
            currency: Currency::Usd,
            enabled: true,
        }
    }

    #[test]
    fn parse_verbose_json_word_and_segment_timestamps() {
        let openai_words_json = r#"{
            "task": "transcribe",
            "language": "en",
            "duration": 5.2,
            "text": "Hello world. Welcome back.",
            "words": [
                { "word": "Hello", "start": 0.10, "end": 0.55 },
                { "word": "world", "start": 0.60, "end": 1.15 },
                { "word": "Welcome", "start": 2.10, "end": 2.65 },
                { "word": "back", "start": 2.70, "end": 3.20 }
            ],
            "segments": [
                { "id": 0, "start": 0.0, "end": 1.30, "text": " Hello world." },
                { "id": 1, "start": 2.0, "end": 3.40, "text": " Welcome back." }
            ]
        }"#;

        let (doc, gran, lang) = parse_cloud_asr_response(openai_words_json).unwrap();
        assert_eq!(gran, TimestampGranularity::Word);
        assert!(doc.has_word_timestamps);
        assert_eq!(lang.as_deref(), Some("en"));
        assert_eq!(doc.language.as_deref(), Some("en"));
        assert_eq!(doc.cues.len(), 2);
        assert_eq!(doc.cues[0].source_text, "Hello world.");
        assert_eq!(doc.cues[0].start_ms, 0);
        assert_eq!(doc.cues[0].end_ms, 1300);
        let words0 = doc.cues[0].words.as_ref().unwrap();
        assert_eq!(words0.len(), 2);
        assert_eq!(words0[0].word, "Hello");
        assert_eq!(words0[0].start_ms, 100);
        assert_eq!(words0[1].word, "world");

        let words1 = doc.cues[1].words.as_ref().unwrap();
        assert_eq!(words1.len(), 2);
        assert_eq!(words1[0].word, "Welcome");
        assert_eq!(words1[1].word, "back");

        // Segment-only verbose_json (no words array)
        let segment_only_json = r#"{
            "language": "ja",
            "duration": 4.0,
            "text": "こんにちは",
            "segments": [
                { "id": 0, "start": 0.25, "end": 2.50, "text": " こんにちは " }
            ]
        }"#;
        let (seg_doc, seg_gran, seg_lang) = parse_cloud_asr_response(segment_only_json).unwrap();
        assert_eq!(seg_gran, TimestampGranularity::Segment);
        assert!(!seg_doc.has_word_timestamps);
        assert_eq!(seg_lang.as_deref(), Some("ja"));
        assert_eq!(seg_doc.cues.len(), 1);
        assert_eq!(seg_doc.cues[0].start_ms, 250);
        assert_eq!(seg_doc.cues[0].end_ms, 2500);
        assert_eq!(seg_doc.cues[0].words, None);
    }

    #[test]
    fn parse_srt_and_vtt_segment_only_responses() {
        let srt = "1\n00:00:00,500 --> 00:00:02,000\nFirst line\n\n2\n00:00:02,500 --> 00:00:04,000\nSecond line\n";
        let (srt_doc, srt_gran, _) = parse_cloud_asr_response(srt).unwrap();
        assert_eq!(srt_gran, TimestampGranularity::Segment);
        assert!(!srt_doc.has_word_timestamps);
        assert_eq!(srt_doc.cues.len(), 2);
        assert_eq!(srt_doc.cues[0].source_text, "First line");
        assert_eq!(srt_doc.cues[1].end_ms, 4000);

        let vtt = "WEBVTT\n\n00:00:01.000 --> 00:00:03.250\nWebVTT cue one\n\n00:04.000 --> 00:06.500\nWebVTT cue two\n";
        let (vtt_doc, vtt_gran, _) = parse_cloud_asr_response(vtt).unwrap();
        assert_eq!(vtt_gran, TimestampGranularity::Segment);
        assert!(!vtt_doc.has_word_timestamps);
        assert_eq!(vtt_doc.cues.len(), 2);
        assert_eq!(vtt_doc.cues[0].start_ms, 1000);
        assert_eq!(vtt_doc.cues[1].start_ms, 4000);
        assert_eq!(vtt_doc.cues[1].end_ms, 6500);
    }

    #[test]
    fn rejects_text_only_responses_with_unsupported_asr_no_timestamps() {
        for payload in [
            r#"{"text": "hello world"}"#,
            r#"{"text": ""}"#,
            r#"{"text": "spoken words without timestamps", "segments": []}"#,
            "plain text response without timestamps",
        ] {
            let err = parse_cloud_asr_response(payload).unwrap_err();
            assert_eq!(
                err,
                CoreError::UnsupportedAsrNoTimestamps,
                "expected UnsupportedAsrNoTimestamps for payload: {payload}"
            );
        }

        // Connectivity probe with silent WAV also rejects text-only JSON without segments/words keys
        let err = parse_cloud_asr_response(r#"{"text": "hello"}"#).unwrap_err();
        assert_eq!(err, CoreError::UnsupportedAsrNoTimestamps);

        // Connectivity probe with explicit empty segments/words keys succeeds
        let (_, probe_gran, _) = parse_cloud_asr_response(
            r#"{"task":"transcribe","language":"en","duration":0.5,"text":"","segments":[],"words":[]}"#,
        )
        .unwrap();
        assert_eq!(probe_gran, TimestampGranularity::Word);
    }

    #[test]
    fn accepts_silent_timestamped_responses_while_still_rejecting_text_only() {
        for silent_payload in [
            r#"{"task":"transcribe","language":"en","duration":8.0,"text":"","segments":[],"words":[]}"#,
            r#"{"language":"en","duration":8.0,"text":"","segments":[]}"#,
            "WEBVTT\n\n",
        ] {
            let (doc, _, _) = parse_cloud_asr_response(silent_payload).unwrap_or_else(|e| {
                panic!("expected silent payload to succeed: {silent_payload}: {e:?}")
            });
            assert!(doc.cues.is_empty());
        }

        for text_only_payload in [
            r#"{"text": "hello"}"#,
            r#"{"text": ""}"#,
            r#"{"text": "", "segments": null}"#,
            r#"{"text": "spoken words", "segments": []}"#,
            "plain text",
        ] {
            let err = parse_cloud_asr_response(text_only_payload).unwrap_err();
            assert_eq!(
                err,
                CoreError::UnsupportedAsrNoTimestamps,
                "must reject text-only payload: {text_only_payload}"
            );
        }
    }

    #[test]
    fn merges_overlapping_chunks_with_global_offset_and_zero_duplicates() {
        let chunk0 = (
            AudioChunkWindow {
                start_ms: 0,
                end_ms: 10_500,
            },
            vec![
                SubtitleCue {
                    id: 1,
                    start_ms: 200,
                    end_ms: 3_500,
                    source_text: "First line".to_string(),
                    target_text: None,
                    words: Some(vec![
                        WordTimestamp {
                            word: "First".to_string(),
                            start_ms: 200,
                            end_ms: 1_500,
                        },
                        WordTimestamp {
                            word: "line".to_string(),
                            start_ms: 1_600,
                            end_ms: 3_500,
                        },
                    ]),
                },
                SubtitleCue {
                    id: 2,
                    start_ms: 8_200,
                    end_ms: 9_700,
                    source_text: "Distinct before overlap end".to_string(),
                    target_text: None,
                    words: None,
                },
                SubtitleCue {
                    id: 3,
                    start_ms: 9_800,
                    end_ms: 10_400,
                    source_text: "Duplicate boundary cue".to_string(),
                    target_text: None,
                    words: None,
                },
            ],
        );

        let chunk1 = (
            AudioChunkWindow {
                start_ms: 9_500,
                end_ms: 20_500,
            },
            vec![
                SubtitleCue {
                    id: 1,
                    start_ms: 300,
                    end_ms: 900,
                    source_text: "Duplicate boundary cue".to_string(),
                    target_text: None,
                    words: None,
                },
                SubtitleCue {
                    id: 2,
                    start_ms: 1_500,
                    end_ms: 5_000,
                    source_text: "Middle chunk cue".to_string(),
                    target_text: None,
                    words: None,
                },
                SubtitleCue {
                    id: 3,
                    start_ms: 9_600,
                    end_ms: 10_950,
                    source_text: "Crossing the".to_string(),
                    target_text: None,
                    words: Some(vec![
                        WordTimestamp {
                            word: "Crossing".to_string(),
                            start_ms: 9_600,
                            end_ms: 10_200,
                        },
                        WordTimestamp {
                            word: "the".to_string(),
                            start_ms: 10_250,
                            end_ms: 10_950,
                        },
                    ]),
                },
            ],
        );

        let chunk2 = (
            AudioChunkWindow {
                start_ms: 19_500,
                end_ms: 30_000,
            },
            vec![
                SubtitleCue {
                    id: 1,
                    start_ms: 750,
                    end_ms: 3_500,
                    source_text: "the boundary line".to_string(),
                    target_text: None,
                    words: Some(vec![
                        WordTimestamp {
                            word: "the".to_string(),
                            start_ms: 750,
                            end_ms: 1_450,
                        },
                        WordTimestamp {
                            word: "boundary".to_string(),
                            start_ms: 1_500,
                            end_ms: 2_500,
                        },
                        WordTimestamp {
                            word: "line".to_string(),
                            start_ms: 2_600,
                            end_ms: 3_500,
                        },
                    ]),
                },
                SubtitleCue {
                    id: 2,
                    start_ms: 4_000,
                    end_ms: 8_500,
                    source_text: "Final line".to_string(),
                    target_text: None,
                    words: None,
                },
            ],
        );

        let merged = merge_chunk_cues(&[chunk0, chunk1, chunk2]);
        let texts: Vec<&str> = merged.iter().map(|c| c.source_text.as_str()).collect();
        assert_eq!(
            texts,
            vec![
                "First line",
                "Distinct before overlap end",
                "Duplicate boundary cue",
                "Middle chunk cue",
                "Crossing the boundary line",
                "Final line",
            ]
        );

        for (idx, cue) in merged.iter().enumerate() {
            assert_eq!(cue.id as usize, idx + 1);
            assert!(cue.start_ms <= cue.end_ms);
            if idx > 0 {
                assert!(
                    merged[idx - 1].end_ms <= cue.start_ms,
                    "overlap between {:?} and {:?}",
                    merged[idx - 1],
                    cue
                );
            }
        }
        assert_eq!(merged[3].start_ms, 11_000);
        assert_eq!(merged[4].start_ms, 19_100);
        assert_eq!(merged[4].end_ms, 23_000);
        assert_eq!(merged[5].start_ms, 23_500);
    }

    #[tokio::test]
    async fn cloud_asr_redacts_api_key_and_proxy_credentials_in_errors() {
        let secret_key = "custom-asr-secret-token-9988";
        let proxy_url = "http://proxyuser:proxypass99@127.0.0.1:1";
        let client = CloudAsrClient::new(
            test_config("http://127.0.0.1:1/v1"),
            secret_key.to_string(),
            PathBuf::from("ffmpeg"),
            Some(proxy_url.to_string()),
        )
        .unwrap();

        let err = client.test_connectivity().await.unwrap_err();
        let display = err.to_string();
        let debug = format!("{err:?}");
        let json = err.to_json_value().to_string();
        for text in [&display, &debug, &json] {
            assert!(!text.contains(secret_key), "leaked api key: {text}");
            assert!(!text.contains("proxypass99"), "leaked proxy pass: {text}");
            assert!(!text.contains("proxyuser"), "leaked proxy user: {text}");
        }
        assert_eq!(sanitize_secret_text(&display), display);
    }
}
