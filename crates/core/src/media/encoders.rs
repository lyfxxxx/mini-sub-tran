use crate::media::configure_tokio_command;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::Path;
use std::time::{Duration, Instant};

const ENCODER_PROBE_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_PROBE_REASON_CHARS: usize = 140;

/// Outcome of actually probing one H.264 encoder with a 1-frame blank encode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum EncoderProbeStatus {
    Available,
    Fallback,
    Unavailable,
}

/// Runtime probe result for a single compiled H.264 encoder candidate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct EncoderProbeResult {
    pub encoder: HardwareEncoder,
    pub codec_name: String,
    pub status: EncoderProbeStatus,
    pub probe_duration_ms: Option<u32>,
    pub reason: Option<String>,
}

/// Summary of FFmpeg version, `libass` subtitle filter support, and real encoder probes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct FfmpegCapabilities {
    pub version: Option<String>,
    pub supports_libass: bool,
    pub encoder_probes: Vec<EncoderProbeResult>,
}

/// Supported H.264 video encoders ordered by hardware preference, plus test injection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum HardwareEncoder {
    VideoToolbox,
    Nvenc,
    Qsv,
    Amf,
    Vaapi,
    #[serde(rename = "software_libx264")]
    SoftwareLibx264,
    Custom(String),
}

impl HardwareEncoder {
    /// Returns the `ffmpeg -c:v` codec identifier for this encoder.
    pub fn ffmpeg_codec_name(&self) -> &str {
        match self {
            Self::VideoToolbox => "h264_videotoolbox",
            Self::Nvenc => "h264_nvenc",
            Self::Qsv => "h264_qsv",
            Self::Amf => "h264_amf",
            Self::Vaapi => "h264_vaapi",
            Self::SoftwareLibx264 => "libx264",
            Self::Custom(name) => name.as_str(),
        }
    }
}

/// Parses `ffmpeg -hide_banner -encoders` stdout and returns available encoders ordered for `target_os`.
pub fn parse_encoders_output(stdout: &str, target_os: &str) -> Vec<HardwareEncoder> {
    let available: BTreeSet<&str> = stdout
        .lines()
        .filter_map(extract_video_encoder_name)
        .collect();

    let priority_order: &[HardwareEncoder] = match target_os.to_ascii_lowercase().as_str() {
        "windows" => &[
            HardwareEncoder::Nvenc,
            HardwareEncoder::Qsv,
            HardwareEncoder::Amf,
        ],
        "macos" | "darwin" => &[HardwareEncoder::VideoToolbox],
        _ => &[HardwareEncoder::Nvenc, HardwareEncoder::Vaapi],
    };

    let mut result = Vec::with_capacity(priority_order.len() + 1);
    for candidate in priority_order {
        if available.contains(candidate.ffmpeg_codec_name()) {
            result.push(candidate.clone());
        }
    }
    result.push(HardwareEncoder::SoftwareLibx264);
    result
}

/// Extracts a compact version string (e.g. `"7.1"`, `"6.1.1"`) from `ffmpeg`/`ffprobe -version`.
pub fn parse_ffmpeg_version(stdout: &str) -> Option<String> {
    let first_line = stdout.lines().next()?.trim();
    let mut parts = first_line.split_whitespace();
    let bin = parts.next()?.to_ascii_lowercase();
    if bin != "ffmpeg" && bin != "ffprobe" {
        return None;
    }
    if !parts.next()?.eq_ignore_ascii_case("version") {
        return None;
    }
    let raw = parts.next()?.trim();
    let trimmed = raw
        .strip_prefix('n')
        .or_else(|| raw.strip_prefix('N'))
        .unwrap_or(raw);
    let compact = trimmed
        .split(['-', '_', '+'])
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.chars().any(|c| c.is_ascii_digit()))?;
    Some(compact.to_string())
}

/// Returns `true` when `ffmpeg -hide_banner -filters` lists the `ass` (`V->V`) subtitle filter.
pub fn parse_libass_support(stdout: &str) -> bool {
    stdout.lines().any(|line| {
        let mut parts = line.split_whitespace();
        let Some(_flags) = parts.next() else {
            return false;
        };
        let Some(name) = parts.next() else {
            return false;
        };
        let Some(direction) = parts.next() else {
            return false;
        };
        name == "ass" && direction == "V->V"
    })
}

/// Builds FFmpeg CLI arguments for a lightweight 1-frame blank H.264 encode probe.
pub(crate) fn build_encoder_probe_args(encoder: &HardwareEncoder, target_os: &str) -> Vec<String> {
    let mut args = vec![
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
    ];

    if matches!(encoder, HardwareEncoder::Vaapi) && target_os.eq_ignore_ascii_case("linux") {
        args.push("-vaapi_device".to_string());
        args.push("/dev/dri/renderD128".to_string());
    }

    // 256x256 satisfies minimum resolution thresholds on NVENC/QSV/AMF/VideoToolbox/VAAPI.
    args.extend([
        "-f".to_string(),
        "lavfi".to_string(),
        "-i".to_string(),
        "color=c=black:s=256x256:d=0.04:r=25".to_string(),
    ]);

    match encoder {
        HardwareEncoder::Vaapi => {
            args.push("-vf".to_string());
            args.push("format=nv12,hwupload".to_string());
        }
        HardwareEncoder::Qsv => {
            args.push("-pix_fmt".to_string());
            args.push("nv12".to_string());
        }
        _ => {
            args.push("-pix_fmt".to_string());
            args.push("yuv420p".to_string());
        }
    }

    args.extend([
        "-frames:v".to_string(),
        "1".to_string(),
        "-c:v".to_string(),
        encoder.ffmpeg_codec_name().to_string(),
        "-f".to_string(),
        "null".to_string(),
        "-".to_string(),
    ]);

    args
}

fn summarize_probe_stderr(stderr: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(stderr);
    let last_line = text.lines().map(str::trim).rfind(|l| !l.is_empty())?;
    let truncated: String = last_line.chars().take(MAX_PROBE_REASON_CHARS).collect();
    if truncated.is_empty() {
        None
    } else {
        Some(truncated)
    }
}

async fn probe_single_encoder(ffmpeg_bin: &Path, encoder: HardwareEncoder) -> EncoderProbeResult {
    let codec_name = encoder.ffmpeg_codec_name().to_string();
    let is_software = matches!(encoder, HardwareEncoder::SoftwareLibx264);
    let args = build_encoder_probe_args(&encoder, std::env::consts::OS);

    let mut cmd = tokio::process::Command::new(ffmpeg_bin);
    configure_tokio_command(&mut cmd);
    cmd.kill_on_drop(true);
    cmd.args(&args);

    let started = Instant::now();
    let output_res = tokio::time::timeout(ENCODER_PROBE_TIMEOUT, cmd.output()).await;
    let duration_ms = started.elapsed().as_millis().min(u32::MAX as u128) as u32;

    match output_res {
        Ok(Ok(output)) if output.status.success() => EncoderProbeResult {
            encoder,
            codec_name,
            status: if is_software {
                EncoderProbeStatus::Fallback
            } else {
                EncoderProbeStatus::Available
            },
            probe_duration_ms: Some(duration_ms),
            reason: None,
        },
        Ok(Ok(output)) => EncoderProbeResult {
            encoder,
            codec_name,
            status: if is_software {
                EncoderProbeStatus::Fallback
            } else {
                EncoderProbeStatus::Unavailable
            },
            probe_duration_ms: Some(duration_ms),
            reason: summarize_probe_stderr(&output.stderr),
        },
        Ok(Err(err)) => EncoderProbeResult {
            encoder,
            codec_name,
            status: if is_software {
                EncoderProbeStatus::Fallback
            } else {
                EncoderProbeStatus::Unavailable
            },
            probe_duration_ms: None,
            reason: Some(
                err.to_string()
                    .chars()
                    .take(MAX_PROBE_REASON_CHARS)
                    .collect(),
            ),
        },
        Err(_) => EncoderProbeResult {
            encoder,
            codec_name,
            status: if is_software {
                EncoderProbeStatus::Fallback
            } else {
                EncoderProbeStatus::Unavailable
            },
            probe_duration_ms: Some(ENCODER_PROBE_TIMEOUT.as_millis() as u32),
            reason: Some("probe timeout".to_string()),
        },
    }
}

async fn list_compiled_encoders(ffmpeg_bin: &Path) -> Vec<HardwareEncoder> {
    let mut cmd = tokio::process::Command::new(ffmpeg_bin);
    configure_tokio_command(&mut cmd);
    cmd.kill_on_drop(true);
    cmd.args(["-hide_banner", "-encoders"]);

    let Ok(Ok(output)) = tokio::time::timeout(ENCODER_PROBE_TIMEOUT, cmd.output()).await else {
        return vec![HardwareEncoder::SoftwareLibx264];
    };
    if !output.status.success() {
        return vec![HardwareEncoder::SoftwareLibx264];
    }
    let Ok(stdout) = std::str::from_utf8(&output.stdout) else {
        return vec![HardwareEncoder::SoftwareLibx264];
    };

    parse_encoders_output(stdout, std::env::consts::OS)
}

/// Probes compiled H.264 encoders in parallel using real 1-frame blank encodes.
///
/// Results are ordered: `Available` (platform priority), then `Fallback`, then `Unavailable`
/// (platform priority).
pub async fn probe_hardware_encoders(ffmpeg_bin: &Path) -> Vec<EncoderProbeResult> {
    if !ffmpeg_bin.is_file() {
        return vec![EncoderProbeResult {
            encoder: HardwareEncoder::SoftwareLibx264,
            codec_name: HardwareEncoder::SoftwareLibx264
                .ffmpeg_codec_name()
                .to_string(),
            status: EncoderProbeStatus::Fallback,
            probe_duration_ms: None,
            reason: None,
        }];
    }

    let candidates = list_compiled_encoders(ffmpeg_bin).await;
    let mut set = tokio::task::JoinSet::new();
    for (idx, encoder) in candidates.into_iter().enumerate() {
        let bin = ffmpeg_bin.to_path_buf();
        set.spawn(async move { (idx, probe_single_encoder(&bin, encoder).await) });
    }

    let mut collected = Vec::new();
    while let Some(res) = set.join_next().await {
        if let Ok(item) = res {
            collected.push(item);
        }
    }

    collected.sort_by_key(|(idx, result)| {
        let group = match result.status {
            EncoderProbeStatus::Available => 0u8,
            EncoderProbeStatus::Fallback => 1u8,
            EncoderProbeStatus::Unavailable => 2u8,
        };
        (group, *idx)
    });

    let mut ordered: Vec<EncoderProbeResult> =
        collected.into_iter().map(|(_, result)| result).collect();
    if ordered.is_empty() {
        ordered.push(EncoderProbeResult {
            encoder: HardwareEncoder::SoftwareLibx264,
            codec_name: HardwareEncoder::SoftwareLibx264
                .ffmpeg_codec_name()
                .to_string(),
            status: EncoderProbeStatus::Fallback,
            probe_duration_ms: None,
            reason: None,
        });
    }
    ordered
}

/// Returns actually usable H.264 encoders (hardware passing 1-frame probe plus `SoftwareLibx264`).
pub async fn detect_available_encoders(ffmpeg_bin: &Path) -> Vec<HardwareEncoder> {
    let probes = probe_hardware_encoders(ffmpeg_bin).await;
    let mut usable: Vec<HardwareEncoder> = probes
        .into_iter()
        .filter(|p| p.status != EncoderProbeStatus::Unavailable)
        .map(|p| p.encoder)
        .collect();
    if !usable.contains(&HardwareEncoder::SoftwareLibx264) {
        usable.push(HardwareEncoder::SoftwareLibx264);
    }
    usable
}

/// Detects the compact version string from an `ffmpeg` or `ffprobe` binary.
pub async fn detect_ffprobe_version(ffprobe_bin: &Path) -> Option<String> {
    let mut cmd = tokio::process::Command::new(ffprobe_bin);
    configure_tokio_command(&mut cmd);
    cmd.kill_on_drop(true);
    cmd.args(["-hide_banner", "-version"]);

    let output = tokio::time::timeout(ENCODER_PROBE_TIMEOUT, cmd.output())
        .await
        .ok()?
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = std::str::from_utf8(&output.stdout).ok()?;
    parse_ffmpeg_version(stdout)
}

async fn detect_libass_support(ffmpeg_bin: &Path) -> bool {
    let mut cmd = tokio::process::Command::new(ffmpeg_bin);
    configure_tokio_command(&mut cmd);
    cmd.kill_on_drop(true);
    cmd.args(["-hide_banner", "-filters"]);

    let Ok(Ok(output)) = tokio::time::timeout(ENCODER_PROBE_TIMEOUT, cmd.output()).await else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let Ok(stdout) = std::str::from_utf8(&output.stdout) else {
        return false;
    };
    parse_libass_support(stdout)
}

/// Runs version, `libass` filter, and hardware encoder probes concurrently for `ffmpeg_bin`.
pub async fn inspect_ffmpeg_capabilities(ffmpeg_bin: &Path) -> FfmpegCapabilities {
    let (version, supports_libass, encoder_probes) = tokio::join!(
        detect_ffprobe_version(ffmpeg_bin),
        detect_libass_support(ffmpeg_bin),
        probe_hardware_encoders(ffmpeg_bin),
    );
    FfmpegCapabilities {
        version,
        supports_libass,
        encoder_probes,
    }
}

fn extract_video_encoder_name(line: &str) -> Option<&str> {
    let mut parts = line.split_whitespace();
    let flags = parts.next()?;
    let name = parts.next()?;
    if name == "=" {
        return None;
    }
    if flags.len() < 4 || !flags.starts_with('V') {
        return None;
    }
    if !flags
        .bytes()
        .skip(1)
        .all(|b| b.is_ascii_uppercase() || b == b'.')
    {
        return None;
    }
    Some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoder_list_always_ends_with_software_libx264_fallback() {
        let parsed = parse_encoders_output(
            " V..... libx264 H.264\n V....D h264_nvenc NVIDIA\n",
            "windows",
        );
        assert_eq!(parsed.first(), Some(&HardwareEncoder::Nvenc));
        assert_eq!(parsed.last(), Some(&HardwareEncoder::SoftwareLibx264));
    }

    #[test]
    fn parse_encoders_output_orders_windows_macos_and_linux_priorities() {
        let windows_out = "\
 V....D h264_amf             AMD AMF H.264 Encoder
 V....D h264_qsv             H.264 QuickSync
 V....D h264_nvenc           NVIDIA NVENC H.264 encoder
 V..... libx264              libx264 H.264
";
        assert_eq!(
            parse_encoders_output(windows_out, "windows"),
            vec![
                HardwareEncoder::Nvenc,
                HardwareEncoder::Qsv,
                HardwareEncoder::Amf,
                HardwareEncoder::SoftwareLibx264,
            ]
        );

        let macos_out = "\
 V..... libx264              libx264 H.264
 V....D h264_videotoolbox    VideoToolbox H.264 Encoder
";
        assert_eq!(
            parse_encoders_output(macos_out, "macos"),
            vec![
                HardwareEncoder::VideoToolbox,
                HardwareEncoder::SoftwareLibx264,
            ]
        );

        let linux_out = "\
 V....D h264_vaapi           H.264/AVC (VAAPI)
 V....D h264_nvenc           NVIDIA NVENC H.264 encoder
 V..... libx264              libx264 H.264
";
        assert_eq!(
            parse_encoders_output(linux_out, "linux"),
            vec![
                HardwareEncoder::Nvenc,
                HardwareEncoder::Vaapi,
                HardwareEncoder::SoftwareLibx264,
            ]
        );
    }

    #[test]
    fn parse_encoders_output_returns_software_fallback_for_empty_or_garbage_input() {
        assert_eq!(
            parse_encoders_output("", "windows"),
            vec![HardwareEncoder::SoftwareLibx264]
        );
        assert_eq!(
            parse_encoders_output("Encoders:\n V..... = Video\n ------\ngarbage", "linux"),
            vec![HardwareEncoder::SoftwareLibx264]
        );
    }

    #[test]
    fn ffmpeg_codec_name_maps_all_variants() {
        assert_eq!(
            HardwareEncoder::VideoToolbox.ffmpeg_codec_name(),
            "h264_videotoolbox"
        );
        assert_eq!(HardwareEncoder::Nvenc.ffmpeg_codec_name(), "h264_nvenc");
        assert_eq!(HardwareEncoder::Qsv.ffmpeg_codec_name(), "h264_qsv");
        assert_eq!(HardwareEncoder::Amf.ffmpeg_codec_name(), "h264_amf");
        assert_eq!(HardwareEncoder::Vaapi.ffmpeg_codec_name(), "h264_vaapi");
        assert_eq!(
            HardwareEncoder::SoftwareLibx264.ffmpeg_codec_name(),
            "libx264"
        );
        assert_eq!(
            HardwareEncoder::Custom("failing_codec".to_string()).ffmpeg_codec_name(),
            "failing_codec"
        );
    }

    #[test]
    fn parse_ffmpeg_version_extracts_compact_versions() {
        assert_eq!(
            parse_ffmpeg_version(
                "ffmpeg version 7.1-full_build-www.gyan.dev Copyright (c) 2000-2024"
            ),
            Some("7.1".to_string())
        );
        assert_eq!(
            parse_ffmpeg_version("ffprobe version n6.1.1-10-g12345 Copyright"),
            Some("6.1.1".to_string())
        );
        assert_eq!(parse_ffmpeg_version("garbage output"), None);
        assert_eq!(parse_ffmpeg_version(""), None);
    }

    #[test]
    fn parse_libass_support_detects_ass_video_filter() {
        let with_ass = "\
Filters:
  .. = ...
 ... ass               V->V       Render ASS subtitles onto input video using the libass library.
 ... scale             V->V       Scale the input video size and/or convert the image format.
";
        let without_ass = "\
Filters:
 ... scale             V->V       Scale the input video size and/or convert the image format.
 ... asset             V->V       Fake filter name.
";
        assert!(parse_libass_support(with_ass));
        assert!(!parse_libass_support(without_ass));
        assert!(!parse_libass_support(""));
    }

    #[test]
    fn build_encoder_probe_args_uses_safe_dimensions_and_platform_flags() {
        let nvenc = build_encoder_probe_args(&HardwareEncoder::Nvenc, "windows");
        assert!(nvenc.iter().any(|a| a.contains("256x256")));
        assert!(nvenc.contains(&"h264_nvenc".to_string()));
        assert!(nvenc.contains(&"yuv420p".to_string()));

        let qsv = build_encoder_probe_args(&HardwareEncoder::Qsv, "windows");
        assert!(qsv.contains(&"nv12".to_string()));

        let vaapi = build_encoder_probe_args(&HardwareEncoder::Vaapi, "linux");
        assert!(vaapi.contains(&"-vaapi_device".to_string()));
        assert!(vaapi.contains(&"format=nv12,hwupload".to_string()));
    }

    #[tokio::test]
    async fn detect_available_encoders_with_real_ffmpeg_and_missing_binary_fallback() {
        let ffmpeg = crate::media::resolve_system_ffmpeg().expect("ffmpeg should be on PATH");
        let encoders = detect_available_encoders(&ffmpeg).await;
        assert!(!encoders.is_empty());
        assert_eq!(encoders.last(), Some(&HardwareEncoder::SoftwareLibx264));

        let fallback = detect_available_encoders(Path::new("nonexistent-ffmpeg-binary-xyz")).await;
        assert_eq!(fallback, vec![HardwareEncoder::SoftwareLibx264]);

        let fallback_probes =
            probe_hardware_encoders(Path::new("nonexistent-ffmpeg-binary-xyz")).await;
        assert_eq!(fallback_probes.len(), 1);
        assert_eq!(fallback_probes[0].status, EncoderProbeStatus::Fallback);
    }

    #[test]
    fn crate_root_reexports_encoder_symbols() {
        let _ = std::any::type_name::<crate::HardwareEncoder>();
        let _ = std::any::type_name::<crate::EncoderProbeStatus>();
        let _ = std::any::type_name::<crate::EncoderProbeResult>();
        let _ = std::any::type_name::<crate::FfmpegCapabilities>();
        let _ = crate::detect_available_encoders;
        let _ = crate::probe_hardware_encoders;
        let _ = crate::inspect_ffmpeg_capabilities;
        let _ = crate::detect_ffprobe_version;
    }
}
