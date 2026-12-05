mod support;

use axum::http::StatusCode;
use mini_sub_core::{
    build_dual_layer_messages, parse_and_validate_alignment, run_smart_split, CancellationToken,
    ChatMessage, CoreError, ExecutionStrategy, LlmClient, LlmNodeConfig, PipelineNode,
    SmartSplitOutcome, SubtitleCue, SubtitleDocument, TokenUsage, TransformIoMode, WordTimestamp,
};
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use support::mock_http::{
    compact_translation_response, patch_response, request_cues, MockHttpServer, MockLlmResponse,
    MockLlmUsage,
};

fn sample_six_cues() -> SubtitleDocument {
    SubtitleDocument {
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
    }
}

#[tokio::test]
async fn g2_3_llm_alignment_retries_and_splits_batches_without_shifting_timestamps() {
    let server = MockHttpServer::start().await;
    server.register_llm_handler("/align/chat/completions", |req| {
        let messages = req.body_json["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 2);
        let cues = request_cues(req);

        if cues.len() >= 4 {
            // Drop the last cue so the batch fails strict 1-to-1 alignment and must be bisected.
            let dropped = &cues[..cues.len() - 1];
            let content = format!(
                "```json\n{}\n```",
                compact_translation_response(dropped, |c| format!("Dropped-batch {}", c.position))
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
        "sk-align-test".to_string(),
        "gpt-4o-mini".to_string(),
        false,
        None,
    )
    .unwrap();

    let doc = sample_six_cues();
    let mut node = PipelineNode::default_translate().llm_config.unwrap();
    node.batch_size = 4;
    node.concurrency = 2;
    node.prompt_template = "Translate into {{target_lang}}. {{context}}".to_string();

    let progress = Arc::new(Mutex::new(Vec::<f32>::new()));
    let progress_cb = Arc::clone(&progress);
    let (out_doc, telemetry) = client
        .execute_transform_node(
            &doc,
            &node,
            Some("Rust = Rust"),
            "zh-CN",
            CancellationToken::new(),
            move |p| progress_cb.lock().unwrap().push(p),
        )
        .await
        .unwrap();

    assert_eq!(out_doc.cues.len(), doc.cues.len());
    for (orig, updated) in doc.cues.iter().zip(out_doc.cues.iter()) {
        assert_eq!(updated.id, orig.id);
        assert_eq!(updated.start_ms, orig.start_ms);
        assert_eq!(updated.end_ms, orig.end_ms);
        assert_eq!(updated.source_text, orig.source_text);
        assert_eq!(
            updated.target_text.as_deref(),
            Some(format!("译文-{}", orig.source_text).as_str())
        );
    }

    assert!(
        telemetry.retries >= 1,
        "expected split retry >= 1, got {}",
        telemetry.retries
    );
    assert!(
        telemetry.batches >= 3,
        "expected split sub-batches >= 3, got {}",
        telemetry.batches
    );
    assert!(telemetry.usage.prompt_tokens > 0);
    assert!(telemetry.usage.completion_tokens > 0);
    assert_eq!(*progress.lock().unwrap().last().unwrap(), 1.0);

    // Every recorded request must have an identical static messages[0] system prefix.
    let recorded = server.recorded_llm_requests("/align/chat/completions");
    assert!(recorded.len() >= 4);
    let first_sys = recorded[0].body_json["messages"][0]["content"]
        .as_str()
        .unwrap()
        .to_string();
    for req in &recorded {
        assert_eq!(
            req.body_json["messages"][0]["content"].as_str().unwrap(),
            first_sys
        );
    }
}

#[tokio::test]
async fn smart_split_remaps_word_timestamps_and_skips_when_words_missing() {
    let server = MockHttpServer::start().await;
    server.register_llm_handler("/split/chat/completions", |_req| MockLlmResponse::JsonContent {
        content: "```json\n{\"lines\":[\"Hello world, welcome to Rust\",\"let us build subtitles.\"]}\n```"
            .to_string(),
        usage: Some(MockLlmUsage {
            prompt_tokens: 90,
            completion_tokens: 25,
            openai_cached_tokens: Some(45),
            ..Default::default()
        }),
    });

    let client = LlmClient::new(
        server.url("/split"),
        "sk-split-test".to_string(),
        "gpt-4o-mini".to_string(),
        false,
        None,
    )
    .unwrap();

    let words = vec![
        WordTimestamp {
            word: "Hello".into(),
            start_ms: 1000,
            end_ms: 1400,
        },
        WordTimestamp {
            word: "world,".into(),
            start_ms: 1450,
            end_ms: 1900,
        },
        WordTimestamp {
            word: "welcome".into(),
            start_ms: 1950,
            end_ms: 2450,
        },
        WordTimestamp {
            word: "to".into(),
            start_ms: 2500,
            end_ms: 2700,
        },
        WordTimestamp {
            word: "Rust".into(),
            start_ms: 2750,
            end_ms: 3300,
        },
        WordTimestamp {
            word: "let".into(),
            start_ms: 3500,
            end_ms: 3800,
        },
        WordTimestamp {
            word: "us".into(),
            start_ms: 3850,
            end_ms: 4100,
        },
        WordTimestamp {
            word: "build".into(),
            start_ms: 4150,
            end_ms: 4650,
        },
        WordTimestamp {
            word: "subtitles.".into(),
            start_ms: 4700,
            end_ms: 5600,
        },
    ];
    let long_doc = SubtitleDocument {
        language: Some("en".to_string()),
        has_word_timestamps: true,
        cues: vec![SubtitleCue {
            id: 1,
            start_ms: 1000,
            end_ms: 5600,
            source_text: "Hello world, welcome to Rust let us build subtitles.".to_string(),
            target_text: None,
            words: Some(words),
        }],
    };

    let mut split_node = PipelineNode::smart_split_default().llm_config.unwrap();
    split_node.max_line_chars = Some(30);

    let (split_doc, outcome, telemetry) = run_smart_split(
        &long_doc,
        &split_node,
        &client,
        Some("Rust"),
        "zh-CN",
        None,
        CancellationToken::new(),
        |_| {},
    )
    .await
    .unwrap();

    assert_eq!(outcome, SmartSplitOutcome::Applied);
    assert!(telemetry.is_some());
    assert_eq!(split_doc.cues.len(), 2);
    assert!(split_doc.has_word_timestamps);

    assert_eq!(split_doc.cues[0].id, 1);
    assert_eq!(
        split_doc.cues[0].source_text,
        "Hello world, welcome to Rust"
    );
    assert_eq!(split_doc.cues[0].start_ms, 1000);
    assert_eq!(split_doc.cues[0].end_ms, 3300);
    assert_eq!(split_doc.cues[0].words.as_ref().unwrap().len(), 5);
    assert!(split_doc.cues[0].source_text.chars().count() <= 30);

    assert_eq!(split_doc.cues[1].id, 2);
    assert_eq!(split_doc.cues[1].source_text, "let us build subtitles.");
    assert_eq!(split_doc.cues[1].start_ms, 3500);
    assert_eq!(split_doc.cues[1].end_ms, 5600);
    assert_eq!(split_doc.cues[1].words.as_ref().unwrap().len(), 4);
    assert!(split_doc.cues[1].source_text.chars().count() <= 30);
    assert!(split_doc.cues[0].end_ms <= split_doc.cues[1].start_ms);

    let reqs_after_split = server
        .recorded_llm_requests("/split/chat/completions")
        .len();
    assert_eq!(reqs_after_split, 1);

    // Without word timestamps -> skip cleanly without calling LLM.
    let no_words_doc = SubtitleDocument {
        language: Some("en".to_string()),
        has_word_timestamps: false,
        cues: vec![SubtitleCue {
            id: 1,
            start_ms: 1000,
            end_ms: 4000,
            source_text: "Segment only subtitle.".to_string(),
            target_text: None,
            words: None,
        }],
    };
    let (skipped_doc, skipped_outcome, skipped_tel) = run_smart_split(
        &no_words_doc,
        &split_node,
        &client,
        None,
        "zh-CN",
        None,
        CancellationToken::new(),
        |_| {},
    )
    .await
    .unwrap();
    assert_eq!(skipped_outcome, SmartSplitOutcome::SkippedNoWordTimestamps);
    assert!(skipped_tel.is_none());
    assert_eq!(skipped_doc, no_words_doc);

    // Even if has_word_timestamps flag is true, missing per-cue words must still skip cleanly.
    let partial_words_doc = SubtitleDocument {
        language: Some("en".to_string()),
        has_word_timestamps: true,
        cues: no_words_doc.cues.clone(),
    };
    let (skipped2_doc, skipped2_outcome, skipped2_tel) = run_smart_split(
        &partial_words_doc,
        &split_node,
        &client,
        None,
        "zh-CN",
        None,
        CancellationToken::new(),
        |_| {},
    )
    .await
    .unwrap();
    assert_eq!(skipped2_outcome, SmartSplitOutcome::SkippedNoWordTimestamps);
    assert!(skipped2_tel.is_none());
    assert_eq!(skipped2_doc, partial_words_doc);

    assert_eq!(
        server
            .recorded_llm_requests("/split/chat/completions")
            .len(),
        reqs_after_split
    );
}

#[tokio::test]
async fn thinking_mode_disabled_by_default_and_usage_parses_openai_and_deepseek_cache_fields() {
    assert!(!LlmNodeConfig::default().thinking_enabled);
    assert!(
        !PipelineNode::smart_split_default()
            .llm_config()
            .unwrap()
            .thinking_enabled
    );
    assert!(
        !PipelineNode::default_proofread()
            .llm_config()
            .unwrap()
            .thinking_enabled
    );
    assert!(
        !PipelineNode::default_translate()
            .llm_config()
            .unwrap()
            .thinking_enabled
    );

    let server = MockHttpServer::start().await;
    server.register_llm_sequence(
        "/thinking/chat/completions",
        vec![
            MockLlmResponse::JsonContent {
                content: r#"{"items":[{"id":1,"text":"你好"}]}"#.to_string(),
                usage: Some(MockLlmUsage {
                    prompt_tokens: 1000,
                    completion_tokens: 200,
                    openai_cached_tokens: Some(800),
                    reasoning_tokens: Some(50),
                    ..Default::default()
                }),
            },
            MockLlmResponse::JsonContent {
                content: r#"{"items":[{"id":1,"text":"你好"}]}"#.to_string(),
                usage: Some(MockLlmUsage {
                    prompt_tokens: 900,
                    completion_tokens: 300,
                    deepseek_cache_hit_tokens: Some(650),
                    deepseek_cache_miss_tokens: Some(250),
                    reasoning_tokens: Some(180),
                    ..Default::default()
                }),
            },
        ],
    );

    let thinking_client = LlmClient::new(
        server.url("/thinking"),
        "sk-think-key".to_string(),
        "deepseek-reasoner".to_string(),
        true,
        None,
    )
    .unwrap();

    let messages = vec![
        ChatMessage {
            role: "system".to_string(),
            content: "Return JSON".to_string(),
        },
        ChatMessage {
            role: "user".to_string(),
            content: "Ping".to_string(),
        },
    ];

    // 1. Default thinking_enabled = false with supports_thinking_param = true -> explicit disable + OpenAI cache parse.
    let (_raw1, usage1) = thinking_client
        .chat_json(messages.clone(), 0.2, false, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(usage1.prompt_tokens, 1000);
    assert_eq!(usage1.completion_tokens, 200);
    assert_eq!(usage1.cached_tokens, Some(800));
    assert_eq!(usage1.reasoning_tokens, Some(50));

    // 2. Explicit thinking_enabled = true -> enabled + DeepSeek cache parse.
    let (_raw2, usage2) = thinking_client
        .chat_json(messages.clone(), 0.2, true, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(usage2.prompt_tokens, 900);
    assert_eq!(usage2.completion_tokens, 300);
    assert_eq!(usage2.cached_tokens, Some(650));
    assert_eq!(usage2.reasoning_tokens, Some(180));

    let think_reqs = server.recorded_llm_requests("/thinking/chat/completions");
    assert_eq!(think_reqs.len(), 2);
    assert_eq!(
        think_reqs[0].body_json["thinking"],
        json!({ "type": "disabled" })
    );
    assert_eq!(
        think_reqs[1].body_json["thinking"],
        json!({ "type": "enabled" })
    );

    // 3. supports_thinking_param = false -> omits thinking/reasoning params; omitted cache -> cached_tokens == None!
    server.register_llm(
        "/standard/chat/completions",
        MockLlmResponse::JsonContent {
            content: r#"{"items":[{"id":1,"text":"Hello"}]}"#.to_string(),
            usage: Some(MockLlmUsage {
                prompt_tokens: 120,
                completion_tokens: 40,
                openai_cached_tokens: None,
                deepseek_cache_hit_tokens: None,
                deepseek_cache_miss_tokens: None,
                reasoning_tokens: None,
            }),
        },
    );
    let std_client = LlmClient::new(
        server.url("/standard"),
        "sk-std-key".to_string(),
        "gpt-4o-mini".to_string(),
        false,
        None,
    )
    .unwrap();
    let (_raw3, usage3) = std_client
        .chat_json(messages, 0.3, false, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(
        usage3,
        TokenUsage {
            prompt_tokens: 120,
            completion_tokens: 40,
            cached_tokens: None,
            reasoning_tokens: None,
        }
    );
    let std_reqs = server.recorded_llm_requests("/standard/chat/completions");
    assert!(std_reqs[0].body_json.get("thinking").is_none());
    assert!(std_reqs[0].body_json.get("reasoning_effort").is_none());
}

#[tokio::test]
async fn two_pass_reflection_runs_draft_and_refine_accumulating_usage_and_redacts_api_key_on_error()
{
    let server = MockHttpServer::start().await;
    server.register_llm_handler("/reflect/chat/completions", |req| {
        let cues = request_cues(req);
        let is_refine = cues[0].second.is_some();

        if !is_refine {
            MockLlmResponse::JsonContent {
                content: compact_translation_response(&cues, |c| format!("草稿-{}", c.source)),
                usage: Some(MockLlmUsage {
                    prompt_tokens: 100,
                    completion_tokens: 40,
                    openai_cached_tokens: Some(50),
                    ..Default::default()
                }),
            }
        } else {
            for cue in &cues {
                assert_eq!(
                    cue.second.as_deref(),
                    Some(format!("草稿-{}", cue.source).as_str()),
                    "Pass 2 must receive the Pass 1 draft as the second tuple element"
                );
            }
            MockLlmResponse::JsonContent {
                content: patch_response(
                    cues.iter()
                        .map(|c| (c.position, format!("精修-{}", c.source))),
                ),
                usage: Some(MockLlmUsage {
                    prompt_tokens: 140,
                    completion_tokens: 60,
                    openai_cached_tokens: Some(90),
                    reasoning_tokens: Some(25),
                    ..Default::default()
                }),
            }
        }
    });

    let reflect_client = LlmClient::new(
        server.url("/reflect"),
        "sk-reflect-test".to_string(),
        "gpt-4o".to_string(),
        false,
        None,
    )
    .unwrap();

    let mut doc = sample_six_cues();
    doc.cues.truncate(4);
    let mut node = PipelineNode::default_reflection_translate()
        .llm_config
        .unwrap();
    node.batch_size = 2;
    node.concurrency = 2;

    let (refined_doc, telemetry) = reflect_client
        .execute_transform_node(
            &doc,
            &node,
            Some("Rust = Rust"),
            "zh-CN",
            CancellationToken::new(),
            |_| {},
        )
        .await
        .unwrap();

    assert_eq!(refined_doc.cues.len(), 4);
    for (orig, updated) in doc.cues.iter().zip(refined_doc.cues.iter()) {
        assert_eq!(updated.start_ms, orig.start_ms);
        assert_eq!(updated.end_ms, orig.end_ms);
        assert_eq!(
            updated.target_text.as_deref(),
            Some(format!("精修-{}", orig.source_text).as_str())
        );
    }
    assert_eq!(telemetry.batches, 4);
    assert_eq!(telemetry.retries, 0);
    assert_eq!(
        telemetry.usage,
        TokenUsage {
            prompt_tokens: 480,
            completion_tokens: 200,
            cached_tokens: Some(280),
            reasoning_tokens: Some(50),
        }
    );

    let reflect_reqs = server.recorded_llm_requests("/reflect/chat/completions");
    assert_eq!(reflect_reqs.len(), 4);
    assert_eq!(
        reflect_reqs[0].body_json["messages"][0], reflect_reqs[1].body_json["messages"][0],
        "Pass-1 system prefix must be byte-identical across batches"
    );
    assert_eq!(
        reflect_reqs[2].body_json["messages"][0], reflect_reqs[3].body_json["messages"][0],
        "Pass-2 system prefix must be byte-identical across batches"
    );

    // 429 transient retry succeeds.
    server.register_llm_sequence(
        "/retry/chat/completions",
        vec![
            MockLlmResponse::StatusError {
                status: StatusCode::TOO_MANY_REQUESTS,
                body: r#"{"error":{"message":"rate limited"}}"#.to_string(),
                retry_after_secs: Some(0),
            },
            MockLlmResponse::StatusError {
                status: StatusCode::SERVICE_UNAVAILABLE,
                body: "upstream overloaded".to_string(),
                retry_after_secs: None,
            },
            MockLlmResponse::JsonContent {
                content: r#"{"ok":true}"#.to_string(),
                usage: Some(MockLlmUsage {
                    prompt_tokens: 10,
                    completion_tokens: 5,
                    ..Default::default()
                }),
            },
        ],
    );
    let retry_client = LlmClient::new(
        server.url("/retry"),
        "sk-retry-test".to_string(),
        "gpt-4o-mini".to_string(),
        false,
        None,
    )
    .unwrap()
    .with_retry_base_delay(Duration::from_millis(10));
    retry_client
        .test_connectivity(CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(
        server
            .recorded_llm_requests("/retry/chat/completions")
            .len(),
        3
    );

    // API key & proxy secret redaction on upstream error.
    let secret_key = "custom-nonprefixed-secret-key-abc123";
    let bearer_leak = format!(
        "{{\"error\":{{\"message\":\"invalid Authorization: Bearer {secret_key} and sk-prefixed-secret-999\"}}}}"
    );
    server.register_llm(
        "/auth-fail/chat/completions",
        MockLlmResponse::StatusError {
            status: StatusCode::UNAUTHORIZED,
            body: bearer_leak,
            retry_after_secs: None,
        },
    );
    let err_client = LlmClient::new(
        server.url("/auth-fail"),
        secret_key.to_string(),
        "gpt-4o-mini".to_string(),
        false,
        None,
    )
    .unwrap();
    let err = err_client
        .test_connectivity(CancellationToken::new())
        .await
        .unwrap_err();
    let rendered = err.to_string();
    let debug_str = format!("{err:?}");
    let json_str = err.to_json_value().to_string();
    for text in [&rendered, &debug_str, &json_str] {
        assert!(!text.contains(secret_key), "leaked secret key: {text}");
        assert!(
            !text.contains("sk-prefixed-secret-999"),
            "leaked sk key: {text}"
        );
        assert!(text.contains("[REDACTED]"), "missing redaction: {text}");
    }

    // Cancellation during slow LLM request aborts cleanly.
    server.register_llm(
        "/slow/chat/completions",
        MockLlmResponse::Delayed {
            delay: Duration::from_secs(5),
            inner: Box::new(MockLlmResponse::JsonContent {
                content: r#"{"ok":true}"#.to_string(),
                usage: None,
            }),
        },
    );
    let slow_client = LlmClient::new(
        server.url("/slow"),
        "sk-slow-test".to_string(),
        "gpt-4o-mini".to_string(),
        false,
        None,
    )
    .unwrap();
    let cancel = CancellationToken::new();
    let cancel_trigger = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(60)).await;
        cancel_trigger.cancel();
    });
    let started = Instant::now();
    let cancel_err = slow_client.test_connectivity(cancel).await.unwrap_err();
    assert_eq!(cancel_err, CoreError::Cancelled);
    assert!(started.elapsed() < Duration::from_secs(2));

    // Also sanity-check public prompt + alignment exports directly from integration test.
    let node_cfg = LlmNodeConfig {
        io_mode: TransformIoMode::SourceToTarget,
        strategy: ExecutionStrategy::SinglePass,
        prompt_template: "Translate to {{target_lang}}. {{context}}".to_string(),
        ..Default::default()
    };
    let msgs = build_dual_layer_messages(&node_cfg, Some("Glossary"), "ja", &doc.cues[..2], &[]);
    assert_eq!(msgs[0].role, "system");
    assert!(!msgs[0].content.contains("{{"));
    let parsed = parse_and_validate_alignment(
        "```json\n{\"items\":[{\"id\":1,\"text\":\"A\"},{\"id\":2,\"text\":\"B\"}]}\n```",
        &[1, 2],
    )
    .unwrap();
    assert_eq!(parsed.get(&1).map(String::as_str), Some("A"));
}

fn five_word_doc() -> SubtitleDocument {
    let words = vec![
        WordTimestamp {
            word: "Hello".into(),
            start_ms: 1000,
            end_ms: 1400,
        },
        WordTimestamp {
            word: "world,".into(),
            start_ms: 1450,
            end_ms: 1900,
        },
        WordTimestamp {
            word: "welcome".into(),
            start_ms: 1950,
            end_ms: 2450,
        },
        WordTimestamp {
            word: "to".into(),
            start_ms: 2500,
            end_ms: 2700,
        },
        WordTimestamp {
            word: "Rust".into(),
            start_ms: 2750,
            end_ms: 3300,
        },
    ];
    SubtitleDocument {
        language: Some("en".to_string()),
        has_word_timestamps: true,
        cues: vec![SubtitleCue {
            id: 1,
            start_ms: 1000,
            end_ms: 3300,
            source_text: "Hello world, welcome to Rust".to_string(),
            target_text: None,
            words: Some(words),
        }],
    }
}

fn counts_response(content: &str) -> MockLlmResponse {
    MockLlmResponse::JsonContent {
        content: content.to_string(),
        usage: Some(MockLlmUsage {
            prompt_tokens: 120,
            completion_tokens: 8,
            ..Default::default()
        }),
    }
}

#[tokio::test]
async fn smart_split_requests_break_counts_only_and_retries_with_feedback() {
    let server = MockHttpServer::start().await;
    server.register_llm_sequence(
        "/counts/chat/completions",
        vec![
            counts_response(r#"{"counts":[1,1]}"#),
            counts_response(r#"{"counts":[3,2]}"#),
        ],
    );

    let client = LlmClient::new(
        server.url("/counts"),
        "sk-counts".to_string(),
        "gpt-4o-mini".to_string(),
        false,
        None,
    )
    .unwrap();

    let doc = five_word_doc();
    let mut node = PipelineNode::smart_split_default().llm_config.unwrap();
    node.max_line_chars = Some(20);

    let (out_doc, outcome, telemetry) = run_smart_split(
        &doc,
        &node,
        &client,
        None,
        "zh-CN",
        None,
        CancellationToken::new(),
        |_| {},
    )
    .await
    .unwrap();

    assert_eq!(outcome, SmartSplitOutcome::Applied);
    assert_eq!(out_doc.cues.len(), 2);
    assert_eq!(out_doc.cues[0].source_text, "Hello world, welcome");
    assert_eq!(out_doc.cues[0].start_ms, 1000);
    assert_eq!(out_doc.cues[0].end_ms, 2450);
    assert_eq!(out_doc.cues[1].source_text, "to Rust");
    assert_eq!(out_doc.cues[1].start_ms, 2500);
    assert_eq!(out_doc.cues[1].end_ms, 3300);

    let telemetry = telemetry.expect("expected split telemetry");
    assert!(telemetry.retries >= 1, "expected one corrective retry");

    let requests = server.recorded_llm_requests("/counts/chat/completions");
    assert_eq!(requests.len(), 2);

    let payload = requests[0].body_json["messages"][1]["content"]
        .as_str()
        .unwrap();
    assert!(payload.contains("\"token_count\":5"));
    assert!(payload.contains("\"stream\":\"Hello|world,|welcome|to|Rust\""));
    assert!(
        !payload.contains("transcript"),
        "duplicate transcript payload returned"
    );
    assert!(
        !payload.contains("\"words\""),
        "per-word JSON array returned"
    );
    assert!(!payload.contains("[Retry feedback]"));

    let retry_payload = requests[1].body_json["messages"][1]["content"]
        .as_str()
        .unwrap();
    assert!(retry_payload.contains("[Retry feedback]"));
    assert!(retry_payload.contains("summed to 2"));

    // The corrective hint must not touch the static prefix, otherwise prompt caching breaks.
    assert_eq!(
        requests[0].body_json["messages"][0]["content"],
        requests[1].body_json["messages"][0]["content"]
    );
}

#[tokio::test]
async fn smart_split_reuses_batch_cache_and_skips_llm_on_rerun() {
    let server = MockHttpServer::start().await;
    server.register_llm(
        "/cache/chat/completions",
        counts_response(r#"{"counts":[2,3]}"#),
    );

    let client = LlmClient::new(
        server.url("/cache"),
        "sk-cache".to_string(),
        "gpt-4o-mini".to_string(),
        false,
        None,
    )
    .unwrap();
    let doc = five_word_doc();
    let mut node = PipelineNode::smart_split_default().llm_config.unwrap();
    node.max_line_chars = Some(20);
    let cache_dir = tempfile::tempdir().unwrap();

    let (first, _, first_tel) = run_smart_split(
        &doc,
        &node,
        &client,
        None,
        "zh-CN",
        Some(cache_dir.path()),
        CancellationToken::new(),
        |_| {},
    )
    .await
    .unwrap();
    assert_eq!(first.cues.len(), 2);
    assert!(first_tel.unwrap().usage.prompt_tokens > 0);
    assert_eq!(
        server
            .recorded_llm_requests("/cache/chat/completions")
            .len(),
        1
    );

    let (second, _, second_tel) = run_smart_split(
        &doc,
        &node,
        &client,
        None,
        "zh-CN",
        Some(cache_dir.path()),
        CancellationToken::new(),
        |_| {},
    )
    .await
    .unwrap();

    assert_eq!(first, second);
    let second_tel = second_tel.expect("cached run still reports telemetry");
    assert_eq!(second_tel.usage.prompt_tokens, 0);
    assert_eq!(
        server
            .recorded_llm_requests("/cache/chat/completions")
            .len(),
        1,
        "cached run must not call the LLM again"
    );
}

#[tokio::test]
async fn deepseek_gateway_downgrades_unsupported_thinking_field_once() {
    let server = MockHttpServer::start().await;
    server.register_llm_sequence(
        "/ds/chat/completions",
        vec![
            MockLlmResponse::StatusError {
                status: StatusCode::BAD_REQUEST,
                body: r#"{"error":{"message":"Unrecognized request argument supplied: thinking"}}"#
                    .to_string(),
                retry_after_secs: None,
            },
            MockLlmResponse::JsonContent {
                content: r#"{"ok":true}"#.to_string(),
                usage: Some(MockLlmUsage {
                    prompt_tokens: 30,
                    completion_tokens: 4,
                    ..Default::default()
                }),
            },
        ],
    );

    let client = LlmClient::new(
        server.url("/ds"),
        "sk-ds".to_string(),
        "deepseek-flash".to_string(),
        false,
        None,
    )
    .unwrap();
    let (content, _usage) = client
        .chat_json(
            vec![ChatMessage {
                role: "user".to_string(),
                content: "hi".to_string(),
            }],
            0.1,
            false,
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(content, r#"{"ok":true}"#);

    let requests = server.recorded_llm_requests("/ds/chat/completions");
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].body_json["thinking"]["type"], "disabled");
    assert!(
        requests[1].body_json.get("thinking").is_none(),
        "rejected thinking field must be dropped on retry"
    );
}

fn five_cue_doc() -> SubtitleDocument {
    SubtitleDocument {
        language: Some("en".to_string()),
        has_word_timestamps: false,
        cues: (1..=5)
            .map(|i| SubtitleCue {
                id: i,
                start_ms: (i as u64 - 1) * 2_000,
                end_ms: (i as u64) * 2_000,
                source_text: format!("Line {i} of the transcript."),
                target_text: None,
                words: None,
            })
            .collect(),
    }
}

#[tokio::test]
async fn proofread_patch_output_only_rewrites_the_returned_cues() {
    let server = MockHttpServer::start().await;
    server.register_llm_sequence(
        "/proof/chat/completions",
        vec![
            // Only cue 2 is corrected; the rest must survive untouched.
            MockLlmResponse::JsonContent {
                content: patch_response([(2usize, "Line 2 of the transcript, fixed.".to_string())]),
                usage: Some(MockLlmUsage {
                    prompt_tokens: 100,
                    completion_tokens: 12,
                    ..Default::default()
                }),
            },
            // Nothing to fix at all: an empty patch must not trigger a retry.
            MockLlmResponse::JsonContent {
                content: patch_response([]),
                usage: Some(MockLlmUsage {
                    prompt_tokens: 90,
                    completion_tokens: 6,
                    ..Default::default()
                }),
            },
        ],
    );

    let client = LlmClient::new(
        server.url("/proof"),
        "sk-proof".to_string(),
        "gpt-4o-mini".to_string(),
        false,
        None,
    )
    .unwrap();

    let doc = five_cue_doc();
    let mut node = PipelineNode::default_proofread().llm_config.unwrap();
    node.batch_size = 5;
    node.concurrency = 1;

    let (out_doc, telemetry) = client
        .execute_transform_node(&doc, &node, None, "zh-CN", CancellationToken::new(), |_| {})
        .await
        .unwrap();

    assert_eq!(
        out_doc.cues[1].source_text,
        "Line 2 of the transcript, fixed."
    );
    assert_eq!(out_doc.cues[0].source_text, "Line 1 of the transcript.");
    assert_eq!(out_doc.cues[4].source_text, "Line 5 of the transcript.");
    assert_eq!(telemetry.retries, 0);
    assert_eq!(telemetry.batches, 1);

    let source_changed = |doc: &SubtitleDocument, orig: &SubtitleDocument| {
        doc.cues
            .iter()
            .zip(orig.cues.iter())
            .filter(|(new, old)| new.source_text != old.source_text)
            .count()
    };
    assert_eq!(source_changed(&out_doc, &doc), 1);

    let (empty_patch_doc, empty_telemetry) = client
        .execute_transform_node(&doc, &node, None, "zh-CN", CancellationToken::new(), |_| {})
        .await
        .unwrap();
    assert_eq!(source_changed(&empty_patch_doc, &doc), 0);
    assert_eq!(empty_telemetry.retries, 0);
    assert_eq!(empty_telemetry.batches, 1);
}

#[tokio::test]
async fn proofread_patch_translated_into_chinese_still_trips_the_language_guard() {
    let server = MockHttpServer::start().await;
    // Two attempts, both silently translated into Chinese: the batch must fail instead of being
    // written back into the source column.
    let translated = patch_response([
        (1usize, "第一行字幕内容".to_string()),
        (2usize, "第二行字幕内容".to_string()),
        (3usize, "第三行字幕内容".to_string()),
    ]);
    server.register_llm_sequence(
        "/drift/chat/completions",
        vec![
            MockLlmResponse::JsonContent {
                content: translated.clone(),
                usage: Some(MockLlmUsage {
                    prompt_tokens: 100,
                    completion_tokens: 30,
                    ..Default::default()
                }),
            },
            MockLlmResponse::JsonContent {
                content: translated,
                usage: Some(MockLlmUsage {
                    prompt_tokens: 100,
                    completion_tokens: 30,
                    ..Default::default()
                }),
            },
        ],
    );

    let client = LlmClient::new(
        server.url("/drift"),
        "sk-drift".to_string(),
        "gpt-4o-mini".to_string(),
        false,
        None,
    )
    .unwrap();

    let doc = SubtitleDocument {
        language: Some("en".to_string()),
        has_word_timestamps: false,
        cues: (1..=3)
            .map(|i| SubtitleCue {
                id: i,
                start_ms: (i as u64 - 1) * 2_000,
                end_ms: (i as u64) * 2_000,
                source_text: "This sentence is clearly long enough to trip the drift guard."
                    .to_string(),
                target_text: None,
                words: None,
            })
            .collect(),
    };
    let mut node = PipelineNode::default_proofread().llm_config.unwrap();
    node.batch_size = 3;
    node.concurrency = 1;

    let err = client
        .execute_transform_node(&doc, &node, None, "zh-CN", CancellationToken::new(), |_| {})
        .await
        .unwrap_err();
    assert!(
        matches!(err, CoreError::LlmAlignmentFailed(_)),
        "expected a language-drift alignment failure, got {err:?}"
    );

    let reqs = server.recorded_llm_requests("/drift/chat/completions");
    assert_eq!(reqs.len(), 2, "the guard must retry once before failing");
    assert!(reqs[1].body_json["messages"][1]["content"]
        .as_str()
        .unwrap()
        .contains("[Retry feedback]"));
}

#[tokio::test]
async fn warmup_sends_the_first_batch_alone_before_the_concurrent_rest() {
    let server = MockHttpServer::start().await;
    let arrivals: Arc<Mutex<Vec<Instant>>> = Arc::new(Mutex::new(Vec::new()));
    let arrivals_c = Arc::clone(&arrivals);

    server.register_llm_handler("/warm/chat/completions", move |req| {
        arrivals_c.lock().unwrap().push(Instant::now());
        let cues = request_cues(req);
        MockLlmResponse::Delayed {
            delay: Duration::from_millis(120),
            inner: Box::new(MockLlmResponse::JsonContent {
                content: compact_translation_response(&cues, |c| format!("译文-{}", c.source)),
                usage: Some(MockLlmUsage {
                    prompt_tokens: 400,
                    completion_tokens: 20,
                    openai_cached_tokens: Some(300),
                    ..Default::default()
                }),
            }),
        }
    });

    let client = LlmClient::new(
        server.url("/warm"),
        "sk-warm".to_string(),
        "gpt-4o-mini".to_string(),
        false,
        None,
    )
    .unwrap();

    let doc = SubtitleDocument {
        language: Some("en".to_string()),
        has_word_timestamps: false,
        cues: (1..=8)
            .map(|i| SubtitleCue {
                id: i,
                start_ms: (i as u64 - 1) * 2_000,
                end_ms: (i as u64) * 2_000,
                source_text: format!("Warm-up line {i} about Rust."),
                target_text: None,
                words: None,
            })
            .collect(),
    };
    let mut node = PipelineNode::default_translate().llm_config.unwrap();
    node.batch_size = 1;
    node.concurrency = 4;
    // A glossary-bearing prefix passes the cacheable-prefix floor and enables warm-up.
    let glossary = "Rust=Rust language. ".repeat(60);

    let (out_doc, telemetry) = client
        .execute_transform_node(
            &doc,
            &node,
            Some(&glossary),
            "zh-CN",
            CancellationToken::new(),
            |_| {},
        )
        .await
        .unwrap();

    assert_eq!(out_doc.cues.len(), 8);
    assert_eq!(telemetry.batches, 8);

    let times = arrivals.lock().unwrap().clone();
    assert_eq!(times.len(), 8);
    let gap = times[1].duration_since(times[0]);
    assert!(
        gap >= Duration::from_millis(80),
        "the second request must wait for the warm-up request to finish, gap={gap:?}"
    );
}

#[tokio::test]
async fn smart_split_emits_short_segments_locally_without_calling_the_llm() {
    let server = MockHttpServer::start().await;
    server.register_llm(
        "/local/chat/completions",
        counts_response(r#"{"counts":[1]}"#),
    );

    let client = LlmClient::new(
        server.url("/local"),
        "sk-local".to_string(),
        "gpt-4o-mini".to_string(),
        false,
        None,
    )
    .unwrap();

    // Two clean sentences separated by a 700 ms pause: both already fit one line.
    let words = vec![
        WordTimestamp {
            word: "Short".into(),
            start_ms: 0,
            end_ms: 200,
        },
        WordTimestamp {
            word: "line.".into(),
            start_ms: 250,
            end_ms: 600,
        },
        WordTimestamp {
            word: "Second".into(),
            start_ms: 1300,
            end_ms: 1600,
        },
        WordTimestamp {
            word: "line.".into(),
            start_ms: 1650,
            end_ms: 2000,
        },
    ];
    let doc = SubtitleDocument {
        language: Some("en".to_string()),
        has_word_timestamps: true,
        cues: vec![SubtitleCue {
            id: 1,
            start_ms: 0,
            end_ms: 2000,
            source_text: "Short line. Second line.".to_string(),
            target_text: None,
            words: Some(words),
        }],
    };
    let mut node = PipelineNode::smart_split_default().llm_config.unwrap();
    node.max_line_chars = Some(42);

    let (out_doc, outcome, telemetry) = run_smart_split(
        &doc,
        &node,
        &client,
        None,
        "zh-CN",
        None,
        CancellationToken::new(),
        |_| {},
    )
    .await
    .unwrap();

    assert_eq!(outcome, SmartSplitOutcome::Applied);
    assert_eq!(out_doc.cues.len(), 2);
    assert_eq!(out_doc.cues[0].source_text, "Short line.");
    assert_eq!(out_doc.cues[1].source_text, "Second line.");
    assert_eq!(out_doc.cues[1].id, 2);
    // Timestamps stay anchored to the ASR words, never to model output.
    assert_eq!(out_doc.cues[0].start_ms, 0);
    assert_eq!(out_doc.cues[0].end_ms, 600);
    assert_eq!(out_doc.cues[1].start_ms, 1300);
    assert_eq!(out_doc.cues[1].end_ms, 2000);

    let telemetry = telemetry.expect("local segmentation still reports telemetry");
    assert_eq!(telemetry.batches, 0);
    assert_eq!(telemetry.usage.prompt_tokens, 0);
    assert!(
        server
            .recorded_llm_requests("/local/chat/completions")
            .is_empty(),
        "purely local segmentation must not spend tokens"
    );
}

#[tokio::test]
async fn warmup_triggers_for_default_translate_without_glossary() {
    let server = MockHttpServer::start().await;
    let arrivals: Arc<Mutex<Vec<Instant>>> = Arc::new(Mutex::new(Vec::new()));
    let arrivals_c = Arc::clone(&arrivals);

    server.register_llm_handler("/warm-default/chat/completions", move |req| {
        arrivals_c.lock().unwrap().push(Instant::now());
        let cues = request_cues(req);
        MockLlmResponse::Delayed {
            delay: Duration::from_millis(120),
            inner: Box::new(MockLlmResponse::JsonContent {
                content: compact_translation_response(&cues, |c| format!("译文-{}", c.source)),
                usage: Some(MockLlmUsage {
                    prompt_tokens: 300,
                    completion_tokens: 20,
                    openai_cached_tokens: Some(180),
                    ..Default::default()
                }),
            }),
        }
    });

    let client = LlmClient::new(
        server.url("/warm-default"),
        "sk-warm-default".to_string(),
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
                start_ms: (i as u64 - 1) * 2_000,
                end_ms: (i as u64) * 2_000,
                source_text: format!("Plain line {i} without any glossary."),
                target_text: None,
                words: None,
            })
            .collect(),
    };
    let mut node = PipelineNode::default_translate().llm_config.unwrap();
    node.batch_size = 1;
    node.concurrency = 3;

    // No global_context at all: the built-in prefix alone must already clear the warm-up floor.
    let (out_doc, telemetry) = client
        .execute_transform_node(&doc, &node, None, "zh-CN", CancellationToken::new(), |_| {})
        .await
        .unwrap();

    assert_eq!(out_doc.cues.len(), 6);
    assert_eq!(telemetry.batches, 6);

    let times = arrivals.lock().unwrap().clone();
    assert_eq!(times.len(), 6);
    let gap = times[1].duration_since(times[0]);
    assert!(
        gap >= Duration::from_millis(80),
        "default translate prefix must warm up 6 batches even with no glossary, gap={gap:?}"
    );
}
