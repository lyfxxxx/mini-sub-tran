//! IPC surface for the two-layer ASR architecture: local model pool, dedicated AUTO probe,
//! storage directories, hardware recommendation, manifest refresh, and the whitelisted
//! "reveal in file manager" entry point.

use super::assets::{engine_status_impl, EngineStatusDto};
use crate::state::AppState;
use mini_sub_core::{
    available_space_for, detect_hardware_profile, effective_models_dir, effective_probe_dir,
    effective_whisper_cli_dir, inspect_ggml_header, load_effective_manifest,
    refresh_remote_manifest as refresh_manifest_remote, validate_path_segment, AppSettings,
    AssetKind, ConfiguredLocalModel, CoreError, CoreErrorPayload, GgmlHeaderInfo,
    HardwareProfileDto, MirrorConfig, ResumableDownloader, DEFAULT_REMOTE_MANIFEST_URL,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, State};
use tauri_specta::Event as _;
use tokio_util::sync::CancellationToken;

use crate::events::{DownloadPhase, DownloadProgressEvent};

static PROBE_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Storage directory probe result for the "change download location" modal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub struct DirCheckDto {
    pub dir_path: String,
    pub exists: bool,
    /// `true` only after a real zero-byte probe file was written and removed.
    pub writable: bool,
    pub free_bytes: u64,
}

/// Returns the cached hardware capability probe (CPU/RAM/GPU) used for model recommendations.
#[tauri::command]
#[specta::specta]
pub async fn get_hardware_profile(
    state: State<'_, AppState>,
) -> Result<HardwareProfileDto, CoreErrorPayload> {
    let profile = state
        .hardware_profile
        .get_or_init(|| async { detect_hardware_profile() })
        .await
        .clone();
    Ok(profile)
}

/// Silently refreshes the remote `manifest.json` (24 h TTL, 3 s timeout) and returns the catalog.
///
/// A refresh failure is never surfaced: the cached or compiled-in catalog is returned instead.
#[tauri::command]
#[specta::specta]
pub async fn refresh_remote_manifest(
    state: State<'_, AppState>,
    force: bool,
) -> Result<Vec<super::assets::DownloadableAssetDto>, CoreErrorPayload> {
    let settings = state.db.load_settings().map_err(super::to_payload)?;
    let mirrors = MirrorConfig::from_settings(&settings);
    let _ = refresh_manifest_remote(
        &state.assets_dir,
        &mirrors,
        Some(DEFAULT_REMOTE_MANIFEST_URL),
        force,
    )
    .await;
    super::assets::list_downloadable_assets_impl(&state).map_err(super::to_payload)
}

/// Checks write access with a zero-byte probe and reports the free space of the target volume.
#[tauri::command]
#[specta::specta]
pub async fn validate_storage_dir(dir_path: String) -> Result<DirCheckDto, CoreErrorPayload> {
    validate_storage_dir_impl(&dir_path).map_err(super::to_payload)
}

pub(crate) fn validate_storage_dir_impl(dir_path: &str) -> mini_sub_core::CoreResult<DirCheckDto> {
    let trimmed = dir_path.trim();
    if trimmed.is_empty() {
        return Err(CoreError::Storage(
            "storage directory cannot be empty".to_string(),
        ));
    }
    let dir = PathBuf::from(trimmed);
    if !dir.is_absolute() {
        return Err(CoreError::Storage(
            "storage directory must be an absolute path".to_string(),
        ));
    }
    let existed = dir.is_dir();
    std::fs::create_dir_all(&dir)?;

    let probe = dir.join(format!(
        ".mini-sub-write-probe-{}-{}",
        std::process::id(),
        PROBE_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let writable = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(&probe);

    Ok(DirCheckDto {
        dir_path: dir.to_string_lossy().into_owned(),
        exists: existed,
        writable,
        free_bytes: available_space_for(&dir),
    })
}

/// Switches the model or `whisper-cli` download directory, optionally migrating existing files.
#[tauri::command]
#[specta::specta]
pub async fn update_storage_dir(
    state: State<'_, AppState>,
    target: String,
    new_dir: String,
    migrate_existing: bool,
) -> Result<EngineStatusDto, CoreErrorPayload> {
    update_storage_dir_impl(&state, &target, &new_dir, migrate_existing)
        .await
        .map_err(super::to_payload)
}

pub(crate) async fn update_storage_dir_impl(
    state: &AppState,
    target: &str,
    new_dir: &str,
    migrate_existing: bool,
) -> mini_sub_core::CoreResult<EngineStatusDto> {
    if state.scheduler.has_active_jobs() || downloads_in_flight(state) {
        return Err(CoreError::InvalidWorkflow(
            "cannot change storage locations while downloads or pipeline jobs are running"
                .to_string(),
        ));
    }

    let clean_target = target.trim().to_ascii_lowercase();
    if clean_target != "model" && clean_target != "cli" && clean_target != "probe" {
        return Err(CoreError::InvalidWorkflow(format!(
            "unknown storage target '{target}' (expected model, cli, or probe)"
        )));
    }

    let check = validate_storage_dir_impl(new_dir)?;
    if !check.writable {
        return Err(CoreError::Storage(format!(
            "target directory '{}' is not writable",
            check.dir_path
        )));
    }

    let mut settings = state.db.load_settings()?;
    let old_dir = match clean_target.as_str() {
        "model" => effective_models_dir(&settings, &state.assets_dir),
        "probe" => effective_probe_dir(&settings, &state.assets_dir),
        _ => effective_whisper_cli_dir(&settings, &state.assets_dir),
    };
    let target_dir = PathBuf::from(&check.dir_path);

    let equivalent = paths_equivalent(&old_dir, &target_dir);
    let nested = !equivalent && target_is_inside(&target_dir, &old_dir);
    if nested {
        // Copying the old tree into its own subtree would recurse forever and the cleanup
        // pass could delete the freshly migrated files; refuse up-front.
        return Err(CoreError::InvalidWorkflow(format!(
            "target directory '{}' must not be inside the current directory '{}'",
            target_dir.display(),
            old_dir.display()
        )));
    }
    if migrate_existing && !equivalent && old_dir.is_dir() {
        if clean_target == "model" {
            // Only the *managed* models recorded in the pool are user data we own; imported
            // models and unrelated files in the old directory must never be touched.
            let managed: Vec<(String, PathBuf)> = settings
                .configured_local_models
                .iter()
                .filter(|model| model.source == mini_sub_core::LocalModelSource::Managed)
                .filter(|model| is_inside(Path::new(&model.path), &old_dir))
                .map(|model| (model.id.clone(), PathBuf::from(&model.path)))
                .collect();
            if !managed.is_empty() {
                let from = old_dir.clone();
                let to = target_dir.clone();
                let files = managed.clone();
                tokio::task::spawn_blocking(move || migrate_managed_files(&files, &from, &to))
                    .await
                    .map_err(|err| {
                        CoreError::Storage(format!("migration task failed to join: {err}"))
                    })??;
            }
            repoint_managed_models_after_move(&mut settings, &old_dir, &target_dir, &managed);
            // Move the dedicated probe alongside the model directory only when using the default subdirectory.
            let probe_uses_default = settings
                .probe_download_dir
                .as_deref()
                .map(str::trim)
                .is_none_or(str::is_empty);
            if probe_uses_default {
                if let Some(raw_probe) = settings.dedicated_probe_model_path.clone() {
                    let probe_path = PathBuf::from(raw_probe.trim());
                    let legacy_probe_dir = state.assets_dir.join("probe");
                    if probe_path.is_file()
                        && (is_inside(&probe_path, &old_dir)
                            || is_inside(&probe_path, &legacy_probe_dir))
                    {
                        if let Some(file_name) = probe_path.file_name() {
                            let new_probe_dir = target_dir.join("probe");
                            if std::fs::create_dir_all(&new_probe_dir).is_ok() {
                                let new_probe_path = new_probe_dir.join(file_name);
                                if !paths_equivalent(&probe_path, &new_probe_path) {
                                    let moved_ok = std::fs::rename(&probe_path, &new_probe_path)
                                        .is_ok()
                                        || (std::fs::copy(&probe_path, &new_probe_path).is_ok()
                                            && std::fs::remove_file(&probe_path).is_ok());
                                    if moved_ok {
                                        settings.dedicated_probe_model_path =
                                            Some(new_probe_path.to_string_lossy().into_owned());
                                    }
                                }
                            }
                        }
                    }
                }
            }
        } else if clean_target == "probe" {
            if let Some(raw_probe) = settings.dedicated_probe_model_path.clone() {
                let probe_path = PathBuf::from(raw_probe.trim());
                let legacy_probe_dir = state.assets_dir.join("probe");
                if probe_path.is_file()
                    && (is_inside(&probe_path, &old_dir)
                        || is_inside(&probe_path, &legacy_probe_dir))
                {
                    if let Some(file_name) = probe_path.file_name() {
                        if std::fs::create_dir_all(&target_dir).is_ok() {
                            let new_probe_path = target_dir.join(file_name);
                            if !paths_equivalent(&probe_path, &new_probe_path) {
                                let moved_ok = std::fs::rename(&probe_path, &new_probe_path)
                                    .is_ok()
                                    || (std::fs::copy(&probe_path, &new_probe_path).is_ok()
                                        && std::fs::remove_file(&probe_path).is_ok());
                                if moved_ok {
                                    settings.dedicated_probe_model_path =
                                        Some(new_probe_path.to_string_lossy().into_owned());
                                }
                            }
                        }
                    }
                }
            }
        } else {
            let from = old_dir.clone();
            let to = target_dir.clone();
            tokio::task::spawn_blocking(move || migrate_directory_tree(&from, &to))
                .await
                .map_err(|err| {
                    CoreError::Storage(format!("migration task failed to join: {err}"))
                })??;
            repoint_settings_after_move(&mut settings, &old_dir, &target_dir);
        }
    }

    match clean_target.as_str() {
        "model" => settings.model_download_dir = Some(check.dir_path.clone()),
        "probe" => settings.probe_download_dir = Some(check.dir_path.clone()),
        _ => settings.whisper_cli_download_dir = Some(check.dir_path.clone()),
    }
    state.db.save_settings(&settings)?;

    engine_status_impl(state).await
}

/// Canonical key that tolerates Windows case-insensitivity and `\\?\` verbatim prefixes.
fn canonical_path_key(path: &Path) -> String {
    let raw = std::fs::canonicalize(path)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| path.to_string_lossy().into_owned());
    let stripped = raw
        .strip_prefix(r"\\?\")
        .map(str::to_string)
        .unwrap_or(raw)
        .replace('/', "\\");
    stripped.to_ascii_lowercase()
}

/// `true` when both paths resolve to the same directory.
fn paths_equivalent(a: &Path, b: &Path) -> bool {
    canonical_path_key(a) == canonical_path_key(b)
}

/// `true` when `path` (or any ancestor) equals `root`.
fn is_inside(path: &Path, root: &Path) -> bool {
    let root_key = canonical_path_key(root);
    let mut current = Some(path);
    while let Some(dir) = current {
        if canonical_path_key(dir) == root_key {
            return true;
        }
        current = dir.parent();
    }
    false
}

fn target_is_inside(target: &Path, old_dir: &Path) -> bool {
    is_inside(target, old_dir)
}

/// `<file>.part` resume companion of a download target.
fn part_file_of(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".part");
    PathBuf::from(os)
}

/// Case-insensitive `strip_prefix`: returns `path` relative to `root` even when the drive or
/// directory casing differs (Windows), mirroring [`is_inside`]. `None` when `path` is outside.
fn relative_path_under(path: &Path, root: &Path) -> Option<PathBuf> {
    let root_key = canonical_path_key(root);
    let mut components: Vec<std::ffi::OsString> = Vec::new();
    let mut current = Some(path);
    while let Some(dir) = current {
        if canonical_path_key(dir) == root_key {
            let relative: PathBuf = components.iter().rev().collect();
            return Some(relative);
        }
        components.push(dir.file_name()?.to_os_string());
        current = dir.parent();
    }
    None
}

/// Copies the given files (plus their `.part` resumes) into `to` with size verification, then
/// deletes the source copies. Never touches directories or unrelated files.
fn migrate_managed_files(
    files: &[(String, PathBuf)],
    from: &Path,
    to: &Path,
) -> mini_sub_core::CoreResult<()> {
    for (_, path) in files {
        for candidate in [path.clone(), part_file_of(path)] {
            if !candidate.is_file() {
                continue;
            }
            let Some(rel) = relative_path_under(&candidate, from) else {
                return Err(CoreError::Storage(format!(
                    "migration path escaped its root: {}",
                    candidate.display()
                )));
            };
            let dest = to.join(rel);
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(&candidate, &dest)?;
            let src_len = std::fs::metadata(&candidate).map(|m| m.len()).unwrap_or(0);
            let dst_len = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
            if src_len != dst_len {
                return Err(CoreError::Storage(format!(
                    "migration verify failed for '{}' ({src_len} != {dst_len})",
                    candidate.display()
                )));
            }
            std::fs::remove_file(&candidate)?;
        }
    }
    Ok(())
}

/// Rewrites only the managed pool entries that were just moved.
fn repoint_managed_models_after_move(
    settings: &mut AppSettings,
    old_dir: &Path,
    new_dir: &Path,
    moved: &[(String, PathBuf)],
) {
    for (id, path) in moved {
        let Some(relative) = relative_path_under(path, old_dir) else {
            continue;
        };
        let updated = new_dir.join(relative).to_string_lossy().into_owned();
        if let Some(model) = settings
            .configured_local_models
            .iter_mut()
            .find(|model| &model.id == id)
        {
            model.path = updated;
        }
    }
    // Keep the active-model pointer pointing at the moved file instead of a stale location.
    for slot in [
        &mut settings.local_asr.model_path,
        &mut settings.dedicated_probe_model_path,
    ] {
        if let Some(raw) = slot.as_deref() {
            let path = Path::new(raw);
            if moved
                .iter()
                .any(|(_, moved_path)| paths_equivalent(moved_path, path))
            {
                if let Some(relative) = relative_path_under(path, old_dir) {
                    *slot = Some(new_dir.join(relative).to_string_lossy().into_owned());
                }
            }
        }
    }
}

fn downloads_in_flight(state: &AppState) -> bool {
    state
        .active_downloads
        .lock()
        .map(|guard| !guard.is_empty())
        .unwrap_or(false)
}

/// Moves every file from `from` into `to` (creating sub-directories) with size verification.
///
/// Files are only removed from the source after their copy has the exact same length, so an
/// interrupted migration never loses a model or a `whisper-cli` companion DLL.
fn migrate_directory_tree(from: &Path, to: &Path) -> mini_sub_core::CoreResult<()> {
    copy_tree_verified(from, from, to)?;
    remove_tree_files(from)?;
    if from != to {
        let _ = std::fs::remove_dir_all(from);
    }
    Ok(())
}

fn copy_tree_verified(root: &Path, current: &Path, to: &Path) -> mini_sub_core::CoreResult<()> {
    for entry in std::fs::read_dir(current)? {
        let entry = entry?;
        let path = entry.path();
        let relative = path
            .strip_prefix(root)
            .map_err(|_| CoreError::Storage("migration path escaped its root".to_string()))?;
        let dest = to.join(relative);
        if path.is_dir() {
            std::fs::create_dir_all(&dest)?;
            copy_tree_verified(root, &path, to)?;
            continue;
        }
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(&path, &dest)?;
        let src_len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let dst_len = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
        if src_len != dst_len {
            return Err(CoreError::Storage(format!(
                "migration verify failed for '{}' ({src_len} != {dst_len})",
                path.display()
            )));
        }
    }
    Ok(())
}

fn remove_tree_files(root: &Path) -> mini_sub_core::CoreResult<()> {
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            remove_tree_files(&path)?;
            let _ = std::fs::remove_dir(&path);
        } else {
            std::fs::remove_file(&path)?;
        }
    }
    Ok(())
}

/// Rewrites every stored path that lived under `old_dir` so settings follow the migrated files.
fn repoint_settings_after_move(settings: &mut AppSettings, old_dir: &Path, new_dir: &Path) {
    let repoint = |raw: &str| -> Option<String> {
        let relative = relative_path_under(Path::new(raw), old_dir)?;
        Some(new_dir.join(relative).to_string_lossy().into_owned())
    };

    for slot in [
        &mut settings.local_asr.whisper_bin_path,
        &mut settings.local_asr.cpu_whisper_bin_path,
        &mut settings.local_asr.model_path,
        &mut settings.dedicated_probe_model_path,
    ] {
        if let Some(raw) = slot.as_deref() {
            if let Some(updated) = repoint(raw) {
                *slot = Some(updated);
            }
        }
    }
    for model in &mut settings.configured_local_models {
        if let Some(updated) = repoint(&model.path) {
            model.path = updated;
        }
    }
}

/// Stable 12-hex-character id suffix derived from the model path (no `uuid` dependency).
fn short_path_hash(path: &str) -> String {
    mini_sub_core::sha256_hex(path.as_bytes())[..12].to_string()
}

/// Reads the GGML 48-byte header of `file_path` for the import preview.
#[tauri::command]
#[specta::specta]
pub async fn inspect_ggml_model(file_path: String) -> Result<GgmlHeaderInfo, CoreErrorPayload> {
    let path = PathBuf::from(file_path.trim());
    if !path.is_file() {
        return Err(super::to_payload(CoreError::Storage(format!(
            "model file does not exist: {}",
            path.display()
        ))));
    }
    inspect_ggml_header(&path).map_err(super::to_payload)
}

/// Imports a local `.bin` file into the explicit model pool after validating the GGML header.
#[tauri::command]
#[specta::specta]
pub async fn import_local_whisper_model(
    state: State<'_, AppState>,
    file_path: String,
    display_name: Option<String>,
) -> Result<ConfiguredLocalModel, CoreErrorPayload> {
    import_local_whisper_model_impl(&state, &file_path, display_name).map_err(super::to_payload)
}

pub(crate) fn import_local_whisper_model_impl(
    state: &AppState,
    file_path: &str,
    display_name: Option<String>,
) -> mini_sub_core::CoreResult<ConfiguredLocalModel> {
    import_local_whisper_model_impl_with_source(
        state,
        file_path,
        display_name,
        mini_sub_core::LocalModelSource::Imported,
    )
}

pub(crate) fn import_local_whisper_model_impl_with_source(
    state: &AppState,
    file_path: &str,
    display_name: Option<String>,
    source: mini_sub_core::LocalModelSource,
) -> mini_sub_core::CoreResult<ConfiguredLocalModel> {
    let trimmed = file_path.trim();
    if trimmed.is_empty() {
        return Err(CoreError::Storage("file_path cannot be empty".to_string()));
    }
    let path = PathBuf::from(trimmed);
    if !path.is_absolute() {
        return Err(CoreError::Storage(
            "imported model path must be an absolute path".to_string(),
        ));
    }
    if !path.is_file() {
        return Err(CoreError::Storage(format!(
            "selected model is not an existing regular file: {}",
            path.display()
        )));
    }
    let header = inspect_ggml_header(&path)?;

    let mut settings = state.db.load_settings()?;
    let path_str = path.to_string_lossy().into_owned();
    if let Some(existing) = settings
        .configured_local_models
        .iter()
        .find(|model| model.path == path_str)
    {
        return Ok(existing.clone());
    }

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("model.bin")
        .to_string();
    let official_tier = mini_sub_core::infer_official_tier(&file_name);
    let model = ConfiguredLocalModel {
        id: format!("imported-{}", short_path_hash(&path_str)),
        display_name: display_name
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| {
                official_tier
                    .clone()
                    .unwrap_or_else(|| file_name.trim_end_matches(".bin").to_string())
            }),
        file_name: file_name.clone(),
        path: path_str,
        size_bytes: header.size_bytes,
        source,
        quantization: header.quantization.clone(),
        arch: header.arch,
        official_tier,
    };
    settings.configured_local_models.push(model.clone());
    if settings.asr_fallback_model_ref.is_none() {
        settings.asr_fallback_model_ref = Some(format!("local:{}", model.id));
    }
    state.db.save_settings(&settings)?;
    Ok(model)
}

/// Downloads a `.bin` from a user-supplied URL and registers it after a GGML header check.
#[tauri::command]
#[specta::specta]
pub async fn download_custom_whisper_url(
    app: AppHandle,
    state: State<'_, AppState>,
    url: String,
    display_name: Option<String>,
) -> Result<ConfiguredLocalModel, CoreErrorPayload> {
    let settings = state.db.load_settings().map_err(super::to_payload)?;
    let cleaned = validate_custom_model_url(&url).map_err(super::to_payload)?;

    let file_name = cleaned
        .split(['?', '#'])
        .next()
        .and_then(|base| base.rsplit('/').next())
        .filter(|name| name.to_ascii_lowercase().ends_with(".bin"))
        .ok_or_else(|| {
            super::to_payload(CoreError::Storage(
                "custom model url must point at a .bin file".to_string(),
            ))
        })?;
    validate_path_segment("model file name", file_name).map_err(super::to_payload)?;

    let models_dir = effective_models_dir(&settings, &state.assets_dir);
    let dest = models_dir.join(file_name);
    let asset_id = format!("custom:{file_name}");
    let token = CancellationToken::new();
    state.register_download(&asset_id, token.clone());

    let result = ResumableDownloader::download_with_validator(
        &cleaned,
        &dest,
        settings.proxy_url.as_deref(),
        token,
        |downloaded, total| {
            let _ = DownloadProgressEvent {
                asset_id: asset_id.clone(),
                downloaded_bytes: downloaded,
                total_bytes: total,
                completed: total > 0 && downloaded >= total,
                phase: DownloadPhase::Downloading,
                error: None,
            }
            .emit(&app);
        },
        mini_sub_core::ggml::validate_ggml_file,
    )
    .await;

    state.unregister_download(&asset_id);
    if let Err(err) = result {
        let payload = err.to_payload();
        let _ = DownloadProgressEvent {
            asset_id: asset_id.clone(),
            downloaded_bytes: 0,
            total_bytes: 0,
            completed: false,
            phase: DownloadPhase::Failed,
            error: Some(payload),
        }
        .emit(&app);
        return Err(super::to_payload(err));
    }

    let _ = DownloadProgressEvent {
        asset_id: asset_id.clone(),
        downloaded_bytes: 1,
        total_bytes: 1,
        completed: true,
        phase: DownloadPhase::Completed,
        error: None,
    }
    .emit(&app);

    // A downloaded model belongs to the managed pool (the migration / delete flows own its file).
    import_local_whisper_model_impl_with_source(
        &state,
        &dest.to_string_lossy(),
        display_name,
        mini_sub_core::LocalModelSource::Managed,
    )
    .map_err(super::to_payload)
}

/// Only HTTPS is accepted; loopback HTTP stays available for tests and local mirrors.
fn validate_custom_model_url(url: &str) -> mini_sub_core::CoreResult<String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err(CoreError::Storage("model url cannot be empty".to_string()));
    }
    let parsed = url::Url::parse(trimmed)
        .map_err(|err| CoreError::Storage(format!("model url is malformed: {err}")))?;
    let host = parsed.host_str().unwrap_or_default();
    let https = parsed.scheme() == "https";
    let loopback = parsed.scheme() == "http" && (host == "127.0.0.1" || host == "[::1]");
    if !https && !loopback {
        return Err(CoreError::Storage(
            "model url must use https:// (http://127.0.0.1 is allowed for local tests)".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

/// Removes a model from the pool, optionally deleting the source file, and cleans references.
#[tauri::command]
#[specta::specta]
pub async fn delete_configured_local_model(
    state: State<'_, AppState>,
    model_id: String,
    delete_source_file: bool,
) -> Result<EngineStatusDto, CoreErrorPayload> {
    delete_configured_local_model_impl(&state, &model_id, delete_source_file)
        .await
        .map_err(super::to_payload)
}

pub(crate) async fn delete_configured_local_model_impl(
    state: &AppState,
    model_id: &str,
    delete_source_file: bool,
) -> mini_sub_core::CoreResult<EngineStatusDto> {
    let mut settings = state.db.load_settings()?;
    let Some(index) = settings
        .configured_local_models
        .iter()
        .position(|model| model.id == model_id)
    else {
        return Err(CoreError::Storage(format!(
            "configured model '{model_id}' was not found"
        )));
    };

    if delete_source_file {
        if state.scheduler.has_active_jobs() {
            return Err(CoreError::InvalidWorkflow(
                "cannot delete a model file while a pipeline job is running".to_string(),
            ));
        }
        let path = PathBuf::from(&settings.configured_local_models[index].path);
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err(CoreError::Storage(format!(
                    "failed to delete '{}': {err}",
                    path.display()
                )))
            }
        }
    }

    let removed = settings.configured_local_models.remove(index);
    let model_ref = format!("local:{}", removed.id);
    if settings.asr_fallback_model_ref.as_deref() == Some(model_ref.as_str()) {
        settings.asr_fallback_model_ref = None;
    }
    settings
        .asr_language_routes
        .retain(|_, route| route.model_ref != model_ref);
    state.db.save_settings(&settings)?;

    engine_status_impl(state).await
}

/// Downloads the manifest's `probe_candidate` model into `{assets}/probe` (never the model pool).
#[tauri::command]
#[specta::specta]
pub async fn download_dedicated_probe(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<EngineStatusDto, CoreErrorPayload> {
    download_dedicated_probe_impl(&app, &state)
        .await
        .map_err(super::to_payload)
}

pub(crate) async fn download_dedicated_probe_impl(
    app: &AppHandle,
    state: &AppState,
) -> mini_sub_core::CoreResult<EngineStatusDto> {
    let settings = state.db.load_settings()?;
    let manifest = load_effective_manifest(&state.assets_dir);
    let entry = manifest
        .assets
        .iter()
        .filter(|entry| entry.kind == AssetKind::WhisperModel && entry.probe_candidate)
        .min_by_key(|entry| entry.size_bytes)
        .cloned()
        .ok_or_else(|| {
            CoreError::Storage("no probe candidate is published in the manifest".to_string())
        })?;

    let file_name = format!("{}.bin", super::assets::slugify_asset_id(&entry.id));
    validate_path_segment("probe file name", &file_name)?;

    let probe_dir = effective_probe_dir(&settings, &state.assets_dir);
    std::fs::create_dir_all(&probe_dir)?;
    let dest = probe_dir.join(&file_name);
    let mirrors = MirrorConfig::from_settings(&settings);
    let resolved_url = mini_sub_core::resolve_asset_url(&entry.url, &mirrors);

    let asset_id = format!("probe:{}", entry.id);
    if dest.is_file() {
        let dest_check = dest.clone();
        let sha_check = entry.sha256.clone();
        let already_valid = tokio::task::spawn_blocking(move || {
            super::assets::file_sha256_matches_sync(&dest_check, &sha_check)
        })
        .await
        .unwrap_or(false);
        if already_valid {
            let mut latest = state.db.load_settings()?;
            latest.dedicated_probe_model_path = Some(dest.to_string_lossy().into_owned());
            state.db.save_settings(&latest)?;
            let _ = DownloadProgressEvent {
                asset_id,
                downloaded_bytes: entry.size_bytes,
                total_bytes: entry.size_bytes,
                completed: true,
                phase: DownloadPhase::Completed,
                error: None,
            }
            .emit(app);
            return engine_status_impl(state).await;
        }
    }

    let _ = state.take_download_discarded(&asset_id);
    let token = CancellationToken::new();
    state.register_download(&asset_id, token.clone());
    let _ = DownloadProgressEvent {
        asset_id: asset_id.clone(),
        downloaded_bytes: 0,
        total_bytes: entry.size_bytes,
        completed: false,
        phase: DownloadPhase::Downloading,
        error: None,
    }
    .emit(app);
    let result = ResumableDownloader::download_verified(
        &resolved_url,
        &dest,
        &entry.sha256,
        settings.proxy_url.as_deref(),
        token,
        |downloaded, total| {
            let _ = DownloadProgressEvent {
                asset_id: asset_id.clone(),
                downloaded_bytes: downloaded,
                total_bytes: total,
                completed: total > 0 && downloaded >= total,
                phase: DownloadPhase::Downloading,
                error: None,
            }
            .emit(app);
        },
    )
    .await;
    state.unregister_download(&asset_id);
    if let Err(err) = result {
        match &err {
            CoreError::Cancelled => {
                if state.take_download_discarded(&asset_id) {
                    super::assets::remove_part_file_sync(&dest);
                    let _ = DownloadProgressEvent {
                        asset_id,
                        downloaded_bytes: 0,
                        total_bytes: 0,
                        completed: false,
                        phase: DownloadPhase::Cancelled,
                        error: None,
                    }
                    .emit(app);
                } else {
                    let _ = DownloadProgressEvent {
                        asset_id,
                        downloaded_bytes: 0,
                        total_bytes: entry.size_bytes,
                        completed: false,
                        phase: DownloadPhase::Paused,
                        error: None,
                    }
                    .emit(app);
                }
            }
            other => {
                let _ = DownloadProgressEvent {
                    asset_id,
                    downloaded_bytes: 0,
                    total_bytes: entry.size_bytes,
                    completed: false,
                    phase: DownloadPhase::Failed,
                    error: Some(other.to_payload()),
                }
                .emit(app);
            }
        }
        return Err(err);
    }

    let mut latest = state.db.load_settings()?;
    latest.dedicated_probe_model_path = Some(dest.to_string_lossy().into_owned());
    state.db.save_settings(&latest)?;
    let _ = DownloadProgressEvent {
        asset_id,
        downloaded_bytes: entry.size_bytes,
        total_bytes: entry.size_bytes,
        completed: true,
        phase: DownloadPhase::Completed,
        error: None,
    }
    .emit(app);

    engine_status_impl(state).await
}

/// Deletes the dedicated probe file and clears its path.
#[tauri::command]
#[specta::specta]
pub async fn delete_dedicated_probe(
    state: State<'_, AppState>,
) -> Result<EngineStatusDto, CoreErrorPayload> {
    // Deleting the probe while a pipeline job reads it would race the AUTO detection.
    if state.scheduler.has_active_jobs() {
        return Err(super::to_payload(CoreError::InvalidWorkflow(
            "cannot delete the dedicated probe while pipeline jobs are running".to_string(),
        )));
    }
    let mut settings = state.db.load_settings().map_err(super::to_payload)?;
    if let Some(raw) = settings
        .dedicated_probe_model_path
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        match std::fs::remove_file(raw) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err(super::to_payload(CoreError::Storage(format!(
                    "failed to delete probe file '{raw}': {err}"
                ))))
            }
        }
    }
    settings.dedicated_probe_model_path = None;
    state
        .db
        .save_settings(&settings)
        .map_err(super::to_payload)?;
    engine_status_impl(&state).await.map_err(super::to_payload)
}

/// Reveals a whitelisted path in the OS file manager without granting any `shell:*` capability.
#[tauri::command]
#[specta::specta]
pub async fn reveal_in_file_manager(
    state: State<'_, AppState>,
    path: String,
) -> Result<(), CoreErrorPayload> {
    reveal_in_file_manager_impl(&state, &path).map_err(super::to_payload)
}

pub(crate) fn reveal_in_file_manager_impl(
    state: &AppState,
    path: &str,
) -> mini_sub_core::CoreResult<()> {
    let canonical = validate_reveal_path(state, path)?;
    spawn_reveal(&canonical)
}

/// Resolves the canonical target of a reveal request, rejecting anything outside the whitelist.
///
/// Persisted task source media is accepted as an **exact** file match only: a sibling file in the
/// same directory is never implicitly whitelisted.
pub(crate) fn validate_reveal_path(
    state: &AppState,
    path: &str,
) -> mini_sub_core::CoreResult<PathBuf> {
    let settings = state.db.load_settings()?;
    let whitelist = reveal_whitelist(state, &settings);
    let target = PathBuf::from(path.trim());
    if target.as_os_str().is_empty() {
        return Err(CoreError::Storage("path cannot be empty".to_string()));
    }
    let canonical = std::fs::canonicalize(&target).map_err(|err| {
        CoreError::Storage(format!("cannot locate '{}': {err}", target.display()))
    })?;
    let allowed = whitelist.iter().any(|allowed_path| {
        std::fs::canonicalize(allowed_path)
            .map(|candidate| canonical == candidate || canonical.starts_with(&candidate))
            .unwrap_or(false)
    });
    if allowed {
        return Ok(canonical);
    }
    let matches_task_media = state
        .db
        .list_task_source_media_paths()?
        .iter()
        .filter_map(|raw| std::fs::canonicalize(raw.trim()).ok())
        .any(|task_canonical| task_canonical == canonical);
    if matches_task_media {
        return Ok(canonical);
    }
    Err(CoreError::InvalidWorkflow(format!(
        "path '{}' is outside the managed assets directories",
        canonical.display()
    )))
}

/// Directories the "reveal in file manager" command may open.
fn reveal_whitelist(state: &AppState, settings: &AppSettings) -> Vec<PathBuf> {
    let mut out = vec![
        state.assets_dir.clone(),
        effective_models_dir(settings, &state.assets_dir),
        effective_probe_dir(settings, &state.assets_dir),
        effective_whisper_cli_dir(settings, &state.assets_dir),
    ];
    if let Some(raw) = settings
        .dedicated_probe_model_path
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        if let Some(parent) = Path::new(raw).parent() {
            out.push(parent.to_path_buf());
        }
    }
    for model in &settings.configured_local_models {
        let path = Path::new(&model.path);
        // Imported models may live anywhere (e.g. `Downloads`): whitelist the file itself,
        // never the whole parent directory.
        match model.source {
            mini_sub_core::LocalModelSource::Imported => out.push(path.to_path_buf()),
            mini_sub_core::LocalModelSource::Managed => {
                if let Some(parent) = path.parent() {
                    out.push(parent.to_path_buf());
                }
            }
        }
    }
    let assets = mini_sub_core::resolve_whisper_assets_with_settings(settings, &state.assets_dir);
    for bin in [assets.accel_bin, assets.cpu_bin].into_iter().flatten() {
        if let Some(parent) = bin.parent() {
            out.push(parent.to_path_buf());
        }
    }
    out
}

#[cfg(windows)]
fn spawn_reveal(path: &Path) -> mini_sub_core::CoreResult<()> {
    // `explorer /select,` cannot parse `\\?\` verbatim prefixes: normalize first.
    let raw = path.to_string_lossy();
    let stripped_raw = raw
        .strip_prefix(r"\\?\")
        .map(str::to_string)
        .unwrap_or(raw.into_owned());
    let normalized = PathBuf::from(stripped_raw);
    let mut cmd = std::process::Command::new("explorer");
    if normalized.is_dir() {
        cmd.arg(&normalized);
    } else {
        cmd.arg(format!("/select,{}", normalized.display()));
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|err| CoreError::Storage(format!("cannot open file manager: {err}")))
}

#[cfg(target_os = "macos")]
fn spawn_reveal(path: &Path) -> mini_sub_core::CoreResult<()> {
    std::process::Command::new("open")
        .arg("-R")
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|err| CoreError::Storage(format!("cannot open Finder: {err}")))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn spawn_reveal(path: &Path) -> mini_sub_core::CoreResult<()> {
    let target = if path.is_dir() {
        path.to_path_buf()
    } else {
        path.parent().unwrap_or(path).to_path_buf()
    };
    std::process::Command::new("xdg-open")
        .arg(target)
        .spawn()
        .map(|_| ())
        .map_err(|err| CoreError::Storage(format!("cannot open file manager: {err}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mini_sub_core::{noop_event_sink, AppDatabase};

    fn write_ggml(path: &Path, n_vocab: i32, ftype: i32) {
        let mut header = [0u8; 48];
        header[0..4].copy_from_slice(&0x6767_6d6cu32.to_le_bytes());
        header[4..8].copy_from_slice(&n_vocab.to_le_bytes());
        header[44..48].copy_from_slice(&ftype.to_le_bytes());
        let mut bytes = header.to_vec();
        bytes.extend_from_slice(&[0u8; 16]);
        std::fs::write(path, bytes).unwrap();
    }

    fn state_in(tmp: &tempfile::TempDir) -> AppState {
        AppState::init(
            tmp.path().join("app_data"),
            tmp.path().join("cache"),
            noop_event_sink(),
        )
        .unwrap()
    }

    fn db_of(state: &AppState) -> &Arc<AppDatabase> {
        &state.db
    }

    use std::sync::Arc;

    #[test]
    fn import_local_model_validates_the_ggml_header_and_binds_the_first_fallback() {
        let tmp = tempfile::tempdir().unwrap();
        let state = state_in(&tmp);
        let model = tmp.path().join("ggml-base-q5_1.bin");
        write_ggml(&model, 51_865, 9);

        let imported = import_local_whisper_model_impl(
            &state,
            &model.to_string_lossy(),
            Some("Base import".to_string()),
        )
        .unwrap();
        assert_eq!(imported.display_name, "Base import");
        assert_eq!(imported.arch, mini_sub_core::WhisperModelArch::Multilingual);
        assert_eq!(imported.quantization, "Q5_1");
        assert_eq!(imported.official_tier.as_deref(), Some("base"));
        assert_eq!(imported.source, mini_sub_core::LocalModelSource::Imported);
        assert!(imported.id.starts_with("imported-"));

        let settings = db_of(&state).load_settings().unwrap();
        assert_eq!(settings.configured_local_models.len(), 1);
        assert_eq!(
            settings.asr_fallback_model_ref.as_deref(),
            Some(format!("local:{}", imported.id).as_str())
        );

        // Re-importing the same path is idempotent instead of duplicating the pool.
        let again =
            import_local_whisper_model_impl(&state, &model.to_string_lossy(), None).unwrap();
        assert_eq!(again.id, imported.id);
        assert_eq!(
            db_of(&state)
                .load_settings()
                .unwrap()
                .configured_local_models
                .len(),
            1
        );

        // Reject relative paths, missing files, and non-GGML payloads.
        assert!(import_local_whisper_model_impl(&state, "models/ggml.bin", None).is_err());
        assert!(import_local_whisper_model_impl(
            &state,
            &tmp.path().join("missing.bin").to_string_lossy(),
            None
        )
        .is_err());
        let bogus = tmp.path().join("not-a-model.bin");
        std::fs::write(&bogus, b"plain text that is definitely not ggml").unwrap();
        let err =
            import_local_whisper_model_impl(&state, &bogus.to_string_lossy(), None).unwrap_err();
        assert!(
            matches!(err, CoreError::InvalidWorkflow(ref msg) if msg.contains("invalid GGML model header")),
            "unexpected error: {err:?}"
        );
    }

    #[test]
    fn inspect_ggml_model_rejects_missing_files() {
        assert!(inspect_ggml_model_blocking("D:/definitely/not/here.bin").is_err());
    }

    fn inspect_ggml_model_blocking(path: &str) -> mini_sub_core::CoreResult<GgmlHeaderInfo> {
        let path = PathBuf::from(path.trim());
        if !path.is_file() {
            return Err(CoreError::Storage("missing".to_string()));
        }
        inspect_ggml_header(&path)
    }

    #[tokio::test]
    async fn deleting_a_configured_model_cleans_fallback_and_routes() {
        let tmp = tempfile::tempdir().unwrap();
        let state = state_in(&tmp);
        let model = tmp.path().join("ggml-kotoba-whisper-bilingual-v1.bin");
        write_ggml(&model, 51_865, 8);

        let imported = import_local_whisper_model_impl(
            &state,
            &model.to_string_lossy(),
            Some("Kotoba JA".to_string()),
        )
        .unwrap();
        let mut settings = db_of(&state).load_settings().unwrap();
        settings.asr_language_routes.insert(
            "ja".to_string(),
            mini_sub_core::AsrLanguageRoute {
                model_ref: format!("local:{}", imported.id),
                lock_detected_language: true,
                enabled: true,
            },
        );
        settings.asr_language_routes.insert(
            "zh".to_string(),
            mini_sub_core::AsrLanguageRoute {
                model_ref: "cloud:keep-me".to_string(),
                lock_detected_language: true,
                enabled: true,
            },
        );
        db_of(&state).save_settings(&settings).unwrap();

        // "Remove record only" keeps the file on disk.
        delete_configured_local_model_impl(&state, &imported.id, false)
            .await
            .unwrap();
        assert!(model.is_file(), "record-only deletion must keep the file");
        let after = db_of(&state).load_settings().unwrap();
        assert!(after.configured_local_models.is_empty());
        assert!(after.asr_fallback_model_ref.is_none());
        assert!(!after.asr_language_routes.contains_key("ja"));
        assert!(
            after.asr_language_routes.contains_key("zh"),
            "unrelated routes must survive"
        );

        // Re-importing and deleting with the file flag really removes the payload.
        let imported =
            import_local_whisper_model_impl(&state, &model.to_string_lossy(), None).unwrap();
        delete_configured_local_model_impl(&state, &imported.id, true)
            .await
            .unwrap();
        assert!(!model.exists());

        assert!(
            delete_configured_local_model_impl(&state, "missing-id", false)
                .await
                .is_err()
        );
    }

    #[test]
    fn storage_dir_probe_reports_writability_and_free_space() {
        let tmp = tempfile::tempdir().unwrap();
        let nested = tmp.path().join("models-target");
        let check = validate_storage_dir_impl(&nested.to_string_lossy()).unwrap();
        assert!(check.writable);
        assert!(!check.exists, "the probe reports the pre-existing state");
        assert!(nested.is_dir());
        assert!(
            check.free_bytes > 0,
            "a real volume must report free space: {}",
            check.free_bytes
        );

        // No probe files may be left behind.
        let leftovers: Vec<_> = std::fs::read_dir(&nested)
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert!(leftovers.is_empty());

        assert!(validate_storage_dir_impl("relative/dir").is_err());
        assert!(validate_storage_dir_impl("   ").is_err());
    }

    #[tokio::test]
    async fn changing_the_model_directory_migrates_files_and_repoints_settings() {
        let tmp = tempfile::tempdir().unwrap();
        let state = state_in(&tmp);
        let source_dir = state.assets_dir.join("models");
        std::fs::create_dir_all(&source_dir).unwrap();
        let model = source_dir.join("ggml-medium-q5_0.bin");
        write_ggml(&model, 51_865, 8);

        let imported =
            import_local_whisper_model_impl(&state, &model.to_string_lossy(), None).unwrap();
        // Promote the imported record to a managed download so the migration owns its file.
        let mut settings = db_of(&state).load_settings().unwrap();
        settings.local_asr.model_path = Some(model.to_string_lossy().into_owned());
        for model in &mut settings.configured_local_models {
            if model.id == imported.id {
                model.source = mini_sub_core::LocalModelSource::Managed;
            }
        }
        db_of(&state).save_settings(&settings).unwrap();

        let target = tmp.path().join("foreign-models");
        update_storage_dir_impl(&state, "model", &target.to_string_lossy(), true)
            .await
            .unwrap();

        let moved = target.join("ggml-medium-q5_0.bin");
        assert!(moved.is_file(), "the model must be migrated");
        assert!(
            !model.exists(),
            "the source copy must be removed after verification"
        );

        let after = db_of(&state).load_settings().unwrap();
        assert_eq!(
            after.model_download_dir.as_deref(),
            Some(target.to_string_lossy().as_ref())
        );
        assert_eq!(
            after.local_asr.model_path.as_deref(),
            Some(moved.to_string_lossy().as_ref())
        );
        assert_eq!(
            after.configured_local_models[0].path,
            moved.to_string_lossy(),
            "pool entries must follow the migration"
        );
        assert_eq!(after.configured_local_models[0].id, imported.id);

        // An unknown target is rejected instead of silently doing nothing.
        assert!(
            update_storage_dir_impl(&state, "fonts", &target.to_string_lossy(), false)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn migration_refuses_nested_targets_and_never_touches_imported_models() {
        let tmp = tempfile::tempdir().unwrap();
        let state = state_in(&tmp);
        let source_dir = state.assets_dir.join("models");
        std::fs::create_dir_all(&source_dir).unwrap();
        let managed_model = source_dir.join("ggml-base-q5_1.bin");
        write_ggml(&managed_model, 51_865, 9);
        let imported_model = tmp.path().join("user-imports").join("ggml-kotoba.bin");
        std::fs::create_dir_all(imported_model.parent().unwrap()).unwrap();
        write_ggml(&imported_model, 51_865, 8);
        let unrelated = source_dir.join("unrelated.txt");
        std::fs::write(&unrelated, b"user file").unwrap();

        // Managed download registered in the pool.
        let mut settings = db_of(&state).load_settings().unwrap();
        settings.configured_local_models = vec![ConfiguredLocalModel {
            id: "managed-1".into(),
            display_name: "base".into(),
            file_name: "ggml-base-q5_1.bin".into(),
            path: managed_model.to_string_lossy().into_owned(),
            size_bytes: 64,
            source: mini_sub_core::LocalModelSource::Managed,
            quantization: "Q5_1".into(),
            arch: mini_sub_core::WhisperModelArch::Multilingual,
            official_tier: Some("base".into()),
        }];
        db_of(&state).save_settings(&settings).unwrap();
        // Imported model registered via the import command keeps its Imported source.
        let imported =
            import_local_whisper_model_impl(&state, &imported_model.to_string_lossy(), None)
                .unwrap();
        assert_eq!(imported.source, mini_sub_core::LocalModelSource::Imported);

        // A nested target must be rejected up-front instead of recursing into itself.
        let nested = source_dir.join("nested");
        let err = update_storage_dir_impl(&state, "model", &nested.to_string_lossy(), true)
            .await
            .unwrap_err();
        assert!(
            matches!(err, CoreError::InvalidWorkflow(ref msg) if msg.contains("must not be inside")),
            "unexpected error: {err:?}"
        );
        assert!(
            managed_model.is_file(),
            "the rejected migration must not move anything"
        );

        // A real migration moves only the managed model; imported files stay put and the
        // unrelated file in the old directory is never deleted.
        let target = tmp.path().join("new-models");
        update_storage_dir_impl(&state, "model", &target.to_string_lossy(), true)
            .await
            .unwrap();

        assert!(target.join("ggml-base-q5_1.bin").is_file());
        assert!(!managed_model.exists(), "managed source must be moved");
        assert!(
            imported_model.is_file(),
            "imported models must never be touched"
        );
        assert!(
            unrelated.is_file(),
            "unrelated files in the old directory must survive"
        );

        let after = db_of(&state).load_settings().unwrap();
        let managed_after = after
            .configured_local_models
            .iter()
            .find(|m| m.id == "managed-1")
            .unwrap();
        assert_eq!(
            managed_after.path,
            target.join("ggml-base-q5_1.bin").to_string_lossy()
        );
        let imported_after = after
            .configured_local_models
            .iter()
            .find(|m| m.id == imported.id)
            .unwrap();
        assert_eq!(
            imported_after.path,
            imported_model.to_string_lossy(),
            "imported path must not be repointed"
        );
    }

    #[tokio::test]
    async fn migration_tolerates_drive_and_directory_casing_differences() {
        let tmp = tempfile::tempdir().unwrap();
        let state = state_in(&tmp);
        // Register the managed model with a deliberately different drive/dir casing than the
        // effective old dir derives from `assets_dir` (Windows is case-insensitive).
        let real_model = state.assets_dir.join("models").join("ggml-base-q5_1.bin");
        std::fs::create_dir_all(real_model.parent().unwrap()).unwrap();
        write_ggml(&real_model, 51_865, 9);
        let cased_path = {
            // Lower-case the whole string: on a case-preserving FS at least one segment will
            // differ in case from the canonical form (skip when the tempdir is already lower).
            let lower = real_model.to_string_lossy().to_lowercase();
            // Skip when the tempdir is already lower-case or the filesystem is case-sensitive.
            if lower == real_model.to_string_lossy() || !Path::new(&lower).is_file() {
                return;
            }
            lower
        };

        let mut settings = db_of(&state).load_settings().unwrap();
        settings.configured_local_models = vec![ConfiguredLocalModel {
            id: "managed-case".into(),
            display_name: "base".into(),
            file_name: "ggml-base-q5_1.bin".into(),
            path: cased_path.clone(),
            size_bytes: 64,
            source: mini_sub_core::LocalModelSource::Managed,
            quantization: "Q5_1".into(),
            arch: mini_sub_core::WhisperModelArch::Multilingual,
            official_tier: Some("base".into()),
        }];
        settings.local_asr.model_path = Some(cased_path.clone());
        db_of(&state).save_settings(&settings).unwrap();

        let target = tmp.path().join("cased-target");
        update_storage_dir_impl(&state, "model", &target.to_string_lossy(), true)
            .await
            .unwrap();

        assert!(
            target.join("ggml-base-q5_1.bin").is_file(),
            "the casing-drifted model must still be migrated"
        );
        assert!(!real_model.exists());
        let after = db_of(&state).load_settings().unwrap();
        assert_eq!(
            after.configured_local_models[0].path,
            target.join("ggml-base-q5_1.bin").to_string_lossy(),
            "pool path must be repointed despite casing drift"
        );
        assert_eq!(
            after.local_asr.model_path.as_deref(),
            Some(target.join("ggml-base-q5_1.bin").to_string_lossy().as_ref())
        );
    }

    #[test]
    fn equivalent_and_case_insensitive_paths_are_detected() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("Models");
        std::fs::create_dir_all(&dir).unwrap();
        assert!(paths_equivalent(&dir, &dir));
        assert!(paths_equivalent(&dir, &tmp.path().join("models")));
        assert!(!paths_equivalent(&dir, &tmp.path().join("other")));
        assert!(is_inside(&dir.join("sub"), &dir));
        assert!(!is_inside(&tmp.path().join("elsewhere"), &dir));
    }

    #[test]
    fn custom_model_urls_must_be_https_or_loopback() {
        assert!(validate_custom_model_url("https://example.com/a.bin").is_ok());
        assert!(validate_custom_model_url("http://127.0.0.1:8080/a.bin").is_ok());
        assert!(validate_custom_model_url("http://example.com/a.bin").is_err());
        assert!(validate_custom_model_url("file:///etc/passwd").is_err());
        assert!(validate_custom_model_url("  ").is_err());
    }

    #[test]
    fn reveal_is_restricted_to_the_managed_assets_tree() {
        let tmp = tempfile::tempdir().unwrap();
        let state = state_in(&tmp);
        let inside = state.assets_dir.join("models");
        std::fs::create_dir_all(&inside).unwrap();
        let model = inside.join("ggml-base-q5_1.bin");
        write_ggml(&model, 51_865, 9);
        let mut settings = db_of(&state).load_settings().unwrap();
        settings.configured_local_models.push(ConfiguredLocalModel {
            id: "inside".to_string(),
            display_name: "base".to_string(),
            file_name: "ggml-base-q5_1.bin".to_string(),
            path: model.to_string_lossy().into_owned(),
            size_bytes: 64,
            source: mini_sub_core::LocalModelSource::Imported,
            quantization: "Q5_1".to_string(),
            arch: mini_sub_core::WhisperModelArch::Multilingual,
            official_tier: Some("base".to_string()),
        });
        db_of(&state).save_settings(&settings).unwrap();

        let whitelist = reveal_whitelist(&state, &settings);
        assert!(whitelist.iter().any(|p| p == &inside));

        // An outside path is rejected before any process is spawned.
        let outside = tmp.path().join("elsewhere");
        std::fs::create_dir_all(&outside).unwrap();
        let err = reveal_in_file_manager_impl(&state, &outside.to_string_lossy()).unwrap_err();
        assert!(
            matches!(err, CoreError::InvalidWorkflow(ref msg) if msg.contains("outside")),
            "unexpected error: {err:?}"
        );
        assert!(reveal_in_file_manager_impl(&state, "   ").is_err());
    }

    #[test]
    fn validate_reveal_path_accepts_exact_task_media_but_rejects_siblings() {
        let tmp = tempfile::tempdir().unwrap();
        let state = state_in(&tmp);
        let media_dir = tmp.path().join("imported-media");
        std::fs::create_dir_all(&media_dir).unwrap();
        let media = media_dir.join("episode-01.mp4");
        std::fs::write(&media, b"source media").unwrap();
        let sibling = media_dir.join("unrelated.txt");
        std::fs::write(&sibling, b"must stay private").unwrap();

        // Persist a task whose source media lives outside the managed assets tree.
        let preset = mini_sub_core::WorkflowPreset::builtin_presets()[0].clone();
        let task = mini_sub_core::TaskRecord::new_from_preset(
            "task-reveal",
            media.to_string_lossy().into_owned(),
            &preset,
        );
        db_of(&state).create_task(&task).unwrap();

        // Exact persisted media path is allowed (canonicalized, not parent-directory based).
        let canonical = validate_reveal_path(&state, &media.to_string_lossy()).unwrap();
        assert_eq!(canonical, std::fs::canonicalize(&media).unwrap());

        // A sibling file in the exact same directory must still be rejected.
        let err = validate_reveal_path(&state, &sibling.to_string_lossy()).unwrap_err();
        assert!(
            matches!(err, CoreError::InvalidWorkflow(ref msg) if msg.contains("outside")),
            "unexpected error: {err:?}"
        );
    }

    #[tokio::test]
    async fn update_storage_dir_probe_updates_setting_and_migrates_probe_file() {
        let tmp = tempfile::tempdir().unwrap();
        let state = state_in(&tmp);
        let old_probe_dir = state.assets_dir.join("models").join("probe");
        std::fs::create_dir_all(&old_probe_dir).unwrap();
        let old_probe_file = old_probe_dir.join("ggml-base-q5_1.bin");
        std::fs::write(&old_probe_file, b"probe-bytes").unwrap();

        let mut settings = db_of(&state).load_settings().unwrap();
        settings.dedicated_probe_model_path = Some(old_probe_file.to_string_lossy().into_owned());
        db_of(&state).save_settings(&settings).unwrap();

        let new_probe_dir = tmp.path().join("custom-probe");
        let status =
            update_storage_dir_impl(&state, "probe", &new_probe_dir.to_string_lossy(), true)
                .await
                .unwrap();

        let expected_file = new_probe_dir.join("ggml-base-q5_1.bin");
        assert!(expected_file.is_file());
        assert!(!old_probe_file.exists());
        assert!(status.dedicated_probe_available);
        assert!(paths_equivalent(
            Path::new(&status.effective_probe_download_dir),
            &new_probe_dir
        ));

        let reloaded = db_of(&state).load_settings().unwrap();
        assert_eq!(
            reloaded.dedicated_probe_model_path.as_deref(),
            Some(expected_file.to_string_lossy().as_ref())
        );
    }
}
