use super::{clean_opt_str, detect_system_fonts_async, to_payload};
use crate::events::DownloadProgressEvent;
use crate::state::AppState;
use mini_sub_core::{
    detect_available_encoders, resolve_asset_url, resolve_ffmpeg_bin, resolve_ffprobe_bin_opt,
    resolve_whisper_assets, validate_path_segment, AppDatabase, AppSettings, AssetKind, CoreError,
    CoreErrorPayload, HardwareEncoder, MirrorConfig, ResumableDownloader, SystemFont,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, State};
use tauri_specta::Event as _;
use tokio_util::sync::CancellationToken;

/// Availability status for external media/ASR binaries, Whisper models, and H.264 encoders.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub struct EngineStatusDto {
    pub ffmpeg_available: bool,
    pub ffmpeg_path: Option<String>,
    pub ffprobe_available: bool,
    pub ffprobe_path: Option<String>,
    pub whisper_bin_available: bool,
    pub whisper_bin_path: Option<String>,
    pub cpu_whisper_bin_available: bool,
    pub cpu_whisper_bin_path: Option<String>,
    pub whisper_model_available: bool,
    pub whisper_model_path: Option<String>,
    pub whisper_model_name: String,
    pub available_encoders: Vec<HardwareEncoder>,
}

/// Request to download and SHA-256-verify an external binary or Whisper model.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct DownloadAssetRequest {
    pub asset_id: String,
    pub kind: AssetKind,
    pub url: String,
    pub sha256: String,
    pub file_name: Option<String>,
    pub github_mirror_prefix: Option<String>,
    pub hf_mirror_base: Option<String>,
    pub proxy_url: Option<String>,
}

/// Task cache disk usage summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub struct CacheStatsDto {
    pub total_bytes: u64,
    pub cache_dir: String,
    pub task_count: usize,
}

/// Detects FFmpeg/ffprobe, local `whisper-cli`, Whisper model status, and H.264 encoders.
#[tauri::command]
#[specta::specta]
pub async fn get_engine_status(
    state: State<'_, AppState>,
) -> Result<EngineStatusDto, CoreErrorPayload> {
    let mut settings = state.db.load_settings().map_err(to_payload)?;
    // Keep detection and execution consistent: persist anything auto-discovered so the
    // pipeline (which reads settings from the DB) sees the same binary paths as the UI.
    if heal_local_asr(&mut settings, &state.assets_dir) {
        let _ = state.db.save_settings(&settings);
    }
    let ffmpeg_path = resolve_ffmpeg_bin(&settings).ok();
    let ffprobe_path = resolve_ffprobe_bin_opt(&settings);

    let available_encoders = match ffmpeg_path.as_ref() {
        Some(path) => detect_available_encoders(path).await,
        None => Vec::new(),
    };

    let whisper_assets = resolve_whisper_assets(&settings.local_asr, &state.assets_dir);
    let whisper_bin = whisper_assets
        .accel_bin
        .clone()
        .map(|p| p.to_string_lossy().into_owned());
    // A single binary doubles as the CPU fallback internally; surfacing it as both would
    // make a CUDA build look like a separate CPU binary in the UI.
    let cpu_whisper_bin = match (&whisper_assets.accel_bin, &whisper_assets.cpu_bin) {
        (Some(accel), Some(cpu)) if accel == cpu => None,
        (_, cpu) => cpu.clone(),
    }
    .map(|p| p.to_string_lossy().into_owned());
    let whisper_model = whisper_assets
        .model_path
        .map(|p| p.to_string_lossy().into_owned());
    let whisper_model_name = whisper_assets
        .model_name
        .unwrap_or_else(|| settings.local_asr.model_name.clone());

    Ok(EngineStatusDto {
        ffmpeg_available: ffmpeg_path.is_some(),
        ffmpeg_path: ffmpeg_path.map(|p| p.to_string_lossy().into_owned()),
        ffprobe_available: ffprobe_path.is_some(),
        ffprobe_path: ffprobe_path.map(|p| p.to_string_lossy().into_owned()),
        whisper_bin_available: whisper_bin.is_some(),
        whisper_bin_path: whisper_bin,
        cpu_whisper_bin_available: cpu_whisper_bin.is_some(),
        cpu_whisper_bin_path: cpu_whisper_bin,
        whisper_model_available: whisper_model.is_some(),
        whisper_model_path: whisper_model,
        whisper_model_name,
        available_encoders,
    })
}

/// Backfills `local_asr` paths from `{assets_dir}/whisper` and `{assets_dir}/models`
/// (and the process `PATH`) so detection, runtime, and UI agree.
///
/// Returns `true` when the settings changed and should be persisted.
pub(crate) fn heal_local_asr(settings: &mut AppSettings, assets_dir: &Path) -> bool {
    let resolved = resolve_whisper_assets(&settings.local_asr, assets_dir);
    let mut changed = false;

    let mut assign = |slot: &mut Option<String>, candidate: Option<std::path::PathBuf>| {
        if let Some(path) = candidate {
            let value = path.to_string_lossy().into_owned();
            if slot.as_deref() != Some(value.as_str()) {
                *slot = Some(value);
                changed = true;
            }
        }
    };

    let accel = resolved.accel_bin.clone();
    let cpu = resolved.cpu_bin.clone();
    // When only one binary exists it serves both roles at runtime; don't mirror it into
    // the CPU slot, otherwise the UI shows a CUDA build as the CPU fallback.
    let same_bin = accel.is_some() && accel == cpu;
    assign(&mut settings.local_asr.whisper_bin_path, accel);
    if !same_bin {
        assign(&mut settings.local_asr.cpu_whisper_bin_path, cpu);
    }

    let configured_model = settings
        .local_asr
        .model_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_file());

    match configured_model {
        Some(current) => {
            let actual = mini_sub_core::infer_model_name_from_file(&current);
            let selected = settings.local_asr.model_name.clone();
            if actual.as_deref() != Some(selected.as_str()) {
                // The dropdown changed: follow it when that model is already downloaded,
                // otherwise fall back to the real name of the configured file so the UI
                // never claims a model that is not the one being executed.
                if let Some(switched) = mini_sub_core::find_model_by_name(assets_dir, &selected) {
                    settings.local_asr.model_path =
                        Some(switched.to_string_lossy().into_owned());
                    if let Some(name) = mini_sub_core::infer_model_name_from_file(&switched) {
                        settings.local_asr.model_name = name;
                    }
                    changed = true;
                } else if let Some(actual) = actual {
                    if settings.local_asr.model_name != actual {
                        settings.local_asr.model_name = actual;
                        changed = true;
                    }
                }
            }
        }
        None => {
            assign(&mut settings.local_asr.model_path, resolved.model_path);
            if let Some(name) = resolved.model_name {
                if !name.is_empty() && settings.local_asr.model_name != name {
                    settings.local_asr.model_name = name;
                    changed = true;
                }
            }
        }
    }

    changed
}

/// Downloads an asset with mirror/proxy rewriting, HTTP Range resume, SHA-256 verification, and progress events.
#[tauri::command]
#[specta::specta]
pub async fn download_asset(
    app: AppHandle,
    state: State<'_, AppState>,
    request: DownloadAssetRequest,
) -> Result<String, CoreErrorPayload> {
    let initial_settings = state.db.load_settings().map_err(to_payload)?;
    let default_mirrors = MirrorConfig::from_settings(&initial_settings);
    let mirrors = MirrorConfig {
        github_mirror_prefix: clean_opt_str(request.github_mirror_prefix)
            .or(default_mirrors.github_mirror_prefix),
        hf_mirror_base: clean_opt_str(request.hf_mirror_base).or(default_mirrors.hf_mirror_base),
        proxy_url: clean_opt_str(request.proxy_url).or(default_mirrors.proxy_url),
    };

    let resolved_url = resolve_asset_url(&request.url, &mirrors);
    let subdir = match request.kind {
        AssetKind::Ffmpeg => "ffmpeg",
        AssetKind::WhisperCli => "whisper",
        AssetKind::WhisperModel => "models",
    };
    let file_name = resolve_safe_asset_filename(
        clean_opt_str(request.file_name),
        &request.url,
        &request.asset_id,
    )
    .map_err(to_payload)?;
    let dest = state.assets_dir.join(subdir).join(&file_name);

    let asset_id = request.asset_id.clone();
    let app_for_progress = app.clone();
    ResumableDownloader::download_verified(
        &resolved_url,
        &dest,
        &request.sha256,
        mirrors.proxy_url.as_deref(),
        CancellationToken::new(),
        move |downloaded_bytes, total_bytes| {
            let completed = total_bytes > 0 && downloaded_bytes >= total_bytes;
            let _ = DownloadProgressEvent {
                asset_id: asset_id.clone(),
                downloaded_bytes,
                total_bytes,
                completed,
            }
            .emit(&app_for_progress);
        },
    )
    .await
    .map_err(to_payload)?;

    #[cfg(unix)]
    if matches!(request.kind, AssetKind::Ffmpeg | AssetKind::WhisperCli)
        && !is_archive_filename(&file_name)
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::metadata(&dest) {
            let mut perms = meta.permissions();
            perms.set_mode(0o755);
            let _ = std::fs::set_permissions(&dest, perms);
        }
    }

    let dest_str = dest.to_string_lossy().into_owned();
    persist_downloaded_asset_settings(
        &state.db,
        request.kind,
        &request.asset_id,
        &file_name,
        &dest_str,
    )
    .map_err(to_payload)?;

    Ok(dest_str)
}

/// Reloads latest `AppSettings` after an async download and updates only the newly downloaded asset field.
pub(crate) fn persist_downloaded_asset_settings(
    db: &AppDatabase,
    kind: AssetKind,
    asset_id: &str,
    file_name: &str,
    dest_str: &str,
) -> mini_sub_core::CoreResult<()> {
    static SETTINGS_MERGE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = SETTINGS_MERGE_LOCK
        .lock()
        .map_err(|_| CoreError::Storage("settings merge lock poisoned".to_string()))?;
    let mut latest = db.load_settings()?;
    if merge_downloaded_asset_into_settings(&mut latest, kind, asset_id, file_name, dest_str) {
        db.save_settings(&latest)?;
    }
    Ok(())
}

pub(crate) fn merge_downloaded_asset_into_settings(
    settings: &mut AppSettings,
    kind: AssetKind,
    asset_id: &str,
    file_name: &str,
    dest_str: &str,
) -> bool {
    match kind {
        AssetKind::WhisperModel if file_name.to_ascii_lowercase().ends_with(".bin") => {
            settings.local_asr.model_path = Some(dest_str.to_string());
            settings.local_asr.model_name = asset_id.to_string();
            true
        }
        AssetKind::Ffmpeg if !is_archive_filename(file_name) => {
            settings.ffmpeg_path = Some(dest_str.to_string());
            true
        }
        AssetKind::WhisperCli if !is_archive_filename(file_name) => {
            if asset_id.to_ascii_lowercase().contains("cpu") {
                settings.local_asr.cpu_whisper_bin_path = Some(dest_str.to_string());
            } else {
                settings.local_asr.whisper_bin_path = Some(dest_str.to_string());
            }
            true
        }
        _ => false,
    }
}

/// Validates and registers a user-selected local `ffmpeg`, `ffprobe`, `whisper-cli`, or `.bin` model path.
#[tauri::command]
#[specta::specta]
pub async fn import_local_asset(
    state: State<'_, AppState>,
    asset_kind: String,
    source_path: String,
) -> Result<String, CoreErrorPayload> {
    import_local_asset_impl(&state, &asset_kind, &source_path).map_err(to_payload)
}

pub(crate) fn import_local_asset_impl(
    state: &AppState,
    asset_kind: &str,
    source_path: &str,
) -> mini_sub_core::CoreResult<String> {
    let trimmed = source_path.trim();
    if trimmed.is_empty() {
        return Err(CoreError::Storage(
            "source_path cannot be empty".to_string(),
        ));
    }
    let path = PathBuf::from(trimmed);
    if !path.is_absolute() {
        return Err(CoreError::Storage(
            "imported asset path must be an absolute path".to_string(),
        ));
    }
    if !path.is_file() {
        return Err(CoreError::Storage(format!(
            "selected asset is not an existing regular file: {}",
            path.display()
        )));
    }

    let path_str = path.to_string_lossy().into_owned();
    let mut settings = state.db.load_settings()?;
    match asset_kind.trim().to_ascii_lowercase().as_str() {
        "ffmpeg" => settings.ffmpeg_path = Some(path_str.clone()),
        "ffprobe" => settings.ffprobe_path = Some(path_str.clone()),
        "whisper_cli" | "whisper-cli" => {
            settings.local_asr.whisper_bin_path = Some(path_str.clone())
        }
        "whisper_cpu_cli" | "cpu_whisper_cli" | "whisper-cpu-cli" => {
            settings.local_asr.cpu_whisper_bin_path = Some(path_str.clone());
        }
        "whisper_model" | "whisper-model" | "model" => {
            settings.local_asr.model_path = Some(path_str.clone());
            // Normalize `ggml-small-q5_1.bin` to `small` so the model dropdown in the UI
            // keeps a matching option instead of going blank.
            if let Some(name) = mini_sub_core::infer_model_name_from_file(&path) {
                settings.local_asr.model_name = name;
            }
        }
        unknown => {
            return Err(CoreError::InvalidWorkflow(format!(
                "unknown asset_kind: {unknown}"
            )));
        }
    }
    state.db.save_settings(&settings)?;
    Ok(path_str)
}

/// Discovers installed system fonts (prioritizing CJK-capable families) on a blocking thread pool.
#[tauri::command]
#[specta::specta]
pub async fn list_system_fonts() -> Result<Vec<SystemFont>, CoreErrorPayload> {
    detect_system_fonts_async().await.map_err(to_payload)
}

/// Computes total disk cache size and task directory count under the app cache root.
#[tauri::command]
#[specta::specta]
pub async fn get_cache_stats(
    state: State<'_, AppState>,
) -> Result<CacheStatsDto, CoreErrorPayload> {
    compute_cache_stats_async(&state).await.map_err(to_payload)
}

/// Clears cached artifacts for a single `task_id` or across all tasks, returning updated cache stats.
#[tauri::command]
#[specta::specta]
pub async fn clear_cache(
    state: State<'_, AppState>,
    task_id: Option<String>,
) -> Result<CacheStatsDto, CoreErrorPayload> {
    clear_cache_impl(&state, task_id).await.map_err(to_payload)
}

pub(crate) async fn clear_cache_impl(
    state: &AppState,
    task_id: Option<String>,
) -> mini_sub_core::CoreResult<CacheStatsDto> {
    if state.scheduler.has_active_jobs() {
        return Err(CoreError::InvalidWorkflow(
            "cannot clear cache while pipeline or export jobs are active".to_string(),
        ));
    }

    let cache = state.cache.clone();
    tokio::task::spawn_blocking(move || match task_id {
        Some(tid) => cache.clear_task(&tid),
        None => cache.clear_all(),
    })
    .await
    .map_err(|e| CoreError::Storage(format!("cache clear join failed: {e}")))??;

    compute_cache_stats_async(state).await
}

pub(crate) async fn compute_cache_stats_async(
    state: &AppState,
) -> mini_sub_core::CoreResult<CacheStatsDto> {
    let cache = state.cache.clone();
    let cache_root = state.cache_root.clone();
    tokio::task::spawn_blocking(move || compute_cache_stats_sync(&cache, &cache_root))
        .await
        .map_err(|e| CoreError::Storage(format!("cache stats join failed: {e}")))?
}

pub(crate) fn compute_cache_stats_sync(
    cache: &mini_sub_core::TaskCacheStore,
    cache_root: &Path,
) -> mini_sub_core::CoreResult<CacheStatsDto> {
    let total_bytes = cache.total_cache_bytes()?;
    let task_count = match std::fs::read_dir(cache_root) {
        Ok(entries) => entries
            .filter_map(Result::ok)
            .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
            .count(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => 0,
        Err(err) => return Err(err.into()),
    };
    Ok(CacheStatsDto {
        total_bytes,
        cache_dir: cache_root.to_string_lossy().into_owned(),
        task_count,
    })
}

pub(crate) fn resolve_safe_asset_filename(
    explicit: Option<String>,
    url: &str,
    asset_id: &str,
) -> mini_sub_core::CoreResult<String> {
    let candidate = explicit
        .or_else(|| {
            url.split(['?', '#'])
                .next()
                .and_then(|base| base.rsplit('/').next())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        })
        .unwrap_or_else(|| format!("{asset_id}.bin"));

    validate_path_segment("asset filename", &candidate)?;
    Ok(candidate)
}

fn is_archive_filename(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".zip") || lower.ends_with(".tar.gz") || lower.ends_with(".tgz")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_safe_asset_filename_rejects_traversal_colons_trailing_dots_and_reserved_names() {
        for bad in [
            "",
            "   ",
            "..",
            "../evil.bin",
            "dir/evil.bin",
            "dir\\evil.bin",
            "C:evil.bin",
            "CON",
            "con.bin",
            "NUL",
            "COM1.exe",
            "LPT9",
            "model.bin.",
            "bad\0name.bin",
            "bad\nname.bin",
        ] {
            assert!(
                resolve_safe_asset_filename(
                    Some(bad.to_string()),
                    "https://example.com/a.bin",
                    "a"
                )
                .is_err(),
                "expected '{bad}' to be rejected"
            );
        }

        assert_eq!(
            resolve_safe_asset_filename(
                None,
                "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_0.bin?download=true",
                "base"
            )
            .unwrap(),
            "ggml-base-q5_0.bin"
        );
    }

    #[test]
    fn heal_local_asr_backfills_binaries_and_keeps_model_name_in_sync() {
        let tmp = tempfile::tempdir().unwrap();
        let assets = tmp.path().join("assets");

        let whisper_dir = assets.join("whisper");
        std::fs::create_dir_all(&whisper_dir).unwrap();
        #[cfg(windows)]
        let bin = whisper_dir.join("whisper-cli.exe");
        #[cfg(not(windows))]
        let bin = whisper_dir.join("whisper-cli");
        std::fs::write(&bin, b"stub").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        let model_dir = assets.join("models");
        std::fs::create_dir_all(&model_dir).unwrap();
        let model = model_dir.join("ggml-base-q5_1.bin");
        std::fs::write(&model, b"stub").unwrap();

        let mut settings = AppSettings::default();
        assert!(heal_local_asr(&mut settings, &assets));
        assert_eq!(
            settings.local_asr.whisper_bin_path.as_deref(),
            Some(bin.to_string_lossy().as_ref())
        );
        assert_eq!(
            settings.local_asr.model_path.as_deref(),
            Some(model.to_string_lossy().as_ref())
        );
        assert_eq!(settings.local_asr.model_name, "base");
        assert!(!heal_local_asr(&mut settings, &assets), "heal must be idempotent");

        // Selecting a model that is not on disk falls back to the executable file's real name.
        settings.local_asr.model_name = "large-v3-turbo".to_string();
        assert!(heal_local_asr(&mut settings, &assets));
        assert_eq!(settings.local_asr.model_name, "base");
        assert_eq!(
            settings.local_asr.model_path.as_deref(),
            Some(model.to_string_lossy().as_ref())
        );
    }

    #[test]
    fn persist_downloaded_asset_settings_preserves_concurrent_settings_edits() {
        let db = AppDatabase::open_in_memory().unwrap();
        let initial = db.load_settings().unwrap();
        assert_eq!(initial.accent_color, "#007AFF");

        // Simulate concurrent user edit happening while download was in flight.
        let mut concurrent = initial;
        concurrent.accent_color = "#34C759".to_string();
        concurrent.ui_language = "en-US".to_string();
        concurrent.proxy_url = Some("http://127.0.0.1:7890".to_string());
        db.save_settings(&concurrent).unwrap();

        persist_downloaded_asset_settings(
            &db,
            AssetKind::WhisperModel,
            "ggml-small-q5_0",
            "ggml-small-q5_0.bin",
            "D:/app/assets/models/ggml-small-q5_0.bin",
        )
        .unwrap();

        let reloaded = db.load_settings().unwrap();
        assert_eq!(reloaded.accent_color, "#34C759");
        assert_eq!(reloaded.ui_language, "en-US");
        assert_eq!(reloaded.proxy_url.as_deref(), Some("http://127.0.0.1:7890"));
        assert_eq!(
            reloaded.local_asr.model_path.as_deref(),
            Some("D:/app/assets/models/ggml-small-q5_0.bin")
        );
        assert_eq!(reloaded.local_asr.model_name, "ggml-small-q5_0");
    }

    #[test]
    fn import_local_asset_rejects_relative_paths_and_registers_absolute_files() {
        let tmp = tempfile::tempdir().unwrap();
        let state = AppState::init(
            tmp.path().join("app_data"),
            tmp.path().join("cache"),
            mini_sub_core::noop_event_sink(),
        )
        .unwrap();

        for rel in ["ffmpeg", "./ffmpeg.exe", "models/ggml-base.bin"] {
            let err = import_local_asset_impl(&state, "ffmpeg", rel).unwrap_err();
            assert!(
                matches!(err, CoreError::Storage(ref msg) if msg.contains("absolute path")),
                "expected relative path '{rel}' to be rejected, got {err:?}"
            );
        }

        let bin_file = tmp.path().join("ffmpeg.exe");
        std::fs::write(&bin_file, b"stub").unwrap();
        let registered =
            import_local_asset_impl(&state, "ffmpeg", &bin_file.to_string_lossy()).unwrap();
        assert_eq!(registered, bin_file.to_string_lossy());
        let settings = state.db.load_settings().unwrap();
        assert_eq!(
            settings.ffmpeg_path.as_deref(),
            Some(bin_file.to_string_lossy().as_ref())
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn clear_cache_rejects_when_active_jobs_are_running_and_succeeds_once_idle() {
        use mini_sub_core::{
            EventSink, PipelineEvent, SubtitleCue, SubtitleDocument, TaskRecord, TaskStatus,
            WorkflowPreset,
        };
        use std::sync::{Arc, Condvar, Mutex};
        use std::time::Duration;

        let tmp = tempfile::tempdir().unwrap();
        let gate = Arc::new((Mutex::new((false, false)), Condvar::new()));
        let gate_sink = Arc::clone(&gate);

        let emit: EventSink = Arc::new(move |ev| {
            if matches!(
                ev,
                PipelineEvent::TaskStatusChanged {
                    status: TaskStatus::Running,
                    ..
                }
            ) {
                let (lock, cvar) = &*gate_sink;
                let mut state = lock.lock().unwrap();
                state.0 = true;
                cvar.notify_all();
                while !state.1 {
                    let (next, res) = cvar.wait_timeout(state, Duration::from_secs(5)).unwrap();
                    state = next;
                    if res.timed_out() {
                        break;
                    }
                }
            }
        });

        let state =
            AppState::init(tmp.path().join("app_data"), tmp.path().join("cache"), emit).unwrap();

        struct ReleaseOnDrop(Arc<(Mutex<(bool, bool)>, Condvar)>);
        impl Drop for ReleaseOnDrop {
            fn drop(&mut self) {
                let (lock, cvar) = &*self.0;
                if let Ok(mut st) = lock.lock() {
                    st.1 = true;
                    cvar.notify_all();
                }
            }
        }
        let _release_guard = ReleaseOnDrop(Arc::clone(&gate));

        let preset = WorkflowPreset::builtin_presets()[0].clone();
        let task = TaskRecord::new_from_preset("t-active-cache", "missing_clip.mp4", &preset);
        state.db.create_task(&task).unwrap();
        state
            .cache
            .write_step_doc(
                "t-other-cached",
                "asr",
                &SubtitleDocument {
                    cues: vec![SubtitleCue {
                        id: 1,
                        start_ms: 0,
                        end_ms: 500,
                        source_text: "hello".to_string(),
                        target_text: None,
                        words: None,
                    }],
                    language: Some("en".to_string()),
                    has_word_timestamps: false,
                },
            )
            .unwrap();

        // Point ffmpeg_path to a missing binary so the job exits cleanly right after release.
        let mut settings = state.db.load_settings().unwrap();
        settings.ffmpeg_path = Some(
            tmp.path()
                .join("missing-ffmpeg.exe")
                .to_string_lossy()
                .into_owned(),
        );
        state.db.save_settings(&settings).unwrap();

        let handle = state
            .scheduler
            .submit_task("t-active-cache", None, true)
            .unwrap();

        {
            let (lock, cvar) = &*gate;
            let mut st = lock.lock().unwrap();
            while !st.0 {
                let (next, res) = cvar.wait_timeout(st, Duration::from_secs(5)).unwrap();
                st = next;
                assert!(!res.timed_out(), "timed out waiting for active job start");
            }
        }
        assert!(state.scheduler.has_active_jobs());

        let err_all = clear_cache_impl(&state, None).await.unwrap_err();
        assert!(matches!(err_all, CoreError::InvalidWorkflow(_)));
        let err_one = clear_cache_impl(&state, Some("t-other-cached".to_string()))
            .await
            .unwrap_err();
        assert!(matches!(err_one, CoreError::InvalidWorkflow(_)));

        // Cached artifact must remain untouched while active job runs.
        assert!(state
            .cache
            .read_step_doc("t-other-cached", "asr")
            .unwrap()
            .is_some());

        {
            let (lock, cvar) = &*gate;
            let mut st = lock.lock().unwrap();
            st.1 = true;
            cvar.notify_all();
        }
        let _ = handle.await;
        assert!(!state.scheduler.has_active_jobs());

        let stats = clear_cache_impl(&state, None).await.unwrap();
        assert_eq!(stats.total_bytes, 0);
        assert_eq!(stats.task_count, 0);
    }
}
