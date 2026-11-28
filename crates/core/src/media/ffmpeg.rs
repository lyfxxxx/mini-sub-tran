use crate::error::{sanitize_secret_text, CoreError, CoreResult};
use crate::media::{
    configure_tokio_command, resolve_default_cjk_font, resolve_system_ffprobe, HardwareEncoder,
};
use crate::models::SynthesisMode;
use crate::storage::replace_file_atomically;
use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

const MAX_CAPTURED_STDERR_BYTES: usize = 64 * 1024;
const TEMP_REMOVE_RETRIES: usize = 5;
const MAX_IN_PROGRESS_RATIO: f32 = 0.99;

/// Escapes a filesystem path for FFmpeg's two-level libavfilter + AVOption parser
/// (e.g., `-vf ass=filename=<escaped>:fontsdir=<escaped>`).
pub fn escape_ffmpeg_filter_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let without_verbatim = if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!("//{unc}")
    } else if let Some(stripped) = raw.strip_prefix(r"\\?\") {
        stripped.to_string()
    } else {
        raw.into_owned()
    };

    let normalized = without_verbatim.replace('\\', "/");
    let char_count = normalized.chars().count();
    let mut out = String::with_capacity(normalized.len() + 16);

    for (idx, ch) in normalized.chars().enumerate() {
        match ch {
            ':' => out.push_str(r"\\:"),
            '=' => out.push_str(r"\\="),
            '\'' => out.push_str(r"\\\'"),
            '[' => out.push_str(r"\["),
            ']' => out.push_str(r"\]"),
            ',' => out.push_str(r"\,"),
            ';' => out.push_str(r"\;"),
            ' ' if idx == 0 || idx + 1 == char_count => out.push_str(r"\\\ "),
            other => out.push(other),
        }
    }

    out
}

/// Extracts the requested 0-based audio track (`-map 0:a:<track_index>`) as 16kHz mono `pcm_s16le` WAV.
pub async fn extract_audio(
    ffmpeg_bin: &Path,
    input: &Path,
    track_index: usize,
    output_wav: &Path,
    cancel: CancellationToken,
    on_progress: impl Fn(f32) + Send + Sync,
) -> CoreResult<()> {
    if cancel.is_cancelled() {
        return Err(CoreError::Cancelled);
    }

    let total_duration_us = probe_duration_us_cancellable(ffmpeg_bin, input, &cancel).await?;
    let temp_path = build_temp_part_path(output_wav);
    let stream_spec = format!("0:a:{track_index}");

    let args = vec![
        OsString::from("-hide_banner"),
        OsString::from("-loglevel"),
        OsString::from("error"),
        OsString::from("-y"),
        OsString::from("-i"),
        input.as_os_str().to_os_string(),
        OsString::from("-map"),
        OsString::from(stream_spec),
        OsString::from("-vn"),
        OsString::from("-sn"),
        OsString::from("-dn"),
        OsString::from("-c:a"),
        OsString::from("pcm_s16le"),
        OsString::from("-ar"),
        OsString::from("16000"),
        OsString::from("-ac"),
        OsString::from("1"),
        OsString::from("-f"),
        OsString::from("wav"),
        OsString::from("-progress"),
        OsString::from("pipe:1"),
        OsString::from("-nostats"),
        temp_path.as_os_str().to_os_string(),
    ];

    run_ffmpeg_to_output(
        ffmpeg_bin,
        &args,
        &temp_path,
        output_wav,
        &cancel,
        total_duration_us,
        &mut |progress| on_progress(progress),
    )
    .await
}

/// Compresses an input audio file into a low-bitrate mono MP3 for cloud ASR upload.
pub async fn compress_audio_for_cloud(
    ffmpeg_bin: &Path,
    input_wav: &Path,
    output_mp3: &Path,
    bitrate_kbps: u32,
    cancel: CancellationToken,
) -> CoreResult<()> {
    if cancel.is_cancelled() {
        return Err(CoreError::Cancelled);
    }

    let temp_path = build_temp_part_path(output_mp3);
    let bitrate_arg = format!("{}k", bitrate_kbps.max(8));

    let args = vec![
        OsString::from("-hide_banner"),
        OsString::from("-loglevel"),
        OsString::from("error"),
        OsString::from("-y"),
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
        temp_path.as_os_str().to_os_string(),
    ];

    run_ffmpeg_to_output(
        ffmpeg_bin,
        &args,
        &temp_path,
        output_mp3,
        &cancel,
        None,
        &mut |_| {},
    )
    .await
}

/// Extracts a single video frame at `timestamp_ms`, downscaling to at most `max_width` without upscaling.
pub async fn extract_frame(
    ffmpeg_bin: &Path,
    input: &Path,
    timestamp_ms: u64,
    output_jpg: &Path,
    max_width: u32,
) -> CoreResult<()> {
    let temp_path = build_temp_part_path(output_jpg);
    let ts_arg = format_ffmpeg_timestamp(timestamp_ms);

    let mut args = vec![
        OsString::from("-hide_banner"),
        OsString::from("-loglevel"),
        OsString::from("error"),
        OsString::from("-y"),
        OsString::from("-ss"),
        OsString::from(ts_arg),
        OsString::from("-i"),
        input.as_os_str().to_os_string(),
    ];

    if let Some(scale_filter) = build_scale_filter(max_width) {
        args.push(OsString::from("-vf"));
        args.push(OsString::from(scale_filter));
    }

    args.extend([
        OsString::from("-frames:v"),
        OsString::from("1"),
        OsString::from("-q:v"),
        OsString::from("2"),
        OsString::from("-update"),
        OsString::from("1"),
        OsString::from("-f"),
        OsString::from("image2"),
        temp_path.as_os_str().to_os_string(),
    ]);

    let cancel = CancellationToken::new();
    run_ffmpeg_to_output(
        ffmpeg_bin,
        &args,
        &temp_path,
        output_jpg,
        &cancel,
        None,
        &mut |_| {},
    )
    .await
}

/// Extracts a frame at `timestamp_ms` and burns ASS subtitles via `libass` with preserved PTS alignment.
pub async fn render_ass_frame_preview(
    ffmpeg_bin: &Path,
    input: &Path,
    timestamp_ms: u64,
    ass_path: &Path,
    fonts_dir: Option<&Path>,
    output_jpg: &Path,
    max_width: u32,
) -> CoreResult<()> {
    let temp_path = build_temp_part_path(output_jpg);
    let ts_arg = format_ffmpeg_timestamp(timestamp_ms);
    let effective_fonts_dir = resolve_effective_fonts_dir_async(fonts_dir).await;
    let mut vf = build_ass_filter(ass_path, effective_fonts_dir.as_deref());
    if let Some(scale_filter) = build_scale_filter(max_width) {
        vf.push(',');
        vf.push_str(&scale_filter);
    }

    let args = vec![
        OsString::from("-hide_banner"),
        OsString::from("-loglevel"),
        OsString::from("error"),
        OsString::from("-y"),
        OsString::from("-ss"),
        OsString::from(ts_arg),
        // Preserve original stream timestamps so `libass` evaluates ASS cue windows at `timestamp_ms`.
        OsString::from("-copyts"),
        OsString::from("-i"),
        input.as_os_str().to_os_string(),
        OsString::from("-vf"),
        OsString::from(vf),
        OsString::from("-frames:v"),
        OsString::from("1"),
        OsString::from("-q:v"),
        OsString::from("2"),
        OsString::from("-update"),
        OsString::from("1"),
        OsString::from("-f"),
        OsString::from("image2"),
        temp_path.as_os_str().to_os_string(),
    ];

    let cancel = CancellationToken::new();
    run_ffmpeg_to_output(
        ffmpeg_bin,
        &args,
        &temp_path,
        output_jpg,
        &cancel,
        None,
        &mut |_| {},
    )
    .await
}

/// Losslessly muxes video/audio with a subtitle stream into MKV (ASS/SRT copy) or MP4 (`mov_text`).
pub async fn mux_softsub(
    ffmpeg_bin: &Path,
    video_path: &Path,
    subtitle_path: &Path,
    output_path: &Path,
    mode: SynthesisMode,
    cancel: CancellationToken,
) -> CoreResult<()> {
    let (container_fmt, sub_codec, faststart) = match mode {
        SynthesisMode::SoftSubMkv => ("matroska", "copy", false),
        SynthesisMode::SoftSubMp4 => ("mp4", "mov_text", true),
        SynthesisMode::HardSubMp4 => {
            return Err(CoreError::InvalidWorkflow(
                "mux_softsub only supports SoftSubMkv and SoftSubMp4".to_string(),
            ));
        }
    };

    if cancel.is_cancelled() {
        return Err(CoreError::Cancelled);
    }

    let temp_path = build_temp_part_path(output_path);
    let mut args = vec![
        OsString::from("-hide_banner"),
        OsString::from("-loglevel"),
        OsString::from("error"),
        OsString::from("-y"),
        OsString::from("-i"),
        video_path.as_os_str().to_os_string(),
        OsString::from("-i"),
        subtitle_path.as_os_str().to_os_string(),
        OsString::from("-map"),
        OsString::from("0:v"),
        OsString::from("-map"),
        OsString::from("0:a?"),
        OsString::from("-map"),
        OsString::from("1:0"),
        OsString::from("-c:v"),
        OsString::from("copy"),
        OsString::from("-c:a"),
        OsString::from("copy"),
        OsString::from("-c:s"),
        OsString::from(sub_codec),
        OsString::from("-disposition:s:0"),
        OsString::from("default"),
        OsString::from("-f"),
        OsString::from(container_fmt),
    ];

    if faststart {
        args.push(OsString::from("-movflags"));
        args.push(OsString::from("+faststart"));
    }

    args.extend([
        OsString::from("-progress"),
        OsString::from("pipe:1"),
        OsString::from("-nostats"),
        temp_path.as_os_str().to_os_string(),
    ]);

    run_ffmpeg_to_output(
        ffmpeg_bin,
        &args,
        &temp_path,
        output_path,
        &cancel,
        None,
        &mut |_| {},
    )
    .await
}

/// Burns ASS subtitles into an MP4 video, falling back across `preferred_encoders` down to `SoftwareLibx264`.
#[allow(clippy::too_many_arguments)]
pub async fn burn_hardsub(
    ffmpeg_bin: &Path,
    video_path: &Path,
    ass_path: &Path,
    fonts_dir: Option<&Path>,
    output_mp4: &Path,
    preferred_encoders: &[HardwareEncoder],
    cancel: CancellationToken,
    on_progress: impl Fn(f32, HardwareEncoder) + Send + Sync,
) -> CoreResult<HardwareEncoder> {
    if cancel.is_cancelled() {
        return Err(CoreError::Cancelled);
    }

    let total_duration_us = probe_duration_us_cancellable(ffmpeg_bin, video_path, &cancel).await?;
    let candidates = build_encoder_candidates(preferred_encoders);
    let effective_fonts_dir = resolve_effective_fonts_dir_async(fonts_dir).await;
    let ass_filter = build_ass_filter(ass_path, effective_fonts_dir.as_deref());
    let mut last_error: Option<CoreError> = None;

    for encoder in candidates {
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }

        let temp_path = build_temp_part_path(output_mp4);
        let args = build_burn_hardsub_args(video_path, &ass_filter, &encoder, &temp_path);

        let attempt_encoder = encoder.clone();
        let attempt_res = run_ffmpeg_to_output(
            ffmpeg_bin,
            &args,
            &temp_path,
            output_mp4,
            &cancel,
            total_duration_us,
            &mut |progress| on_progress(progress, attempt_encoder.clone()),
        )
        .await;

        match attempt_res {
            Ok(()) => return Ok(encoder),
            Err(err @ CoreError::Cancelled) | Err(err @ CoreError::FfmpegMissing) => {
                return Err(err);
            }
            Err(err @ CoreError::Storage(_)) => return Err(err),
            Err(err) => {
                last_error = Some(err);
            }
        }
    }

    Err(last_error
        .unwrap_or_else(|| CoreError::FfmpegFailed("all video encoders failed".to_string())))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProgressEvent {
    OutTimeUs(u64),
    End,
}

pub(crate) fn parse_ffmpeg_progress_line(line: &str) -> Option<ProgressEvent> {
    let trimmed = line.trim();
    let (key, val) = trimmed.split_once('=')?;
    match key.trim() {
        "out_time_us" => {
            let v = val.trim();
            if v.eq_ignore_ascii_case("N/A") {
                return None;
            }
            let signed = v.parse::<i64>().ok()?;
            Some(ProgressEvent::OutTimeUs(signed.max(0) as u64))
        }
        "out_time" => {
            let us = parse_hms_microseconds(val.trim())?;
            Some(ProgressEvent::OutTimeUs(us))
        }
        "progress" if val.trim().eq_ignore_ascii_case("end") => Some(ProgressEvent::End),
        _ => None,
    }
}

pub(crate) fn compute_progress_ratio(out_time_us: u64, total_duration_us: Option<u64>) -> f32 {
    let Some(total) = total_duration_us.filter(|&d| d > 0) else {
        return 0.0;
    };
    ((out_time_us as f64) / (total as f64)).clamp(0.0, 1.0) as f32
}

pub(crate) fn build_temp_part_path(output_path: &Path) -> PathBuf {
    let parent = output_path.parent().unwrap_or_else(|| Path::new(""));
    let unique = uuid::Uuid::new_v4().simple().to_string();
    let short_id = &unique[..8];

    let filename = match (
        output_path.file_stem().and_then(|s| s.to_str()),
        output_path.extension().and_then(|e| e.to_str()),
    ) {
        (Some(stem), Some(ext)) if !stem.is_empty() && !ext.is_empty() => {
            format!("{stem}.{short_id}.part.{ext}")
        }
        _ => {
            let base = output_path
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|n| !n.is_empty())
                .unwrap_or("output");
            format!("{base}.{short_id}.part")
        }
    };

    parent.join(filename)
}

pub(crate) fn build_encoder_candidates(
    preferred_encoders: &[HardwareEncoder],
) -> Vec<HardwareEncoder> {
    if preferred_encoders.is_empty() {
        return vec![HardwareEncoder::SoftwareLibx264];
    }

    let mut candidates = preferred_encoders.to_vec();
    if !candidates.contains(&HardwareEncoder::SoftwareLibx264) {
        candidates.push(HardwareEncoder::SoftwareLibx264);
    }
    candidates
}

pub(crate) fn format_ffmpeg_timestamp(timestamp_ms: u64) -> String {
    let secs = timestamp_ms / 1000;
    let millis = timestamp_ms % 1000;
    format!("{secs}.{millis:03}")
}

pub(crate) fn resolve_effective_fonts_dir(fonts_dir: Option<&Path>) -> Option<PathBuf> {
    match fonts_dir {
        Some(dir) => Some(dir.to_path_buf()),
        None => resolve_default_cjk_font()
            .and_then(|font| font.path.parent().map(Path::to_path_buf))
            .filter(|dir| !dir.as_os_str().is_empty() && dir.is_dir()),
    }
}

async fn resolve_effective_fonts_dir_async(fonts_dir: Option<&Path>) -> Option<PathBuf> {
    match fonts_dir {
        Some(dir) => Some(dir.to_path_buf()),
        None => tokio::task::spawn_blocking(|| resolve_effective_fonts_dir(None))
            .await
            .ok()
            .flatten(),
    }
}

fn build_ass_filter(ass_path: &Path, fonts_dir: Option<&Path>) -> String {
    let mut filter = format!("ass=filename={}", escape_ffmpeg_filter_path(ass_path));
    if let Some(dir) = fonts_dir {
        filter.push_str(":fontsdir=");
        filter.push_str(&escape_ffmpeg_filter_path(dir));
    }
    filter
}

fn build_scale_filter(max_width: u32) -> Option<String> {
    if max_width == 0 {
        None
    } else {
        Some(format!("scale='min(iw,{max_width})':-2"))
    }
}

fn build_burn_hardsub_args(
    video_path: &Path,
    ass_filter: &str,
    encoder: &HardwareEncoder,
    temp_path: &Path,
) -> Vec<OsString> {
    build_burn_hardsub_args_for_os(
        video_path,
        ass_filter,
        encoder,
        temp_path,
        std::env::consts::OS,
    )
}

fn build_burn_hardsub_args_for_os(
    video_path: &Path,
    ass_filter: &str,
    encoder: &HardwareEncoder,
    temp_path: &Path,
    target_os: &str,
) -> Vec<OsString> {
    let mut vf = format!("scale=trunc(iw/2)*2:trunc(ih/2)*2,{ass_filter}");
    if matches!(encoder, HardwareEncoder::Vaapi) {
        vf.push_str(",format=nv12,hwupload");
    }

    let mut args = vec![
        OsString::from("-hide_banner"),
        OsString::from("-loglevel"),
        OsString::from("error"),
        OsString::from("-y"),
    ];

    if matches!(encoder, HardwareEncoder::Vaapi) && target_os.eq_ignore_ascii_case("linux") {
        args.extend([
            OsString::from("-vaapi_device"),
            OsString::from("/dev/dri/renderD128"),
        ]);
    }

    args.extend([
        OsString::from("-i"),
        video_path.as_os_str().to_os_string(),
        OsString::from("-vf"),
        OsString::from(vf),
        OsString::from("-map"),
        OsString::from("0:v:0"),
        OsString::from("-map"),
        OsString::from("0:a?"),
        OsString::from("-c:v"),
        OsString::from(encoder.ffmpeg_codec_name()),
    ]);

    match encoder {
        HardwareEncoder::SoftwareLibx264 => {
            args.extend([
                OsString::from("-preset"),
                OsString::from("fast"),
                OsString::from("-crf"),
                OsString::from("20"),
                OsString::from("-pix_fmt"),
                OsString::from("yuv420p"),
            ]);
        }
        HardwareEncoder::Nvenc => {
            args.extend([
                OsString::from("-preset"),
                OsString::from("p4"),
                OsString::from("-cq"),
                OsString::from("20"),
                OsString::from("-b:v"),
                OsString::from("0"),
                OsString::from("-pix_fmt"),
                OsString::from("yuv420p"),
            ]);
        }
        HardwareEncoder::VideoToolbox => {
            args.extend([
                OsString::from("-q:v"),
                OsString::from("65"),
                OsString::from("-pix_fmt"),
                OsString::from("yuv420p"),
            ]);
        }
        HardwareEncoder::Qsv => {
            args.extend([
                OsString::from("-global_quality"),
                OsString::from("22"),
                OsString::from("-pix_fmt"),
                OsString::from("nv12"),
            ]);
        }
        HardwareEncoder::Amf => {
            args.extend([
                OsString::from("-quality"),
                OsString::from("balanced"),
                OsString::from("-rc"),
                OsString::from("cqp"),
                OsString::from("-qp_i"),
                OsString::from("22"),
                OsString::from("-qp_p"),
                OsString::from("22"),
                OsString::from("-pix_fmt"),
                OsString::from("yuv420p"),
            ]);
        }
        HardwareEncoder::Vaapi => {
            args.extend([OsString::from("-qp"), OsString::from("22")]);
        }
        HardwareEncoder::Custom(_) => {
            args.extend([OsString::from("-pix_fmt"), OsString::from("yuv420p")]);
        }
    }

    args.extend([
        OsString::from("-c:a"),
        OsString::from("aac"),
        OsString::from("-b:a"),
        OsString::from("192k"),
        OsString::from("-f"),
        OsString::from("mp4"),
        OsString::from("-movflags"),
        OsString::from("+faststart"),
        OsString::from("-progress"),
        OsString::from("pipe:1"),
        OsString::from("-nostats"),
        temp_path.as_os_str().to_os_string(),
    ]);

    args
}

#[derive(Debug)]
pub(crate) struct TempFileGuard {
    path: PathBuf,
    armed: bool,
}

impl TempFileGuard {
    pub(crate) fn arm(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            armed: true,
        }
    }

    pub(crate) fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        for attempt in 0..TEMP_REMOVE_RETRIES {
            match std::fs::remove_file(&self.path) {
                Ok(()) => return,
                Err(err) if err.kind() == ErrorKind::NotFound => return,
                Err(_) if attempt + 1 < TEMP_REMOVE_RETRIES => {
                    std::thread::sleep(std::time::Duration::from_millis(15 * (attempt as u64 + 1)));
                }
                Err(_) => return,
            }
        }
    }
}

async fn run_ffmpeg_to_output<F>(
    ffmpeg_bin: &Path,
    args: &[OsString],
    temp_path: &Path,
    output_path: &Path,
    cancel: &CancellationToken,
    total_duration_us: Option<u64>,
    on_progress: &mut F,
) -> CoreResult<()>
where
    F: FnMut(f32),
{
    if cancel.is_cancelled() {
        return Err(CoreError::Cancelled);
    }

    ensure_parent_dir(output_path).await?;
    let mut temp_guard = TempFileGuard::arm(temp_path);
    let _ = tokio::fs::remove_file(temp_path).await;

    let mut cmd = Command::new(ffmpeg_bin);
    configure_tokio_command(&mut cmd);
    cmd.args(args);
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    cmd.kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|err| {
        if err.kind() == ErrorKind::NotFound {
            CoreError::FfmpegMissing
        } else {
            CoreError::FfmpegFailed(format!("failed to execute ffmpeg: {err}"))
        }
    })?;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let stderr_task = tokio::spawn(async move {
        match stderr {
            Some(stream) => read_capped_stream(stream, MAX_CAPTURED_STDERR_BYTES).await,
            None => Vec::new(),
        }
    });

    let mut last_progress = -1.0_f32;
    if let Some(stdout_stream) = stdout {
        let mut lines = BufReader::new(stdout_stream).lines();
        loop {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    kill_wait_and_cleanup(&mut child, stderr_task, temp_path).await;
                    return Err(CoreError::Cancelled);
                }
                next_line = lines.next_line() => {
                    match next_line {
                        Ok(Some(line)) => match parse_ffmpeg_progress_line(&line) {
                            Some(ProgressEvent::OutTimeUs(us)) => {
                                // Defer 1.0 until commit_temp_output succeeds so observers never
                                // read output_path prematurely or see 1.0 on post-end errors/cancels.
                                let ratio = compute_progress_ratio(us, total_duration_us)
                                    .min(MAX_IN_PROGRESS_RATIO);
                                if ratio > last_progress {
                                    last_progress = ratio;
                                    on_progress(last_progress);
                                }
                            }
                            Some(ProgressEvent::End) | None => {}
                        },
                        Ok(None) | Err(_) => break,
                    }
                }
            }
        }
    }

    let status = tokio::select! {
        biased;
        _ = cancel.cancelled() => {
            kill_wait_and_cleanup(&mut child, stderr_task, temp_path).await;
            return Err(CoreError::Cancelled);
        }
        wait_res = child.wait() => {
            wait_res.map_err(|err| {
                CoreError::FfmpegFailed(format!("failed waiting for ffmpeg: {err}"))
            })?
        }
    };

    if cancel.is_cancelled() {
        stderr_task.abort();
        let _ = stderr_task.await;
        remove_temp_file_with_retry(temp_path).await;
        return Err(CoreError::Cancelled);
    }

    let stderr_bytes = stderr_task.await.unwrap_or_default();
    if !status.success() {
        remove_temp_file_with_retry(temp_path).await;
        let stderr_text = sanitize_secret_text(String::from_utf8_lossy(&stderr_bytes).trim());
        let msg = if stderr_text.is_empty() {
            format!("ffmpeg exited with status {status}")
        } else {
            format!("ffmpeg exited with status {status}: {stderr_text}")
        };
        return Err(CoreError::FfmpegFailed(msg));
    }

    if !tokio::fs::try_exists(temp_path).await.unwrap_or(false) {
        return Err(CoreError::FfmpegFailed(
            "ffmpeg succeeded without creating output file".to_string(),
        ));
    }

    commit_temp_output(temp_path, output_path).await?;
    temp_guard.disarm();
    on_progress(1.0);

    Ok(())
}

async fn kill_wait_and_cleanup(
    child: &mut Child,
    stderr_task: JoinHandle<Vec<u8>>,
    temp_path: &Path,
) {
    let _ = child.start_kill();
    let _ = child.wait().await;
    stderr_task.abort();
    let _ = stderr_task.await;
    remove_temp_file_with_retry(temp_path).await;
}

async fn remove_temp_file_with_retry(temp_path: &Path) {
    for attempt in 0..TEMP_REMOVE_RETRIES {
        match tokio::fs::remove_file(temp_path).await {
            Ok(()) => return,
            Err(err) if err.kind() == ErrorKind::NotFound => return,
            Err(_) if attempt + 1 < TEMP_REMOVE_RETRIES => {
                tokio::time::sleep(std::time::Duration::from_millis(15 * (attempt as u64 + 1)))
                    .await;
            }
            Err(_) => return,
        }
    }
}

async fn ensure_parent_dir(output_path: &Path) -> CoreResult<()> {
    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() {
            tokio::fs::create_dir_all(parent).await?;
        }
    }
    Ok(())
}

async fn commit_temp_output(temp_path: &Path, output_path: &Path) -> CoreResult<()> {
    let src = temp_path.to_path_buf();
    let dst = output_path.to_path_buf();
    tokio::task::spawn_blocking(move || replace_file_atomically(&src, &dst, false))
        .await
        .map_err(|err| CoreError::Storage(format!("failed to join atomic rename task: {err}")))?
}

async fn read_capped_stream<R: AsyncRead + Unpin>(mut reader: R, max_bytes: usize) -> Vec<u8> {
    let mut captured = Vec::new();
    let mut chunk = [0u8; 4096];
    while let Ok(read) = reader.read(&mut chunk).await {
        if read == 0 {
            break;
        }
        if captured.len() < max_bytes {
            let remaining = max_bytes - captured.len();
            captured.extend_from_slice(&chunk[..read.min(remaining)]);
        }
    }
    captured
}

async fn probe_duration_us_cancellable(
    ffmpeg_bin: &Path,
    input: &Path,
    cancel: &CancellationToken,
) -> CoreResult<Option<u64>> {
    if cancel.is_cancelled() {
        return Err(CoreError::Cancelled);
    }

    let Some(ffprobe_bin) =
        resolve_sibling_ffprobe(ffmpeg_bin).or_else(|| resolve_system_ffprobe().ok())
    else {
        return Ok(None);
    };

    let mut cmd = Command::new(ffprobe_bin);
    configure_tokio_command(&mut cmd);
    cmd.args([
        "-v",
        "error",
        "-show_entries",
        "format=duration",
        "-of",
        "default=noprint_wrappers=1:nokey=1",
    ])
    .arg(input);
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    cmd.kill_on_drop(true);

    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(_) => return Ok(None),
    };

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let stdout_task = tokio::spawn(async move {
        match stdout {
            Some(stream) => read_capped_stream(stream, 16 * 1024).await,
            None => Vec::new(),
        }
    });
    let stderr_task = tokio::spawn(async move {
        match stderr {
            Some(stream) => read_capped_stream(stream, 16 * 1024).await,
            None => Vec::new(),
        }
    });

    let status = tokio::select! {
        biased;
        _ = cancel.cancelled() => {
            let _ = child.start_kill();
            let _ = child.wait().await;
            abort_and_join_tasks(stdout_task, stderr_task).await;
            return Err(CoreError::Cancelled);
        }
        wait_res = child.wait() => {
            match wait_res {
                Ok(status) => status,
                Err(_) => {
                    abort_and_join_tasks(stdout_task, stderr_task).await;
                    return Ok(None);
                }
            }
        }
    };

    if cancel.is_cancelled() {
        abort_and_join_tasks(stdout_task, stderr_task).await;
        return Err(CoreError::Cancelled);
    }

    let stdout_bytes = stdout_task.await.unwrap_or_default();
    let _ = stderr_task.await;
    if !status.success() {
        return Ok(None);
    }

    Ok(parse_ffprobe_duration_output(&stdout_bytes))
}

async fn abort_and_join_tasks(stdout_task: JoinHandle<Vec<u8>>, stderr_task: JoinHandle<Vec<u8>>) {
    stdout_task.abort();
    stderr_task.abort();
    let _ = stdout_task.await;
    let _ = stderr_task.await;
}

fn parse_ffprobe_duration_output(stdout_bytes: &[u8]) -> Option<u64> {
    let text = std::str::from_utf8(stdout_bytes).ok()?.trim();
    if text.is_empty() || text.eq_ignore_ascii_case("N/A") {
        return None;
    }
    if let Ok(secs) = text.parse::<f64>() {
        if secs.is_finite() && secs > 0.0 {
            return Some((secs * 1_000_000.0).round() as u64);
        }
    }
    parse_hms_microseconds(text).filter(|&us| us > 0)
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

    for name in names {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn parse_hms_microseconds(text: &str) -> Option<u64> {
    let mut parts = text.trim().split(':');
    let hours: u64 = parts.next()?.parse().ok()?;
    let minutes: u64 = parts.next()?.parse().ok()?;
    let secs_str = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let secs: f64 = secs_str.parse().ok()?;
    if !secs.is_finite() || secs < 0.0 {
        return None;
    }
    let base_us = hours
        .checked_mul(3_600_000_000)?
        .checked_add(minutes.checked_mul(60_000_000)?)?;
    base_us.checked_add((secs * 1_000_000.0).round() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::CoreError;
    use crate::media::{probe_media, resolve_system_ffmpeg, resolve_system_ffprobe};

    #[test]
    fn escape_ffmpeg_filter_path_handles_windows_special_chars() {
        let win_path = Path::new(r"D:\测试 目录\sub'1[a],b;c=d.ass");
        assert_eq!(
            escape_ffmpeg_filter_path(win_path),
            r"D\\:/测试 目录/sub\\\'1\[a\]\,b\;c\\=d.ass"
        );

        let verbatim = Path::new(r"\\?\C:\媒体 路径\sub'2.ass");
        assert_eq!(
            escape_ffmpeg_filter_path(verbatim),
            r"C\\:/媒体 路径/sub\\\'2.ass"
        );

        let unix_path = Path::new("/tmp/my subs/line'1[0].ass");
        assert_eq!(
            escape_ffmpeg_filter_path(unix_path),
            r"/tmp/my subs/line\\\'1\[0\].ass"
        );

        let trailing_space = Path::new(r"C:\dir\sub ");
        assert_eq!(
            escape_ffmpeg_filter_path(trailing_space),
            r"C\\:/dir/sub\\\ "
        );

        let leading_space = Path::new(" lead.ass");
        assert_eq!(escape_ffmpeg_filter_path(leading_space), r"\\\ lead.ass");

        let both_spaces = Path::new(" sub ");
        assert_eq!(escape_ffmpeg_filter_path(both_spaces), r"\\\ sub\\\ ");
    }

    #[test]
    fn parse_ffmpeg_progress_line_parses_out_time_us_hms_and_end() {
        assert_eq!(
            parse_ffmpeg_progress_line("out_time_us=-500000"),
            Some(ProgressEvent::OutTimeUs(0))
        );
        assert_eq!(
            parse_ffmpeg_progress_line("out_time_us=1250000"),
            Some(ProgressEvent::OutTimeUs(1_250_000))
        );
        assert_eq!(
            parse_ffmpeg_progress_line("out_time=00:01:02.500000"),
            Some(ProgressEvent::OutTimeUs(62_500_000))
        );
        assert_eq!(parse_ffmpeg_progress_line("out_time_us=N/A"), None);
        assert_eq!(parse_ffmpeg_progress_line("frame=42"), None);
        assert_eq!(parse_ffmpeg_progress_line("progress=continue"), None);
        assert_eq!(
            parse_ffmpeg_progress_line("progress=end"),
            Some(ProgressEvent::End)
        );
    }

    #[test]
    fn compute_progress_ratio_clamps_and_handles_missing_duration() {
        assert_eq!(compute_progress_ratio(0, Some(2_000_000)), 0.0);
        assert!((compute_progress_ratio(500_000, Some(2_000_000)) - 0.25).abs() < 1e-6);
        assert_eq!(compute_progress_ratio(3_000_000, Some(2_000_000)), 1.0);
        assert_eq!(compute_progress_ratio(500_000, Some(0)), 0.0);
        assert_eq!(compute_progress_ratio(500_000, None), 0.0);
    }

    #[test]
    fn build_temp_part_path_preserves_parent_stem_and_extension() {
        let p1 = build_temp_part_path(Path::new("/tmp/media/out.mp4"));
        assert_eq!(p1.parent(), Some(Path::new("/tmp/media")));
        let name1 = p1.file_name().unwrap().to_str().unwrap();
        assert!(name1.starts_with("out."));
        assert!(name1.ends_with(".part.mp4"), "got {name1}");

        let p2 = build_temp_part_path(Path::new("audio.wav"));
        let name2 = p2.file_name().unwrap().to_str().unwrap();
        assert!(name2.starts_with("audio."));
        assert!(name2.ends_with(".part.wav"), "got {name2}");

        let p3 = build_temp_part_path(Path::new("/tmp/noext"));
        let name3 = p3.file_name().unwrap().to_str().unwrap();
        assert!(name3.starts_with("noext."));
        assert!(name3.ends_with(".part"), "got {name3}");
    }

    #[test]
    fn build_encoder_candidates_defaults_and_appends_software_fallback() {
        assert_eq!(
            build_encoder_candidates(&[]),
            vec![HardwareEncoder::SoftwareLibx264]
        );
        assert_eq!(
            build_encoder_candidates(&[HardwareEncoder::Nvenc]),
            vec![HardwareEncoder::Nvenc, HardwareEncoder::SoftwareLibx264]
        );
        assert_eq!(
            build_encoder_candidates(&[
                HardwareEncoder::Custom("fake".into()),
                HardwareEncoder::SoftwareLibx264
            ]),
            vec![
                HardwareEncoder::Custom("fake".into()),
                HardwareEncoder::SoftwareLibx264
            ]
        );
    }

    #[test]
    fn format_ffmpeg_timestamp_formats_milliseconds() {
        assert_eq!(format_ffmpeg_timestamp(0), "0.000");
        assert_eq!(format_ffmpeg_timestamp(1500), "1.500");
        assert_eq!(format_ffmpeg_timestamp(65005), "65.005");
    }

    #[tokio::test]
    async fn missing_ffmpeg_binary_returns_ffmpeg_missing() {
        let tmp = tempfile::tempdir().unwrap();
        let fake_bin = tmp.path().join("nonexistent_ffmpeg_xyz");
        let dummy_in = tmp.path().join("in.mp4");
        std::fs::write(&dummy_in, b"stub").unwrap();
        let dummy_out = tmp.path().join("out.wav");

        let err = extract_audio(
            &fake_bin,
            &dummy_in,
            0,
            &dummy_out,
            CancellationToken::new(),
            |_| {},
        )
        .await
        .expect_err("missing ffmpeg must return FfmpegMissing");
        assert!(matches!(err, CoreError::FfmpegMissing), "got {err:?}");
    }

    #[tokio::test]
    async fn mux_softsub_rejects_hardsub_mode_as_invalid_workflow() {
        let tmp = tempfile::tempdir().unwrap();
        let err = mux_softsub(
            Path::new("ffmpeg"),
            &tmp.path().join("v.mp4"),
            &tmp.path().join("s.ass"),
            &tmp.path().join("o.mp4"),
            SynthesisMode::HardSubMp4,
            CancellationToken::new(),
        )
        .await
        .expect_err("HardSubMp4 passed to mux_softsub must fail");
        assert!(matches!(err, CoreError::InvalidWorkflow(_)), "got {err:?}");
    }

    #[tokio::test]
    async fn extract_frame_downscales_wide_video_without_upscaling() {
        let tmp = tempfile::tempdir().unwrap();
        let ffmpeg = resolve_system_ffmpeg().unwrap();
        let ffprobe = resolve_system_ffprobe().unwrap();

        let wide_mp4 = tmp.path().join("wide.mp4");
        let mut cmd = Command::new(&ffmpeg);
        configure_tokio_command(&mut cmd);
        let gen = cmd
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=1600x900:rate=25:duration=1",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&wide_mp4)
            .output()
            .await
            .unwrap();
        assert!(gen.status.success());

        let downscaled_jpg = tmp.path().join("downscaled.jpg");
        extract_frame(&ffmpeg, &wide_mp4, 200, &downscaled_jpg, 1280)
            .await
            .unwrap();

        let mut probe_cmd = Command::new(&ffprobe);
        configure_tokio_command(&mut probe_cmd);
        let probe_out = probe_cmd
            .args([
                "-v",
                "error",
                "-select_streams",
                "v:0",
                "-show_entries",
                "stream=width,height",
                "-of",
                "csv=p=0:s=x",
            ])
            .arg(&downscaled_jpg)
            .output()
            .await
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&probe_out.stdout).trim(),
            "1280x720"
        );
    }

    #[tokio::test]
    async fn mux_softsub_mp4_embeds_mov_text_subtitle_stream() {
        let tmp = tempfile::tempdir().unwrap();
        let ffmpeg = resolve_system_ffmpeg().unwrap();
        let ffprobe = resolve_system_ffprobe().unwrap();

        let src_mp4 = tmp.path().join("src.mp4");
        let mut cmd = Command::new(&ffmpeg);
        configure_tokio_command(&mut cmd);
        let gen = cmd
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=320x180:rate=25:duration=1",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000:duration=1",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
            ])
            .arg(&src_mp4)
            .output()
            .await
            .unwrap();
        assert!(gen.status.success());

        let srt_path = tmp.path().join("sub.srt");
        std::fs::write(&srt_path, "1\n00:00:00,000 --> 00:00:00,900\nHello MP4\n").unwrap();

        let out_mp4 = tmp.path().join("soft_out.mp4");
        mux_softsub(
            &ffmpeg,
            &src_mp4,
            &srt_path,
            &out_mp4,
            SynthesisMode::SoftSubMp4,
            CancellationToken::new(),
        )
        .await
        .unwrap();

        let probe = probe_media(&ffprobe, &out_mp4).await.unwrap();
        assert_eq!(probe.audio_tracks.len(), 1);

        let mut stream_cmd = Command::new(&ffprobe);
        configure_tokio_command(&mut stream_cmd);
        let out = stream_cmd
            .args([
                "-v",
                "error",
                "-select_streams",
                "s:0",
                "-show_entries",
                "stream=codec_name",
                "-of",
                "default=noprint_wrappers=1:nokey=1",
            ])
            .arg(&out_mp4)
            .output()
            .await
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "mov_text");
    }

    #[tokio::test]
    async fn burn_hardsub_handles_silent_video_and_special_fonts_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let ffmpeg = resolve_system_ffmpeg().unwrap();
        let ffprobe = resolve_system_ffprobe().unwrap();

        let silent_mp4 = tmp.path().join("silent.mp4");
        let mut cmd = Command::new(&ffmpeg);
        configure_tokio_command(&mut cmd);
        let gen = cmd
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=320x180:rate=25:duration=1",
                "-an",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&silent_mp4)
            .output()
            .await
            .unwrap();
        assert!(gen.status.success());

        let fonts_dir = tmp.path().join("字体'目录 [1]");
        std::fs::create_dir_all(&fonts_dir).unwrap();
        let ass_path = tmp.path().join("silent.ass");
        std::fs::write(
            &ass_path,
            "[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 360\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Primary,Microsoft YaHei,32,&H00FFFFFF,&H00FFFFFF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,2,1,2,20,20,20,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:00.00,0:00:01.00,Primary,,0,0,0,,Silent OK\n",
        )
        .unwrap();

        let out_mp4 = tmp.path().join("silent_burned.mp4");
        let enc = burn_hardsub(
            &ffmpeg,
            &silent_mp4,
            &ass_path,
            Some(&fonts_dir),
            &out_mp4,
            &[],
            CancellationToken::new(),
            |_, _| {},
        )
        .await
        .expect("burn_hardsub should succeed on silent video");
        assert_eq!(enc, HardwareEncoder::SoftwareLibx264);

        let err = probe_media(&ffprobe, &out_mp4).await.unwrap_err();
        assert!(matches!(err, CoreError::NoAudioTrack));
    }

    #[tokio::test]
    async fn compress_audio_for_cloud_respects_pre_cancellation() {
        let tmp = tempfile::tempdir().unwrap();
        let cancel = CancellationToken::new();
        cancel.cancel();

        let out_mp3 = tmp.path().join("cancelled.mp3");
        let err = compress_audio_for_cloud(
            Path::new("ffmpeg"),
            &tmp.path().join("in.wav"),
            &out_mp3,
            32,
            cancel,
        )
        .await
        .expect_err("pre-cancelled compress_audio_for_cloud must return Cancelled");
        assert!(matches!(err, CoreError::Cancelled));
        assert!(!out_mp3.exists());
    }

    #[tokio::test]
    async fn probe_duration_us_cancellable_kills_and_reaps_ffprobe_on_cancel() {
        let tmp = tempfile::tempdir().unwrap();
        let started_flag = tmp.path().join("probe.started");
        let lock_file = tmp.path().join("probe.lock");

        #[cfg(windows)]
        let (fake_ffmpeg, fake_ffprobe) = (
            tmp.path().join("ffmpeg.cmd"),
            tmp.path().join("ffprobe.cmd"),
        );
        #[cfg(not(windows))]
        let (fake_ffmpeg, fake_ffprobe) = (tmp.path().join("ffmpeg"), tmp.path().join("ffprobe"));

        std::fs::write(&fake_ffmpeg, b"").unwrap();

        #[cfg(windows)]
        {
            let script = "@echo off\r\ncall :sub > \"%~dp0probe.lock\"\r\nexit /b 0\r\n:sub\r\necho started> \"%~dp0probe.started\"\r\n:loop\r\ngoto loop\r\n";
            std::fs::write(&fake_ffprobe, script).unwrap();
        }
        #[cfg(not(windows))]
        {
            use std::os::unix::fs::PermissionsExt;
            let script =
                "#!/bin/sh\necho started > \"$(dirname \"$0\")/probe.started\"\nexec sleep 30\n";
            std::fs::write(&fake_ffprobe, script).unwrap();
            std::fs::set_permissions(&fake_ffmpeg, std::fs::Permissions::from_mode(0o755)).unwrap();
            std::fs::set_permissions(&fake_ffprobe, std::fs::Permissions::from_mode(0o755))
                .unwrap();
        }

        let cancel = CancellationToken::new();
        let cancel_trigger = cancel.clone();
        let started_wait = started_flag.clone();
        let watcher = tokio::spawn(async move {
            for _ in 0..100 {
                if started_wait.is_file() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            }
            cancel_trigger.cancel();
        });

        let input = tmp.path().join("dummy.mp4");
        let res = probe_duration_us_cancellable(&fake_ffmpeg, &input, &cancel).await;
        let _ = watcher.await;

        assert!(
            matches!(res, Err(CoreError::Cancelled)),
            "expected Cancelled, got {res:?}"
        );
        assert!(
            started_flag.is_file(),
            "fake ffprobe should have started before cancel fired"
        );
        #[cfg(windows)]
        assert!(
            std::fs::remove_file(&lock_file).is_ok(),
            "ffprobe child process must be killed and reaped so probe.lock handle is released"
        );
        #[cfg(not(windows))]
        let _ = lock_file;
    }

    #[tokio::test]
    async fn progress_one_point_zero_only_emitted_after_output_file_exists() {
        let tmp = tempfile::tempdir().unwrap();
        let ffmpeg = resolve_system_ffmpeg().unwrap();

        let src_mp4 = tmp.path().join("src.mp4");
        let mut cmd = Command::new(&ffmpeg);
        configure_tokio_command(&mut cmd);
        let gen = cmd
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=320x180:rate=25:duration=1",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000:duration=1",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
            ])
            .arg(&src_mp4)
            .output()
            .await
            .unwrap();
        assert!(gen.status.success());

        let out_wav = tmp.path().join("out.wav");
        let wav_events = std::sync::Arc::new(std::sync::Mutex::new(Vec::<(f32, bool)>::new()));
        let wav_events_cb = std::sync::Arc::clone(&wav_events);
        let wav_check_path = out_wav.clone();

        extract_audio(
            &ffmpeg,
            &src_mp4,
            0,
            &out_wav,
            CancellationToken::new(),
            move |p| {
                wav_events_cb
                    .lock()
                    .unwrap()
                    .push((p, wav_check_path.is_file()));
            },
        )
        .await
        .unwrap();

        let recorded_wav = wav_events.lock().unwrap().clone();
        assert!(!recorded_wav.is_empty());
        assert_eq!(recorded_wav.last().copied(), Some((1.0, true)));
        assert!(recorded_wav[..recorded_wav.len() - 1]
            .iter()
            .all(|&(p, _)| p < 1.0));

        let ass_path = tmp.path().join("sub.ass");
        std::fs::write(
            &ass_path,
            "[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 360\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Primary,Microsoft YaHei,32,&H00FFFFFF,&H00FFFFFF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,2,1,2,20,20,20,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:00.00,0:00:01.00,Primary,,0,0,0,,Test\n",
        )
        .unwrap();

        let out_mp4 = tmp.path().join("burned.mp4");
        let mp4_events = std::sync::Arc::new(std::sync::Mutex::new(Vec::<(f32, bool)>::new()));
        let mp4_events_cb = std::sync::Arc::clone(&mp4_events);
        let mp4_check_path = out_mp4.clone();

        burn_hardsub(
            &ffmpeg,
            &src_mp4,
            &ass_path,
            None,
            &out_mp4,
            &[HardwareEncoder::SoftwareLibx264],
            CancellationToken::new(),
            move |p, _| {
                mp4_events_cb
                    .lock()
                    .unwrap()
                    .push((p, mp4_check_path.is_file()));
            },
        )
        .await
        .unwrap();

        let recorded_mp4 = mp4_events.lock().unwrap().clone();
        assert!(!recorded_mp4.is_empty());
        assert_eq!(recorded_mp4.last().copied(), Some((1.0, true)));
        assert!(recorded_mp4[..recorded_mp4.len() - 1]
            .iter()
            .all(|&(p, _)| p < 1.0));
    }

    #[tokio::test]
    async fn progress_one_point_zero_not_emitted_when_ffmpeg_fails_after_progress_end() {
        let tmp = tempfile::tempdir().unwrap();
        #[cfg(windows)]
        let fake_ffmpeg = tmp.path().join("ffmpeg.cmd");
        #[cfg(not(windows))]
        let fake_ffmpeg = tmp.path().join("ffmpeg");

        #[cfg(windows)]
        std::fs::write(
            &fake_ffmpeg,
            "@echo off\r\necho out_time_us=500000\r\necho progress=end\r\nexit /b 1\r\n",
        )
        .unwrap();
        #[cfg(not(windows))]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::write(
                &fake_ffmpeg,
                "#!/bin/sh\necho out_time_us=500000\necho progress=end\nexit 1\n",
            )
            .unwrap();
            std::fs::set_permissions(&fake_ffmpeg, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        let out_wav = tmp.path().join("should_not_exist.wav");
        let temp_part = build_temp_part_path(&out_wav);
        let recorded = std::sync::Arc::new(std::sync::Mutex::new(Vec::<f32>::new()));
        let recorded_cb = std::sync::Arc::clone(&recorded);

        let err = run_ffmpeg_to_output(
            &fake_ffmpeg,
            &[],
            &temp_part,
            &out_wav,
            &CancellationToken::new(),
            Some(500_000),
            &mut |p| recorded_cb.lock().unwrap().push(p),
        )
        .await
        .expect_err("non-zero ffmpeg after progress=end must fail");

        assert!(matches!(err, CoreError::FfmpegFailed(_)));
        assert!(!out_wav.exists());
        let events = recorded.lock().unwrap();
        assert!(events.iter().all(|&p| p < 1.0), "got events: {events:?}");
    }

    #[test]
    fn build_burn_hardsub_args_configures_all_encoders_and_even_dimensions() {
        let video = Path::new("in.mp4");
        let ass_filter = "ass=filename=sub.ass";
        let temp = Path::new("out.part.mp4");

        let to_strings = |args: Vec<OsString>| -> Vec<String> {
            args.into_iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect()
        };
        let has_pair = |args: &[String], flag: &str, val: &str| -> bool {
            args.windows(2).any(|w| w[0] == flag && w[1] == val)
        };
        let vf_of = |args: &[String]| -> String {
            args.windows(2)
                .find(|w| w[0] == "-vf")
                .map(|w| w[1].clone())
                .expect("missing -vf")
        };

        let sw = to_strings(build_burn_hardsub_args(
            video,
            ass_filter,
            &HardwareEncoder::SoftwareLibx264,
            temp,
        ));
        assert_eq!(
            vf_of(&sw),
            "scale=trunc(iw/2)*2:trunc(ih/2)*2,ass=filename=sub.ass"
        );
        assert!(has_pair(&sw, "-c:v", "libx264"));
        assert!(has_pair(&sw, "-preset", "fast"));
        assert!(has_pair(&sw, "-crf", "20"));
        assert!(has_pair(&sw, "-pix_fmt", "yuv420p"));

        let nvenc = to_strings(build_burn_hardsub_args(
            video,
            ass_filter,
            &HardwareEncoder::Nvenc,
            temp,
        ));
        assert_eq!(
            vf_of(&nvenc),
            "scale=trunc(iw/2)*2:trunc(ih/2)*2,ass=filename=sub.ass"
        );
        assert!(has_pair(&nvenc, "-c:v", "h264_nvenc"));
        assert!(has_pair(&nvenc, "-preset", "p4"));
        assert!(has_pair(&nvenc, "-cq", "20"));
        assert!(has_pair(&nvenc, "-b:v", "0"));
        assert!(has_pair(&nvenc, "-pix_fmt", "yuv420p"));

        let vt = to_strings(build_burn_hardsub_args(
            video,
            ass_filter,
            &HardwareEncoder::VideoToolbox,
            temp,
        ));
        assert_eq!(
            vf_of(&vt),
            "scale=trunc(iw/2)*2:trunc(ih/2)*2,ass=filename=sub.ass"
        );
        assert!(has_pair(&vt, "-c:v", "h264_videotoolbox"));
        assert!(has_pair(&vt, "-q:v", "65"));
        assert!(has_pair(&vt, "-pix_fmt", "yuv420p"));

        let qsv = to_strings(build_burn_hardsub_args(
            video,
            ass_filter,
            &HardwareEncoder::Qsv,
            temp,
        ));
        assert_eq!(
            vf_of(&qsv),
            "scale=trunc(iw/2)*2:trunc(ih/2)*2,ass=filename=sub.ass"
        );
        assert!(has_pair(&qsv, "-c:v", "h264_qsv"));
        assert!(has_pair(&qsv, "-global_quality", "22"));
        assert!(has_pair(&qsv, "-pix_fmt", "nv12"));
        assert!(!has_pair(&qsv, "-pix_fmt", "yuv420p"));

        let amf = to_strings(build_burn_hardsub_args(
            video,
            ass_filter,
            &HardwareEncoder::Amf,
            temp,
        ));
        assert_eq!(
            vf_of(&amf),
            "scale=trunc(iw/2)*2:trunc(ih/2)*2,ass=filename=sub.ass"
        );
        assert!(has_pair(&amf, "-c:v", "h264_amf"));
        assert!(has_pair(&amf, "-quality", "balanced"));
        assert!(has_pair(&amf, "-rc", "cqp"));
        assert!(has_pair(&amf, "-qp_i", "22"));
        assert!(has_pair(&amf, "-qp_p", "22"));
        assert!(has_pair(&amf, "-pix_fmt", "yuv420p"));

        let vaapi_linux = to_strings(build_burn_hardsub_args_for_os(
            video,
            ass_filter,
            &HardwareEncoder::Vaapi,
            temp,
            "linux",
        ));
        assert!(has_pair(
            &vaapi_linux,
            "-vaapi_device",
            "/dev/dri/renderD128"
        ));
        let vaapi_dev_pos = vaapi_linux
            .iter()
            .position(|a| a == "-vaapi_device")
            .unwrap();
        let input_pos = vaapi_linux.iter().position(|a| a == "-i").unwrap();
        assert!(vaapi_dev_pos < input_pos);
        assert_eq!(
            vf_of(&vaapi_linux),
            "scale=trunc(iw/2)*2:trunc(ih/2)*2,ass=filename=sub.ass,format=nv12,hwupload"
        );
        assert!(has_pair(&vaapi_linux, "-c:v", "h264_vaapi"));
        assert!(has_pair(&vaapi_linux, "-qp", "22"));
        assert!(!vaapi_linux.iter().any(|a| a == "-pix_fmt"));

        let vaapi_win = to_strings(build_burn_hardsub_args_for_os(
            video,
            ass_filter,
            &HardwareEncoder::Vaapi,
            temp,
            "windows",
        ));
        assert!(!vaapi_win.iter().any(|a| a == "-vaapi_device"));
        assert!(!vaapi_win.iter().any(|a| a == "-pix_fmt"));

        let custom = to_strings(build_burn_hardsub_args(
            video,
            ass_filter,
            &HardwareEncoder::Custom("my_enc".to_string()),
            temp,
        ));
        assert!(has_pair(&custom, "-c:v", "my_enc"));
        assert!(has_pair(&custom, "-pix_fmt", "yuv420p"));
    }

    #[tokio::test]
    async fn burn_hardsub_rounds_odd_dimensions_to_even_and_succeeds() {
        let tmp = tempfile::tempdir().unwrap();
        let ffmpeg = resolve_system_ffmpeg().unwrap();
        let ffprobe = resolve_system_ffprobe().unwrap();

        let odd_mov = tmp.path().join("odd.mov");
        let mut cmd = Command::new(&ffmpeg);
        configure_tokio_command(&mut cmd);
        let gen = cmd
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=321x181:rate=25:duration=1",
                "-an",
                "-c:v",
                "png",
            ])
            .arg(&odd_mov)
            .output()
            .await
            .unwrap();
        assert!(
            gen.status.success(),
            "odd fixture generation failed: {}",
            String::from_utf8_lossy(&gen.stderr)
        );

        let ass_path = tmp.path().join("odd.ass");
        std::fs::write(
            &ass_path,
            "[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 360\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Primary,Microsoft YaHei,32,&H00FFFFFF,&H00FFFFFF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,2,1,2,20,20,20,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:00.00,0:00:01.00,Primary,,0,0,0,,Odd OK\n",
        )
        .unwrap();

        let out_mp4 = tmp.path().join("even_out.mp4");
        burn_hardsub(
            &ffmpeg,
            &odd_mov,
            &ass_path,
            None,
            &out_mp4,
            &[HardwareEncoder::SoftwareLibx264],
            CancellationToken::new(),
            |_, _| {},
        )
        .await
        .expect("burn_hardsub should round odd dimensions cleanly");

        let mut probe_cmd = Command::new(&ffprobe);
        configure_tokio_command(&mut probe_cmd);
        let probe_out = probe_cmd
            .args([
                "-v",
                "error",
                "-select_streams",
                "v:0",
                "-show_entries",
                "stream=width,height",
                "-of",
                "csv=p=0:s=x",
            ])
            .arg(&out_mp4)
            .output()
            .await
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&probe_out.stdout).trim(), "320x180");
    }

    #[test]
    fn resolve_effective_fonts_dir_auto_resolves_cjk_dir_and_preserves_custom_path() {
        let custom = Path::new("/custom/fonts/dir");
        assert_eq!(
            resolve_effective_fonts_dir(Some(custom)),
            Some(custom.to_path_buf())
        );

        let auto = resolve_effective_fonts_dir(None);
        if let Some(cjk_font) = resolve_default_cjk_font() {
            let expected_dir = cjk_font.path.parent().unwrap().to_path_buf();
            assert_eq!(auto.as_ref(), Some(&expected_dir));
            assert!(auto.unwrap().is_dir());
        }
    }

    #[test]
    fn temp_file_guard_deletes_file_on_drop_unless_disarmed() {
        let tmp = tempfile::tempdir().unwrap();

        let armed_path = tmp.path().join("armed.part.mp4");
        std::fs::write(&armed_path, b"partial").unwrap();
        {
            let _guard = TempFileGuard::arm(&armed_path);
            assert!(armed_path.exists());
        }
        assert!(
            !armed_path.exists(),
            "armed TempFileGuard must delete temp file on drop"
        );

        let disarmed_path = tmp.path().join("disarmed.part.mp4");
        std::fs::write(&disarmed_path, b"committed").unwrap();
        {
            let mut guard = TempFileGuard::arm(&disarmed_path);
            guard.disarm();
        }
        assert!(
            disarmed_path.exists(),
            "disarmed TempFileGuard must preserve file on drop"
        );
    }

    #[tokio::test]
    async fn dropped_ffmpeg_future_kills_child_and_removes_part_file() {
        let tmp = tempfile::tempdir().unwrap();
        let ffmpeg = resolve_system_ffmpeg().unwrap();
        let out_mp4 = tmp.path().join("dropped.mp4");
        let temp_part = build_temp_part_path(&out_mp4);

        let args = vec![
            OsString::from("-hide_banner"),
            OsString::from("-loglevel"),
            OsString::from("error"),
            OsString::from("-y"),
            OsString::from("-f"),
            OsString::from("lavfi"),
            OsString::from("-i"),
            OsString::from("testsrc=size=1280x720:rate=30:duration=30"),
            OsString::from("-c:v"),
            OsString::from("libx264"),
            OsString::from("-preset"),
            OsString::from("fast"),
            OsString::from("-f"),
            OsString::from("mp4"),
            temp_part.as_os_str().to_os_string(),
        ];

        let temp_probe = temp_part.clone();
        let cancel = CancellationToken::new();
        let mut progress_cb = |_: f32| {};
        let mut fut = Box::pin(run_ffmpeg_to_output(
            &ffmpeg,
            &args,
            &temp_part,
            &out_mp4,
            &cancel,
            None,
            &mut progress_cb,
        ));

        tokio::select! {
            res = &mut fut => {
                panic!("expected future to remain in-flight before drop, got {res:?}");
            }
            _ = async {
                for _ in 0..250 {
                    if temp_probe.is_file() {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
            } => {}
        }

        assert!(
            temp_part.is_file(),
            "ffmpeg should have created .part.mp4 before drop"
        );
        drop(fut);
        assert!(
            !temp_part.exists(),
            "dropping future must clean up .part.mp4 via TempFileGuard"
        );
        assert!(!out_mp4.exists());
    }

    #[test]
    fn crate_root_reexports_ffmpeg_symbols() {
        let _: fn(&Path) -> String = crate::escape_ffmpeg_filter_path;
        let _reexports_check = |p: &Path, mode: SynthesisMode| {
            drop(crate::extract_audio(
                p,
                p,
                0,
                p,
                CancellationToken::new(),
                |_| {},
            ));
            drop(crate::compress_audio_for_cloud(
                p,
                p,
                p,
                32,
                CancellationToken::new(),
            ));
            drop(crate::extract_frame(p, p, 0, p, 1280));
            drop(crate::render_ass_frame_preview(p, p, 0, p, None, p, 1280));
            drop(crate::mux_softsub(
                p,
                p,
                p,
                p,
                mode,
                CancellationToken::new(),
            ));
            drop(crate::burn_hardsub(
                p,
                p,
                p,
                None,
                p,
                &[],
                CancellationToken::new(),
                |_, _| {},
            ));
        };
    }
}
