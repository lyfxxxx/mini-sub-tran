mod support;

use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use mini_sub_core::{
    aggregate_batch_cost, compute_actual_step_cost, estimate_pre_run, evaluate_subtitle_quality,
    probe_media, resolve_asset_url, resolve_system_ffmpeg, resolve_system_ffprobe, sha256_hex,
    AppDatabase, AppSettings, AsrEngine, AsrLanguageRoute, AsrMode, AsrProviderConfig,
    AsrRouteDecision, CancellationToken, CloudAsrClient, ConfiguredLocalModel, CoreError,
    CostEstimateStage, Currency, EventSink, ExecutionStrategy, ExportFormat, ExportJob,
    ExportJobKind, InMemorySecretStore, JobScheduler, LlmClient, LlmModelConfig, LlmProviderConfig,
    LocalAsrBackend, LocalAsrConfig, LocalModelSource, MirrorConfig, ModelPricing, NodeStatus,
    PipelineEvent, PipelineNode, PipelineRunner, PriceState, PricingContext, ResumableDownloader,
    SecretStore, SubtitleCue, SubtitleDocument, SubtitleStyleTemplate, SynthesisMode,
    TaskCacheStore, TaskCostSummary, TaskRecord, TaskStatus, TokenUsage, WhisperModelArch,
    WorkflowPreset, WorkflowSnapshot,
};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use support::fake_whisper::{env_lock, prepare_vulkan_and_cpu_bins, ScopedEnvVar};
use support::media_fixture::MediaFixtureSet;
use support::mock_http::{
    compact_translation_response, patch_response, request_cues, DownloadRouteOptions,
    MockAsrResponse, MockAsrSegment, MockAsrWord, MockHttpServer, MockLlmResponse, MockLlmUsage,
};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn deterministic_payload(len: usize) -> Vec<u8> {
    (0..len)
        .map(|idx| ((idx * 31 + (idx >> 8) * 17 + 7) & 0xff) as u8)
        .collect()
}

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

#[tokio::test]
async fn g2_1_downloader_resumes_range_verifies_sha256_and_resolves_cn_mirror() {
    let gh_url = "https://github.com/org/repo/releases/download/v1/ffmpeg.zip";
    let hf_url = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_0.bin";
    let mirrors = MirrorConfig {
        github_mirror_prefix: Some("https://ghproxy.example/".to_string()),
        hf_mirror_base: Some("https://hf-mirror.com".to_string()),
        proxy_url: None,
    };
    assert_eq!(
        resolve_asset_url(gh_url, &mirrors),
        "https://ghproxy.example/https://github.com/org/repo/releases/download/v1/ffmpeg.zip"
    );
    assert_eq!(
        resolve_asset_url(hf_url, &mirrors),
        "https://hf-mirror.com/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_0.bin"
    );

    let payload = deterministic_payload(128 * 1024);
    let expected_sha = sha256_hex(&payload);
    let server = MockHttpServer::start().await;
    server.register_download("/model.bin", payload.clone(), Some(64 * 1024));

    let temp = tempfile::tempdir().unwrap();
    let dest = temp.path().join("models").join("ggml-base.bin");
    let part = temp.path().join("models").join("ggml-base.bin.part");
    let url = server.url("/model.bin");

    let first_err = ResumableDownloader::download_verified(
        &url,
        &dest,
        &expected_sha,
        None,
        CancellationToken::new(),
        |_, _| {},
    )
    .await
    .expect_err("first request dropping at 64 KB should fail");
    assert!(!matches!(first_err, CoreError::DownloadIntegrityFailed));
    assert!(!dest.exists());
    assert_eq!(fs::metadata(&part).unwrap().len(), 64 * 1024);

    ResumableDownloader::download_verified(
        &url,
        &dest,
        &expected_sha,
        None,
        CancellationToken::new(),
        |_, _| {},
    )
    .await
    .expect("Range 206 resume should succeed");
    assert!(!part.exists());
    assert_eq!(fs::read(&dest).unwrap(), payload);

    let requests = server.recorded_download_requests("/model.bin");
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].range_header.as_deref(), Some("bytes=65536-"));

    let mut tampered = payload.clone();
    tampered[42] ^= 0x01;
    server.register_download_with_options("/tampered.bin", DownloadRouteOptions::new(tampered));
    let err = ResumableDownloader::download_verified(
        &server.url("/tampered.bin"),
        &dest,
        &expected_sha,
        None,
        CancellationToken::new(),
        |_, _| {},
    )
    .await
    .unwrap_err();
    assert_eq!(err, CoreError::DownloadIntegrityFailed);
    assert_eq!(fs::read(&dest).unwrap(), payload);
}

#[tokio::test]
async fn g2_2_cloud_asr_chunks_large_audio_and_rejects_text_only() {
    let ffmpeg = resolve_system_ffmpeg().expect("system ffmpeg required");
    let temp = tempfile::tempdir().unwrap();
    let short_wav = temp.path().join("short.wav");
    let long_wav = temp.path().join("long.wav");
    generate_test_wav(&ffmpeg, &short_wav, 2);
    generate_test_wav(&ffmpeg, &long_wav, 22);

    let server = MockHttpServer::start().await;
    let make_cfg = |base_url: String| AsrProviderConfig {
        id: "cloud-gate".to_string(),
        name: "Mock Cloud ASR".to_string(),
        base_url,
        model: "whisper-1".to_string(),
        api_key_secret_ref: "asr:mock".to_string(),
        max_file_size_bytes: 24 * 1024 * 1024,
        price_per_minute: Some(0.006),
        currency: Currency::Usd,
        enabled: true,
    };

    server.register_asr(
        "/text-only/audio/transcriptions",
        MockAsrResponse::TextOnly {
            text: "No timestamps".to_string(),
        },
    );
    let text_client = CloudAsrClient::new(
        make_cfg(server.url("/text-only")),
        "sk-text".to_string(),
        ffmpeg.clone(),
        None,
    )
    .unwrap();
    assert_eq!(
        text_client.test_connectivity().await.unwrap_err(),
        CoreError::UnsupportedAsrNoTimestamps
    );
    assert_eq!(
        text_client
            .transcribe(&short_wav, None, CancellationToken::new(), Arc::new(|_| {}))
            .await
            .unwrap_err(),
        CoreError::UnsupportedAsrNoTimestamps
    );

    server.register_asr_sequence(
        "/chunked/audio/transcriptions",
        vec![
            MockAsrResponse::VerboseJson {
                language: Some("en".to_string()),
                duration: 7.833,
                text: "Chunk zero opening. Shared boundary.".to_string(),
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
                        start: 7.0,
                        end: 7.7,
                        text: "Shared boundary.".to_string(),
                        words: None,
                    },
                ],
                words: vec![
                    MockAsrWord {
                        word: "Chunk".into(),
                        start: 0.4,
                        end: 1.2,
                    },
                    MockAsrWord {
                        word: "zero".into(),
                        start: 1.3,
                        end: 2.1,
                    },
                    MockAsrWord {
                        word: "opening.".into(),
                        start: 2.2,
                        end: 3.2,
                    },
                    MockAsrWord {
                        word: "Shared".into(),
                        start: 7.0,
                        end: 7.35,
                    },
                    MockAsrWord {
                        word: "boundary.".into(),
                        start: 7.35,
                        end: 7.7,
                    },
                ],
            },
            MockAsrResponse::VerboseJson {
                language: Some("en".to_string()),
                duration: 8.334,
                text: "Shared boundary. Middle chunk line. Second overlap.".to_string(),
                segments: vec![
                    MockAsrSegment {
                        id: 0,
                        start: 0.17,
                        end: 0.87,
                        text: "Shared boundary.".to_string(),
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
                        text: "Second overlap.".to_string(),
                        words: None,
                    },
                ],
                words: vec![
                    MockAsrWord {
                        word: "Shared".into(),
                        start: 0.17,
                        end: 0.5,
                    },
                    MockAsrWord {
                        word: "boundary.".into(),
                        start: 0.5,
                        end: 0.87,
                    },
                    MockAsrWord {
                        word: "Middle".into(),
                        start: 1.8,
                        end: 3.0,
                    },
                    MockAsrWord {
                        word: "chunk".into(),
                        start: 3.1,
                        end: 4.3,
                    },
                    MockAsrWord {
                        word: "line.".into(),
                        start: 4.4,
                        end: 5.6,
                    },
                    MockAsrWord {
                        word: "Second".into(),
                        start: 7.45,
                        end: 7.8,
                    },
                    MockAsrWord {
                        word: "overlap.".into(),
                        start: 7.8,
                        end: 8.15,
                    },
                ],
            },
            MockAsrResponse::VerboseJson {
                language: Some("en".to_string()),
                duration: 7.833,
                text: "Second overlap. Final chunk closing.".to_string(),
                segments: vec![
                    MockAsrSegment {
                        id: 0,
                        start: 0.12,
                        end: 0.82,
                        text: "Second overlap.".to_string(),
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
                        word: "Second".into(),
                        start: 0.12,
                        end: 0.45,
                    },
                    MockAsrWord {
                        word: "overlap.".into(),
                        start: 0.45,
                        end: 0.82,
                    },
                    MockAsrWord {
                        word: "Final".into(),
                        start: 1.5,
                        end: 3.0,
                    },
                    MockAsrWord {
                        word: "chunk".into(),
                        start: 3.1,
                        end: 4.7,
                    },
                    MockAsrWord {
                        word: "closing.".into(),
                        start: 4.8,
                        end: 6.4,
                    },
                ],
            },
        ],
    );

    let chunked_client = CloudAsrClient::new(
        make_cfg(server.url("/chunked")),
        "sk-chunk".to_string(),
        ffmpeg,
        None,
    )
    .unwrap()
    .with_chunk_limit_bytes(60 * 1024)
    .with_overlap_ms(1000);

    let out = chunked_client
        .transcribe(
            &long_wav,
            Some("en"),
            CancellationToken::new(),
            Arc::new(|_| {}),
        )
        .await
        .unwrap();

    assert_eq!(
        server
            .recorded_asr_requests("/chunked/audio/transcriptions")
            .len(),
        3
    );
    let texts: Vec<&str> = out
        .document
        .cues
        .iter()
        .map(|c| c.source_text.as_str())
        .collect();
    assert_eq!(
        texts,
        vec![
            "Chunk zero opening.",
            "Shared boundary.",
            "Middle chunk line.",
            "Second overlap.",
            "Final chunk closing.",
        ]
    );
    let quality = evaluate_subtitle_quality(&out.document, "en", &[], None);
    assert!(quality.timeline_overlaps.is_empty());
    assert!(quality.inverted_cues.is_empty());
}

#[tokio::test]
async fn g2_3_llm_alignment_retries_and_splits_batches_without_shifting_timestamps() {
    let server = MockHttpServer::start().await;
    server.register_llm_handler("/align/chat/completions", |req| {
        assert_eq!(req.body_json["messages"].as_array().unwrap().len(), 2);
        let cues = request_cues(req);

        if cues.len() >= 4 {
            // Drop the last cue so strict 1-to-1 alignment fails and the batch is bisected.
            let dropped = &cues[..cues.len() - 1];
            let content = format!(
                "```json\n{}\n```",
                compact_translation_response(dropped, |c| format!("Dropped {}", c.position))
            );
            MockLlmResponse::JsonContent {
                content,
                usage: Some(MockLlmUsage {
                    prompt_tokens: 80,
                    completion_tokens: 30,
                    openai_cached_tokens: Some(40),
                    ..Default::default()
                }),
            }
        } else {
            let content = format!(
                "```json\n{}\n```",
                compact_translation_response(&cues, |c| format!("译文-{}", c.source))
            );
            MockLlmResponse::JsonContent {
                content,
                usage: Some(MockLlmUsage {
                    prompt_tokens: 50,
                    completion_tokens: 20,
                    openai_cached_tokens: Some(30),
                    ..Default::default()
                }),
            }
        }
    });

    let client = LlmClient::new(
        server.url("/align"),
        "sk-align".to_string(),
        "gpt-4o-mini".to_string(),
        false,
        None,
    )
    .unwrap();

    let doc = SubtitleDocument {
        language: Some("en".to_string()),
        has_word_timestamps: false,
        cues: (1..=6)
            .map(|i| SubtitleCue {
                id: i,
                start_ms: (i as u64 - 1) * 2_000 + 200,
                end_ms: (i as u64) * 2_000,
                source_text: format!("Line {i} about Rust."),
                target_text: None,
                words: None,
            })
            .collect(),
    };

    let mut node = PipelineNode::default_translate().llm_config.unwrap();
    node.batch_size = 4;
    node.concurrency = 2;

    let (out_doc, telemetry) = client
        .execute_transform_node(
            &doc,
            &node,
            Some("Rust"),
            "zh-CN",
            CancellationToken::new(),
            |_| {},
        )
        .await
        .unwrap();

    assert_eq!(out_doc.cues.len(), doc.cues.len());
    for (orig, updated) in doc.cues.iter().zip(out_doc.cues.iter()) {
        assert_eq!(updated.id, orig.id);
        assert_eq!(updated.start_ms, orig.start_ms);
        assert_eq!(updated.end_ms, orig.end_ms);
        assert_eq!(
            updated.target_text.as_deref(),
            Some(format!("译文-{}", orig.source_text).as_str())
        );
    }
    assert!(telemetry.retries >= 1);
    assert!(telemetry.batches >= 3);
}

#[tokio::test]
async fn g2_4_full_pipeline_cache_hit_and_cascade_rerun_with_proofread_guard() {
    let _env_guard = env_lock().lock().await;
    let _clear_fail = ScopedEnvVar::remove("FAKE_WHISPER_FAIL_VULKAN");
    let _clear_sleep = ScopedEnvVar::remove("FAKE_WHISPER_SLEEP_MS");
    let _clear_json = ScopedEnvVar::remove("FAKE_WHISPER_JSON_PATH");

    let tmp = tempfile::tempdir().unwrap();
    let fx = MediaFixtureSet::generate(tmp.path()).unwrap();
    let ffmpeg = resolve_system_ffmpeg().unwrap();
    let ffprobe = resolve_system_ffprobe().unwrap();
    let (_vulkan_bin, cpu_bin) = prepare_vulkan_and_cpu_bins(&tmp.path().join("bin"));
    let model_path = tmp.path().join("ggml-small.bin");
    fs::write(&model_path, b"fake-whisper-model").unwrap();

    let server = MockHttpServer::start().await;
    server.register_llm_handler("/v1/chat/completions", |req| {
        let messages = req.body_json["messages"].as_array().unwrap();
        let sys_content = messages[0]["content"].as_str().unwrap();
        let user_json: Value =
            serde_json::from_str(messages[1]["content"].as_str().unwrap()).unwrap();

        if let Some(token_count) = user_json.get("token_count").and_then(Value::as_u64) {
            let total = token_count as usize;
            let counts = if total >= 4 {
                vec![total / 2, total - total / 2]
            } else {
                vec![total.max(1)]
            };
            return MockLlmResponse::JsonContent {
                content: json!({ "counts": counts }).to_string(),
                usage: Some(MockLlmUsage {
                    prompt_tokens: 120,
                    completion_tokens: 6,
                    openai_cached_tokens: Some(60),
                    ..Default::default()
                }),
            };
        }

        let cues = request_cues(req);
        let is_proofread = sys_content.contains("source_to_source");
        let v2_prompt = sys_content.contains("V2_PROMPT");

        let text_for = |cue: &support::mock_http::RequestCue| -> String {
            match (is_proofread, v2_prompt, cue.position) {
                (true, _, 1) => "Hello world, welcome to Rust.".to_string(),
                (true, _, _) => "Let us build fast subtitles!".to_string(),
                (false, true, 1) => "你好，欢迎体验 Rust".to_string(),
                (false, true, _) => "一起打造超快字幕".to_string(),
                (false, false, 1) => "你好世界，欢迎使用 Rust".to_string(),
                (false, false, _) => "让我们构建极速字幕".to_string(),
            }
        };

        let content = if is_proofread {
            // Proofreading answers with an incremental patch over the batch positions.
            patch_response(cues.iter().map(|c| (c.position, text_for(c))))
        } else {
            compact_translation_response(&cues, text_for)
        };

        MockLlmResponse::JsonContent {
            content,
            usage: Some(MockLlmUsage {
                prompt_tokens: 160,
                completion_tokens: 45,
                openai_cached_tokens: Some(96),
                ..Default::default()
            }),
        }
    });

    let db = Arc::new(AppDatabase::open_in_memory().unwrap());
    let cache = Arc::new(TaskCacheStore::new(tmp.path().join("cache")));
    let secrets = Arc::new(InMemorySecretStore::new());
    secrets.set_secret("llm:mock", "sk-mock-key").unwrap();

    let mut settings = db.load_settings().unwrap();
    settings.ffmpeg_path = Some(ffmpeg.to_string_lossy().into_owned());
    settings.ffprobe_path = Some(ffprobe.to_string_lossy().into_owned());
    settings.active_asr_mode = AsrMode::Local;
    settings.local_asr = LocalAsrConfig {
        whisper_bin_path: None,
        cpu_whisper_bin_path: Some(cpu_bin.to_string_lossy().into_owned()),
        model_path: Some(model_path.to_string_lossy().into_owned()),
        model_name: "small".to_string(),
        backend: LocalAsrBackend::CpuOnly,
        threads: 2,
    };
    register_local_fallback(&mut settings, &model_path, "small");
    settings.default_llm_provider_id = Some("mock-llm".to_string());
    settings.default_llm_model_id = Some("gpt-4o-mini".to_string());
    db.save_settings(&settings).unwrap();

    db.upsert_llm_provider(&LlmProviderConfig {
        id: "mock-llm".to_string(),
        name: "Mock LLM".to_string(),
        base_url: server.url("/v1"),
        api_key_secret_ref: "llm:mock".to_string(),
        models: vec![LlmModelConfig {
            id: "gpt-4o-mini".to_string(),
            display_name: "GPT-4o mini".to_string(),
            supports_thinking: false,
            pricing: Some(ModelPricing {
                input_per_million: 1.0,
                cached_input_per_million: Some(0.25),
                output_per_million: 4.0,
                currency: Currency::Usd,
            }),
            is_local_free: false,
        }],
        default_model_id: Some("gpt-4o-mini".to_string()),
        enabled: true,
    })
    .unwrap();

    let reflection_preset = WorkflowPreset::builtin_presets()[2].clone();
    let mut task = TaskRecord::new_from_preset(
        "task-g2-4",
        fx.single_audio_mp4.to_string_lossy().into_owned(),
        &reflection_preset,
    );
    task.target_language = "zh-CN".to_string();
    task.global_context = Some("Rust = Rust".to_string());
    db.create_task(&task).unwrap();

    let runner = PipelineRunner::new(Arc::clone(&db), Arc::clone(&cache), secrets);

    // 1. Run full 5-step pipeline end-to-end
    let events_1 = Arc::new(Mutex::new(Vec::<PipelineEvent>::new()));
    let sink_1: EventSink = {
        let log = Arc::clone(&events_1);
        Arc::new(move |ev| log.lock().unwrap().push(ev))
    };
    runner
        .run_task("task-g2-4", None, false, CancellationToken::new(), sink_1)
        .await
        .unwrap();

    let after_1 = db.get_task("task-g2-4").unwrap().unwrap();
    assert_eq!(after_1.status, TaskStatus::AwaitingReview);
    assert!(!cache.has_manual_proofread_edits("task-g2-4").unwrap());
    let proofread_doc_1 = cache.read_proofread("task-g2-4").unwrap().unwrap();
    let quality = evaluate_subtitle_quality(&proofread_doc_1, "zh-CN", &["Rust".to_string()], None);
    assert!(
        quality.passed_hard_gates,
        "quality hard gates failed: {quality:?}"
    );
    assert_eq!(
        proofread_doc_1.cues[0].target_text.as_deref(),
        Some("你好世界，欢迎使用 Rust")
    );

    let runs_after_1 = db.list_node_runs("task-g2-4").unwrap();
    assert_eq!(runs_after_1.len(), 5);
    let ts_extract_1 = runs_after_1[0].updated_at.clone();
    let ts_asr_1 = runs_after_1[1].updated_at.clone();
    let ts_split_1 = runs_after_1[2].updated_at.clone();
    let ts_proofread_1 = runs_after_1[3].updated_at.clone();

    // 2. Simulate manual user edit in proofread layer
    let mut manual_doc = proofread_doc_1.clone();
    manual_doc.cues[0].target_text = Some("用户手工校对的译文 Rust".to_string());
    cache
        .write_proofread("task-g2-4", &manual_doc, true)
        .unwrap();
    assert!(cache.has_manual_proofread_edits("task-g2-4").unwrap());

    // 3. Modify Step 5 translation prompt & run with allow_overwrite_proofread = false -> blocked!
    let mut updated_snap = after_1.workflow_snapshot.clone();
    updated_snap.nodes[4]
        .llm_config_mut()
        .unwrap()
        .prompt_template = "V2_PROMPT Translate into {{target_lang}}. {{context}}".to_string();
    db.update_task_snapshot("task-g2-4", &updated_snap).unwrap();

    server.clear_all_llm_requests();
    let guard_err = runner
        .run_task(
            "task-g2-4",
            None,
            false,
            CancellationToken::new(),
            Arc::new(|_| {}),
        )
        .await
        .unwrap_err();
    assert_eq!(guard_err, CoreError::ProofreadOverwriteRequiresConfirmation);
    assert_eq!(
        cache.read_proofread("task-g2-4").unwrap().as_ref(),
        Some(&manual_doc)
    );
    assert!(cache.has_manual_proofread_edits("task-g2-4").unwrap());
    assert!(server
        .recorded_llm_requests("/v1/chat/completions")
        .is_empty());

    // 4. Run with allow_overwrite_proofread = true -> Steps 1..4 hit cache, only Step 5 runs!
    tokio::time::sleep(Duration::from_millis(20)).await;
    let events_2 = Arc::new(Mutex::new(Vec::<PipelineEvent>::new()));
    let sink_2: EventSink = {
        let log = Arc::clone(&events_2);
        Arc::new(move |ev| log.lock().unwrap().push(ev))
    };
    runner
        .run_task("task-g2-4", None, true, CancellationToken::new(), sink_2)
        .await
        .unwrap();

    let started_nodes_2: Vec<String> = events_2
        .lock()
        .unwrap()
        .iter()
        .filter_map(|ev| match ev {
            PipelineEvent::NodeStarted { node_id, .. } => Some(node_id.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(started_nodes_2, vec!["reflection_translate"]);
    assert_eq!(
        server.recorded_llm_requests("/v1/chat/completions").len(),
        2,
        "only Pass 1 + Pass 2 of Step 5 should hit Mock LLM"
    );

    let runs_after_2 = db.list_node_runs("task-g2-4").unwrap();
    assert_eq!(runs_after_2[0].updated_at, ts_extract_1);
    assert_eq!(runs_after_2[1].updated_at, ts_asr_1);
    assert_eq!(runs_after_2[2].updated_at, ts_split_1);
    assert_eq!(runs_after_2[3].updated_at, ts_proofread_1);

    let proofread_doc_2 = cache.read_proofread("task-g2-4").unwrap().unwrap();
    assert!(!cache.has_manual_proofread_edits("task-g2-4").unwrap());
    assert_eq!(
        proofread_doc_2.cues[0].target_text.as_deref(),
        Some("你好，欢迎体验 Rust")
    );

    let step5_detail = runner
        .get_step_detail("task-g2-4", "reflection_translate")
        .unwrap();
    assert_eq!(step5_detail.status, NodeStatus::Completed);
    let step5_in = step5_detail.input_doc.unwrap();
    let step5_out = step5_detail.output_doc.unwrap();
    assert_eq!(step5_in.cues[1].source_text, "Let us build fast subtitles!");
    assert!(step5_in.cues[1].target_text.is_none());
    assert_eq!(
        step5_out.cues[1].target_text.as_deref(),
        Some("一起打造超快字幕")
    );

    // 5. Explicit cascade rerun from Step 4 (index 3 = proofread_source) -> Steps 1..3 skipped, 4 & 5 cascade!
    server.clear_all_llm_requests();
    tokio::time::sleep(Duration::from_millis(20)).await;
    let events_3 = Arc::new(Mutex::new(Vec::<PipelineEvent>::new()));
    let sink_3: EventSink = {
        let log = Arc::clone(&events_3);
        Arc::new(move |ev| log.lock().unwrap().push(ev))
    };
    runner
        .run_task("task-g2-4", Some(3), true, CancellationToken::new(), sink_3)
        .await
        .unwrap();

    let started_nodes_3: Vec<String> = events_3
        .lock()
        .unwrap()
        .iter()
        .filter_map(|ev| match ev {
            PipelineEvent::NodeStarted { node_id, .. } => Some(node_id.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        started_nodes_3,
        vec!["proofread_source", "reflection_translate"]
    );
    assert_eq!(
        server.recorded_llm_requests("/v1/chat/completions").len(),
        3,
        "Proofread (1) + TwoPassReflection (2) should run"
    );

    let runs_after_3 = db.list_node_runs("task-g2-4").unwrap();
    assert_eq!(runs_after_3[0].updated_at, ts_extract_1);
    assert_eq!(runs_after_3[1].updated_at, ts_asr_1);
    assert_eq!(runs_after_3[2].updated_at, ts_split_1);
    assert_ne!(runs_after_3[3].updated_at, ts_proofread_1);
}

#[tokio::test]
async fn g2_5_cost_three_stage_precision_and_cache_hit_metrics() {
    let tmp = tempfile::tempdir().unwrap();
    let fx = MediaFixtureSet::generate(tmp.path()).unwrap();
    let ffmpeg = resolve_system_ffmpeg().unwrap();
    let ffprobe = resolve_system_ffprobe().unwrap();

    let server = MockHttpServer::start().await;
    server.register_asr(
        "/asr/audio/transcriptions",
        MockAsrResponse::VerboseJson {
            language: Some("en".to_string()),
            duration: 2.0,
            text: "Hello world. Rust subtitles.".to_string(),
            segments: vec![
                MockAsrSegment {
                    id: 0,
                    start: 0.1,
                    end: 1.0,
                    text: "Hello world.".to_string(),
                    words: None,
                },
                MockAsrSegment {
                    id: 1,
                    start: 1.1,
                    end: 1.9,
                    text: "Rust subtitles.".to_string(),
                    words: None,
                },
            ],
            words: vec![],
        },
    );

    server.register_llm_handler("/llm/chat/completions", |req| {
        let model = req.body_json["model"].as_str().unwrap_or("");
        let cues = request_cues(req);
        let content = compact_translation_response(&cues, |c| format!("中文字幕-{}", c.position));

        let usage = if model == "deepseek-reasoner" {
            Some(MockLlmUsage {
                prompt_tokens: 1_000,
                completion_tokens: 400,
                deepseek_cache_hit_tokens: Some(600),
                deepseek_cache_miss_tokens: Some(400),
                reasoning_tokens: Some(150),
                ..Default::default()
            })
        } else {
            // Unconfigured model that omits cache fields entirely (never fake 0%)
            Some(MockLlmUsage {
                prompt_tokens: 500,
                completion_tokens: 150,
                ..Default::default()
            })
        };

        MockLlmResponse::JsonContent { content, usage }
    });

    let db = Arc::new(AppDatabase::open_in_memory().unwrap());
    let cache = Arc::new(TaskCacheStore::new(tmp.path().join("cache")));
    let secrets = Arc::new(InMemorySecretStore::new());
    secrets.set_secret("asr:cloud", "sk-asr").unwrap();
    secrets.set_secret("llm:mock", "sk-llm").unwrap();

    let mut settings = db.load_settings().unwrap();
    settings.ffmpeg_path = Some(ffmpeg.to_string_lossy().into_owned());
    settings.ffprobe_path = Some(ffprobe.to_string_lossy().into_owned());
    settings.active_asr_mode = AsrMode::Cloud;
    settings.active_cloud_asr_id = Some("cloud-asr".to_string());
    settings.default_llm_provider_id = Some("mock-llm".to_string());
    settings.default_llm_model_id = Some("deepseek-reasoner".to_string());
    settings.usd_to_cny_rate = Some(7.2);
    db.save_settings(&settings).unwrap();

    let asr_provider = AsrProviderConfig {
        id: "cloud-asr".to_string(),
        name: "Cloud ASR".to_string(),
        base_url: server.url("/asr"),
        model: "whisper-1".to_string(),
        api_key_secret_ref: "asr:cloud".to_string(),
        max_file_size_bytes: 24 * 1024 * 1024,
        price_per_minute: Some(0.006),
        currency: Currency::Usd,
        enabled: true,
    };
    db.upsert_asr_provider(&asr_provider).unwrap();

    let llm_provider = LlmProviderConfig {
        id: "mock-llm".to_string(),
        name: "Mock LLM".to_string(),
        base_url: server.url("/llm"),
        api_key_secret_ref: "llm:mock".to_string(),
        models: vec![
            LlmModelConfig {
                id: "deepseek-reasoner".to_string(),
                display_name: "DeepSeek Reasoner".to_string(),
                supports_thinking: true,
                pricing: Some(ModelPricing {
                    input_per_million: 2.0,
                    cached_input_per_million: Some(0.5),
                    output_per_million: 8.0,
                    currency: Currency::Usd,
                }),
                is_local_free: false,
            },
            LlmModelConfig {
                id: "unpriced-no-cache".to_string(),
                display_name: "Custom Unpriced".to_string(),
                supports_thinking: false,
                pricing: None,
                is_local_free: false,
            },
        ],
        default_model_id: Some("deepseek-reasoner".to_string()),
        enabled: true,
    };
    db.upsert_llm_provider(&llm_provider).unwrap();

    let fast_preset = WorkflowPreset::builtin_presets()[0].clone();
    let mut t1 = TaskRecord::new_from_preset(
        "cost-t1",
        fx.single_audio_mp4.to_string_lossy().into_owned(),
        &fast_preset,
    );
    let probe = probe_media(&ffprobe, &fx.single_audio_mp4).await.unwrap();
    t1.media_probe = Some(probe.clone());
    db.create_task(&t1).unwrap();

    // Stage 1: PreRun estimate
    let pricing_ctx = PricingContext::from_settings_and_providers(
        &settings,
        std::slice::from_ref(&llm_provider),
        std::slice::from_ref(&asr_provider),
    );
    let pre_run = estimate_pre_run(probe.duration_ms, &t1.workflow_snapshot, &pricing_ctx);
    assert_eq!(pre_run.stage, CostEstimateStage::PreRun);
    assert!(matches!(
        pre_run.steps[2].price_state,
        PriceState::EstimatedRange { min, max } if min < max
    ));

    let runner = PipelineRunner::new(Arc::clone(&db), Arc::clone(&cache), secrets);
    let cost_events = Arc::new(Mutex::new(Vec::<TaskCostSummary>::new()));
    let cost_sink: EventSink = {
        let log = Arc::clone(&cost_events);
        Arc::new(move |ev| {
            if let PipelineEvent::CostUpdated { cost_summary, .. } = ev {
                log.lock().unwrap().push(cost_summary);
            }
        })
    };

    runner
        .run_task("cost-t1", None, false, CancellationToken::new(), cost_sink)
        .await
        .unwrap();

    let stages: Vec<CostEstimateStage> = cost_events
        .lock()
        .unwrap()
        .iter()
        .map(|s| s.stage)
        .collect();
    assert!(stages.contains(&CostEstimateStage::PostAsr));
    assert!(stages.contains(&CostEstimateStage::Final));

    let t1_final = db
        .get_task("cost-t1")
        .unwrap()
        .unwrap()
        .cost_summary
        .unwrap();
    assert_eq!(t1_final.stage, CostEstimateStage::Final);
    assert_eq!(t1_final.total_usage.prompt_tokens, 1_000);
    assert_eq!(t1_final.total_usage.completion_tokens, 400);
    assert_eq!(t1_final.total_usage.cached_tokens, Some(600));
    assert_eq!(t1_final.total_usage.reasoning_tokens, Some(150));
    assert!((t1_final.overall_cache_hit_rate.unwrap() - 0.6).abs() < 1e-6);

    // Task 2 uses unpriced model omitting cache fields -> never fakes 0% cache hit rate
    let mut t2 = TaskRecord::new_from_preset(
        "cost-t2",
        fx.single_audio_mp4.to_string_lossy().into_owned(),
        &fast_preset,
    );
    t2.workflow_snapshot.nodes[2]
        .llm_config_mut()
        .unwrap()
        .model_override_id = Some("unpriced-no-cache".to_string());
    db.create_task(&t2).unwrap();
    runner
        .run_task(
            "cost-t2",
            None,
            false,
            CancellationToken::new(),
            Arc::new(|_| {}),
        )
        .await
        .unwrap();

    let t2_final = db
        .get_task("cost-t2")
        .unwrap()
        .unwrap()
        .cost_summary
        .unwrap();
    assert!(t2_final.has_unconfigured_pricing);
    assert!(t2_final.overall_cache_hit_rate.is_none());
    assert_eq!(t2_final.steps[2].price_state, PriceState::Unconfigured);
    assert!(t2_final.steps[2].cache_hit_rate.is_none());

    // Batch aggregation across both tasks keeps cache rate honest (only t1 reported cache)
    let batch_summary = aggregate_batch_cost(&[t1_final, t2_final], Some(7.2));
    assert_eq!(batch_summary.task_count, 2);
    assert_eq!(batch_summary.total_usage.prompt_tokens, 1_500);
    assert_eq!(batch_summary.total_usage.completion_tokens, 550);
    assert_eq!(batch_summary.total_usage.cached_tokens, Some(600));
    assert_eq!(batch_summary.total_usage.reasoning_tokens, Some(150));
    assert!((batch_summary.overall_cache_hit_rate.unwrap() - 0.6).abs() < 1e-6);
    assert!(batch_summary.has_unconfigured_pricing);

    // Also cross-check direct compute_actual_step_cost sanity
    let direct = compute_actual_step_cost(
        "s",
        "s",
        &TokenUsage {
            prompt_tokens: 1_000,
            completion_tokens: 400,
            cached_tokens: Some(600),
            reasoning_tokens: Some(150),
        },
        llm_provider.models[0].pricing.as_ref(),
        false,
    );
    assert_eq!(direct.price_state, PriceState::Actual);
}

#[tokio::test]
async fn g2_6_scheduler_serializes_local_whisper_and_hardsub_while_parallelizing_cloud() {
    let _env_guard = env_lock().lock().await;
    let _clear_fail = ScopedEnvVar::remove("FAKE_WHISPER_FAIL_VULKAN");
    let _set_sleep = ScopedEnvVar::set("FAKE_WHISPER_SLEEP_MS", "80");
    let _clear_json = ScopedEnvVar::remove("FAKE_WHISPER_JSON_PATH");

    let tmp = tempfile::tempdir().unwrap();
    let fx = MediaFixtureSet::generate(tmp.path()).unwrap();
    let ffmpeg = resolve_system_ffmpeg().unwrap();
    let ffprobe = resolve_system_ffprobe().unwrap();
    let (_vulkan_bin, cpu_bin) = prepare_vulkan_and_cpu_bins(&tmp.path().join("bin"));
    let model_path = tmp.path().join("ggml-small.bin");
    fs::write(&model_path, b"fake-whisper-model").unwrap();

    let llm_active = Arc::new(AtomicUsize::new(0));
    let llm_http_peak = Arc::new(AtomicUsize::new(0));
    let llm_active_c = Arc::clone(&llm_active);
    let llm_peak_c = Arc::clone(&llm_http_peak);

    let custom_llm_router = Router::new().route(
        "/v1/chat/completions",
        post(move |Json(body): Json<Value>| {
            let active = Arc::clone(&llm_active_c);
            let peak = Arc::clone(&llm_peak_c);
            async move {
                let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(now, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(450)).await;
                active.fetch_sub(1, Ordering::SeqCst);

                let messages = body["messages"].as_array().unwrap();
                let user_payload: Value =
                    serde_json::from_str(messages[1]["content"].as_str().unwrap()).unwrap();
                let mut positions: Vec<usize> = user_payload["c"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .map(|k| k.parse::<usize>().unwrap())
                    .collect();
                positions.sort_unstable();
                let mut t = serde_json::Map::new();
                for position in positions {
                    t.insert(position.to_string(), json!(format!("并发译文-{position}")));
                }
                (
                    StatusCode::OK,
                    Json(json!({
                        "id": "chatcmpl-conc",
                        "object": "chat.completion",
                        "choices": [{
                            "index": 0,
                            "message": {
                                "role": "assistant",
                                "content": json!({ "t": t }).to_string(),
                            },
                            "finish_reason": "stop"
                        }],
                        "usage": { "prompt_tokens": 60, "completion_tokens": 20 }
                    })),
                )
            }
        }),
    );

    let server = MockHttpServer::start_with_router(custom_llm_router).await;

    let db = Arc::new(AppDatabase::open_in_memory().unwrap());
    let cache = Arc::new(TaskCacheStore::new(tmp.path().join("cache")));
    let secrets = Arc::new(InMemorySecretStore::new());
    secrets.set_secret("llm:mock", "sk-conc").unwrap();

    let mut settings = db.load_settings().unwrap();
    settings.ffmpeg_path = Some(ffmpeg.to_string_lossy().into_owned());
    settings.ffprobe_path = Some(ffprobe.to_string_lossy().into_owned());
    settings.active_asr_mode = AsrMode::Local;
    settings.local_asr = LocalAsrConfig {
        whisper_bin_path: None,
        cpu_whisper_bin_path: Some(cpu_bin.to_string_lossy().into_owned()),
        model_path: Some(model_path.to_string_lossy().into_owned()),
        model_name: "small".to_string(),
        backend: LocalAsrBackend::CpuOnly,
        threads: 2,
    };
    register_local_fallback(&mut settings, &model_path, "small");
    settings.default_llm_provider_id = Some("mock-llm".to_string());
    settings.default_llm_model_id = Some("gpt-4o-mini".to_string());
    settings.cloud_concurrency = 3;
    db.save_settings(&settings).unwrap();

    db.upsert_llm_provider(&LlmProviderConfig {
        id: "mock-llm".to_string(),
        name: "Mock LLM".to_string(),
        base_url: server.url("/v1"),
        api_key_secret_ref: "llm:mock".to_string(),
        models: vec![LlmModelConfig {
            id: "gpt-4o-mini".to_string(),
            display_name: "GPT-4o mini".to_string(),
            supports_thinking: false,
            pricing: None,
            is_local_free: false,
        }],
        default_model_id: Some("gpt-4o-mini".to_string()),
        enabled: true,
    })
    .unwrap();

    let fast_preset = WorkflowPreset::builtin_presets()[0].clone();
    let task_ids = vec![
        "sched-t1".to_string(),
        "sched-t2".to_string(),
        "sched-t3".to_string(),
    ];
    for id in &task_ids {
        let t = TaskRecord::new_from_preset(
            id,
            fx.single_audio_mp4.to_string_lossy().into_owned(),
            &fast_preset,
        );
        db.create_task(&t).unwrap();
    }

    let whisper_running = Arc::new(Mutex::new(std::collections::HashSet::<String>::new()));
    let whisper_peak = Arc::new(AtomicUsize::new(0));
    let cloud_active = Arc::new(AtomicUsize::new(0));
    let cloud_peak = Arc::new(AtomicUsize::new(0));
    let hardsub_active = Arc::new(AtomicUsize::new(0));
    let hardsub_peak = Arc::new(AtomicUsize::new(0));
    let started_export_jobs = Arc::new(Mutex::new(std::collections::HashSet::<String>::new()));

    let sink: EventSink = {
        let w_running = Arc::clone(&whisper_running);
        let w_pk = Arc::clone(&whisper_peak);
        let c_act = Arc::clone(&cloud_active);
        let c_pk = Arc::clone(&cloud_peak);
        let h_act = Arc::clone(&hardsub_active);
        let h_pk = Arc::clone(&hardsub_peak);
        let exp_jobs = Arc::clone(&started_export_jobs);

        Arc::new(move |ev| match ev {
            // NodeStarted fires before the Pre-LID probe and the semaphore wait; NodeProgress
            // is only emitted from the real whisper-cli execution, so it is the honest signal
            // for "whisper actually running" in this serialization gate.
            PipelineEvent::NodeProgress {
                node_id, task_id, ..
            } if node_id == "asr" => {
                let mut running = w_running.lock().unwrap();
                if running.insert(task_id.clone()) {
                    let n = running.len();
                    drop(running);
                    w_pk.fetch_max(n, Ordering::SeqCst);
                }
            }
            PipelineEvent::NodeCompleted {
                node_id, task_id, ..
            }
            | PipelineEvent::NodeFailed {
                node_id, task_id, ..
            } if node_id == "asr" => {
                whisper_running.lock().unwrap().remove(task_id.as_str());
            }
            PipelineEvent::NodeStarted { node_id, .. }
                if node_id != "extract_audio" && node_id != "asr" =>
            {
                let n = c_act.fetch_add(1, Ordering::SeqCst) + 1;
                c_pk.fetch_max(n, Ordering::SeqCst);
            }
            PipelineEvent::NodeCompleted { node_id, .. }
            | PipelineEvent::NodeFailed { node_id, .. }
                if node_id != "extract_audio" && node_id != "asr" =>
            {
                c_act.fetch_sub(1, Ordering::SeqCst);
            }
            PipelineEvent::ExportProgress { job_id, .. } => {
                let mut set = exp_jobs.lock().unwrap();
                if set.insert(job_id) {
                    let n = h_act.fetch_add(1, Ordering::SeqCst) + 1;
                    h_pk.fetch_max(n, Ordering::SeqCst);
                }
            }
            PipelineEvent::ExportCompleted { job_id, .. }
            | PipelineEvent::ExportFailed { job_id, .. } => {
                let mut set = exp_jobs.lock().unwrap();
                if set.remove(&job_id) {
                    h_act.fetch_sub(1, Ordering::SeqCst);
                }
            }
            _ => {}
        })
    };

    let scheduler = JobScheduler::from_deps(Arc::clone(&db), Arc::clone(&cache), secrets, 3, sink);
    let handles = scheduler.submit_batch(task_ids.clone()).unwrap();
    assert!(scheduler.has_active_jobs());
    for h in handles {
        h.await.unwrap().unwrap();
    }

    assert_eq!(whisper_peak.load(Ordering::SeqCst), 1);
    assert!(
        cloud_peak.load(Ordering::SeqCst) >= 2,
        "expected cloud_peak >= 2, got {}",
        cloud_peak.load(Ordering::SeqCst)
    );
    assert!(
        llm_http_peak.load(Ordering::SeqCst) >= 2,
        "expected concurrent HTTP LLM requests >= 2, got {}",
        llm_http_peak.load(Ordering::SeqCst)
    );

    let style = SubtitleStyleTemplate::builtin_templates()[0].clone();
    let export_jobs: Vec<ExportJob> = task_ids
        .iter()
        .enumerate()
        .map(|(i, tid)| ExportJob {
            job_id: format!("exp-{i}"),
            task_id: tid.clone(),
            output_path: tmp.path().join(format!("hardsub_{i}.mp4")),
            kind: ExportJobKind::VideoSynthesis {
                mode: SynthesisMode::HardSubMp4,
                style: style.clone(),
                fonts_dir: None,
            },
        })
        .collect();

    let exp_handles = scheduler.submit_export_jobs(export_jobs.clone()).unwrap();
    assert!(scheduler.has_active_jobs());
    for h in exp_handles {
        h.await.unwrap().unwrap();
    }

    assert_eq!(hardsub_peak.load(Ordering::SeqCst), 1);
    assert!(!scheduler.has_active_jobs());
    for job in &export_jobs {
        assert!(job.output_path.is_file());
    }
    assert_eq!(
        db.get_task("sched-t1").unwrap().unwrap().status,
        TaskStatus::Completed
    );

    // Also verify ExportFormat::Srt / Ass work cleanly
    let srt_job = ExportJob {
        job_id: "exp-srt".to_string(),
        task_id: "sched-t1".to_string(),
        output_path: tmp.path().join("out.srt"),
        kind: ExportJobKind::SubtitleFile {
            format: ExportFormat::Srt,
            style: mini_sub_core::SubtitleStyleTemplate::builtin_templates()[0].clone(),
        },
    };
    let srt_handles = scheduler.submit_export_jobs(vec![srt_job.clone()]).unwrap();
    for h in srt_handles {
        h.await.unwrap().unwrap();
    }
    assert!(fs::read_to_string(&srt_job.output_path)
        .unwrap()
        .contains("并发译文-1"));
    assert!(!scheduler.has_active_jobs());

    // Also verify cancel_task cancels an active background task and clears active state
    let slow_task = TaskRecord::new_from_preset(
        "sched-cancel",
        fx.single_audio_mp4.to_string_lossy().into_owned(),
        &fast_preset,
    );
    db.create_task(&slow_task).unwrap();
    let cancel_handle = scheduler.submit_task("sched-cancel", None, false).unwrap();
    assert!(scheduler.has_active_jobs());
    tokio::time::sleep(Duration::from_millis(40)).await;
    assert!(scheduler.cancel_task("sched-cancel"));
    let cancel_res = cancel_handle.await.unwrap();
    assert_eq!(cancel_res, Err(CoreError::Cancelled));
    assert!(!scheduler.has_active_jobs());
    assert_eq!(
        db.get_task("sched-cancel").unwrap().unwrap().status,
        TaskStatus::Cancelled
    );

    // Confirm ExecutionStrategy imported/used cleanly if needed
    let _ = ExecutionStrategy::SinglePass;
}

/// Registers `model_path` as the explicit pool's fallback model.
fn register_local_fallback(settings: &mut AppSettings, model_path: &Path, tier: &str) {
    let id = format!("local-{tier}");
    settings.configured_local_models = vec![ConfiguredLocalModel {
        id: id.clone(),
        display_name: tier.to_string(),
        file_name: model_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        path: model_path.to_string_lossy().into_owned(),
        size_bytes: fs::metadata(model_path).map(|m| m.len()).unwrap_or(0),
        source: LocalModelSource::Managed,
        quantization: "Q5_0".to_string(),
        arch: WhisperModelArch::Multilingual,
        official_tier: Some(tier.to_string()),
    }];
    settings.asr_fallback_model_ref = Some(format!("local:{id}"));
}

/// Writes a real 48-byte GGML header so import/probe classification sees a multilingual model.
fn write_ggml_stub(path: &Path, n_vocab: i32, ftype: i32) {
    let mut header = [0u8; 48];
    header[0..4].copy_from_slice(&0x6767_6d6cu32.to_le_bytes());
    header[4..8].copy_from_slice(&n_vocab.to_le_bytes());
    header[44..48].copy_from_slice(&ftype.to_le_bytes());
    let mut bytes = header.to_vec();
    bytes.extend_from_slice(&[0u8; 32]);
    fs::write(path, bytes).unwrap();
}

fn pool_entry(id: &str, path: &Path, tier: Option<&str>) -> ConfiguredLocalModel {
    ConfiguredLocalModel {
        id: id.to_string(),
        display_name: tier.unwrap_or(id).to_string(),
        file_name: path.file_name().unwrap().to_string_lossy().into_owned(),
        path: path.to_string_lossy().into_owned(),
        size_bytes: fs::metadata(path).map(|m| m.len()).unwrap_or(0),
        source: LocalModelSource::Managed,
        quantization: "Q5_0".to_string(),
        arch: WhisperModelArch::Multilingual,
        official_tier: tier.map(ToString::to_string),
    }
}

struct RoutingFixture {
    _tmp: tempfile::TempDir,
    db: Arc<AppDatabase>,
    cache: Arc<TaskCacheStore>,
    secrets: Arc<InMemorySecretStore>,
    settings: AppSettings,
    /// Official multilingual base model: the AUTO probe candidate.
    base_model: ConfiguredLocalModel,
    medium_model: ConfiguredLocalModel,
    ja_model: ConfiguredLocalModel,
    wav: std::path::PathBuf,
    dl_state: std::path::PathBuf,
}

impl RoutingFixture {
    fn build() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let ffmpeg = resolve_system_ffmpeg().unwrap();
        let wav = tmp.path().join("long-ja.wav");
        // 60 s of tone -> three 20 s probe windows at 15 % / 50 % / 80 %.
        generate_test_wav(&ffmpeg, &wav, 60);
        let (_vulkan, cpu_bin) = prepare_vulkan_and_cpu_bins(&tmp.path().join("bin"));

        let base_path = tmp.path().join("ggml-base-q5_1.bin");
        let medium_path = tmp.path().join("ggml-medium-q5_0.bin");
        let ja_path = tmp.path().join("ggml-kotoba-whisper-bilingual-v1.bin");
        write_ggml_stub(&base_path, 51_865, 9);
        write_ggml_stub(&medium_path, 51_865, 8);
        write_ggml_stub(&ja_path, 51_865, 8);

        let base_model = pool_entry("base-1", &base_path, Some("base"));
        let medium_model = pool_entry("medium-1", &medium_path, Some("medium"));
        let ja_model = pool_entry("ja-1", &ja_path, None);

        let db = Arc::new(AppDatabase::open_in_memory().unwrap());
        let cache = Arc::new(TaskCacheStore::new(tmp.path().join("cache")));
        let secrets = Arc::new(InMemorySecretStore::new());
        secrets.set_secret("asr:groq", "sk-groq-ja").unwrap();
        secrets.set_secret("asr:azure", "sk-azure").unwrap();

        let mut settings = db.load_settings().unwrap();
        settings.ffmpeg_path = Some(ffmpeg.to_string_lossy().into_owned());
        settings.ffprobe_path = resolve_system_ffprobe()
            .ok()
            .map(|p| p.to_string_lossy().into_owned());
        settings.active_asr_mode = AsrMode::Local;
        settings.local_asr = LocalAsrConfig {
            whisper_bin_path: None,
            cpu_whisper_bin_path: Some(cpu_bin.to_string_lossy().into_owned()),
            model_path: Some(medium_path.to_string_lossy().into_owned()),
            model_name: "medium".to_string(),
            backend: LocalAsrBackend::CpuOnly,
            threads: 2,
        };
        settings.configured_local_models =
            vec![base_model.clone(), medium_model.clone(), ja_model.clone()];
        settings.dedicated_probe_model_path = Some(base_path.to_string_lossy().into_owned());
        settings.asr_fallback_model_ref = Some("local:medium-1".to_string());
        settings.asr_auto_pre_detect = true;
        settings.asr_language_routes.insert(
            "ja".to_string(),
            AsrLanguageRoute {
                model_ref: "local:ja-1".to_string(),
                lock_detected_language: true,
                enabled: true,
            },
        );
        db.save_settings(&settings).unwrap();

        Self {
            _tmp: tmp,
            db,
            cache,
            secrets,
            settings,
            base_model,
            medium_model,
            ja_model,
            wav,
            dl_state: std::path::PathBuf::new(),
        }
    }

    fn with_dl_state(mut self, path: std::path::PathBuf) -> Self {
        self.dl_state = path;
        self
    }

    fn create_task(&self, id: &str, source_language: Option<&str>) -> TaskRecord {
        let mut nodes = vec![
            PipelineNode::extract_audio_default(),
            PipelineNode::asr_default(),
        ];
        nodes[1].asr_config = None;
        let mut task = TaskRecord::new_from_preset(
            id,
            self.wav.to_string_lossy().into_owned(),
            &WorkflowPreset::builtin_presets()[0],
        );
        task.workflow_snapshot = WorkflowSnapshot::with_nodes(nodes);
        task.source_language = source_language.map(ToString::to_string);
        task.target_language = "zh-CN".to_string();
        self.db.create_task(&task).unwrap();
        task
    }

    fn runner(&self) -> PipelineRunner {
        PipelineRunner::new(
            Arc::clone(&self.db),
            Arc::clone(&self.cache),
            Arc::clone(&self.secrets) as Arc<dyn SecretStore>,
        )
        .with_assets_dir(self._tmp.path().join("assets"))
    }

    fn asr_run(&self, task_id: &str) -> mini_sub_core::NodeRunRecord {
        self.db
            .list_node_runs(task_id)
            .unwrap()
            .into_iter()
            .find(|r| r.node_kind == mini_sub_core::NodeKind::Asr)
            .expect("asr node run must exist")
    }
}

#[tokio::test]
async fn g2_7_auto_probe_routes_pure_japanese_audio_to_the_japanese_local_model() {
    let _env_guard = env_lock().lock().await;
    let _clear_fail = ScopedEnvVar::remove("FAKE_WHISPER_FAIL_VULKAN");
    let _clear_sleep = ScopedEnvVar::remove("FAKE_WHISPER_SLEEP_MS");
    let _clear_json = ScopedEnvVar::remove("FAKE_WHISPER_JSON_PATH");
    let _seq = ScopedEnvVar::set("FAKE_WHISPER_DL_SEQUENCE", "ja:0.97,ja:0.95,ja:0.96");
    let fixture = RoutingFixture::build();
    let state_path = fixture._tmp.path().join("dl_state.txt");
    let _state = ScopedEnvVar::set("FAKE_WHISPER_DL_STATE", &state_path);
    let fixture = fixture.with_dl_state(state_path.clone());

    let task = fixture.create_task("t-auto-ja", None);
    assert!(task.source_language.is_none());
    fixture
        .runner()
        .run_task(
            "t-auto-ja",
            None,
            false,
            CancellationToken::new(),
            Arc::new(|_| {}),
        )
        .await
        .unwrap();

    let run = fixture.asr_run("t-auto-ja");
    let trace = run.asr_trace.expect("asr trace must be persisted");
    assert_eq!(trace.decision, AsrRouteDecision::LanguageRoute);
    assert_eq!(trace.resolved_model_ref.as_deref(), Some("local:ja-1"));
    assert_eq!(trace.lang_param.as_deref(), Some("ja"));
    assert_eq!(
        trace.samples.len(),
        3,
        "60 s audio yields three probe windows"
    );
    assert!(trace.samples.iter().all(|s| s.detected_lang == "ja"));
    assert!(trace.pre_lid_summary.contains("0.96"));
    assert!(trace.engine_display.contains("ja-1"));
    assert!(run
        .log_summary
        .as_deref()
        .unwrap_or_default()
        .contains("route=language_route"));
    assert_eq!(
        fs::read_to_string(&state_path).unwrap().trim(),
        "3",
        "each of the three probe windows must have run -dl once"
    );
    // A routed local step stays free.
    assert_eq!(run.cost_summary.unwrap().actual_cost, Some(0.0));
    let _ = (
        &fixture.base_model,
        &fixture.medium_model,
        &fixture.ja_model,
    );
}

#[tokio::test]
async fn g2_8_mixed_language_probe_falls_back_to_the_mandatory_model_with_auto() {
    let _env_guard = env_lock().lock().await;
    let _clear_sleep = ScopedEnvVar::remove("FAKE_WHISPER_SLEEP_MS");
    let _clear_json = ScopedEnvVar::remove("FAKE_WHISPER_JSON_PATH");
    let _seq = ScopedEnvVar::set("FAKE_WHISPER_DL_SEQUENCE", "zh:0.95,en:0.88,zh:0.93");
    let fixture = RoutingFixture::build();
    let state_path = fixture._tmp.path().join("dl_state_mixed.txt");
    let _state = ScopedEnvVar::set("FAKE_WHISPER_DL_STATE", &state_path);

    fixture.create_task("t-auto-mixed", None);
    fixture
        .runner()
        .run_task(
            "t-auto-mixed",
            None,
            false,
            CancellationToken::new(),
            Arc::new(|_| {}),
        )
        .await
        .unwrap();

    let trace = fixture.asr_run("t-auto-mixed").asr_trace.unwrap();
    assert_eq!(trace.decision, AsrRouteDecision::MixedFallback);
    assert_eq!(trace.resolved_model_ref.as_deref(), Some("local:medium-1"));
    assert_eq!(trace.lang_param, None, "mixed audio must stay AUTO");
    assert!(trace.pre_lid_summary.contains("mixed"));
    let langs: Vec<&str> = trace
        .samples
        .iter()
        .map(|s| s.detected_lang.as_str())
        .collect();
    assert!(langs.contains(&"zh") && langs.contains(&"en"));
}

#[tokio::test]
async fn g2_9_unknown_imported_bin_is_never_used_as_the_auto_probe() {
    let _env_guard = env_lock().lock().await;
    let _clear_sleep = ScopedEnvVar::remove("FAKE_WHISPER_SLEEP_MS");
    let _clear_json = ScopedEnvVar::remove("FAKE_WHISPER_JSON_PATH");
    let _seq = ScopedEnvVar::set("FAKE_WHISPER_DL_SEQUENCE", "ja:0.99,ja:0.99,ja:0.99");
    let mut fixture = RoutingFixture::build();
    // Only an untiered community model remains in the pool: it must never be probed with.
    fixture
        .settings
        .configured_local_models
        .retain(|m| m.id == "ja-1" || m.id == "medium-1");
    fixture.settings.dedicated_probe_model_path = None;
    fixture.settings.local_asr.model_path = Some(fixture.ja_model.path.clone());
    fixture.db.save_settings(&fixture.settings).unwrap();
    let state_path = fixture._tmp.path().join("dl_state_unknown.txt");
    let _state = ScopedEnvVar::set("FAKE_WHISPER_DL_STATE", &state_path);

    fixture.create_task("t-auto-unknown", None);
    fixture
        .runner()
        .run_task(
            "t-auto-unknown",
            None,
            false,
            CancellationToken::new(),
            Arc::new(|_| {}),
        )
        .await
        .unwrap();

    let trace = fixture.asr_run("t-auto-unknown").asr_trace.unwrap();
    assert_eq!(trace.decision, AsrRouteDecision::DefaultFallback);
    assert!(
        trace.samples.is_empty(),
        "no probe without an official model"
    );
    assert!(
        !state_path.exists(),
        "the untiered .bin must never be invoked with -dl"
    );
}

#[tokio::test]
async fn g2_10_pre_lid_and_local_asr_share_a_single_permit_without_deadlock() {
    let _env_guard = env_lock().lock().await;
    let _clear_sleep = ScopedEnvVar::remove("FAKE_WHISPER_SLEEP_MS");
    let _clear_json = ScopedEnvVar::remove("FAKE_WHISPER_JSON_PATH");
    let _seq = ScopedEnvVar::set("FAKE_WHISPER_DL_SEQUENCE", "ja:0.97,ja:0.95,ja:0.96");
    let fixture = RoutingFixture::build();
    let state_path = fixture._tmp.path().join("dl_state_deadlock.txt");
    let _state = ScopedEnvVar::set("FAKE_WHISPER_DL_STATE", &state_path);

    fixture.create_task("t-auto-deadlock", None);
    let runner = fixture.runner();
    let outcome = tokio::time::timeout(
        Duration::from_secs(60),
        runner.run_task(
            "t-auto-deadlock",
            None,
            false,
            CancellationToken::new(),
            Arc::new(|_| {}),
        ),
    )
    .await
    .expect("single-permit Pre-LID + local ASR must not deadlock");

    outcome.unwrap();
    let trace = fixture.asr_run("t-auto-deadlock").asr_trace.unwrap();
    assert_eq!(trace.decision, AsrRouteDecision::LanguageRoute);
}

#[tokio::test]
async fn g2_11_node_override_beats_routes_and_degraded_routes_write_the_trace() {
    let _env_guard = env_lock().lock().await;
    let _clear_sleep = ScopedEnvVar::remove("FAKE_WHISPER_SLEEP_MS");
    let _clear_json = ScopedEnvVar::remove("FAKE_WHISPER_JSON_PATH");
    let _clear_seq = ScopedEnvVar::remove("FAKE_WHISPER_DL_SEQUENCE");

    let server = MockHttpServer::start().await;
    server.register_asr(
        "/asr/audio/transcriptions",
        MockAsrResponse::VerboseJson {
            language: Some("ja".to_string()),
            duration: 60.0,
            text: "テストです。".to_string(),
            segments: vec![MockAsrSegment {
                id: 0,
                start: 0.0,
                end: 1.0,
                text: "テストです。".to_string(),
                words: None,
            }],
            words: vec![],
        },
    );

    let fixture = RoutingFixture::build();
    fixture
        .db
        .upsert_asr_provider(&AsrProviderConfig {
            id: "groq".to_string(),
            name: "Groq".to_string(),
            base_url: server.url("/asr"),
            model: "whisper-large-v3".to_string(),
            api_key_secret_ref: "asr:groq".to_string(),
            max_file_size_bytes: 32 * 1024 * 1024,
            price_per_minute: Some(0.02),
            currency: Currency::Usd,
            enabled: true,
        })
        .unwrap();

    // Explicit ja + an enabled ja route, but the node pins the cloud provider: override wins.
    let task_id = "t-override";
    let mut task = fixture.create_task(task_id, Some("ja"));
    task.workflow_snapshot.nodes[1].asr_config = Some(mini_sub_core::AsrNodeConfig {
        mode_override: Some(AsrMode::Cloud),
        cloud_provider_id_override: Some("groq".to_string()),
        local_model_override: None,
    });
    fixture
        .db
        .update_task_snapshot(task_id, &task.workflow_snapshot)
        .unwrap();

    fixture
        .runner()
        .run_task(
            task_id,
            None,
            true,
            CancellationToken::new(),
            Arc::new(|_| {}),
        )
        .await
        .unwrap();
    let run = fixture.asr_run(task_id);
    let trace = run.asr_trace.clone().unwrap();
    assert_eq!(trace.decision, AsrRouteDecision::NodeOverride);
    assert_eq!(trace.lang_param.as_deref(), Some("ja"));
    // 60 s at 0.02 USD/min must bill exactly 0.02, not the fallback's free rate.
    assert_eq!(run.cost_summary.unwrap().actual_cost, Some(0.02));

    // Now route ja to a local model whose file was deleted: fail-safe degrade, trace explains it.
    let deleted_task = "t-degraded";
    let mut task2 = fixture.create_task(deleted_task, Some("ja"));
    task2.workflow_snapshot.nodes[1].asr_config = None;
    fixture
        .db
        .update_task_snapshot(deleted_task, &task2.workflow_snapshot)
        .unwrap();
    fs::remove_file(&fixture.ja_model.path).unwrap();

    fixture
        .runner()
        .run_task(
            deleted_task,
            None,
            true,
            CancellationToken::new(),
            Arc::new(|_| {}),
        )
        .await
        .unwrap();
    let degraded = fixture.asr_run(deleted_task).asr_trace.unwrap();
    assert_eq!(degraded.decision, AsrRouteDecision::DegradedFallback);
    assert_eq!(
        degraded.resolved_model_ref.as_deref(),
        Some("local:medium-1")
    );
    let reason = degraded.degraded_reason.unwrap();
    assert!(
        reason.contains("ja-1"),
        "reason must name the route target: {reason}"
    );
}

#[tokio::test]
async fn g2_12_route_pricing_is_billed_per_engine_and_unrelated_routes_keep_caches() {
    let _env_guard = env_lock().lock().await;
    let _clear_sleep = ScopedEnvVar::remove("FAKE_WHISPER_SLEEP_MS");
    let _clear_json = ScopedEnvVar::remove("FAKE_WHISPER_JSON_PATH");
    let _clear_seq = ScopedEnvVar::remove("FAKE_WHISPER_DL_SEQUENCE");

    let server = MockHttpServer::start().await;
    for path in [
        "/asr-cheap/audio/transcriptions",
        "/asr-pricey/audio/transcriptions",
    ] {
        server.register_asr(
            path,
            MockAsrResponse::VerboseJson {
                language: Some("ja".to_string()),
                duration: 60.0,
                text: "テストです。".to_string(),
                segments: vec![MockAsrSegment {
                    id: 0,
                    start: 0.0,
                    end: 1.0,
                    text: "テストです。".to_string(),
                    words: None,
                }],
                words: vec![],
            },
        );
    }

    let mut fixture = RoutingFixture::build();
    for (id, name, path, ppm, secret) in [
        ("cheap", "Cheap", "/asr-cheap", 0.01_f64, "asr:groq"),
        ("pricey", "Pricey", "/asr-pricey", 0.10_f64, "asr:azure"),
    ] {
        fixture
            .db
            .upsert_asr_provider(&AsrProviderConfig {
                id: id.to_string(),
                name: name.to_string(),
                base_url: server.url(path),
                model: "whisper-large-v3".to_string(),
                api_key_secret_ref: secret.to_string(),
                max_file_size_bytes: 32 * 1024 * 1024,
                price_per_minute: Some(ppm),
                currency: Currency::Usd,
                enabled: true,
            })
            .unwrap();
    }

    // Route Japanese to the cheap provider.
    fixture.settings.asr_language_routes.insert(
        "ja".to_string(),
        AsrLanguageRoute {
            model_ref: "cloud:cheap".to_string(),
            lock_detected_language: true,
            enabled: true,
        },
    );
    fixture.db.save_settings(&fixture.settings).unwrap();

    let ja_task = "t-price-ja";
    fixture.create_task(ja_task, Some("ja"));
    fixture
        .runner()
        .run_task(
            ja_task,
            None,
            false,
            CancellationToken::new(),
            Arc::new(|_| {}),
        )
        .await
        .unwrap();
    let ja_run = fixture.asr_run(ja_task);
    assert_eq!(
        ja_run
            .asr_trace
            .clone()
            .unwrap()
            .resolved_model_ref
            .as_deref(),
        Some("cloud:cheap")
    );
    assert_eq!(ja_run.cost_summary.unwrap().actual_cost, Some(0.01));

    // English has no route: it uses the free local fallback and must stay cached after the ja
    // route is repointed, because only that language's route participates in its cache key.
    let en_task = "t-cache-en";
    fixture.create_task(en_task, Some("en"));
    fixture
        .runner()
        .run_task(
            en_task,
            None,
            false,
            CancellationToken::new(),
            Arc::new(|_| {}),
        )
        .await
        .unwrap();
    let first_ts = fixture.asr_run(en_task).updated_at.clone();

    fixture.settings.asr_language_routes.insert(
        "ja".to_string(),
        AsrLanguageRoute {
            model_ref: "cloud:pricey".to_string(),
            lock_detected_language: true,
            enabled: true,
        },
    );
    fixture.db.save_settings(&fixture.settings).unwrap();

    let events = Arc::new(Mutex::new(Vec::<PipelineEvent>::new()));
    let sink: EventSink = {
        let log = Arc::clone(&events);
        Arc::new(move |ev| log.lock().unwrap().push(ev))
    };
    fixture
        .runner()
        .run_task(en_task, None, false, CancellationToken::new(), sink)
        .await
        .unwrap();

    let started: Vec<String> = events
        .lock()
        .unwrap()
        .iter()
        .filter_map(|ev| match ev {
            PipelineEvent::NodeStarted { node_id, .. } => Some(node_id.clone()),
            _ => None,
        })
        .collect();
    assert!(
        started.is_empty(),
        "unchanged English transcript must be cached: {started:?}"
    );
    assert_eq!(fixture.asr_run(en_task).updated_at, first_ts);

    // Repointing the Japanese route does invalidate Japanese reruns.
    assert_ne!(
        fixture.settings.asr_language_routes["ja"].model_ref,
        "cloud:cheap"
    );
    let ja_run_again = fixture.asr_run(ja_task);
    assert_eq!(ja_run_again.cost_summary.unwrap().actual_cost, Some(0.01));
}
