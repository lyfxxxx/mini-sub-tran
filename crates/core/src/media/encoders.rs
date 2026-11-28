use crate::media::configure_tokio_command;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::Path;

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

/// Probes available H.264 hardware/software encoders via `ffmpeg -hide_banner -encoders`.
pub async fn detect_available_encoders(ffmpeg_bin: &Path) -> Vec<HardwareEncoder> {
    let mut cmd = tokio::process::Command::new(ffmpeg_bin);
    configure_tokio_command(&mut cmd);
    cmd.kill_on_drop(true);
    cmd.args(["-hide_banner", "-encoders"]);

    let Ok(output) = cmd.output().await else {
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

    #[tokio::test]
    async fn detect_available_encoders_with_real_ffmpeg_and_missing_binary_fallback() {
        let ffmpeg = crate::media::resolve_system_ffmpeg().expect("ffmpeg should be on PATH");
        let encoders = detect_available_encoders(&ffmpeg).await;
        assert!(!encoders.is_empty());
        assert_eq!(encoders.last(), Some(&HardwareEncoder::SoftwareLibx264));

        let fallback = detect_available_encoders(Path::new("nonexistent-ffmpeg-binary-xyz")).await;
        assert_eq!(fallback, vec![HardwareEncoder::SoftwareLibx264]);
    }

    #[test]
    fn crate_root_reexports_encoder_symbols() {
        let _ = std::any::type_name::<crate::HardwareEncoder>();
        let _ = crate::detect_available_encoders;
    }
}
