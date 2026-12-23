pub mod encoders;
pub mod ffmpeg;
pub mod fonts;
pub mod probe;

pub use encoders::{
    detect_available_encoders, detect_ffprobe_version, inspect_ffmpeg_capabilities,
    parse_encoders_output, parse_ffmpeg_version, parse_libass_support, probe_hardware_encoders,
    EncoderProbeResult, EncoderProbeStatus, FfmpegCapabilities, HardwareEncoder,
};
pub use ffmpeg::{
    burn_hardsub, compress_audio_for_cloud, escape_ffmpeg_filter_path, extract_audio,
    extract_frame, mux_softsub, render_ass_frame_preview,
};
pub use fonts::{detect_system_fonts, resolve_default_cjk_font, SystemFont};
pub use probe::probe_media;

use crate::error::{CoreError, CoreResult};
use std::ffi::OsStr;
use std::path::PathBuf;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Resolves the `ffmpeg` binary from the current process `PATH`.
pub fn resolve_system_ffmpeg() -> CoreResult<PathBuf> {
    resolve_binary_in_path_env(
        "ffmpeg",
        std::env::var_os("PATH").as_deref(),
        std::env::var_os("PATHEXT").as_deref(),
    )
}

/// Resolves the `ffprobe` binary from the current process `PATH`.
pub fn resolve_system_ffprobe() -> CoreResult<PathBuf> {
    resolve_binary_in_path_env(
        "ffprobe",
        std::env::var_os("PATH").as_deref(),
        std::env::var_os("PATHEXT").as_deref(),
    )
}

pub(crate) fn configure_tokio_command(cmd: &mut tokio::process::Command) {
    cmd.stdin(std::process::Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
}

pub(crate) fn resolve_binary_in_path_env(
    binary_name: &str,
    path_var: Option<&OsStr>,
    pathext_var: Option<&OsStr>,
) -> CoreResult<PathBuf> {
    if binary_name.trim().is_empty() {
        return Err(CoreError::FfmpegMissing);
    }
    let Some(path_var) = path_var else {
        return Err(CoreError::FfmpegMissing);
    };

    #[cfg(windows)]
    let extensions = windows_executable_extensions(pathext_var);
    #[cfg(not(windows))]
    let _ = pathext_var;

    for dir in std::env::split_paths(path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }

        #[cfg(windows)]
        {
            if std::path::Path::new(binary_name).extension().is_some() {
                let candidate = dir.join(binary_name);
                if candidate.is_file() {
                    return Ok(candidate);
                }
                continue;
            }

            for ext in &extensions {
                let candidate = dir.join(format!("{binary_name}{ext}"));
                if candidate.is_file() {
                    return Ok(candidate);
                }
            }

            let bare = dir.join(binary_name);
            if bare.is_file() {
                return Ok(bare);
            }
        }

        #[cfg(not(windows))]
        {
            let candidate = dir.join(binary_name);
            if candidate.is_file() && is_unix_executable(&candidate) {
                return Ok(candidate);
            }
        }
    }

    Err(CoreError::FfmpegMissing)
}

#[cfg(windows)]
fn windows_executable_extensions(pathext_var: Option<&OsStr>) -> Vec<String> {
    let mut exts = vec![".exe".to_string()];
    let raw = pathext_var
        .and_then(|v| v.to_str())
        .unwrap_or(".COM;.EXE;.BAT;.CMD");

    for part in raw.split(';') {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        let normalized = if trimmed.starts_with('.') {
            trimmed.to_ascii_lowercase()
        } else {
            format!(".{}", trimmed.to_ascii_lowercase())
        };
        if !exts.iter().any(|existing| existing == &normalized) {
            exts.push(normalized);
        }
    }
    exts
}

#[cfg(not(windows))]
fn is_unix_executable(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|meta| meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::fs;

    #[test]
    fn resolve_binary_in_path_env_returns_ffmpeg_missing_when_absent_or_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let dir_only = tmp.path().join("bin");
        fs::create_dir_all(dir_only.join("ffmpeg.exe")).unwrap();
        fs::create_dir_all(dir_only.join("ffmpeg")).unwrap();

        let path_val = std::env::join_paths([&dir_only]).unwrap();
        assert!(matches!(
            resolve_binary_in_path_env("ffmpeg", None, None),
            Err(CoreError::FfmpegMissing)
        ));
        assert!(matches!(
            resolve_binary_in_path_env("ffmpeg", Some(OsStr::new("")), None),
            Err(CoreError::FfmpegMissing)
        ));
        assert!(matches!(
            resolve_binary_in_path_env("ffmpeg", Some(path_val.as_os_str()), None),
            Err(CoreError::FfmpegMissing)
        ));
    }

    #[test]
    fn resolve_binary_in_path_env_finds_executable_in_later_path_entry() {
        let tmp = tempfile::tempdir().unwrap();
        let first_dir = tmp.path().join("empty_bin");
        let second_dir = tmp.path().join("real_bin");
        fs::create_dir_all(&first_dir).unwrap();
        fs::create_dir_all(&second_dir).unwrap();

        #[cfg(windows)]
        let expected = second_dir.join("ffprobe.exe");
        #[cfg(not(windows))]
        let expected = second_dir.join("ffprobe");

        fs::write(&expected, b"stub").unwrap();
        #[cfg(not(windows))]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&expected, fs::Permissions::from_mode(0o755)).unwrap();
        }

        let joined: OsString = std::env::join_paths([&first_dir, &second_dir]).unwrap();
        let resolved =
            resolve_binary_in_path_env("ffprobe", Some(joined.as_os_str()), None).unwrap();
        assert_eq!(resolved, expected);
    }
}
