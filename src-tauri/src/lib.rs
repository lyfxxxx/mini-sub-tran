pub mod commands;
pub mod events;
pub mod state;

use mini_sub_core::EventSink;
use state::AppState;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager, RunEvent, WebviewWindowBuilder, WindowEvent, Wry,
};
use tauri_specta::{collect_commands, collect_events, Builder};

/// Builds the `tauri-specta` command & event registry for both runtime IPC and TS binding export.
pub fn build_specta_builder() -> Builder<Wry> {
    Builder::<Wry>::new()
        .commands(collect_commands![
            commands::tasks::probe_files,
            commands::tasks::estimate_task_cost,
            commands::tasks::create_tasks,
            commands::tasks::list_history,
            commands::tasks::get_task_detail,
            commands::tasks::get_step_detail,
            commands::tasks::update_task_snapshot,
            commands::tasks::pause_task,
            commands::tasks::rerun_from_step,
            commands::tasks::delete_task,
            commands::tasks::delete_tasks_batch,
            commands::proofread::get_proofread,
            commands::proofread::save_proofread,
            commands::proofread::evaluate_proofread_quality,
            commands::proofread::extract_preview_frame,
            commands::proofread::render_precise_preview,
            commands::proofread::export_subtitles,
            commands::proofread::queue_export_jobs,
            commands::config::list_workflow_presets,
            commands::config::save_workflow_preset,
            commands::config::delete_workflow_preset,
            commands::config::list_style_templates,
            commands::config::save_style_template,
            commands::config::list_providers,
            commands::config::save_provider,
            commands::config::test_provider_connection,
            commands::config::get_settings,
            commands::config::save_settings,
            commands::config::delete_provider,
            commands::config::get_exchange_rates,
            commands::config::refresh_exchange_rates,
            commands::assets::get_engine_status,
            commands::assets::reprobe_media_engines,
            commands::assets::list_downloadable_assets,
            commands::assets::download_asset,
            commands::assets::pause_asset_download,
            commands::assets::cancel_asset_download,
            commands::assets::test_network_connectivity,
            commands::assets::detect_network_region,
            commands::assets::import_local_asset,
            commands::assets::list_system_fonts,
            commands::assets::get_cache_stats,
            commands::assets::clear_cache,
            commands::asr_models::get_hardware_profile,
            commands::asr_models::refresh_remote_manifest,
            commands::asr_models::validate_storage_dir,
            commands::asr_models::update_storage_dir,
            commands::asr_models::inspect_ggml_model,
            commands::asr_models::import_local_whisper_model,
            commands::asr_models::download_custom_whisper_url,
            commands::asr_models::delete_configured_local_model,
            commands::asr_models::download_dedicated_probe,
            commands::asr_models::delete_dedicated_probe,
            commands::asr_models::reveal_in_file_manager,
        ])
        .events(collect_events![
            events::TaskProgressEvent,
            events::NodeStatusEvent,
            events::CostUpdatedEvent,
            events::ExportProgressEvent,
            events::DownloadProgressEvent,
        ])
}

/// Renders normalized LF TypeScript bindings with `number` BigInt export matching `serde_json`.
pub fn export_typescript_string() -> Result<String, specta_typescript::ExportError> {
    let raw = build_specta_builder().export_str(
        specta_typescript::Typescript::default()
            .bigint(specta_typescript::BigIntExportBehavior::Number),
    )?;
    Ok(normalize_line_endings(&raw))
}

fn normalize_line_endings(raw: &str) -> String {
    let mut normalized = raw.replace("\r\n", "\n");
    if !normalized.ends_with('\n') {
        normalized.push('\n');
    }
    normalized
}

fn show_or_recreate_main_window(app: &AppHandle) {
    if let Some(state) = app.try_state::<AppState>() {
        state.set_tray_sleep(false);
    }

    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        return;
    }

    let main_cfg = app
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == "main")
        .or_else(|| app.config().app.windows.first())
        .cloned();

    if let Some(win_cfg) = main_cfg {
        if let Ok(builder) = WebviewWindowBuilder::from_config(app, &win_cfg) {
            if let Ok(win) = builder.build() {
                let _ = win.show();
                let _ = win.set_focus();
            }
        }
    }
}

fn resolve_cache_root(app_cache_dir: Option<PathBuf>) -> PathBuf {
    app_cache_dir
        .unwrap_or_else(|| std::env::temp_dir().join("mini-sub-tran-cache"))
        .join("tasks")
}

/// Boots the Tauri 2 desktop shell, system tray lifecycle, and background `JobScheduler`.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let specta_builder = build_specta_builder();
    let invoke_handler = specta_builder.invoke_handler();

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_shell::init())
        .invoke_handler(invoke_handler)
        .setup(move |app| {
            let app_data_dir = app.path().app_data_dir()?;
            let cache_root = resolve_cache_root(app.path().app_cache_dir().ok());

            let handle = app.handle().clone();
            let emit: EventSink = Arc::new(move |ev| {
                events::forward_pipeline_event(&handle, ev);
            });
            let state = AppState::init(app_data_dir, cache_root, emit)?;
            app.manage(state);

            specta_builder.mount_events(app);

            let show_item = MenuItem::with_id(app, "show", "Show Window", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let tray_menu = Menu::with_items(app, &[&show_item, &quit_item])?;

            let mut tray_builder = TrayIconBuilder::with_id("main-tray")
                .menu(&tray_menu)
                .show_menu_on_left_click(false)
                .tooltip("mini-sub-tran")
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "show" => show_or_recreate_main_window(app),
                    "quit" => {
                        if let Some(state) = app.try_state::<AppState>() {
                            state.set_tray_sleep(false);
                        }
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_or_recreate_main_window(tray.app_handle());
                    }
                });

            if let Some(icon) = app.default_window_icon().cloned() {
                tray_builder = tray_builder.icon(icon);
            }
            let _tray = tray_builder.build(app)?;

            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    if let Some(state) = window.try_state::<AppState>() {
                        if state.should_sleep_to_tray() {
                            state.set_tray_sleep(true);
                            api.prevent_close();
                            let _ = window.destroy();
                        }
                    }
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building mini-sub-tran Tauri application");

    app.run(|app_handle, event| {
        if let RunEvent::ExitRequested { api, code, .. } = event {
            if code.is_none() {
                if let Some(state) = app_handle.try_state::<AppState>() {
                    if state.is_tray_sleep() || state.should_sleep_to_tray() {
                        api.prevent_exit();
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::config::{
        list_providers_impl, save_provider_impl, ProviderKind, SaveProviderPayload,
        SaveProviderRequest,
    };
    use crate::commands::tasks::{
        create_tasks_impl, get_task_detail_impl, update_task_snapshot_impl, CreateTaskRequest,
        UpdateTaskSnapshotRequest,
    };
    use mini_sub_core::{
        noop_event_sink, CoreError, Currency, LlmModelConfig, ModelPricing, SubtitleCue,
        SubtitleDocument, TaskStatus, WorkflowPreset,
    };
    use std::path::Path;

    #[test]
    fn export_typescript_bindings_succeeds_without_drift() {
        let generated = export_typescript_string().expect("specta export must succeed");
        assert!(generated.contains("export const commands"));
        assert!(generated.contains("export const events"));
        for expected_symbol in [
            "probeFiles",
            "estimateTaskCost",
            "createTasks",
            "listHistory",
            "getTaskDetail",
            "getStepDetail",
            "updateTaskSnapshot",
            "pauseTask",
            "rerunFromStep",
            "deleteTask",
            "deleteTasksBatch",
            "getProofread",
            "saveProofread",
            "evaluateProofreadQuality",
            "extractPreviewFrame",
            "renderPrecisePreview",
            "exportSubtitles",
            "queueExportJobs",
            "listWorkflowPresets",
            "saveWorkflowPreset",
            "deleteWorkflowPreset",
            "listStyleTemplates",
            "saveStyleTemplate",
            "listProviders",
            "saveProvider",
            "testProviderConnection",
            "getSettings",
            "saveSettings",
            "getExchangeRates",
            "refreshExchangeRates",
            "getEngineStatus",
            "reprobeMediaEngines",
            "listDownloadableAssets",
            "downloadAsset",
            "pauseAssetDownload",
            "detectNetworkRegion",
            "importLocalAsset",
            "listSystemFonts",
            "getCacheStats",
            "clearCache",
            "deleteProvider",
            "getHardwareProfile",
            "refreshRemoteManifest",
            "validateStorageDir",
            "updateStorageDir",
            "inspectGgmlModel",
            "importLocalWhisperModel",
            "downloadCustomWhisperUrl",
            "deleteConfiguredLocalModel",
            "downloadDedicatedProbe",
            "deleteDedicatedProbe",
            "revealInFileManager",
            "taskProgressEvent",
            "nodeStatusEvent",
            "costUpdatedEvent",
            "exportProgressEvent",
            "downloadProgressEvent",
        ] {
            assert!(
                generated.contains(expected_symbol),
                "missing exported symbol '{expected_symbol}' in bindings.ts"
            );
        }

        // Verify BigIntExportBehavior::Number is active (no TS `bigint` types for u64/usize fields).
        assert!(
            !generated.contains(": bigint"),
            "bindings.ts must export u64/usize as number instead of bigint"
        );
        // Verify serde/specta wire parity for enum variants containing numbers.
        assert!(generated.contains("\"soft_sub_mp4\""));
        assert!(generated.contains("\"hard_sub_mp4\""));
        assert!(generated.contains("\"software_libx264\""));
        assert!(!generated.contains("mp_4"));
        assert!(!generated.contains("libx_264"));

        let bindings_path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("src")
            .join("bindings.ts");

        if std::env::var("UPDATE_BINDINGS").as_deref() == Ok("1") {
            if let Some(parent) = bindings_path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(&bindings_path, &generated).unwrap();
        }

        let on_disk_raw = std::fs::read_to_string(&bindings_path).unwrap_or_else(|e| {
            panic!(
                "missing {} ({e}); run with UPDATE_BINDINGS=1 cargo test -p mini-sub-tran-app export_typescript_bindings",
                bindings_path.display()
            )
        });
        let normalized_disk = normalize_line_endings(&on_disk_raw);
        assert_eq!(
            generated, normalized_disk,
            "src/bindings.ts drifted from Rust commands/events; re-run with UPDATE_BINDINGS=1"
        );
    }

    #[test]
    fn app_state_tasks_providers_and_proofread_guard_work_end_to_end() {
        let tmp = tempfile::tempdir().unwrap();
        let state = AppState::init(
            tmp.path().join("app_data"),
            tmp.path().join("cache"),
            noop_event_sink(),
        )
        .unwrap();

        // Save provider secret without leaking plaintext via list_providers.
        save_provider_impl(
            &state,
            SaveProviderRequest {
                provider: SaveProviderPayload::Llm {
                    id: "openai".to_string(),
                    name: "OpenAI".to_string(),
                    base_url: "https://api.openai.com/v1".to_string(),
                    models: vec![LlmModelConfig {
                        id: "gpt-4o-mini".to_string(),
                        display_name: "GPT-4o mini".to_string(),
                        supports_thinking: false,
                        pricing: Some(ModelPricing {
                            input_per_million: 0.15,
                            cached_input_per_million: Some(0.075),
                            output_per_million: 0.60,
                            currency: Currency::Usd,
                        }),
                        is_local_free: false,
                    }],
                    default_model_id: Some("gpt-4o-mini".to_string()),
                    enabled: true,
                },
                api_key: Some("sk-super-secret-live-key-9999".to_string()),
            },
        )
        .unwrap();

        let providers = list_providers_impl(&state).unwrap();
        assert_eq!(providers.llm_providers.len(), 1);
        assert!(providers.llm_providers[0].has_api_key);
        let serialized_providers = serde_json::to_string(&providers).unwrap();
        assert!(!serialized_providers.contains("sk-super-secret-live-key-9999"));

        // Create two tasks -> auto-grouped into a BatchRecord.
        let preset = WorkflowPreset::builtin_presets()[1].clone();
        let snapshot = preset.to_snapshot();
        let created = create_tasks_impl(
            &state,
            vec![
                CreateTaskRequest {
                    source_media_path: "D:/media/ep01.mp4".to_string(),
                    media_probe: None,
                    selected_audio_track: 0,
                    source_language: Some("auto".to_string()),
                    target_language: "zh-CN".to_string(),
                    global_context: None,
                    workflow_snapshot: snapshot.clone(),
                    style_template_id: None,
                    title: None,
                },
                CreateTaskRequest {
                    source_media_path: "D:/media/ep02.mp4".to_string(),
                    media_probe: None,
                    selected_audio_track: 0,
                    source_language: Some("en".to_string()),
                    target_language: "ja".to_string(),
                    global_context: Some("Glossary: Tauri".to_string()),
                    workflow_snapshot: snapshot,
                    style_template_id: None,
                    title: None,
                },
            ],
            None,
            false,
        )
        .unwrap();
        assert!(created.batch_id.is_some());
        assert_eq!(created.task_ids.len(), 2);
        assert_eq!(created.tasks[0].source_language, None);

        // Manual proofread edit blocks rerun preflight until allow_overwrite_proofread=true.
        let tid = &created.task_ids[0];
        let sample_doc = SubtitleDocument {
            cues: vec![SubtitleCue {
                id: 1,
                start_ms: 1000,
                end_ms: 3000,
                source_text: "Hello world".to_string(),
                target_text: Some("你好世界".to_string()),
                words: None,
            }],
            language: Some("en".to_string()),
            has_word_timestamps: false,
        };
        state.cache.write_proofread(tid, &sample_doc, true).unwrap();
        let detail = get_task_detail_impl(&state, tid).unwrap();
        assert!(detail.has_manual_proofread_edits);
        assert_eq!(detail.invalidated_from, Some(0));
        assert_eq!(
            state
                .scheduler
                .submit_task(tid, Some(0), false)
                .unwrap_err(),
            CoreError::ProofreadOverwriteRequiresConfirmation
        );

        // Reject snapshot update while task is Running.
        let mut running_task = detail.task.clone();
        running_task.status = TaskStatus::Running;
        state.db.update_task(&running_task).unwrap();
        let update_err = update_task_snapshot_impl(
            &state,
            UpdateTaskSnapshotRequest {
                task_id: tid.clone(),
                workflow_snapshot: running_task.workflow_snapshot.clone(),
                source_language: None,
                target_language: None,
                global_context: None,
                selected_audio_track: None,
                style_template_id: None,
            },
        )
        .unwrap_err();
        assert!(matches!(update_err, CoreError::InvalidWorkflow(_)));

        // Tray sleep flag only triggers when both active jobs exist and minimize_to_tray_on_close is enabled.
        assert!(!state.should_sleep_to_tray());
        state.set_tray_sleep(true);
        assert!(state.is_tray_sleep());
        state.set_tray_sleep(false);
        assert!(!state.is_tray_sleep());

        // Silence unused import warning if ProviderKind only used in config tests.
        let _ = ProviderKind::Asr;
    }

    #[test]
    fn tauri_conf_enforces_no_external_bin_and_asset_protocol_and_cache_stats_work() {
        let conf_str = include_str!("../tauri.conf.json");
        assert!(
            !conf_str.contains("externalBin"),
            "G4-3 violation: tauri.conf.json must not bundle ffmpeg or whisper-cli in externalBin"
        );
        let conf: serde_json::Value = serde_json::from_str(conf_str).unwrap();
        assert_eq!(
            conf["app"]["security"]["assetProtocol"]["enable"],
            serde_json::Value::Bool(true)
        );
        let scope = conf["app"]["security"]["assetProtocol"]["scope"]
            .as_array()
            .expect("assetProtocol.scope array");
        assert!(!scope.iter().any(|v| v == "$APPDATA/**"));
        assert!(!scope.iter().any(|v| v == "$CACHE/**"));
        assert!(!scope.iter().any(|v| v == "$TEMP/**"));
        assert!(
            !scope
                .iter()
                .filter_map(|v| v.as_str())
                .any(|s| s.starts_with("$APPDATA")
                    || s.starts_with("$CACHE")
                    || s.starts_with("$TEMP")),
            "assetProtocol.scope must not expose $APPDATA, $CACHE, or $TEMP"
        );
        assert!(scope.iter().any(|v| v == "$APPCACHE/tasks/*/previews/**"));

        let preview_pat = tauri::scope::fs::Pattern::new("/appcache/tasks/*/previews/**").unwrap();
        assert!(preview_pat.matches_path(Path::new("/appcache/tasks/task-1/previews/frame_0.jpg")));
        assert!(!preview_pat.matches_path(Path::new("/appcache/tasks/task-1/proofread.json")));
        assert!(!preview_pat.matches_path(Path::new("/appcache/tasks/task-1/steps/asr.json")));

        let fallback_cache = resolve_cache_root(None);
        assert_eq!(
            fallback_cache,
            std::env::temp_dir()
                .join("mini-sub-tran-cache")
                .join("tasks")
        );

        let cap_str = include_str!("../capabilities/default.json");
        let cap: serde_json::Value = serde_json::from_str(cap_str).unwrap();
        assert!(
            cap.get("remote").is_none(),
            "capabilities/default.json must not define remote.urls"
        );
        let perms = cap["permissions"]
            .as_array()
            .expect("capabilities/default.json permissions array");
        assert!(perms.iter().any(|v| v == "core:default"));
        assert!(perms.iter().any(|v| v == "dialog:default"));
        assert!(!perms.iter().any(|v| v == "shell:default"));
        assert!(
            !perms
                .iter()
                .filter_map(|v| v.as_str())
                .any(|p| p.starts_with("shell:")),
            "capabilities/default.json must not grant unused shell permissions"
        );

        let tmp = tempfile::tempdir().unwrap();
        let state = AppState::init(
            tmp.path().join("app_data"),
            tmp.path().join("cache"),
            noop_event_sink(),
        )
        .unwrap();
        state
            .cache
            .write_step_doc(
                "task-cache-1",
                "asr",
                &SubtitleDocument {
                    cues: vec![SubtitleCue {
                        id: 1,
                        start_ms: 0,
                        end_ms: 1000,
                        source_text: "hi".to_string(),
                        target_text: None,
                        words: None,
                    }],
                    language: None,
                    has_word_timestamps: false,
                },
            )
            .unwrap();
        let stats =
            crate::commands::assets::compute_cache_stats_sync(&state.cache, &state.cache_root)
                .unwrap();
        assert!(stats.total_bytes > 0);
        assert_eq!(stats.task_count, 1);

        state.cache.clear_task("task-cache-1").unwrap();
        let cleared =
            crate::commands::assets::compute_cache_stats_sync(&state.cache, &state.cache_root)
                .unwrap();
        assert_eq!(cleared.total_bytes, 0);
        assert_eq!(cleared.task_count, 0);
    }
}
