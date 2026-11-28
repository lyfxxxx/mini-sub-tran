use crate::error::{CoreError, CoreResult};
use crate::media::configure_tokio_command;
use crate::models::{AudioTrackInfo, MediaProbe};
use serde_json::{Map, Value};
use std::path::Path;

const PROPRIETARY_ENCRYPTED_EXTENSIONS: &[&str] = &[
    "qsv", "qlv", "kux", "qmc", "qmc0", "qmc3", "qmcflac", "qmcogg",
];

/// Probes a media file using `ffprobe` and returns structured container and audio stream metadata.
pub async fn probe_media(ffprobe_bin: &Path, media_path: &Path) -> CoreResult<MediaProbe> {
    if let Some(ext) = media_path.extension().and_then(|e| e.to_str()) {
        let ext_lower = ext.to_ascii_lowercase();
        if PROPRIETARY_ENCRYPTED_EXTENSIONS.contains(&ext_lower.as_str()) {
            return Err(CoreError::UnsupportedEncryptedMedia(format!(
                "proprietary encrypted media container '.{ext_lower}' is not supported: {}",
                media_path.display()
            )));
        }
    }

    let metadata = tokio::fs::metadata(media_path).await.map_err(|err| {
        CoreError::Storage(format!(
            "cannot access media file '{}': {err}",
            media_path.display()
        ))
    })?;
    if !metadata.is_file() {
        return Err(CoreError::Storage(format!(
            "media path is not a regular file: {}",
            media_path.display()
        )));
    }
    let fallback_size_bytes = metadata.len();

    let mut cmd = tokio::process::Command::new(ffprobe_bin);
    configure_tokio_command(&mut cmd);
    cmd.kill_on_drop(true);
    cmd.args([
        "-v",
        "error",
        "-print_format",
        "json",
        "-show_format",
        "-show_streams",
    ])
    .arg(media_path);

    let output = cmd.output().await.map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            CoreError::FfmpegMissing
        } else {
            CoreError::FfmpegFailed(format!("failed to execute ffprobe: {err}"))
        }
    })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if stderr_indicates_encryption(&stderr) {
            return Err(CoreError::UnsupportedEncryptedMedia(stderr));
        }
        let detail = if stderr.is_empty() {
            format!("ffprobe exited with status {}", output.status)
        } else {
            stderr
        };
        return Err(CoreError::CorruptedMedia(detail));
    }

    let stdout_text = std::str::from_utf8(&output.stdout).map_err(|err| {
        CoreError::CorruptedMedia(format!("ffprobe stdout was not valid UTF-8: {err}"))
    })?;

    parse_ffprobe_json(stdout_text, media_path, fallback_size_bytes)
}

pub(crate) fn parse_ffprobe_json(
    json_text: &str,
    media_path: &Path,
    fallback_size_bytes: u64,
) -> CoreResult<MediaProbe> {
    let root: Value = serde_json::from_str(json_text)
        .map_err(|err| CoreError::CorruptedMedia(format!("invalid ffprobe JSON output: {err}")))?;
    let root_obj = root
        .as_object()
        .ok_or_else(|| CoreError::CorruptedMedia("ffprobe JSON root is not an object".into()))?;

    let format_obj = root_obj.get("format").and_then(Value::as_object);
    let streams_arr = root_obj.get("streams").and_then(Value::as_array);

    if format_obj.is_none() && streams_arr.is_none() {
        return Err(CoreError::CorruptedMedia(
            "ffprobe output missing both format and streams".into(),
        ));
    }

    detect_drm_or_encryption(format_obj, streams_arr.map(Vec::as_slice))?;

    let format_name = format_obj
        .and_then(|fmt| fmt.get("format_name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .ok_or_else(|| {
            CoreError::CorruptedMedia("ffprobe output missing container format_name".into())
        })?;

    let size_bytes = format_obj
        .and_then(|fmt| fmt.get("size"))
        .and_then(parse_u64_json)
        .unwrap_or(fallback_size_bytes);

    let streams = streams_arr.map(Vec::as_slice).unwrap_or(&[]);
    if streams.is_empty() {
        return Err(CoreError::CorruptedMedia(
            "media container contains no streams".into(),
        ));
    }

    let primary_video = streams.iter().find(|stream| {
        stream.get("codec_type").and_then(Value::as_str) == Some("video")
            && !is_attached_pic(stream)
    });

    let width = primary_video
        .and_then(|stream| stream.get("width"))
        .and_then(parse_u32_json)
        .unwrap_or(0);
    let height = primary_video
        .and_then(|stream| stream.get("height"))
        .and_then(parse_u32_json)
        .unwrap_or(0);
    let video_codec = primary_video
        .and_then(|stream| stream.get("codec_name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    let mut audio_tracks = Vec::new();
    for (fallback_idx, stream) in streams.iter().enumerate() {
        if stream.get("codec_type").and_then(Value::as_str) != Some("audio") {
            continue;
        }
        let ordinal = audio_tracks.len();
        let stream_index = stream
            .get("index")
            .and_then(parse_usize_json)
            .unwrap_or(fallback_idx);
        let codec_name = stream
            .get("codec_name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("unknown")
            .to_string();
        let tags = stream.get("tags").and_then(Value::as_object);
        let language = find_tag_ci(tags, "language");
        let title = find_tag_ci(tags, "title");
        let channels = stream.get("channels").and_then(parse_u32_json).unwrap_or(0);
        let sample_rate = stream
            .get("sample_rate")
            .and_then(parse_u32_json)
            .unwrap_or(0);

        audio_tracks.push(AudioTrackInfo {
            index: ordinal,
            stream_index,
            codec_name,
            language,
            title,
            channels,
            sample_rate,
        });
    }

    if audio_tracks.is_empty() {
        return Err(CoreError::NoAudioTrack);
    }

    let duration_ms = resolve_duration_ms(format_obj, streams);

    Ok(MediaProbe {
        path: media_path.to_string_lossy().into_owned(),
        format_name,
        duration_ms,
        width,
        height,
        size_bytes,
        video_codec,
        audio_tracks,
    })
}

fn stderr_indicates_encryption(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("decryption")
        || lower.contains("decrypt")
        || lower.contains("encrypted")
        || has_ascii_word_token(&lower, "cenc")
        || has_ascii_word_token(&lower, "drm")
}

fn has_ascii_word_token(text_lower: &str, needle: &str) -> bool {
    text_lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|token| token == needle)
}

fn detect_drm_or_encryption(
    format_obj: Option<&Map<String, Value>>,
    streams: Option<&[Value]>,
) -> CoreResult<()> {
    if let Some(fmt) = format_obj {
        check_object_encryption_fields(fmt, "format")?;
        if let Some(tags) = fmt.get("tags").and_then(Value::as_object) {
            check_encrypted_tags(tags, "format")?;
        }
    }

    if let Some(streams) = streams {
        for (idx, stream) in streams.iter().enumerate() {
            let scope = format!("stream[{idx}]");
            if let Some(obj) = stream.as_object() {
                check_object_encryption_fields(obj, &scope)?;
                if let Some(codec_name) = obj.get("codec_name").and_then(Value::as_str) {
                    let lower = codec_name.to_ascii_lowercase();
                    if lower == "cenc" || lower.contains("drm") {
                        return Err(CoreError::UnsupportedEncryptedMedia(format!(
                            "encrypted codec '{codec_name}' detected in {scope}"
                        )));
                    }
                }
                if let Some(codec_tag) = obj.get("codec_tag_string").and_then(Value::as_str) {
                    let lower = codec_tag.to_ascii_lowercase();
                    if matches!(lower.as_str(), "encv" | "enca" | "enct" | "encs" | "drmi") {
                        return Err(CoreError::UnsupportedEncryptedMedia(format!(
                            "encrypted codec tag '{codec_tag}' detected in {scope}"
                        )));
                    }
                }
                if let Some(tags) = obj.get("tags").and_then(Value::as_object) {
                    check_encrypted_tags(tags, &scope)?;
                }
                if let Some(side_data) = obj.get("side_data_list").and_then(Value::as_array) {
                    for entry in side_data {
                        if let Some(kind) = entry.get("side_data_type").and_then(Value::as_str) {
                            let lower = kind.to_ascii_lowercase();
                            if lower.contains("encryption")
                                || lower.contains("cenc")
                                || lower.contains("protection system")
                                || lower.contains("pssh")
                            {
                                return Err(CoreError::UnsupportedEncryptedMedia(format!(
                                    "DRM side data '{kind}' detected in {scope}"
                                )));
                            }
                        }
                    }
                }
            }
        }
    }

    Ok(())
}

fn check_object_encryption_fields(obj: &Map<String, Value>, scope: &str) -> CoreResult<()> {
    for key in ["encryption", "encryption_scheme", "drm_scheme"] {
        if let Some(val) = obj.get(key) {
            if value_is_truthy_encryption_marker(val) {
                return Err(CoreError::UnsupportedEncryptedMedia(format!(
                    "encrypted media marker '{key}' detected in {scope}"
                )));
            }
        }
    }
    Ok(())
}

fn check_encrypted_tags(tags: &Map<String, Value>, scope: &str) -> CoreResult<()> {
    for (key, val) in tags {
        let key_lower = key.to_ascii_lowercase();
        let key_is_encryption =
            key_lower
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|token| {
                    matches!(
                        token,
                        "encryption"
                            | "encrypted"
                            | "cenc"
                            | "drm"
                            | "pssh"
                            | "widevine"
                            | "fairplay"
                            | "playready"
                            | "sinf"
                            | "schm"
                    )
                });

        if key_is_encryption && value_is_truthy_encryption_marker(val) {
            return Err(CoreError::UnsupportedEncryptedMedia(format!(
                "encrypted metadata tag '{key}' detected in {scope}"
            )));
        }

        if matches!(
            key_lower.as_str(),
            "scheme" | "protection" | "crypto_scheme"
        ) {
            if let Some(s) = val.as_str() {
                let s_lower = s.to_ascii_lowercase();
                if s_lower.contains("cenc")
                    || s_lower.contains("cbcs")
                    || s_lower.contains("cens")
                    || s_lower.contains("cbc1")
                    || s_lower.contains("drm")
                    || s_lower.contains("encrypt")
                {
                    return Err(CoreError::UnsupportedEncryptedMedia(format!(
                        "encrypted protection scheme '{s}' detected in {scope}"
                    )));
                }
            }
        }
    }
    Ok(())
}

fn value_is_truthy_encryption_marker(val: &Value) -> bool {
    match val {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_u64() != Some(0),
        Value::String(s) => {
            let lower = s.trim().to_ascii_lowercase();
            !lower.is_empty() && lower != "none" && lower != "false" && lower != "0"
        }
        Value::Array(arr) => !arr.is_empty(),
        Value::Object(map) => !map.is_empty(),
        Value::Null => false,
    }
}

fn is_attached_pic(stream: &Value) -> bool {
    stream
        .get("disposition")
        .and_then(|d| d.get("attached_pic"))
        .and_then(parse_u64_json)
        == Some(1)
}

fn find_tag_ci(tags: Option<&Map<String, Value>>, target_key: &str) -> Option<String> {
    let tags = tags?;
    for (key, value) in tags {
        if key.eq_ignore_ascii_case(target_key) {
            if let Some(s) = value.as_str() {
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            }
        }
    }
    None
}

fn resolve_duration_ms(format_obj: Option<&Map<String, Value>>, streams: &[Value]) -> u64 {
    if let Some(ms) = format_obj
        .and_then(|fmt| fmt.get("duration"))
        .and_then(parse_duration_ms_json)
        .filter(|&ms| ms > 0)
    {
        return ms;
    }

    let mut max_stream_ms = 0u64;
    for stream in streams {
        if let Some(ms) = stream.get("duration").and_then(parse_duration_ms_json) {
            max_stream_ms = max_stream_ms.max(ms);
        } else if let Some(tags) = stream.get("tags").and_then(Value::as_object) {
            if let Some(dur_str) = find_tag_ci(Some(tags), "duration") {
                if let Some(ms) = parse_hms_duration_ms(&dur_str) {
                    max_stream_ms = max_stream_ms.max(ms);
                }
            }
        }
    }
    max_stream_ms
}

fn parse_duration_ms_json(val: &Value) -> Option<u64> {
    match val {
        Value::Number(n) => secs_to_ms(n.as_f64()?),
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("N/A") {
                return None;
            }
            if let Ok(secs) = trimmed.parse::<f64>() {
                return secs_to_ms(secs);
            }
            parse_hms_duration_ms(trimmed)
        }
        _ => None,
    }
}

fn secs_to_ms(secs: f64) -> Option<u64> {
    if secs.is_finite() && secs >= 0.0 {
        Some((secs * 1000.0).round() as u64)
    } else {
        None
    }
}

fn parse_hms_duration_ms(text: &str) -> Option<u64> {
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
    let base_ms = hours
        .checked_mul(3_600_000)?
        .checked_add(minutes.checked_mul(60_000)?)?;
    base_ms.checked_add((secs * 1000.0).round() as u64)
}

fn parse_u64_json(val: &Value) -> Option<u64> {
    match val {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.trim().parse::<u64>().ok(),
        _ => None,
    }
}

fn parse_u32_json(val: &Value) -> Option<u32> {
    parse_u64_json(val).and_then(|v| u32::try_from(v).ok())
}

fn parse_usize_json(val: &Value) -> Option<usize> {
    parse_u64_json(val).and_then(|v| usize::try_from(v).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[tokio::test]
    async fn probe_rejects_proprietary_encrypted_extensions_case_insensitively() {
        let missing_probe = Path::new("definitely-missing-ffprobe-binary");
        for sample in [
            "movie.qsv",
            "movie.QSV",
            "clip.qlv",
            "clip.Qlv",
            "drama.kux",
            "drama.KUX",
            "song.qmc",
            "song.QMC",
        ] {
            let err = probe_media(missing_probe, Path::new(sample))
                .await
                .expect_err("blacklisted extension must be rejected before spawning ffprobe");
            assert!(
                matches!(err, CoreError::UnsupportedEncryptedMedia(_)),
                "expected UnsupportedEncryptedMedia for {sample}, got {err:?}"
            );
        }
    }

    #[tokio::test]
    async fn probe_returns_ffmpeg_missing_when_ffprobe_binary_does_not_exist() {
        let tmp = tempfile::Builder::new()
            .suffix(".mp4")
            .tempfile()
            .expect("create temp mp4 placeholder");
        let missing_probe = tmp.path().with_file_name("nonexistent_ffprobe_bin_xyz");
        let err = probe_media(&missing_probe, tmp.path())
            .await
            .expect_err("missing ffprobe binary must return FfmpegMissing");
        assert!(matches!(err, CoreError::FfmpegMissing), "got {err:?}");
    }

    #[test]
    fn parse_ffprobe_json_rejects_encrypted_or_drm_streams() {
        let cenc_tag_json = r#"{
            "format": {
                "format_name": "mov,mp4,m4a,3gp,3g2,mj2",
                "duration": "2.000000",
                "size": "12345",
                "tags": { "encryption_scheme": "cenc" }
            },
            "streams": [
                {
                    "index": 0,
                    "codec_type": "video",
                    "codec_name": "h264",
                    "width": 640,
                    "height": 360
                },
                {
                    "index": 1,
                    "codec_type": "audio",
                    "codec_name": "aac",
                    "channels": 2,
                    "sample_rate": "48000"
                }
            ]
        }"#;
        let err = parse_ffprobe_json(cenc_tag_json, Path::new("drm.mp4"), 12345)
            .expect_err("DRM format tag must fail");
        assert!(matches!(err, CoreError::UnsupportedEncryptedMedia(_)));

        let stream_encryption_json = r#"{
            "format": {
                "format_name": "mov,mp4",
                "duration": "5.0",
                "size": "2048"
            },
            "streams": [
                {
                    "index": 0,
                    "codec_type": "video",
                    "codec_name": "h264",
                    "codec_tag_string": "encv",
                    "width": 1280,
                    "height": 720,
                    "tags": { "encryption": "aes-128" }
                },
                {
                    "index": 1,
                    "codec_type": "audio",
                    "codec_name": "aac",
                    "channels": 2,
                    "sample_rate": "44100"
                }
            ]
        }"#;
        let err = parse_ffprobe_json(stream_encryption_json, Path::new("enc.mp4"), 2048)
            .expect_err("encrypted stream must fail");
        assert!(matches!(err, CoreError::UnsupportedEncryptedMedia(_)));

        let side_data_json = r#"{
            "format": {
                "format_name": "mov,mp4",
                "duration": "5.0"
            },
            "streams": [
                {
                    "index": 0,
                    "codec_type": "audio",
                    "codec_name": "aac",
                    "channels": 2,
                    "sample_rate": "48000",
                    "side_data_list": [
                        { "side_data_type": "CENC Encryption Info" }
                    ]
                }
            ]
        }"#;
        let err = parse_ffprobe_json(side_data_json, Path::new("side.mp4"), 1024)
            .expect_err("CENC side data must fail");
        assert!(matches!(err, CoreError::UnsupportedEncryptedMedia(_)));
    }

    #[test]
    fn parse_ffprobe_json_rejects_no_audio_track() {
        let json = r#"{
            "format": {
                "format_name": "mov,mp4,m4a,3gp,3g2,mj2",
                "duration": "2.0",
                "size": "5000"
            },
            "streams": [
                {
                    "index": 0,
                    "codec_type": "video",
                    "codec_name": "h264",
                    "width": 640,
                    "height": 360
                }
            ]
        }"#;
        let err = parse_ffprobe_json(json, Path::new("silent.mp4"), 5000)
            .expect_err("video without audio tracks must fail");
        assert!(matches!(err, CoreError::NoAudioTrack));
    }

    #[test]
    fn parse_ffprobe_json_rejects_invalid_json_as_corrupted_media() {
        let err = parse_ffprobe_json("{not-json", Path::new("bad.mp4"), 100)
            .expect_err("malformed json must return CorruptedMedia");
        assert!(matches!(err, CoreError::CorruptedMedia(_)));
    }

    #[test]
    fn parse_ffprobe_json_extracts_dual_audio_tracks_and_skips_attached_pic() {
        let json = r#"{
            "format": {
                "format_name": "matroska,webm",
                "duration": "2.150000",
                "size": "54321",
                "tags": {
                    "title": "Sample Video"
                }
            },
            "streams": [
                {
                    "index": 0,
                    "codec_type": "video",
                    "codec_name": "mjpeg",
                    "width": 300,
                    "height": 300,
                    "disposition": { "attached_pic": 1 }
                },
                {
                    "index": 1,
                    "codec_type": "video",
                    "codec_name": "h264",
                    "width": 640,
                    "height": 360,
                    "disposition": { "attached_pic": 0 }
                },
                {
                    "index": 2,
                    "codec_type": "audio",
                    "codec_name": "aac",
                    "channels": 2,
                    "sample_rate": "48000",
                    "tags": {
                        "LANGUAGE": "eng",
                        "TITLE": "English"
                    }
                },
                {
                    "index": 3,
                    "codec_type": "audio",
                    "codec_name": "opus",
                    "channels": 1,
                    "sample_rate": "44100",
                    "tags": {
                        "language": "jpn",
                        "title": "Japanese"
                    }
                }
            ]
        }"#;

        let probe = parse_ffprobe_json(json, &PathBuf::from("dual.mkv"), 999)
            .expect("valid ffprobe json should parse");
        assert_eq!(probe.path, "dual.mkv");
        assert_eq!(probe.format_name, "matroska,webm");
        assert_eq!(probe.duration_ms, 2150);
        assert_eq!((probe.width, probe.height), (640, 360));
        assert_eq!(probe.size_bytes, 54321);
        assert_eq!(probe.video_codec.as_deref(), Some("h264"));
        assert_eq!(probe.audio_tracks.len(), 2);

        assert_eq!(probe.audio_tracks[0].index, 0);
        assert_eq!(probe.audio_tracks[0].stream_index, 2);
        assert_eq!(probe.audio_tracks[0].codec_name, "aac");
        assert_eq!(probe.audio_tracks[0].language.as_deref(), Some("eng"));
        assert_eq!(probe.audio_tracks[0].title.as_deref(), Some("English"));
        assert_eq!(probe.audio_tracks[0].channels, 2);
        assert_eq!(probe.audio_tracks[0].sample_rate, 48000);

        assert_eq!(probe.audio_tracks[1].index, 1);
        assert_eq!(probe.audio_tracks[1].stream_index, 3);
        assert_eq!(probe.audio_tracks[1].codec_name, "opus");
        assert_eq!(probe.audio_tracks[1].language.as_deref(), Some("jpn"));
        assert_eq!(probe.audio_tracks[1].title.as_deref(), Some("Japanese"));
        assert_eq!(probe.audio_tracks[1].channels, 1);
        assert_eq!(probe.audio_tracks[1].sample_rate, 44100);
    }

    #[test]
    fn resolve_system_binaries_find_ffmpeg_and_ffprobe() {
        let ffmpeg = crate::media::resolve_system_ffmpeg().expect("ffmpeg should be on PATH");
        let ffprobe = crate::media::resolve_system_ffprobe().expect("ffprobe should be on PATH");
        assert!(ffmpeg.is_file());
        assert!(ffprobe.is_file());
    }

    #[test]
    fn parse_ffprobe_json_does_not_false_positive_on_benign_tags_or_titles() {
        let json = r#"{
            "format": {
                "format_name": "matroska,webm",
                "duration": "3.5",
                "size": "4096",
                "tags": {
                    "title": "The Encryption Puzzle & DRM History",
                    "decency": "pg",
                    "misinfo": "none"
                }
            },
            "streams": [
                {
                    "index": 0,
                    "codec_type": "audio",
                    "codec_name": "aac",
                    "channels": 2,
                    "sample_rate": "48000",
                    "tags": {
                        "language": "eng",
                        "title": "Encrypted Dialogue Track"
                    }
                }
            ]
        }"#;
        let probe = parse_ffprobe_json(json, Path::new("benign.mkv"), 4096)
            .expect("benign titles/tag names must not trigger DRM false positive");
        assert_eq!(probe.duration_ms, 3500);
        assert_eq!(probe.video_codec, None);
        assert_eq!((probe.width, probe.height), (0, 0));
        assert_eq!(probe.audio_tracks.len(), 1);
    }

    #[test]
    fn parse_ffprobe_json_rejects_empty_streams_as_corrupted() {
        let json = r#"{
            "format": {
                "format_name": "mov,mp4",
                "size": "64"
            },
            "streams": []
        }"#;
        let err = parse_ffprobe_json(json, Path::new("empty_streams.mp4"), 64)
            .expect_err("container with zero streams must fail as CorruptedMedia");
        assert!(matches!(err, CoreError::CorruptedMedia(_)), "got {err:?}");
    }

    #[test]
    fn parse_ffprobe_json_handles_audio_only_with_cover_art_and_hms_duration() {
        let json = r#"{
            "format": {
                "format_name": "mp3",
                "size": "2048"
            },
            "streams": [
                {
                    "index": 0,
                    "codec_type": "audio",
                    "codec_name": "mp3",
                    "channels": 2,
                    "sample_rate": 44100,
                    "tags": {
                        "DURATION": "00:01:02.500000000"
                    }
                },
                {
                    "index": 1,
                    "codec_type": "video",
                    "codec_name": "png",
                    "width": 500,
                    "height": 500,
                    "disposition": { "attached_pic": 1 }
                }
            ]
        }"#;
        let probe = parse_ffprobe_json(json, Path::new("song.mp3"), 2048)
            .expect("audio-only file with cover art should parse");
        assert_eq!(probe.duration_ms, 62_500);
        assert_eq!((probe.width, probe.height), (0, 0));
        assert_eq!(probe.video_codec, None);
        assert_eq!(probe.audio_tracks.len(), 1);
        assert_eq!(probe.audio_tracks[0].sample_rate, 44100);
    }

    #[tokio::test]
    async fn probe_rejects_missing_media_file_with_storage_error() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("does_not_exist.mp4");
        let err = probe_media(Path::new("nonexistent-ffprobe"), &missing)
            .await
            .expect_err("missing media file should fail");
        assert!(matches!(err, CoreError::Storage(_)), "got {err:?}");
    }
}
