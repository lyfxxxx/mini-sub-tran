use mini_sub_core::{resolve_system_ffmpeg, CoreError, CoreResult};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Synthetic media fixture paths generated on demand by real `ffmpeg`.
#[derive(Debug, Clone)]
pub struct MediaFixtureSet {
    pub single_audio_mp4: PathBuf,
    pub dual_audio_mkv: PathBuf,
    pub no_audio_mp4: PathBuf,
    pub corrupt_mp4: PathBuf,
    pub proprietary_qsv: PathBuf,
}

impl MediaFixtureSet {
    /// Generates all synthetic media fixtures inside `temp_dir` using local `ffmpeg`.
    pub fn generate(temp_dir: &Path) -> CoreResult<Self> {
        fs::create_dir_all(temp_dir)?;
        let ffmpeg = resolve_system_ffmpeg()?;

        let single_audio_mp4 = temp_dir.join("single_audio.mp4");
        let dual_audio_mkv = temp_dir.join("dual_audio.mkv");
        let no_audio_mp4 = temp_dir.join("no_audio.mp4");
        let corrupt_mp4 = temp_dir.join("corrupt.mp4");
        let proprietary_qsv = temp_dir.join("proprietary.qsv");

        let mut cmd = Command::new(&ffmpeg);
        cmd.stdin(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        cmd.args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=640x360:rate=25:duration=2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=880:sample_rate=48000:duration=2",
            // Output 1: single audio MP4
            "-map",
            "0:v",
            "-map",
            "1:a",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-tune",
            "zerolatency",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "64k",
            "-metadata:s:a:0",
            "language=eng",
            "-metadata:s:a:0",
            "title=English",
        ])
        .arg(&single_audio_mp4)
        .args([
            // Output 2: dual audio MKV
            "-map",
            "0:v",
            "-map",
            "1:a",
            "-map",
            "2:a",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-tune",
            "zerolatency",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "64k",
            "-metadata:s:a:0",
            "language=eng",
            "-metadata:s:a:0",
            "title=English",
            "-metadata:s:a:1",
            "language=jpn",
            "-metadata:s:a:1",
            "title=Japanese",
        ])
        .arg(&dual_audio_mkv)
        .args([
            // Output 3: video-only MP4
            "-map",
            "0:v",
            "-an",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-tune",
            "zerolatency",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&no_audio_mp4);

        let output = cmd.output().map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                CoreError::FfmpegMissing
            } else {
                CoreError::FfmpegFailed(format!("failed to spawn ffmpeg for fixtures: {err}"))
            }
        })?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(CoreError::FfmpegFailed(format!(
                "ffmpeg fixture generation failed ({}): {stderr}",
                output.status
            )));
        }

        fs::write(
            &corrupt_mp4,
            b"\x00\x00\x00\x18ftypmp42\x00\x00\x00\x00mp42isom\x00\x00\x00\x10mdat\xff\xfe\xfdtruncated",
        )?;
        fs::write(&proprietary_qsv, b"QIYI_QSV_ENCRYPTED_CACHE_DUMMY\x00")?;

        Ok(Self {
            single_audio_mp4,
            dual_audio_mkv,
            no_audio_mp4,
            corrupt_mp4,
            proprietary_qsv,
        })
    }
}
