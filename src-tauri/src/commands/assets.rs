use super::{clean_opt_str, to_payload};
use crate::events::DownloadProgressEvent;
use crate::state::AppState;
use mini_sub_core::{
    detect_available_encoders, detect_system_fonts, resolve_asset_url, resolve_ffmpeg_bin,
    resolve_ffprobe_bin_opt, AssetKind, CoreError, CoreErrorPayload, HardwareEncoder, MirrorConfig,
    ResumableDownloader, SystemFont,
};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};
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
    let settings = state.db.load_settings().map_err(to_payload)?;
    let ffmpeg_path = resolve_ffmpeg_bin(&settings).ok();
    let ffprobe_path = resolve_ffprobe_bin_opt(&settings);

    let available_encoders = match ffmpeg_path.as_ref() {
        Some(path) => detect_available_encoders(path).await,
        None => Vec::new(),
    };

    let whisper_bin =
        clean_opt_str(settings.local_asr.whisper_bin_path).filter(|p| Path::new(p).is_file());
    let cpu_whisper_bin =
        clean_opt_str(settings.local_asr.cpu_whisper_bin_path).filter(|p| Path::new(p).is_file());
    let whisper_model =
        clean_opt_str(settings.local_asr.model_path).filter(|p| Path::new(p).is_file());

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
        whisper_model_name: settings.local_asr.model_name,
        available_encoders,
    })
}

/// Downloads an asset with mirror/proxy rewriting, HTTP Range resume, SHA-256 verification, and progress events.
#[tauri::command]
#[specta::specta]
pub async fn download_asset(
    app: AppHandle,
    state: State<'_, AppState>,
    request: DownloadAssetRequest,
) -> Result<String, CoreErrorPayload> {
    let mut settings = state.db.load_settings().map_err(to_payload)?;
    let default_mirrors = MirrorConfig::from_settings(&settings);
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
    let mut updated_settings = false;
    match request.kind {
        AssetKind::WhisperModel if file_name.to_ascii_lowercase().ends_with(".bin") => {
            settings.local_asr.model_path = Some(dest_str.clone());
            settings.local_asr.model_name = request.asset_id;
            updated_settings = true;
        }
        AssetKind::Ffmpeg if !is_archive_filename(&file_name) => {
            settings.ffmpeg_path = Some(dest_str.clone());
            updated_settings = true;
        }
        AssetKind::WhisperCli if !is_archive_filename(&file_name) => {
            settings.local_asr.whisper_bin_path = Some(dest_str.clone());
            updated_settings = true;
        }
        _ => {}
    }
    if updated_settings {
        state.db.save_settings(&settings).map_err(to_payload)?;
    }

    Ok(dest_str)
}

/// Validates and registers a user-selected local `ffmpeg`, `ffprobe`, `whisper-cli`, or `.bin` model path.
#[tauri::command]
#[specta::specta]
pub async fn import_local_asset(
    state: State<'_, AppState>,
    asset_kind: String,
    source_path: String,
) -> Result<String, CoreErrorPayload> {
    let trimmed = source_path.trim();
    if trimmed.is_empty() {
        return Err(to_payload(CoreError::Storage(
            "source_path cannot be empty".to_string(),
        )));
    }
    let path = PathBuf::from(trimmed);
    if !path.is_file() {
        return Err(to_payload(CoreError::Storage(format!(
            "selected asset is not an existing regular file: {}",
            path.display()
        ))));
    }

    let path_str = path.to_string_lossy().into_owned();
    let mut settings = state.db.load_settings().map_err(to_payload)?;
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
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                if !stem.is_empty() {
                    settings.local_asr.model_name = stem.to_string();
                }
            }
        }
        unknown => {
            return Err(to_payload(CoreError::InvalidWorkflow(format!(
                "unknown asset_kind: {unknown}"
            ))));
        }
    }
    state.db.save_settings(&settings).map_err(to_payload)?;
    Ok(path_str)
}

/// Discovers installed system fonts (prioritizing CJK-capable families) on a blocking thread pool.
#[tauri::command]
#[specta::specta]
pub async fn list_system_fonts() -> Result<Vec<SystemFont>, CoreErrorPayload> {
    tokio::task::spawn_blocking(detect_system_fonts)
        .await
        .map_err(|e| to_payload(CoreError::Other(format!("font scan join failed: {e}"))))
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
    let cache = state.cache.clone();
    tokio::task::spawn_blocking(move || match task_id {
        Some(tid) => cache.clear_task(&tid),
        None => cache.clear_all(),
    })
    .await
    .map_err(|e| to_payload(CoreError::Storage(format!("cache clear join failed: {e}"))))?
    .map_err(to_payload)?;

    compute_cache_stats_async(&state).await.map_err(to_payload)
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

fn resolve_safe_asset_filename(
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

    let mut comps = Path::new(&candidate).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None)
            if !candidate.contains('/')
                && !candidate.contains('\\')
                && !candidate.contains("..") =>
        {
            Ok(candidate)
        }
        _ => Err(CoreError::Storage(format!(
            "invalid asset filename: '{candidate}'"
        ))),
    }
}

fn is_archive_filename(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".zip") || lower.ends_with(".tar.gz") || lower.ends_with(".tgz")
}
