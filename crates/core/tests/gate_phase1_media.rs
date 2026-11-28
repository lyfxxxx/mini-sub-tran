mod support;

use mini_sub_core::{
    burn_hardsub, compress_audio_for_cloud, extract_audio, extract_frame, mux_softsub, probe_media,
    render_ass_frame_preview, resolve_system_ffmpeg, resolve_system_ffprobe, serialize_ass,
    CancellationToken, CoreError, HardwareEncoder, SubtitleCue, SubtitleDocument,
    SubtitleStyleTemplate, SynthesisMode,
};
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use support::media_fixture::MediaFixtureSet;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn run_sync_ffmpeg_or_ffprobe(bin: &Path, args: &[&str]) -> std::process::Output {
    let mut cmd = Command::new(bin);
    cmd.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.args(args)
        .output()
        .expect("system ffmpeg/ffprobe should execute")
}

fn ffprobe_streams(ffprobe: &Path, media: &Path) -> Vec<Value> {
    let media_str = media.to_str().expect("utf8 path");
    let output = run_sync_ffmpeg_or_ffprobe(
        ffprobe,
        &[
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_streams",
            media_str,
        ],
    );
    assert!(
        output.status.success(),
        "ffprobe failed on {}: {}",
        media.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    let root: Value = serde_json::from_slice(&output.stdout).expect("valid ffprobe json");
    root["streams"]
        .as_array()
        .cloned()
        .expect("streams array in ffprobe json")
}

fn decode_image_to_rgb24(ffmpeg: &Path, image: &Path) -> Vec<u8> {
    let img_str = image.to_str().expect("utf8 path");
    let output = run_sync_ffmpeg_or_ffprobe(
        ffmpeg,
        &[
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
            img_str,
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "pipe:1",
        ],
    );
    assert!(
        output.status.success(),
        "failed to decode image {}: {}",
        image.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn sample_bilingual_document() -> SubtitleDocument {
    SubtitleDocument {
        language: Some("en".to_string()),
        has_word_timestamps: false,
        cues: vec![
            SubtitleCue {
                id: 1,
                start_ms: 500,
                end_ms: 2000,
                source_text: "Hello world".to_string(),
                target_text: Some("你好世界".to_string()),
                words: None,
            },
            SubtitleCue {
                id: 2,
                start_ms: 2100,
                end_ms: 4000,
                source_text: "Second line".to_string(),
                target_text: Some("第二行字幕".to_string()),
                words: None,
            },
        ],
    }
}

fn count_wav_zero_crossings(wav_bytes: &[u8]) -> usize {
    assert!(wav_bytes.len() > 44, "WAV file too short");
    assert_eq!(&wav_bytes[0..4], b"RIFF");
    assert_eq!(&wav_bytes[8..12], b"WAVE");

    let mut pos = 12usize;
    let mut data_slice: Option<&[u8]> = None;
    while pos + 8 <= wav_bytes.len() {
        let chunk_id = &wav_bytes[pos..pos + 4];
        let chunk_len =
            u32::from_le_bytes(wav_bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let data_start = pos + 8;
        let data_end = data_start.saturating_add(chunk_len).min(wav_bytes.len());
        if chunk_id == b"data" {
            data_slice = Some(&wav_bytes[data_start..data_end]);
            break;
        }
        pos = data_start.saturating_add(chunk_len + (chunk_len % 2));
    }

    let pcm = data_slice.expect("WAV must contain a data chunk");
    let mut prev: Option<i16> = None;
    let mut crossings = 0usize;
    for chunk in pcm.as_chunks::<2>().0 {
        let sample = i16::from_le_bytes(*chunk);
        if let Some(p) = prev {
            if (p < 0 && sample >= 0) || (p >= 0 && sample < 0) {
                crossings += 1;
            }
        }
        prev = Some(sample);
    }
    crossings
}

fn assert_no_part_files(dir: &Path) {
    let entries: Vec<String> = fs::read_dir(dir)
        .expect("read dir")
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    assert!(
        !entries.iter().any(|name| name.contains(".part.")),
        "unexpected leftover .part. temp files in {}: {:?}",
        dir.display(),
        entries
    );
}

#[tokio::test]
async fn g1_2_extract_audio_from_dual_track_mkv_selects_requested_track() {
    let tmp = tempfile::tempdir().unwrap();
    let fx = MediaFixtureSet::generate(tmp.path()).unwrap();
    let ffmpeg = resolve_system_ffmpeg().unwrap();
    let ffprobe = resolve_system_ffprobe().unwrap();

    let track0_wav = tmp.path().join("track0.wav");
    let track1_wav = tmp.path().join("track1.wav");
    let progress_events = Arc::new(Mutex::new(Vec::<f32>::new()));
    let progress_clone = Arc::clone(&progress_events);

    extract_audio(
        &ffmpeg,
        &fx.dual_audio_mkv,
        0,
        &track0_wav,
        CancellationToken::new(),
        |_| {},
    )
    .await
    .expect("extract track 0 should succeed");

    extract_audio(
        &ffmpeg,
        &fx.dual_audio_mkv,
        1,
        &track1_wav,
        CancellationToken::new(),
        move |p| progress_clone.lock().unwrap().push(p),
    )
    .await
    .expect("extract track 1 should succeed");

    assert!(track1_wav.is_file());
    assert_no_part_files(tmp.path());

    let probe = probe_media(&ffprobe, &track1_wav).await.unwrap();
    assert_eq!(probe.audio_tracks.len(), 1);
    assert_eq!(probe.audio_tracks[0].codec_name, "pcm_s16le");
    assert_eq!(probe.audio_tracks[0].sample_rate, 16_000);
    assert_eq!(probe.audio_tracks[0].channels, 1);
    assert!(probe.duration_ms >= 1800 && probe.duration_ms <= 2500);

    // Track 0 is 440Hz and track 1 is 880Hz in MediaFixtureSet, so track 1 has ~2x zero crossings.
    let wav0 = fs::read(&track0_wav).unwrap();
    let wav1 = fs::read(&track1_wav).unwrap();
    let zc0 = count_wav_zero_crossings(&wav0);
    let zc1 = count_wav_zero_crossings(&wav1);
    assert!(
        zc1 > (zc0 * 3) / 2,
        "expected track 1 (880Hz, zc={zc1}) to have ~2x zero crossings of track 0 (440Hz, zc={zc0})"
    );

    let recorded = progress_events.lock().unwrap().clone();
    assert!(!recorded.is_empty(), "progress callback should be invoked");
    assert!(recorded.iter().all(|&p| (0.0..=1.0).contains(&p)));
    assert!((recorded.last().copied().unwrap_or(0.0) - 1.0).abs() < 1e-4);

    // Also verify cloud MP3 compression on extracted WAV.
    let cloud_mp3 = tmp.path().join("cloud.mp3");
    compress_audio_for_cloud(
        &ffmpeg,
        &track1_wav,
        &cloud_mp3,
        32,
        CancellationToken::new(),
    )
    .await
    .expect("compress_audio_for_cloud should succeed");
    let mp3_probe = probe_media(&ffprobe, &cloud_mp3).await.unwrap();
    assert_eq!(mp3_probe.audio_tracks[0].codec_name, "mp3");
    assert_eq!(mp3_probe.audio_tracks[0].channels, 1);
}

#[tokio::test]
async fn g1_3_extract_frame_and_render_ass_preview_produce_valid_jpegs() {
    let tmp = tempfile::tempdir().unwrap();
    let fx = MediaFixtureSet::generate(tmp.path()).unwrap();
    let ffmpeg = resolve_system_ffmpeg().unwrap();
    let ffprobe = resolve_system_ffprobe().unwrap();

    let doc = sample_bilingual_document();
    let style = SubtitleStyleTemplate::builtin_templates()[0].clone();
    let ass_text = serialize_ass(&doc, &style, 1920, 1080);
    let ass_path = tmp.path().join("preview.ass");
    fs::write(&ass_path, ass_text).unwrap();

    let raw_jpg = tmp.path().join("preview_raw.jpg");
    let libass_jpg = tmp.path().join("preview_libass.jpg");

    extract_frame(&ffmpeg, &fx.single_audio_mp4, 1500, &raw_jpg, 1280)
        .await
        .expect("extract_frame should succeed");
    render_ass_frame_preview(
        &ffmpeg,
        &fx.single_audio_mp4,
        1500,
        &ass_path,
        None,
        &libass_jpg,
        1280,
    )
    .await
    .expect("render_ass_frame_preview should succeed");

    assert_no_part_files(tmp.path());

    let raw_bytes = fs::read(&raw_jpg).unwrap();
    let libass_bytes = fs::read(&libass_jpg).unwrap();
    assert!(raw_bytes.starts_with(&[0xFF, 0xD8]), "raw JPEG SOI magic");
    assert!(
        libass_bytes.starts_with(&[0xFF, 0xD8]),
        "libass JPEG SOI magic"
    );

    let raw_streams = ffprobe_streams(&ffprobe, &raw_jpg);
    let libass_streams = ffprobe_streams(&ffprobe, &libass_jpg);
    let raw_w = raw_streams[0]["width"].as_u64().unwrap();
    let raw_h = raw_streams[0]["height"].as_u64().unwrap();
    let lib_w = libass_streams[0]["width"].as_u64().unwrap();
    let lib_h = libass_streams[0]["height"].as_u64().unwrap();
    assert!(raw_w <= 1280 && raw_w == 640, "must not upscale: {raw_w}");
    assert!(lib_w <= 1280 && lib_w == 640, "must not upscale: {lib_w}");
    assert_eq!((raw_w, raw_h), (lib_w, lib_h));

    let raw_rgb = decode_image_to_rgb24(&ffmpeg, &raw_jpg);
    let lib_rgb = decode_image_to_rgb24(&ffmpeg, &libass_jpg);
    let expected_len = (raw_w as usize) * (raw_h as usize) * 3;
    assert_eq!(raw_rgb.len(), expected_len);
    assert_eq!(lib_rgb.len(), expected_len);

    // Bottom 25% of frame must contain visible rendered subtitle pixels.
    let bottom_start = (expected_len * 3) / 4;
    let bottom_diff_bytes = raw_rgb[bottom_start..]
        .iter()
        .zip(&lib_rgb[bottom_start..])
        .filter(|(&a, &b)| a.abs_diff(b) > 20)
        .count();
    assert!(
        bottom_diff_bytes > 500,
        "expected significant RGB pixel difference in bottom 25% subtitle safe zone, got {bottom_diff_bytes}"
    );

    // Top 50% must match closely, verifying both previews come from the exact same timestamp.
    let top_end = expected_len / 2;
    let top_diff_bytes = raw_rgb[..top_end]
        .iter()
        .zip(&lib_rgb[..top_end])
        .filter(|(&a, &b)| a.abs_diff(b) > 20)
        .count();
    assert_eq!(
        top_diff_bytes, 0,
        "expected top 50% of same-timestamp frame to match identically, got {top_diff_bytes} differing bytes"
    );
}

#[tokio::test]
async fn g1_4_burn_hardsub_windows_special_path_and_softsub_mkv() {
    let tmp = tempfile::tempdir().unwrap();
    let fx = MediaFixtureSet::generate(tmp.path()).unwrap();
    let ffmpeg = resolve_system_ffmpeg().unwrap();
    let ffprobe = resolve_system_ffprobe().unwrap();

    let special_dir = tmp.path().join("测试 目录");
    fs::create_dir_all(&special_dir).unwrap();
    let ass_path = special_dir.join("sub'1.ass");

    let doc = sample_bilingual_document();
    let style = SubtitleStyleTemplate::builtin_templates()[0].clone();
    fs::write(&ass_path, serialize_ass(&doc, &style, 1920, 1080)).unwrap();

    // 1. Soft-subtitle MKV
    let softsub_mkv = special_dir.join("softsub_out.mkv");
    mux_softsub(
        &ffmpeg,
        &fx.single_audio_mp4,
        &ass_path,
        &softsub_mkv,
        SynthesisMode::SoftSubMkv,
        CancellationToken::new(),
    )
    .await
    .expect("mux_softsub MKV should succeed");

    let mkv_streams = ffprobe_streams(&ffprobe, &softsub_mkv);
    assert!(mkv_streams.iter().any(|s| s["codec_type"] == "video"));
    assert!(mkv_streams.iter().any(|s| s["codec_type"] == "audio"));
    assert!(mkv_streams
        .iter()
        .any(|s| s["codec_type"] == "subtitle" && s["codec_name"] == "ass"));
    let mkv_probe = probe_media(&ffprobe, &softsub_mkv).await.unwrap();
    assert_eq!(mkv_probe.audio_tracks.len(), 1);

    // 2. Hard-subtitle MP4 with Windows special path (CJK + space + single quote + drive colon)
    let hardsub_mp4 = special_dir.join("hardsub_out.mp4");
    let used_encoder = burn_hardsub(
        &ffmpeg,
        &fx.single_audio_mp4,
        &ass_path,
        None,
        &hardsub_mp4,
        &[HardwareEncoder::SoftwareLibx264],
        CancellationToken::new(),
        |_, _| {},
    )
    .await
    .expect("burn_hardsub with Windows special path should succeed");
    assert_eq!(used_encoder, HardwareEncoder::SoftwareLibx264);
    assert_no_part_files(&special_dir);

    let mp4_probe = probe_media(&ffprobe, &hardsub_mp4).await.unwrap();
    assert_eq!((mp4_probe.width, mp4_probe.height), (640, 360));
    assert!(mp4_probe.duration_ms >= 1800 && mp4_probe.duration_ms <= 2500);
    assert_eq!(mp4_probe.audio_tracks.len(), 1);
}

#[tokio::test]
async fn g1_5_burn_hardsub_falls_back_to_libx264_on_hw_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let fx = MediaFixtureSet::generate(tmp.path()).unwrap();
    let ffmpeg = resolve_system_ffmpeg().unwrap();
    let ffprobe = resolve_system_ffprobe().unwrap();

    let ass_path = tmp.path().join("fallback.ass");
    let doc = sample_bilingual_document();
    let style = SubtitleStyleTemplate::builtin_templates()[1].clone();
    fs::write(&ass_path, serialize_ass(&doc, &style, 1920, 1080)).unwrap();

    let output_mp4 = tmp.path().join("fallback_out.mp4");
    let encoders_seen = Arc::new(Mutex::new(Vec::<(f32, HardwareEncoder)>::new()));
    let encoders_clone = Arc::clone(&encoders_seen);

    let selected = burn_hardsub(
        &ffmpeg,
        &fx.single_audio_mp4,
        &ass_path,
        None,
        &output_mp4,
        &[
            HardwareEncoder::Custom("nonexistent_hw_enc".into()),
            HardwareEncoder::SoftwareLibx264,
        ],
        CancellationToken::new(),
        move |p, enc| encoders_clone.lock().unwrap().push((p, enc)),
    )
    .await
    .expect("burn_hardsub should fall back to SoftwareLibx264");

    assert_eq!(selected, HardwareEncoder::SoftwareLibx264);
    assert!(output_mp4.is_file());
    assert_no_part_files(tmp.path());

    let probe = probe_media(&ffprobe, &output_mp4).await.unwrap();
    assert_eq!((probe.width, probe.height), (640, 360));
    assert_eq!(probe.video_codec.as_deref(), Some("h264"));

    let events = encoders_seen.lock().unwrap();
    assert!(events
        .iter()
        .any(|(p, enc)| *enc == HardwareEncoder::SoftwareLibx264 && (*p - 1.0).abs() < 1e-4));
}

#[tokio::test]
async fn g1_6_cancel_cleans_partial_output() {
    let tmp = tempfile::tempdir().unwrap();
    let fx = MediaFixtureSet::generate(tmp.path()).unwrap();
    let ffmpeg = resolve_system_ffmpeg().unwrap();

    let ass_path = tmp.path().join("cancel.ass");
    let doc = sample_bilingual_document();
    let style = SubtitleStyleTemplate::builtin_templates()[0].clone();
    fs::write(&ass_path, serialize_ass(&doc, &style, 1920, 1080)).unwrap();

    // 1. Pre-cancelled token on extract_audio and burn_hardsub
    let pre_cancel = CancellationToken::new();
    pre_cancel.cancel();

    let pre_wav = tmp.path().join("pre_cancel.wav");
    let err_audio = extract_audio(
        &ffmpeg,
        &fx.dual_audio_mkv,
        0,
        &pre_wav,
        pre_cancel.clone(),
        |_| {},
    )
    .await
    .expect_err("pre-cancelled extract_audio must return Cancelled");
    assert!(matches!(err_audio, CoreError::Cancelled));
    assert!(!pre_wav.exists());

    let pre_mp4 = tmp.path().join("pre_cancel.mp4");
    let err_burn = burn_hardsub(
        &ffmpeg,
        &fx.single_audio_mp4,
        &ass_path,
        None,
        &pre_mp4,
        &[HardwareEncoder::SoftwareLibx264],
        pre_cancel,
        |_, _| {},
    )
    .await
    .expect_err("pre-cancelled burn_hardsub must return Cancelled");
    assert!(matches!(err_burn, CoreError::Cancelled));
    assert!(!pre_mp4.exists());
    assert_no_part_files(tmp.path());

    // 2. In-flight cancellation while ffmpeg child process is running:
    // Generate a 15-second 1280x720 video so burn_hardsub cannot finish before cancellation fires.
    let long_mp4 = tmp.path().join("long_source.mp4");
    let long_mp4_str = long_mp4.to_str().unwrap();
    let gen_out = run_sync_ffmpeg_or_ffprobe(
        &ffmpeg,
        &[
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=1280x720:rate=30:duration=15",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=15",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-crf",
            "35",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "64k",
            long_mp4_str,
        ],
    );
    assert!(gen_out.status.success(), "long clip generation failed");

    let live_cancel = CancellationToken::new();
    let cancel_from_progress = live_cancel.clone();
    let cancel_from_timer = live_cancel.clone();
    let timer_handle = tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        cancel_from_timer.cancel();
    });

    let live_out_mp4 = tmp.path().join("inflight_cancel.mp4");
    let err_inflight = burn_hardsub(
        &ffmpeg,
        &long_mp4,
        &ass_path,
        None,
        &live_out_mp4,
        &[HardwareEncoder::SoftwareLibx264],
        live_cancel,
        move |p, _| {
            if p > 0.0 {
                cancel_from_progress.cancel();
            }
        },
    )
    .await
    .expect_err("in-flight cancelled burn_hardsub must return Cancelled");
    let _ = timer_handle.await;

    assert!(
        matches!(err_inflight, CoreError::Cancelled),
        "expected Cancelled, got {err_inflight:?}"
    );
    assert!(!live_out_mp4.exists(), "cancelled target must not exist");
    assert_no_part_files(tmp.path());

    // 3. Pre-existing target file must remain intact if operation is cancelled
    let preserved = tmp.path().join("preserved_target.mp4");
    fs::write(&preserved, b"keep-original-bytes").unwrap();
    let pre_cancel2 = CancellationToken::new();
    pre_cancel2.cancel();
    let err_preserved = mux_softsub(
        &ffmpeg,
        &fx.single_audio_mp4,
        &ass_path,
        &preserved,
        SynthesisMode::SoftSubMp4,
        pre_cancel2,
    )
    .await
    .expect_err("cancelled mux_softsub must return Cancelled");
    assert!(matches!(err_preserved, CoreError::Cancelled));
    assert_eq!(fs::read(&preserved).unwrap(), b"keep-original-bytes");
    assert_no_part_files(tmp.path());
}
