mod support;

use axum::http::StatusCode;
use mini_sub_core::{
    evaluate_subtitle_quality, resolve_system_ffmpeg, AsrEngine, AsrProviderConfig,
    CancellationToken, CloudAsrClient, CoreError, Currency, LocalWhisperEngine,
    TimestampGranularity,
};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use support::fake_whisper::{env_lock, prepare_vulkan_and_cpu_bins, ScopedEnvVar};
use support::mock_http::{MockAsrResponse, MockAsrSegment, MockAsrWord, MockHttpServer};
use tokio::sync::Notify;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn generate_test_wav(ffmpeg: &Path, dest: &Path, duration_secs: u32) {
    let mut cmd = Command::new(ffmpeg);
    cmd.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let filter = format!("sine=frequency=440:sample_rate=16000:duration={duration_secs}");
    let out = cmd
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
        ])
        .arg(&filter)
        .args(["-c:a", "pcm_s16le", "-ar", "16000", "-ac", "1"])
        .arg(dest)
        .output()
        .expect("execute ffmpeg to generate test wav");
    assert!(
        out.status.success(),
        "ffmpeg wav generation failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn cloud_asr_config(base_url: String) -> AsrProviderConfig {
    AsrProviderConfig {
        id: "cloud-test".to_string(),
        name: "Mock Cloud ASR".to_string(),
        base_url,
        model: "whisper-1".to_string(),
        api_key_secret_ref: "cloud_asr_key".to_string(),
        max_file_size_bytes: 24 * 1024 * 1024,
        price_per_minute: Some(0.006),
        currency: Currency::Usd,
        enabled: true,
    }
}

#[tokio::test]
async fn g2_2_cloud_asr_chunks_large_audio_and_rejects_text_only() {
    let ffmpeg = resolve_system_ffmpeg().expect("system ffmpeg required");
    let temp = tempfile::tempdir().unwrap();
    let short_wav = temp.path().join("short.wav");
    let long_wav = temp.path().join("long.wav");
    generate_test_wav(&ffmpeg, &short_wav, 2);
    // 22s @ 48kbps MP3 (~132 KB) exceeds 60 KB limit -> splits into 3 overlapping chunks.
    generate_test_wav(&ffmpeg, &long_wav, 22);

    let server = MockHttpServer::start().await;

    // 1. Text-only endpoint must fail connectivity check AND transcribe with UnsupportedAsrNoTimestamps.
    server.register_asr(
        "/text-only/audio/transcriptions",
        MockAsrResponse::TextOnly {
            text: "Hello from text-only ASR".to_string(),
        },
    );
    let text_client = CloudAsrClient::new(
        cloud_asr_config(server.url("/text-only")),
        "sk-text-only-secret".to_string(),
        ffmpeg.clone(),
        None,
    )
    .unwrap();
    let conn_err = text_client.test_connectivity().await.unwrap_err();
    assert_eq!(conn_err, CoreError::UnsupportedAsrNoTimestamps);

    let trans_err = text_client
        .transcribe(&short_wav, None, CancellationToken::new(), Arc::new(|_| {}))
        .await
        .unwrap_err();
    assert_eq!(trans_err, CoreError::UnsupportedAsrNoTimestamps);

    // 2. verbose_json endpoint with word timestamps.
    server.register_asr(
        "/verbose/audio/transcriptions",
        MockAsrResponse::VerboseJson {
            language: Some("en".to_string()),
            duration: 2.0,
            text: "Hello world.".to_string(),
            segments: vec![MockAsrSegment {
                id: 0,
                start: 0.1,
                end: 1.8,
                text: " Hello world.".to_string(),
                words: None,
            }],
            words: vec![
                MockAsrWord {
                    word: "Hello".to_string(),
                    start: 0.1,
                    end: 0.8,
                },
                MockAsrWord {
                    word: "world.".to_string(),
                    start: 0.9,
                    end: 1.8,
                },
            ],
        },
    );
    let verbose_client = CloudAsrClient::new(
        cloud_asr_config(server.url("/verbose")),
        "sk-verbose-secret".to_string(),
        ffmpeg.clone(),
        None,
    )
    .unwrap();
    assert_eq!(
        verbose_client.test_connectivity().await.unwrap(),
        TimestampGranularity::Word
    );
    let verbose_out = verbose_client
        .transcribe(
            &short_wav,
            Some("en"),
            CancellationToken::new(),
            Arc::new(|_| {}),
        )
        .await
        .unwrap();
    assert_eq!(verbose_out.granularity, TimestampGranularity::Word);
    assert!(verbose_out.document.has_word_timestamps);
    assert_eq!(verbose_out.detected_language.as_deref(), Some("en"));
    assert_eq!(verbose_out.document.cues.len(), 1);
    assert_eq!(
        verbose_out.document.cues[0].words.as_ref().unwrap().len(),
        2
    );

    // 3. SRT segment-only endpoint.
    server.register_asr(
        "/srt/audio/transcriptions",
        MockAsrResponse::Srt(
            "1\n00:00:00,200 --> 00:00:01,800\nSegment only subtitle\n".to_string(),
        ),
    );
    let srt_client = CloudAsrClient::new(
        cloud_asr_config(server.url("/srt")),
        "sk-srt-secret".to_string(),
        ffmpeg.clone(),
        None,
    )
    .unwrap();
    assert_eq!(
        srt_client.test_connectivity().await.unwrap(),
        TimestampGranularity::Segment
    );
    let srt_out = srt_client
        .transcribe(&short_wav, None, CancellationToken::new(), Arc::new(|_| {}))
        .await
        .unwrap();
    assert_eq!(srt_out.granularity, TimestampGranularity::Segment);
    assert!(!srt_out.document.has_word_timestamps);
    assert_eq!(srt_out.document.cues.len(), 1);
    assert_eq!(
        srt_out.document.cues[0].source_text,
        "Segment only subtitle"
    );

    // 4. Multi-chunk splitting (3 chunks with 1s overlap), global offset & overlap deduplication.
    // 22s divided into 3 windows with 1000ms overlap:
    //   Chunk 0: [0..7833]      (offset 0)
    //   Chunk 1: [6833..15167]  (offset ~6833)
    //   Chunk 2: [14167..22000] (offset ~14167)
    server.register_asr_sequence(
        "/chunked/audio/transcriptions",
        vec![
            MockAsrResponse::VerboseJson {
                language: Some("en".to_string()),
                duration: 7.833,
                text: "Chunk zero opening. Distinct before cut. Shared boundary one.".to_string(),
                segments: vec![
                    MockAsrSegment {
                        id: 0,
                        start: 0.4,
                        end: 3.2,
                        text: "Chunk zero opening.".to_string(),
                        words: None,
                    },
                    MockAsrSegment {
                        id: 1,
                        start: 3.6,
                        end: 6.5,
                        text: "Distinct before cut.".to_string(),
                        words: None,
                    },
                    MockAsrSegment {
                        id: 2,
                        start: 7.0,
                        end: 7.7,
                        text: "Shared boundary one.".to_string(),
                        words: None,
                    },
                ],
                words: vec![
                    MockAsrWord {
                        word: "Chunk".into(),
                        start: 0.4,
                        end: 1.0,
                    },
                    MockAsrWord {
                        word: "zero".into(),
                        start: 1.1,
                        end: 1.8,
                    },
                    MockAsrWord {
                        word: "opening.".into(),
                        start: 1.9,
                        end: 3.2,
                    },
                    MockAsrWord {
                        word: "Distinct".into(),
                        start: 3.6,
                        end: 4.5,
                    },
                    MockAsrWord {
                        word: "before".into(),
                        start: 4.6,
                        end: 5.5,
                    },
                    MockAsrWord {
                        word: "cut.".into(),
                        start: 5.6,
                        end: 6.5,
                    },
                    MockAsrWord {
                        word: "Shared".into(),
                        start: 7.0,
                        end: 7.25,
                    },
                    MockAsrWord {
                        word: "boundary".into(),
                        start: 7.25,
                        end: 7.5,
                    },
                    MockAsrWord {
                        word: "one.".into(),
                        start: 7.5,
                        end: 7.7,
                    },
                ],
            },
            MockAsrResponse::VerboseJson {
                language: Some("en".to_string()),
                duration: 8.334,
                text: "Shared boundary one. Middle chunk line. Shared boundary two.".to_string(),
                segments: vec![
                    MockAsrSegment {
                        id: 0,
                        start: 0.17,
                        end: 0.87,
                        text: "Shared boundary one.".to_string(),
                        words: None,
                    },
                    MockAsrSegment {
                        id: 1,
                        start: 1.8,
                        end: 5.6,
                        text: "Middle chunk line.".to_string(),
                        words: None,
                    },
                    MockAsrSegment {
                        id: 2,
                        start: 7.45,
                        end: 8.15,
                        text: "Shared boundary two.".to_string(),
                        words: None,
                    },
                ],
                words: vec![
                    MockAsrWord {
                        word: "Shared".into(),
                        start: 0.17,
                        end: 0.40,
                    },
                    MockAsrWord {
                        word: "boundary".into(),
                        start: 0.40,
                        end: 0.65,
                    },
                    MockAsrWord {
                        word: "one.".into(),
                        start: 0.65,
                        end: 0.87,
                    },
                    MockAsrWord {
                        word: "Middle".into(),
                        start: 1.8,
                        end: 2.9,
                    },
                    MockAsrWord {
                        word: "chunk".into(),
                        start: 3.0,
                        end: 4.2,
                    },
                    MockAsrWord {
                        word: "line.".into(),
                        start: 4.3,
                        end: 5.6,
                    },
                    MockAsrWord {
                        word: "Shared".into(),
                        start: 7.45,
                        end: 7.70,
                    },
                    MockAsrWord {
                        word: "boundary".into(),
                        start: 7.70,
                        end: 7.95,
                    },
                    MockAsrWord {
                        word: "two.".into(),
                        start: 7.95,
                        end: 8.15,
                    },
                ],
            },
            MockAsrResponse::VerboseJson {
                language: Some("en".to_string()),
                duration: 7.833,
                text: "Shared boundary two. Final chunk closing.".to_string(),
                segments: vec![
                    MockAsrSegment {
                        id: 0,
                        start: 0.12,
                        end: 0.82,
                        text: "Shared boundary two.".to_string(),
                        words: None,
                    },
                    MockAsrSegment {
                        id: 1,
                        start: 1.5,
                        end: 6.4,
                        text: "Final chunk closing.".to_string(),
                        words: None,
                    },
                ],
                words: vec![
                    MockAsrWord {
                        word: "Shared".into(),
                        start: 0.12,
                        end: 0.35,
                    },
                    MockAsrWord {
                        word: "boundary".into(),
                        start: 0.35,
                        end: 0.60,
                    },
                    MockAsrWord {
                        word: "two.".into(),
                        start: 0.60,
                        end: 0.82,
                    },
                    MockAsrWord {
                        word: "Final".into(),
                        start: 1.5,
                        end: 2.9,
                    },
                    MockAsrWord {
                        word: "chunk".into(),
                        start: 3.0,
                        end: 4.6,
                    },
                    MockAsrWord {
                        word: "closing.".into(),
                        start: 4.7,
                        end: 6.4,
                    },
                ],
            },
        ],
    );

    let chunk_limit = 60 * 1024;
    let chunked_client = CloudAsrClient::new(
        cloud_asr_config(server.url("/chunked")),
        "sk-chunked-secret".to_string(),
        ffmpeg,
        None,
    )
    .unwrap()
    .with_chunk_limit_bytes(chunk_limit)
    .with_overlap_ms(1000);

    let progress_log = Arc::new(Mutex::new(Vec::<f32>::new()));
    let progress_clone = Arc::clone(&progress_log);
    let chunked_out = chunked_client
        .transcribe(
            &long_wav,
            Some("en"),
            CancellationToken::new(),
            Arc::new(move |p| {
                progress_clone.lock().unwrap().push(p);
            }),
        )
        .await
        .unwrap();

    let recorded = server.recorded_asr_requests("/chunked/audio/transcriptions");
    assert_eq!(
        recorded.len(),
        3,
        "22s compressed audio should split into exactly 3 chunks under 60 KB threshold"
    );
    for (idx, req) in recorded.iter().enumerate() {
        assert!(
            req.file_size > 0 && req.file_size <= chunk_limit as usize,
            "chunk {idx} size {} exceeded limit {chunk_limit}",
            req.file_size
        );
        assert_eq!(
            req.authorization.as_deref(),
            Some("Bearer sk-chunked-secret")
        );
        assert_eq!(req.model.as_deref(), Some("whisper-1"));
        assert_eq!(req.response_format.as_deref(), Some("verbose_json"));
    }

    let texts: Vec<&str> = chunked_out
        .document
        .cues
        .iter()
        .map(|c| c.source_text.as_str())
        .collect();
    assert_eq!(
        texts,
        vec![
            "Chunk zero opening.",
            "Distinct before cut.",
            "Shared boundary one.",
            "Middle chunk line.",
            "Shared boundary two.",
            "Final chunk closing.",
        ]
    );
    assert!(chunked_out.document.has_word_timestamps);
    assert_eq!(chunked_out.granularity, TimestampGranularity::Word);
    assert!(chunked_out.duration_ms >= 21_500);

    // Check global offset & strictly monotonic non-overlapping timeline
    assert!(chunked_out.document.cues[3].start_ms >= 8_000);
    assert!(chunked_out.document.cues[5].start_ms >= 15_000);
    let quality = evaluate_subtitle_quality(&chunked_out.document, "en", &[], None);
    assert!(
        quality.timeline_overlaps.is_empty(),
        "{:?}",
        quality.timeline_overlaps
    );
    assert!(
        quality.inverted_cues.is_empty(),
        "{:?}",
        quality.inverted_cues
    );

    let probs = progress_log.lock().unwrap();
    assert!(!probs.is_empty());
    assert_eq!(*probs.last().unwrap(), 1.0);
}

#[tokio::test]
async fn cloud_asr_cancels_cleanly_during_upload() {
    let ffmpeg = resolve_system_ffmpeg().expect("system ffmpeg required");
    let temp = tempfile::tempdir().unwrap();
    let short_wav = temp.path().join("cancel.wav");
    generate_test_wav(&ffmpeg, &short_wav, 2);

    let server = Arc::new(MockHttpServer::start().await);
    server.register_asr(
        "/slow/audio/transcriptions",
        MockAsrResponse::Delayed {
            delay: Duration::from_secs(5),
            inner: Box::new(MockAsrResponse::TextOnly {
                text: "too late".to_string(),
            }),
        },
    );

    let client = CloudAsrClient::new(
        cloud_asr_config(server.url("/slow")),
        "sk-cancel-secret".to_string(),
        ffmpeg,
        None,
    )
    .unwrap();
    let cancel = CancellationToken::new();
    let cancel_trigger = cancel.clone();
    let server_observer = Arc::clone(&server);
    tokio::spawn(async move {
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if !server_observer
                .recorded_asr_requests("/slow/audio/transcriptions")
                .is_empty()
            {
                cancel_trigger.cancel();
                return;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        cancel_trigger.cancel();
    });

    let started = Instant::now();
    let err = client
        .transcribe(&short_wav, None, cancel, Arc::new(|_| {}))
        .await
        .unwrap_err();
    assert_eq!(err, CoreError::Cancelled);
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(
        server
            .recorded_asr_requests("/slow/audio/transcriptions")
            .len(),
        1
    );
}

#[tokio::test]
async fn cloud_asr_handles_format_fallback_vtt_and_missing_vulkan_fallback() {
    let ffmpeg = resolve_system_ffmpeg().expect("system ffmpeg required");
    let temp = tempfile::tempdir().unwrap();
    let short_wav = temp.path().join("short.wav");
    generate_test_wav(&ffmpeg, &short_wav, 2);

    let server = MockHttpServer::start().await;

    // 1. Server rejects timestamp_granularities[] with 400, then succeeds on verbose_json.
    server.register_asr_sequence(
        "/no-gran/audio/transcriptions",
        vec![
            MockAsrResponse::StatusError {
                status: StatusCode::BAD_REQUEST,
                body: r#"{"error":{"message":"timestamp_granularities is not supported"}}"#
                    .to_string(),
            },
            MockAsrResponse::VerboseJson {
                language: Some("en".to_string()),
                duration: 2.0,
                text: "Fallback segment".to_string(),
                segments: vec![MockAsrSegment {
                    id: 0,
                    start: 0.2,
                    end: 1.8,
                    text: "Fallback segment".to_string(),
                    words: None,
                }],
                words: vec![],
            },
        ],
    );
    let fallback_client = CloudAsrClient::new(
        cloud_asr_config(server.url("/no-gran")),
        "sk-fallback".to_string(),
        ffmpeg.clone(),
        None,
    )
    .unwrap();
    assert_eq!(
        fallback_client.test_connectivity().await.unwrap(),
        TimestampGranularity::Segment
    );
    assert_eq!(
        server
            .recorded_asr_requests("/no-gran/audio/transcriptions")
            .len(),
        2
    );

    // 2. Server rejects both verbose_json and srt with 400 -> UnsupportedAsrNoTimestamps.
    server.register_asr(
        "/text-only-400/audio/transcriptions",
        MockAsrResponse::StatusError {
            status: StatusCode::BAD_REQUEST,
            body: r#"{"error":{"message":"response_format 'verbose_json' or 'srt' is not supported"}}"#
                .to_string(),
        },
    );
    let reject_client = CloudAsrClient::new(
        cloud_asr_config(server.url("/text-only-400")),
        "sk-reject".to_string(),
        ffmpeg.clone(),
        None,
    )
    .unwrap();
    assert_eq!(
        reject_client.test_connectivity().await.unwrap_err(),
        CoreError::UnsupportedAsrNoTimestamps
    );

    // 3. WebVTT endpoint returns segment timestamps.
    server.register_asr(
        "/vtt/audio/transcriptions",
        MockAsrResponse::Vtt("WEBVTT\n\n00:00:00.250 --> 00:00:01.750\nVTT line\n".to_string()),
    );
    let vtt_client = CloudAsrClient::new(
        cloud_asr_config(server.url("/vtt")),
        "sk-vtt".to_string(),
        ffmpeg,
        None,
    )
    .unwrap();
    let vtt_out = vtt_client
        .transcribe(&short_wav, None, CancellationToken::new(), Arc::new(|_| {}))
        .await
        .unwrap();
    assert_eq!(vtt_out.granularity, TimestampGranularity::Segment);
    assert_eq!(vtt_out.document.cues[0].source_text, "VTT line");

    // 4. LocalWhisperEngine with nonexistent vulkan_bin falls back cleanly to cpu_bin.
    let _guard = env_lock().lock().await;
    let _clear_fail = ScopedEnvVar::remove("FAKE_WHISPER_FAIL_VULKAN");
    let _clear_sleep = ScopedEnvVar::remove("FAKE_WHISPER_SLEEP_MS");
    let (_v, cpu_bin) = prepare_vulkan_and_cpu_bins(&temp.path().join("bin"));
    let model_path = temp.path().join("ggml-small.bin");
    std::fs::write(&model_path, b"fake-ggml-model").unwrap();
    let missing_vulkan = temp.path().join("bin").join("nonexistent-vulkan-bin");

    let local_engine = LocalWhisperEngine::new(
        Some(missing_vulkan),
        cpu_bin,
        model_path,
        2,
        Some("vulkan".to_string()),
    );
    let local_out = local_engine
        .transcribe(&short_wav, None, CancellationToken::new(), Arc::new(|_| {}))
        .await
        .unwrap();
    assert_eq!(local_out.backend_used, "cpu");
    assert!(local_out.document.has_word_timestamps);
}

#[tokio::test]
async fn cloud_asr_handles_silent_and_instrumental_chunks_without_failing() {
    let ffmpeg = resolve_system_ffmpeg().expect("system ffmpeg required");
    let temp = tempfile::tempdir().unwrap();
    let short_wav = temp.path().join("silent.wav");
    let long_wav = temp.path().join("instrumental_middle.wav");
    generate_test_wav(&ffmpeg, &short_wav, 2);
    generate_test_wav(&ffmpeg, &long_wav, 22);

    let server = MockHttpServer::start().await;

    // 1. Single silent verbose_json response succeeds with 0 cues.
    server.register_asr(
        "/silent-json/audio/transcriptions",
        MockAsrResponse::VerboseJson {
            language: Some("en".to_string()),
            duration: 2.0,
            text: String::new(),
            segments: vec![],
            words: vec![],
        },
    );
    let silent_json_client = CloudAsrClient::new(
        cloud_asr_config(server.url("/silent-json")),
        "sk-silent-json".to_string(),
        ffmpeg.clone(),
        None,
    )
    .unwrap();
    let silent_json_out = silent_json_client
        .transcribe(&short_wav, None, CancellationToken::new(), Arc::new(|_| {}))
        .await
        .expect("silent verbose_json should succeed with empty cues");
    assert!(silent_json_out.document.cues.is_empty());
    assert_eq!(silent_json_out.detected_language.as_deref(), Some("en"));

    // 2. Single silent WEBVTT response succeeds with 0 cues.
    server.register_asr(
        "/silent-vtt/audio/transcriptions",
        MockAsrResponse::Vtt("WEBVTT\n\n".to_string()),
    );
    let silent_vtt_client = CloudAsrClient::new(
        cloud_asr_config(server.url("/silent-vtt")),
        "sk-silent-vtt".to_string(),
        ffmpeg.clone(),
        None,
    )
    .unwrap();
    let silent_vtt_out = silent_vtt_client
        .transcribe(&short_wav, None, CancellationToken::new(), Arc::new(|_| {}))
        .await
        .expect("silent WEBVTT should succeed with empty cues");
    assert!(silent_vtt_out.document.cues.is_empty());

    // 3. Single silent empty SRT response (after 400 rejecting verbose_json) succeeds with 0 cues.
    server.register_asr_sequence(
        "/silent-srt/audio/transcriptions",
        vec![
            MockAsrResponse::StatusError {
                status: StatusCode::BAD_REQUEST,
                body: r#"{"error":{"message":"response_format 'verbose_json' is not supported"}}"#
                    .to_string(),
            },
            MockAsrResponse::Srt(String::new()),
        ],
    );
    let silent_srt_client = CloudAsrClient::new(
        cloud_asr_config(server.url("/silent-srt")),
        "sk-silent-srt".to_string(),
        ffmpeg.clone(),
        None,
    )
    .unwrap();
    let silent_srt_out = silent_srt_client
        .transcribe(&short_wav, None, CancellationToken::new(), Arc::new(|_| {}))
        .await
        .expect("silent empty SRT should succeed with empty cues");
    assert!(silent_srt_out.document.cues.is_empty());

    // 4. Multi-chunk audio where middle chunk is silent/instrumental preserves spoken chunks intact.
    server.register_asr_sequence(
        "/mixed-silent/audio/transcriptions",
        vec![
            MockAsrResponse::VerboseJson {
                language: Some("en".to_string()),
                duration: 7.833,
                text: "Opening spoken line.".to_string(),
                segments: vec![MockAsrSegment {
                    id: 0,
                    start: 0.5,
                    end: 3.5,
                    text: "Opening spoken line.".to_string(),
                    words: None,
                }],
                words: vec![
                    MockAsrWord {
                        word: "Opening".into(),
                        start: 0.5,
                        end: 1.4,
                    },
                    MockAsrWord {
                        word: "spoken".into(),
                        start: 1.5,
                        end: 2.4,
                    },
                    MockAsrWord {
                        word: "line.".into(),
                        start: 2.5,
                        end: 3.5,
                    },
                ],
            },
            MockAsrResponse::VerboseJson {
                language: Some("en".to_string()),
                duration: 8.334,
                text: String::new(),
                segments: vec![],
                words: vec![],
            },
            MockAsrResponse::VerboseJson {
                language: Some("en".to_string()),
                duration: 7.833,
                text: "Closing spoken line.".to_string(),
                segments: vec![MockAsrSegment {
                    id: 0,
                    start: 1.2,
                    end: 4.5,
                    text: "Closing spoken line.".to_string(),
                    words: None,
                }],
                words: vec![
                    MockAsrWord {
                        word: "Closing".into(),
                        start: 1.2,
                        end: 2.2,
                    },
                    MockAsrWord {
                        word: "spoken".into(),
                        start: 2.3,
                        end: 3.3,
                    },
                    MockAsrWord {
                        word: "line.".into(),
                        start: 3.4,
                        end: 4.5,
                    },
                ],
            },
        ],
    );
    let mixed_client = CloudAsrClient::new(
        cloud_asr_config(server.url("/mixed-silent")),
        "sk-mixed-silent".to_string(),
        ffmpeg.clone(),
        None,
    )
    .unwrap()
    .with_chunk_limit_bytes(60 * 1024)
    .with_overlap_ms(1000);
    let mixed_out = mixed_client
        .transcribe(&long_wav, None, CancellationToken::new(), Arc::new(|_| {}))
        .await
        .expect("multi-chunk with silent middle chunk should succeed");
    assert_eq!(
        server
            .recorded_asr_requests("/mixed-silent/audio/transcriptions")
            .len(),
        3
    );
    let mixed_texts: Vec<&str> = mixed_out
        .document
        .cues
        .iter()
        .map(|c| c.source_text.as_str())
        .collect();
    assert_eq!(
        mixed_texts,
        vec!["Opening spoken line.", "Closing spoken line."]
    );
    assert!(mixed_out.document.has_word_timestamps);
    assert!(mixed_out.document.cues[1].start_ms >= 15_000);

    // 5. Text-only endpoint with non-empty text & empty segments is STILL rejected.
    server.register_asr(
        "/text-only-empty-segs/audio/transcriptions",
        MockAsrResponse::VerboseJson {
            language: Some("en".to_string()),
            duration: 2.0,
            text: "spoken text without timestamps".to_string(),
            segments: vec![],
            words: vec![],
        },
    );
    let text_only_segs_client = CloudAsrClient::new(
        cloud_asr_config(server.url("/text-only-empty-segs")),
        "sk-text-only".to_string(),
        ffmpeg,
        None,
    )
    .unwrap();
    let err = text_only_segs_client
        .transcribe(&short_wav, None, CancellationToken::new(), Arc::new(|_| {}))
        .await
        .unwrap_err();
    assert_eq!(err, CoreError::UnsupportedAsrNoTimestamps);
}

#[tokio::test]
async fn local_whisper_parses_word_timestamps_progress_and_falls_back_from_vulkan_to_cpu() {
    let _guard = env_lock().lock().await;
    let _clear_fail = ScopedEnvVar::remove("FAKE_WHISPER_FAIL_VULKAN");
    let _clear_sleep = ScopedEnvVar::remove("FAKE_WHISPER_SLEEP_MS");

    let ffmpeg = resolve_system_ffmpeg().expect("system ffmpeg required");
    let temp = tempfile::tempdir().unwrap();
    let (vulkan_bin, cpu_bin) = prepare_vulkan_and_cpu_bins(&temp.path().join("bin"));
    let model_path = temp.path().join("ggml-small.bin");
    std::fs::write(&model_path, b"fake-ggml-model").unwrap();
    let wav_path = temp.path().join("sample.wav");
    generate_test_wav(&ffmpeg, &wav_path, 4);

    // 1. Vulkan succeeds when FAKE_WHISPER_FAIL_VULKAN is unset
    let engine = LocalWhisperEngine::new(
        Some(vulkan_bin.clone()),
        cpu_bin.clone(),
        model_path.clone(),
        4,
        Some("vulkan".to_string()),
    );
    let progress_events = Arc::new(Mutex::new(Vec::<f32>::new()));
    let progress_clone = Arc::clone(&progress_events);
    let out = engine
        .transcribe(
            &wav_path,
            None,
            CancellationToken::new(),
            Arc::new(move |p| progress_clone.lock().unwrap().push(p)),
        )
        .await
        .unwrap();

    assert_eq!(out.backend_used, "vulkan");
    assert_eq!(out.granularity, TimestampGranularity::Word);
    assert!(out.document.has_word_timestamps);
    assert_eq!(out.detected_language.as_deref(), Some("en"));
    assert!(!out.document.cues.is_empty());
    assert!(out
        .document
        .cues
        .iter()
        .all(|c| c.words.as_ref().is_some_and(|w| !w.is_empty())));
    {
        let events = progress_events.lock().unwrap();
        assert!(
            events.iter().any(|&p| p > 0.0 && p < 1.0),
            "expected intermediate stderr progress: {events:?}"
        );
        assert_eq!(*events.last().unwrap(), 1.0);
    }

    // 2. Vulkan fails with FAKE_WHISPER_FAIL_VULKAN=1 -> transparent fallback to CPU!
    let _fail_vulkan = ScopedEnvVar::set("FAKE_WHISPER_FAIL_VULKAN", "1");
    let fallback_out = engine
        .transcribe(
            &wav_path,
            Some("ja"),
            CancellationToken::new(),
            Arc::new(|_| {}),
        )
        .await
        .unwrap();

    assert_eq!(fallback_out.backend_used, "cpu");
    assert_eq!(fallback_out.granularity, TimestampGranularity::Word);
    assert!(fallback_out.document.has_word_timestamps);
    assert_eq!(fallback_out.detected_language.as_deref(), Some("ja"));
}

#[tokio::test]
async fn local_whisper_cancellation_kills_child_and_cleans_temp_json() {
    let _guard = env_lock().lock().await;
    let _clear_fail = ScopedEnvVar::remove("FAKE_WHISPER_FAIL_VULKAN");
    let _sleep = ScopedEnvVar::set("FAKE_WHISPER_SLEEP_MS", "2000");

    let ffmpeg = resolve_system_ffmpeg().expect("system ffmpeg required");
    let temp = tempfile::tempdir().unwrap();
    let (_vulkan_bin, cpu_bin) = prepare_vulkan_and_cpu_bins(&temp.path().join("bin"));
    let model_path = temp.path().join("ggml-small.bin");
    std::fs::write(&model_path, b"fake-ggml-model").unwrap();
    let wav_path = temp.path().join("cancel.wav");
    generate_test_wav(&ffmpeg, &wav_path, 3);

    let before_entries: std::collections::HashSet<std::ffi::OsString> =
        std::fs::read_dir(std::env::temp_dir())
            .unwrap()
            .filter_map(|e| e.ok().map(|entry| entry.file_name()))
            .filter(|name| name.to_string_lossy().starts_with("mini-sub-whisper-"))
            .collect();

    let engine = LocalWhisperEngine::new(None, cpu_bin, model_path, 2, Some("cpu".to_string()));
    let cancel = CancellationToken::new();
    let cancel_trigger = cancel.clone();
    let progress_seen = Arc::new(Notify::new());
    let progress_notify = Arc::clone(&progress_seen);
    let seen_events = Arc::new(Mutex::new(Vec::<f32>::new()));
    let events_clone = Arc::clone(&seen_events);

    tokio::spawn(async move {
        let _ = tokio::time::timeout(Duration::from_millis(1200), progress_seen.notified()).await;
        cancel_trigger.cancel();
    });

    let started = Instant::now();
    let err = engine
        .transcribe(
            &wav_path,
            None,
            cancel,
            Arc::new(move |p| {
                events_clone.lock().unwrap().push(p);
                if p > 0.0 && p < 1.0 {
                    progress_notify.notify_one();
                }
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(err, CoreError::Cancelled);
    assert!(
        started.elapsed() < Duration::from_millis(1500),
        "cancellation took too long: {:?}",
        started.elapsed()
    );
    assert!(
        !seen_events.lock().unwrap().is_empty(),
        "expected stderr progress event before cancellation"
    );

    let after_entries: Vec<String> = std::fs::read_dir(std::env::temp_dir())
        .unwrap()
        .filter_map(|e| e.ok().map(|entry| entry.file_name()))
        .filter(|name| {
            name.to_string_lossy().starts_with("mini-sub-whisper-")
                && !before_entries.contains(name)
        })
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    assert!(
        after_entries.is_empty(),
        "temp whisper work dirs leaked after cancellation: {after_entries:?}"
    );
}

#[tokio::test]
async fn cloud_asr_normalizes_regional_language_codes_and_omits_auto() {
    let ffmpeg = resolve_system_ffmpeg().expect("system ffmpeg required");
    let temp = tempfile::tempdir().unwrap();
    let short_wav = temp.path().join("lang.wav");
    generate_test_wav(&ffmpeg, &short_wav, 2);

    let server = MockHttpServer::start().await;
    server.register_asr(
        "/lang/audio/transcriptions",
        MockAsrResponse::VerboseJson {
            language: Some("zh".to_string()),
            duration: 2.0,
            text: "你好世界".to_string(),
            segments: vec![MockAsrSegment {
                id: 0,
                start: 0.1,
                end: 1.8,
                text: "你好世界".to_string(),
                words: None,
            }],
            words: vec![],
        },
    );

    let client = CloudAsrClient::new(
        cloud_asr_config(server.url("/lang")),
        "sk-lang-test".to_string(),
        ffmpeg,
        None,
    )
    .unwrap();

    for lang_opt in [Some("zh-CN"), Some("zh_TW"), None, Some("auto")] {
        client
            .transcribe(
                &short_wav,
                lang_opt,
                CancellationToken::new(),
                Arc::new(|_| {}),
            )
            .await
            .unwrap();
    }

    let recorded = server.recorded_asr_requests("/lang/audio/transcriptions");
    assert_eq!(recorded.len(), 4);
    assert_eq!(recorded[0].language.as_deref(), Some("zh"));
    assert_eq!(recorded[1].language.as_deref(), Some("zh"));
    assert_eq!(recorded[2].language, None);
    assert_eq!(recorded[3].language, None);
}
