use super::{clean_opt_str, detect_system_fonts_async, to_payload};
use crate::events::{DownloadPhase, DownloadProgressEvent};
use crate::state::AppState;
use mini_sub_core::{
    detect_ffprobe_version, effective_models_dir, effective_probe_dir, effective_whisper_cli_dir,
    extract_archive_safely, inspect_ffmpeg_capabilities, inspect_ggml_header,
    load_effective_manifest, probe_network_region, resolve_asset_url, resolve_ffmpeg_bin,
    resolve_ffprobe_bin_opt, validate_path_segment, AppDatabase, AppSettings, AssetEntry,
    AssetKind, ConfiguredLocalModel, CoreError, CoreErrorPayload, EncoderProbeResult,
    EncoderProbeStatus, HardwareEncoder, LocalModelSource, MirrorConfig, NetworkRegionDto,
    ResumableDownloader, SystemFont, WhisperModelArch,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, State};
use tauri_specta::Event as _;
use tokio_util::sync::CancellationToken;

/// Origin classification for a resolved `ffmpeg` / `ffprobe` binary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum BinarySource {
    System,
    Managed,
    Manual,
}

/// Availability status for external media/ASR binaries, Whisper models, and H.264 encoders.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub struct EngineStatusDto {
    pub ffmpeg_available: bool,
    pub ffmpeg_path: Option<String>,
    pub ffmpeg_source: Option<BinarySource>,
    pub ffmpeg_version: Option<String>,
    pub ffprobe_available: bool,
    pub ffprobe_path: Option<String>,
    pub ffprobe_source: Option<BinarySource>,
    pub ffprobe_version: Option<String>,
    pub ffmpeg_supports_libass: bool,
    pub encoder_probes: Vec<EncoderProbeResult>,
    pub whisper_bin_available: bool,
    pub whisper_bin_path: Option<String>,
    pub cpu_whisper_bin_available: bool,
    pub cpu_whisper_bin_path: Option<String>,
    pub whisper_model_available: bool,
    pub whisper_model_path: Option<String>,
    pub whisper_model_name: String,
    pub available_encoders: Vec<HardwareEncoder>,
    /// Runtime existence of every explicitly configured model, keyed by `ConfiguredLocalModel.id`.
    ///
    /// Kept out of the persisted settings so a stale `true` can never survive a file deletion.
    pub local_model_file_exists: BTreeMap<String, bool>,
    pub dedicated_probe_available: bool,
    pub dedicated_probe_path: Option<String>,
    pub effective_whisper_cli_dir: String,
    pub effective_model_download_dir: String,
    pub effective_probe_download_dir: String,
    pub whisper_cli_version: Option<String>,
}

/// Request to download, verify and (when needed) extract an external binary or Whisper model.
///
/// `kind` / `url` / `sha256` may be omitted: the built-in catalog then supplies them for
/// `asset_id`, so the UI never has to hardcode release URLs or checksums.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct DownloadAssetRequest {
    pub asset_id: String,
    #[serde(default)]
    pub kind: Option<AssetKind>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub file_name: Option<String>,
    #[serde(default)]
    pub github_mirror_prefix: Option<String>,
    #[serde(default)]
    pub hf_mirror_base: Option<String>,
    #[serde(default)]
    pub proxy_url: Option<String>,
}

/// One installable row in the "Models & Engines" download list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct DownloadableAssetDto {
    pub id: String,
    pub kind: AssetKind,
    pub display_name: String,
    /// `core` for FFmpeg / whisper-cli, otherwise the `base` / `medium` / `large-v3` model tier.
    pub tier: String,
    pub quantization: Option<String>,
    pub recommended: bool,
    pub url: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub already_installed: bool,
    /// Bytes already present in the `<dest>.part` file, so a restarted app can offer "resume".
    pub partial_bytes: u64,
    /// Manifest v2 recommendation bucket (`fast` / `balanced` / `flagship`); `None` for engines.
    pub slot: Option<String>,
    pub featured: bool,
    pub params_label: Option<String>,
    pub min_whisper_cli_version: Option<String>,
    pub probe_candidate: bool,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub recommended_languages: Vec<String>,
    pub display_titles: BTreeMap<String, String>,
    pub descriptions: BTreeMap<String, String>,
}

/// Result of importing a user-selected local binary or `.bin` model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct ImportAssetResultDto {
    pub engine_status: EngineStatusDto,
    /// `true` when importing `ffmpeg` also registered the `ffprobe` found in the same folder.
    pub auto_linked_ffprobe: bool,
}

/// Result of probing one download host (Hugging Face or GitHub) with the user's draft proxy/mirror.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub struct ConnectivityTargetResult {
    pub target: String,
    pub host: String,
    pub reachable: bool,
    pub latency_ms: Option<u64>,
    pub status_code: Option<u16>,
    pub error: Option<String>,
}

/// Request payload for checking mirror/proxy connectivity without persisting settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type, Default)]
pub struct NetworkConnectivityRequest {
    #[serde(default)]
    pub github_mirror_prefix: Option<String>,
    #[serde(default)]
    pub hf_mirror_base: Option<String>,
    #[serde(default)]
    pub proxy_url: Option<String>,
    #[serde(default)]
    pub include_github: bool,
}

/// Aggregated connectivity probe results.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub struct NetworkConnectivityResultDto {
    pub results: Vec<ConnectivityTargetResult>,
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
    engine_status_impl(&state).await.map_err(to_payload)
}

/// Clears the cached FFmpeg/encoder probe and re-runs real hardware detection.
#[tauri::command]
#[specta::specta]
pub async fn reprobe_media_engines(
    state: State<'_, AppState>,
) -> Result<EngineStatusDto, CoreErrorPayload> {
    {
        let mut cache = state.ffmpeg_probe_cache.lock().await;
        *cache = None;
    }
    engine_status_impl(&state).await.map_err(to_payload)
}

pub(crate) fn classify_binary_source(
    resolved: Option<&Path>,
    configured: Option<&str>,
    assets_dir: &Path,
) -> Option<BinarySource> {
    let resolved_path = resolved?;
    let norm_resolved = normalize_path_for_compare(resolved_path);
    let norm_assets = normalize_path_for_compare(assets_dir);
    if !norm_assets.is_empty()
        && (norm_resolved == norm_assets || norm_resolved.starts_with(&format!("{norm_assets}/")))
    {
        return Some(BinarySource::Managed);
    }
    if configured.map(str::trim).is_some_and(|s| !s.is_empty()) {
        return Some(BinarySource::Manual);
    }
    Some(BinarySource::System)
}

fn normalize_path_for_compare(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let stripped = raw.trim_end_matches('/');
    #[cfg(windows)]
    {
        stripped.to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        stripped.to_string()
    }
}

pub(crate) async fn engine_status_impl(
    state: &AppState,
) -> mini_sub_core::CoreResult<EngineStatusDto> {
    let mut settings = state.db.load_settings()?;
    // Keep detection and execution consistent: persist anything auto-discovered so the
    // pipeline (which reads settings from the DB) sees the same binary paths as the UI.
    if heal_local_asr(&mut settings, &state.assets_dir) {
        let _ = state.db.save_settings(&settings);
    }
    let ffmpeg_path = resolve_ffmpeg_bin(&settings).ok();
    let ffprobe_path = resolve_ffprobe_bin_opt(&settings);

    let ffmpeg_source = classify_binary_source(
        ffmpeg_path.as_deref(),
        settings.ffmpeg_path.as_deref(),
        &state.assets_dir,
    );
    let ffprobe_source = classify_binary_source(
        ffprobe_path.as_deref(),
        settings.ffprobe_path.as_deref(),
        &state.assets_dir,
    );

    let (ffmpeg_version, ffprobe_version, ffmpeg_supports_libass, encoder_probes) =
        match ffmpeg_path.as_deref() {
            Some(ff_path) => {
                let cached = {
                    let guard = state.ffmpeg_probe_cache.lock().await;
                    guard.as_ref().and_then(|entry| {
                        if entry.ffmpeg_path == ff_path && entry.ffprobe_path == ffprobe_path {
                            Some(entry.clone())
                        } else {
                            None
                        }
                    })
                };
                if let Some(hit) = cached {
                    (
                        hit.ffmpeg_version,
                        hit.ffprobe_version,
                        hit.supports_libass,
                        hit.encoder_probes,
                    )
                } else {
                    let probe_opt = ffprobe_path.as_deref();
                    let (caps, fp_ver) =
                        tokio::join!(inspect_ffmpeg_capabilities(ff_path), async {
                            match probe_opt {
                                Some(p) => detect_ffprobe_version(p).await,
                                None => None,
                            }
                        });
                    let entry = crate::state::CachedFfmpegProbe {
                        ffmpeg_path: ff_path.to_path_buf(),
                        ffprobe_path: ffprobe_path.clone(),
                        ffmpeg_version: caps.version.clone(),
                        ffprobe_version: fp_ver.clone(),
                        supports_libass: caps.supports_libass,
                        encoder_probes: caps.encoder_probes.clone(),
                    };
                    {
                        let mut guard = state.ffmpeg_probe_cache.lock().await;
                        *guard = Some(entry);
                    }
                    (
                        caps.version,
                        fp_ver,
                        caps.supports_libass,
                        caps.encoder_probes,
                    )
                }
            }
            None => {
                let fp_ver = match ffprobe_path.as_deref() {
                    Some(p) => detect_ffprobe_version(p).await,
                    None => None,
                };
                (None, fp_ver, false, Vec::new())
            }
        };

    let available_encoders = if ffmpeg_path.is_some() {
        let mut usable: Vec<HardwareEncoder> = encoder_probes
            .iter()
            .filter(|p| p.status != EncoderProbeStatus::Unavailable)
            .map(|p| p.encoder.clone())
            .collect();
        if usable.is_empty() {
            usable.push(HardwareEncoder::SoftwareLibx264);
        }
        usable
    } else {
        Vec::new()
    };

    let whisper_assets =
        mini_sub_core::resolve_whisper_assets_with_settings(&settings, &state.assets_dir);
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
    let whisper_cli_version = detect_whisper_cli_version(whisper_bin.as_deref()).await;

    let mut local_model_file_exists = BTreeMap::new();
    for model in &settings.configured_local_models {
        local_model_file_exists.insert(model.id.clone(), Path::new(&model.path).is_file());
    }
    let dedicated_probe_path = settings
        .dedicated_probe_model_path
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(ToString::to_string);

    Ok(EngineStatusDto {
        ffmpeg_available: ffmpeg_path.is_some(),
        ffmpeg_path: ffmpeg_path.map(|p| p.to_string_lossy().into_owned()),
        ffmpeg_source,
        ffmpeg_version,
        ffprobe_available: ffprobe_path.is_some(),
        ffprobe_path: ffprobe_path.map(|p| p.to_string_lossy().into_owned()),
        ffprobe_source,
        ffprobe_version,
        ffmpeg_supports_libass,
        encoder_probes,
        whisper_bin_available: whisper_bin.is_some(),
        whisper_bin_path: whisper_bin,
        cpu_whisper_bin_available: cpu_whisper_bin.is_some(),
        cpu_whisper_bin_path: cpu_whisper_bin,
        whisper_model_available: whisper_model.is_some(),
        whisper_model_path: whisper_model,
        whisper_model_name,
        available_encoders,
        local_model_file_exists,
        dedicated_probe_available: dedicated_probe_path
            .as_deref()
            .is_some_and(|p| Path::new(p).is_file()),
        dedicated_probe_path,
        effective_whisper_cli_dir: effective_whisper_cli_dir(&settings, &state.assets_dir)
            .to_string_lossy()
            .into_owned(),
        effective_model_download_dir: effective_models_dir(&settings, &state.assets_dir)
            .to_string_lossy()
            .into_owned(),
        effective_probe_download_dir: effective_probe_dir(&settings, &state.assets_dir)
            .to_string_lossy()
            .into_owned(),
        whisper_cli_version,
    })
}

/// Hard cap for the `--version` probe so a wedged binary can never stall engine detection.
const WHISPER_VERSION_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

/// Windows: never flash a console window for a background probe.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Reads `whisper-cli --version`, returning a normalized `major.minor.patch` when printable.
///
/// Async with a 2 s timeout and `CREATE_NO_WINDOW` on Windows: an unknown flag, a stubbed binary,
/// or a hung process simply yields `None` and the manifest version filter is skipped.
async fn detect_whisper_cli_version(bin: Option<&str>) -> Option<String> {
    let bin = bin.map(str::trim).filter(|p| !p.is_empty())?;
    let bin_path = PathBuf::from(bin);

    let output = tokio::time::timeout(WHISPER_VERSION_TIMEOUT, async {
        tokio::task::spawn_blocking(move || {
            let mut cmd = std::process::Command::new(&bin_path);
            cmd.arg("--version")
                .stdin(std::process::Stdio::null())
                .stderr(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(CREATE_NO_WINDOW);
            }
            cmd.output().ok()
        })
        .await
        .ok()?
    })
    .await
    .ok()??;

    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    parse_whisper_cli_version_output(&text)
}

/// Extracts a dotted `major.minor.patch` version string (e.g. `1.7.4`) from `whisper-cli --version`.
///
/// Rejects bare integers (`"1"`) and two-part GPU specs (`"compute capability 8.9"`) so runtime
/// banners are never mistaken for a version number.
fn parse_whisper_cli_version_output(text: &str) -> Option<String> {
    let pick_triplet = |line: &str| {
        line.split_whitespace().find_map(|token| {
            let trimmed = token
                .trim_matches(|ch: char| matches!(ch, ',' | ';' | ':' | '(' | ')' | '[' | ']'));
            if trimmed.matches('.').count() < 2 {
                return None;
            }
            mini_sub_core::parse_version_triplet(trimmed)?;
            Some(trimmed.trim_start_matches(['v', 'V']).to_string())
        })
    };

    let candidate_lines = text.lines().filter(|line| {
        let lower = line.to_ascii_lowercase();
        !lower.contains("compute capability")
            && !lower.contains("ggml_cuda_init")
            && !lower.contains("ggml_vulkan")
            && !lower.contains("device ")
    });

    candidate_lines
        .clone()
        .filter(|line| {
            let lower = line.to_ascii_lowercase();
            lower.contains("whisper") || lower.contains("version")
        })
        .find_map(pick_triplet)
        .or_else(|| candidate_lines.filter_map(pick_triplet).next())
}

/// Repairs only the `whisper-cli` binary paths from the effective engine directory and `PATH`.
///
/// Model paths are deliberately **not** touched: `configured_local_models` is the single source of
/// truth, and a directory scan here is exactly the bug that used to resurrect models the user had
/// deleted. `asr_fallback_model_ref` / language routes therefore stay authoritative.
///
/// Returns `true` when the settings changed and should be persisted.
pub(crate) fn heal_local_asr(settings: &mut AppSettings, assets_dir: &Path) -> bool {
    // Settings-aware so `whisper_cli_download_dir` binaries are discovered and healed too.
    let resolved = mini_sub_core::resolve_whisper_assets_with_settings(settings, assets_dir);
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
    changed
}

/// Resolves the catalog entry for `asset_id` from the effective manifest (remote cache or built-in).
pub(crate) fn catalog_entry(assets_dir: &Path, asset_id: &str) -> Option<AssetEntry> {
    let wanted = asset_id.trim();
    load_effective_manifest(assets_dir)
        .assets
        .into_iter()
        .find(|entry| entry.id == wanted)
}

/// Maps Rust's `std::env::consts` target names onto the manifest's `platform` / `arch` columns.
fn runtime_platform() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    }
}

fn runtime_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => other,
    }
}

fn asset_subdir(kind: AssetKind) -> &'static str {
    match kind {
        AssetKind::Ffmpeg => "ffmpeg",
        AssetKind::WhisperCli => "whisper",
        AssetKind::WhisperModel => "models",
    }
}

/// Preferred `whisper-cli` backend per platform, falling back to the CPU build.
fn preferred_whisper_backends() -> &'static [&'static str] {
    match runtime_platform() {
        "darwin" => &["metal", "cpu"],
        _ => &["vulkan", "cpu"],
    }
}

/// Derives the `base` / `medium` / `large-v3` tier from a GGML asset id.
fn model_tier(asset_id: &str) -> String {
    let lower = asset_id.to_ascii_lowercase();
    if lower.contains("large-v3") {
        "large-v3".to_string()
    } else if lower.contains("medium") {
        "medium".to_string()
    } else if lower.contains("base") {
        "base".to_string()
    } else if lower.contains("small") {
        "small".to_string()
    } else if lower.contains("tiny") {
        "tiny".to_string()
    } else {
        "custom".to_string()
    }
}

/// Derives the quantization suffix (`q5_0`, `q5_1`, `q8_0`, `fp16`).
fn model_quantization(asset_id: &str) -> Option<String> {
    let lower = asset_id.to_ascii_lowercase();
    let idx = lower.rfind("-q")?;
    let tail = &lower[idx + 1..];
    let valid = tail.strip_prefix('q').is_some_and(|rest| {
        !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit() || c == '_')
    });
    valid.then(|| tail.to_string())
}

fn display_name_for(entry: &AssetEntry) -> String {
    entry
        .url
        .split(['?', '#'])
        .next()
        .and_then(|base| base.rsplit('/').next())
        .filter(|name| !name.is_empty())
        .unwrap_or(&entry.id)
        .to_string()
}

fn model_storage_filename(entry: &AssetEntry) -> String {
    format!("{}.bin", slugify_asset_id(&entry.id))
}

fn dest_path_for(
    state: &AppState,
    kind: AssetKind,
    entry: &AssetEntry,
) -> mini_sub_core::CoreResult<PathBuf> {
    // A user-configured download directory must own the whole lifecycle, so every path
    // (destination, extraction target, catalog "already installed") resolves through it.
    let settings = state.db.load_settings()?;
    let base = effective_asset_dir(&settings, &state.assets_dir, kind);
    let file_name = if kind == AssetKind::WhisperModel {
        model_storage_filename(entry)
    } else {
        resolve_safe_asset_filename(None, &entry.url, &entry.id)?
    };
    Ok(base.join(file_name))
}

/// Resolves the target file path and expected size for either a normal catalog asset or `probe:<id>`.
pub(crate) fn resolve_dest_for_asset_id(
    state: &AppState,
    asset_id: &str,
) -> Option<(PathBuf, u64)> {
    let clean = asset_id.trim();
    if let Some(raw_id) = clean.strip_prefix("probe:") {
        let entry = catalog_entry(&state.assets_dir, raw_id)?;
        let settings = state.db.load_settings().ok()?;
        let probe_dir = effective_probe_dir(&settings, &state.assets_dir);
        return Some((
            probe_dir.join(model_storage_filename(&entry)),
            entry.size_bytes,
        ));
    }
    let entry = catalog_entry(&state.assets_dir, clean)?;
    let dest = dest_path_for(state, entry.kind, &entry).ok()?;
    Some((dest, entry.size_bytes))
}

/// Removes `<dest>.part` when present.
pub(crate) fn remove_part_file_sync(dest: &Path) {
    let mut part = dest.as_os_str().to_os_string();
    part.push(".part");
    let _ = std::fs::remove_file(PathBuf::from(part));
}

/// Checks synchronously whether `path` exists and matches `expected_sha256`.
pub(crate) fn file_sha256_matches_sync(path: &Path, expected_sha256: &str) -> bool {
    mini_sub_core::file_sha256_matches_sync(path, expected_sha256)
}

/// Effective directory for one asset kind, honoring `model_download_dir` / `whisper_cli_download_dir`.
pub(crate) fn effective_asset_dir(
    settings: &AppSettings,
    assets_dir: &Path,
    kind: AssetKind,
) -> PathBuf {
    match kind {
        AssetKind::WhisperModel => effective_models_dir(settings, assets_dir),
        AssetKind::WhisperCli => effective_whisper_cli_dir(settings, assets_dir),
        AssetKind::Ffmpeg => assets_dir.join(asset_subdir(kind)),
    }
}

/// Lists installable assets for the current OS/arch with install and resume state.
#[tauri::command]
#[specta::specta]
pub async fn list_downloadable_assets(
    state: State<'_, AppState>,
) -> Result<Vec<DownloadableAssetDto>, CoreErrorPayload> {
    list_downloadable_assets_impl(&state).map_err(to_payload)
}

pub(crate) fn list_downloadable_assets_impl(
    state: &AppState,
) -> mini_sub_core::CoreResult<Vec<DownloadableAssetDto>> {
    let manifest = load_effective_manifest(&state.assets_dir);
    let platform = runtime_platform();
    let arch = runtime_arch();
    let settings = state.db.load_settings()?;
    let mut out: Vec<DownloadableAssetDto> = Vec::new();

    for kind in [AssetKind::Ffmpeg, AssetKind::WhisperCli] {
        let backends: &[&str] = match kind {
            AssetKind::WhisperCli => preferred_whisper_backends(),
            _ => &["static"],
        };
        let entry = backends
            .iter()
            .find_map(|backend| manifest.find_asset(kind, platform, arch, backend).cloned());
        let Some(entry) = entry else {
            continue;
        };
        let dest = dest_path_for(state, kind, &entry)?;
        out.push(DownloadableAssetDto {
            id: entry.id.clone(),
            kind,
            display_name: display_name_for(&entry),
            tier: "core".to_string(),
            quantization: None,
            recommended: true,
            url: entry.url.clone(),
            sha256: entry.sha256.clone(),
            size_bytes: entry.size_bytes,
            already_installed: binary_already_installed(state, &settings, kind),
            partial_bytes: partial_bytes(&dest),
            slot: entry.slot.clone(),
            featured: entry.featured,
            params_label: entry.params_label.clone(),
            min_whisper_cli_version: entry.min_whisper_cli_version.clone(),
            probe_candidate: entry.probe_candidate,
            category: None,
            recommended_languages: Vec::new(),
            display_titles: entry.display_titles.clone(),
            descriptions: entry.descriptions.clone(),
        });
    }

    for entry in manifest
        .assets
        .iter()
        .filter(|entry| entry.kind == AssetKind::WhisperModel)
    {
        let dest = dest_path_for(state, AssetKind::WhisperModel, entry)?;
        let tier = model_tier(&entry.id);
        let managed_id = format!("managed-{}", slugify_asset_id(&entry.id));
        let expected_name = model_storage_filename(entry);
        let already_installed = settings.configured_local_models.iter().any(|model| {
            let matches_entry = model.id == managed_id
                || model.file_name.eq_ignore_ascii_case(&expected_name)
                || Path::new(&model.path) == dest.as_path();
            matches_entry && Path::new(&model.path).is_file()
        }) || dest.is_file();
        out.push(DownloadableAssetDto {
            id: entry.id.clone(),
            kind: AssetKind::WhisperModel,
            display_name: entry.display_title(&settings.ui_language),
            recommended: entry.recommended || tier == "medium",
            quantization: entry
                .quantization
                .clone()
                .or_else(|| model_quantization(&entry.id))
                .or_else(|| Some("fp16".to_string())),
            tier,
            url: entry.url.clone(),
            sha256: entry.sha256.clone(),
            size_bytes: entry.size_bytes,
            already_installed,
            partial_bytes: partial_bytes(&dest),
            slot: entry.slot.clone(),
            featured: entry.featured,
            params_label: entry.params_label.clone(),
            min_whisper_cli_version: entry.min_whisper_cli_version.clone(),
            probe_candidate: entry.probe_candidate,
            category: entry.category.clone(),
            recommended_languages: entry.recommended_languages.clone(),
            display_titles: entry.display_titles.clone(),
            descriptions: entry.descriptions.clone(),
        });
    }

    Ok(out)
}

/// Whether an extracted media engine is already usable.
///
/// The archive that produced it is deleted right after extraction, so `dest.is_file()` can never
/// be the signal — it would report "not installed" forever after a successful download. Instead we
/// ask the same resolver the pipeline uses, which covers managed assets, explicit paths and `PATH`.
fn binary_already_installed(state: &AppState, settings: &AppSettings, kind: AssetKind) -> bool {
    match kind {
        // FFmpeg without ffprobe cannot probe media, so both halves are required.
        AssetKind::Ffmpeg => {
            resolve_ffmpeg_bin(settings).is_ok() && resolve_ffprobe_bin_opt(settings).is_some()
        }
        AssetKind::WhisperCli => {
            mini_sub_core::resolve_whisper_assets_with_settings(settings, &state.assets_dir)
                .accel_bin
                .is_some()
        }
        AssetKind::WhisperModel => settings
            .local_asr
            .model_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|raw| Path::new(raw).is_file())
            .unwrap_or(false),
    }
}

/// Length of the `<dest>.part` resume file, or 0 when the download never started.
fn partial_bytes(dest: &Path) -> u64 {
    let mut part = dest.as_os_str().to_os_string();
    part.push(".part");
    std::fs::metadata(PathBuf::from(part))
        .map(|meta| meta.len())
        .unwrap_or(0)
}

/// Cancels an in-flight download while keeping its `.part` file for a later resume.
#[tauri::command]
#[specta::specta]
pub async fn pause_asset_download(
    app: AppHandle,
    state: State<'_, AppState>,
    asset_id: String,
) -> Result<bool, CoreErrorPayload> {
    let clean_id = asset_id.trim().to_string();
    let cancelled = state.cancel_download(&clean_id);
    let (downloaded_bytes, total_bytes) = resolve_dest_for_asset_id(&state, &clean_id)
        .map(|(dest, size)| (partial_bytes(&dest), size))
        .unwrap_or((0, 0));

    let _ = DownloadProgressEvent {
        asset_id: clean_id,
        downloaded_bytes,
        total_bytes,
        completed: false,
        phase: DownloadPhase::Paused,
        error: None,
    }
    .emit(&app);

    Ok(cancelled)
}

/// Cancels an in-flight (or paused) download and deletes its `.part` residue file.
#[tauri::command]
#[specta::specta]
pub async fn cancel_asset_download(
    app: AppHandle,
    state: State<'_, AppState>,
    asset_id: String,
) -> Result<bool, CoreErrorPayload> {
    let clean_id = asset_id.trim().to_string();
    state.mark_download_discarded(&clean_id);
    let cancelled = state.cancel_download(&clean_id);
    if let Some((dest, _)) = resolve_dest_for_asset_id(&state, &clean_id) {
        remove_part_file_sync(&dest);
    }
    if !cancelled {
        // No running task will consume the discard flag (e.g. cancelling an already-paused item);
        // clear it now so a future pause does not delete the new `.part` file.
        let _ = state.take_download_discarded(&clean_id);
    }

    let _ = DownloadProgressEvent {
        asset_id: clean_id,
        downloaded_bytes: 0,
        total_bytes: 0,
        completed: false,
        phase: DownloadPhase::Cancelled,
        error: None,
    }
    .emit(&app);

    Ok(cancelled)
}

/// Probes Hugging Face (and optionally GitHub) with a 5-second HEAD request using draft proxy/mirror settings.
#[tauri::command]
#[specta::specta]
pub async fn test_network_connectivity(
    request: NetworkConnectivityRequest,
) -> Result<NetworkConnectivityResultDto, CoreErrorPayload> {
    let mirrors = MirrorConfig {
        github_mirror_prefix: clean_opt_str(request.github_mirror_prefix),
        hf_mirror_base: clean_opt_str(request.hf_mirror_base),
        proxy_url: clean_opt_str(request.proxy_url),
    };
    let mut targets: Vec<(&'static str, String)> = vec![(
        "huggingface",
        resolve_asset_url(
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_1.bin",
            &mirrors,
        ),
    )];
    if request.include_github {
        targets.push((
            "github",
            resolve_asset_url(
                "https://github.com/mini-sub-tran/mini-sub-tran/releases/latest",
                &mirrors,
            ),
        ));
    }

    let mut results = Vec::with_capacity(targets.len());
    for (target, url) in targets {
        let probed = mini_sub_core::probe_url_head(&url, mirrors.proxy_url.as_deref()).await;
        results.push(ConnectivityTargetResult {
            target: target.to_string(),
            host: probed.host,
            reachable: probed.reachable,
            latency_ms: probed.latency_ms,
            status_code: probed.status_code,
            error: probed.error,
        });
    }

    Ok(NetworkConnectivityResultDto { results })
}

/// Silently probes the network region once and caches the result for the whole session.
#[tauri::command]
#[specta::specta]
pub async fn detect_network_region(
    state: State<'_, AppState>,
) -> Result<NetworkRegionDto, CoreErrorPayload> {
    let dto = state
        .detected_region
        .get_or_init(probe_network_region)
        .await
        .clone();
    Ok(dto)
}

/// Downloads an asset with mirror/proxy rewriting, HTTP Range resume, SHA-256 verification,
/// safe extraction and progress phases.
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

    let catalog = catalog_entry(&state.assets_dir, &request.asset_id);
    let kind = match request
        .kind
        .or_else(|| catalog.as_ref().map(|entry| entry.kind))
    {
        Some(kind) => kind,
        None => {
            return Err(to_payload(CoreError::Storage(format!(
                "unknown asset id '{}': supply kind/url/sha256 explicitly",
                request.asset_id
            ))))
        }
    };
    let url = match clean_opt_str(request.url.clone())
        .or_else(|| catalog.as_ref().map(|entry| entry.url.clone()))
    {
        Some(url) => url,
        None => {
            return Err(to_payload(CoreError::Storage(
                "download request is missing a url".to_string(),
            )))
        }
    };
    let sha256 = match clean_opt_str(request.sha256.clone())
        .or_else(|| catalog.as_ref().map(|entry| entry.sha256.clone()))
    {
        Some(sha) => sha,
        None => {
            return Err(to_payload(CoreError::Storage(
                "download request is missing a sha256 checksum".to_string(),
            )))
        }
    };

    let resolved_url = resolve_asset_url(&url, &mirrors);
    let effective_dir = effective_asset_dir(&initial_settings, &state.assets_dir, kind);
    let file_name = if let Some(explicit) = clean_opt_str(request.file_name) {
        resolve_safe_asset_filename(Some(explicit), &url, &request.asset_id).map_err(to_payload)?
    } else if kind == AssetKind::WhisperModel {
        catalog
            .as_ref()
            .map(model_storage_filename)
            .unwrap_or_else(|| format!("{}.bin", slugify_asset_id(&request.asset_id)))
    } else {
        resolve_safe_asset_filename(None, &url, &request.asset_id).map_err(to_payload)?
    };
    let dest = effective_dir.join(&file_name);
    let asset_id = request.asset_id.trim().to_string();
    let expected_total = catalog.as_ref().map(|entry| entry.size_bytes).unwrap_or(0);

    // Pre-download deduplication: skip network download when a matching verified model already exists.
    if kind == AssetKind::WhisperModel && dest.is_file() {
        let dest_check = dest.clone();
        let sha_check = sha256.clone();
        let already_valid =
            tokio::task::spawn_blocking(move || file_sha256_matches_sync(&dest_check, &sha_check))
                .await
                .unwrap_or(false);
        if already_valid {
            let dest_str = dest.to_string_lossy().into_owned();
            persist_downloaded_asset_settings(&state.db, kind, &asset_id, &file_name, &dest_str)
                .map_err(to_payload)?;
            let _ = DownloadProgressEvent {
                asset_id,
                downloaded_bytes: expected_total,
                total_bytes: expected_total,
                completed: true,
                phase: DownloadPhase::Completed,
                error: None,
            }
            .emit(&app);
            return Ok(dest_str);
        }
    }

    let _ = state.take_download_discarded(&asset_id);
    let token = CancellationToken::new();
    state.register_download(&asset_id, token.clone());

    let result = run_download(
        &app,
        &state,
        &asset_id,
        kind,
        &resolved_url,
        &dest,
        &effective_dir,
        &sha256,
        mirrors.proxy_url.as_deref(),
        expected_total,
        token,
    )
    .await;

    state.unregister_download(&asset_id);
    result.map_err(to_payload)
}

#[allow(clippy::too_many_arguments)]
async fn run_download(
    app: &AppHandle,
    state: &AppState,
    asset_id: &str,
    kind: AssetKind,
    resolved_url: &str,
    dest: &Path,
    extract_dir: &Path,
    sha256: &str,
    proxy_url: Option<&str>,
    expected_total: u64,
    token: CancellationToken,
) -> mini_sub_core::CoreResult<String> {
    let emit_phase = |phase: DownloadPhase,
                      downloaded: u64,
                      total: u64,
                      completed: bool,
                      error: Option<CoreErrorPayload>| {
        let _ = DownloadProgressEvent {
            asset_id: asset_id.to_string(),
            downloaded_bytes: downloaded,
            total_bytes: total,
            completed,
            phase,
            error,
        }
        .emit(app);
    };

    emit_phase(DownloadPhase::Downloading, 0, expected_total, false, None);

    let app_for_progress = app.clone();
    let asset_id_for_progress = asset_id.to_string();
    let progress = move |downloaded_bytes: u64, total_bytes: u64| {
        let completed = total_bytes > 0 && downloaded_bytes >= total_bytes;
        let _ = DownloadProgressEvent {
            asset_id: asset_id_for_progress.clone(),
            downloaded_bytes,
            total_bytes,
            completed: false,
            phase: if completed {
                DownloadPhase::Verifying
            } else {
                DownloadPhase::Downloading
            },
            error: None,
        }
        .emit(&app_for_progress);
    };

    if let Err(err) = ResumableDownloader::download_verified(
        resolved_url,
        dest,
        sha256,
        proxy_url,
        token.clone(),
        progress,
    )
    .await
    {
        let (downloaded, total) = (partial_bytes(dest), expected_total);
        return match err {
            CoreError::Cancelled => {
                if state.take_download_discarded(asset_id) {
                    remove_part_file_sync(dest);
                    emit_phase(DownloadPhase::Cancelled, 0, 0, false, None);
                } else {
                    // Report the bytes already on disk so the UI can offer "resume" with real progress.
                    emit_phase(DownloadPhase::Paused, downloaded, total, false, None);
                }
                Err(CoreError::Cancelled)
            }
            other => {
                let payload = other.to_payload();
                emit_phase(
                    DownloadPhase::Failed,
                    downloaded,
                    total,
                    false,
                    Some(payload),
                );
                Err(other)
            }
        };
    }

    if !is_archive_filename(&file_name_of(dest)) {
        emit_phase(
            DownloadPhase::Verifying,
            expected_total,
            expected_total,
            false,
            None,
        );
        #[cfg(unix)]
        if matches!(kind, AssetKind::Ffmpeg | AssetKind::WhisperCli) {
            use std::os::unix::fs::PermissionsExt;
            if let Ok(meta) = std::fs::metadata(dest) {
                let mut perms = meta.permissions();
                perms.set_mode(0o755);
                let _ = std::fs::set_permissions(dest, perms);
            }
        }
        let dest_str = dest.to_string_lossy().into_owned();
        persist_downloaded_asset_settings(
            &state.db,
            kind,
            asset_id,
            &file_name_of(dest),
            &dest_str,
        )?;
        if matches!(kind, AssetKind::Ffmpeg) {
            let mut cache = state.ffmpeg_probe_cache.lock().await;
            *cache = None;
        }
        emit_phase(
            DownloadPhase::Completed,
            expected_total.max(std::fs::metadata(dest).map(|m| m.len()).unwrap_or(0)),
            expected_total,
            true,
            None,
        );
        return Ok(dest_str);
    }

    emit_phase(
        DownloadPhase::Extracting,
        expected_total,
        expected_total,
        false,
        None,
    );
    let archive = dest.to_path_buf();
    let target_dir = extract_dir.to_path_buf();
    let extracted =
        tokio::task::spawn_blocking(move || extract_archive_safely(&archive, &target_dir, kind))
            .await
            .map_err(|err| {
                CoreError::Storage(format!("extraction task failed to join: {err}"))
            })??;

    // The archive itself is only an intermediate artifact once its payload is in place.
    let _ = std::fs::remove_file(dest);

    let primary = extracted.primary_bin.to_string_lossy().into_owned();
    persist_extracted_asset_settings(
        &state.db,
        kind,
        asset_id,
        &primary,
        extracted
            .companion_ffprobe
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned()),
    )?;
    if matches!(kind, AssetKind::Ffmpeg) {
        let mut cache = state.ffmpeg_probe_cache.lock().await;
        *cache = None;
    }

    emit_phase(
        DownloadPhase::Completed,
        expected_total,
        expected_total,
        true,
        None,
    );
    Ok(primary)
}

fn file_name_of(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_string()
}

/// Persists an extracted asset, wiring `ffprobe` next to `ffmpeg` and model paths when relevant.
pub(crate) fn persist_extracted_asset_settings(
    db: &AppDatabase,
    kind: AssetKind,
    asset_id: &str,
    primary_path: &str,
    companion_ffprobe: Option<String>,
) -> mini_sub_core::CoreResult<()> {
    static SETTINGS_MERGE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = SETTINGS_MERGE_LOCK
        .lock()
        .map_err(|_| CoreError::Storage("settings merge lock poisoned".to_string()))?;
    let mut latest = db.load_settings()?;

    match kind {
        AssetKind::Ffmpeg => {
            latest.ffmpeg_path = Some(primary_path.to_string());
            if let Some(ffprobe) = companion_ffprobe {
                latest.ffprobe_path = Some(ffprobe);
            }
        }
        AssetKind::WhisperCli => {
            if asset_id.to_ascii_lowercase().contains("cpu") {
                latest.local_asr.cpu_whisper_bin_path = Some(primary_path.to_string());
            } else {
                latest.local_asr.whisper_bin_path = Some(primary_path.to_string());
            }
        }
        AssetKind::WhisperModel => {
            latest.local_asr.model_path = Some(primary_path.to_string());
            latest.local_asr.model_name = asset_id.to_string();
        }
    }

    db.save_settings(&latest)?;
    Ok(())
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
            // Register the download in the explicit pool: the pool, not the file system, is what
            // the UI and the router read, so a later deletion cannot be silently undone by a scan.
            let path = Path::new(dest_str);
            let header = inspect_ggml_header(path).ok();
            let raw_stem = file_name.trim_end_matches(".bin");
            let official_tier = mini_sub_core::infer_official_tier(file_name);
            let model_id = format!("managed-{}", slugify_asset_id(asset_id));
            if !settings
                .configured_local_models
                .iter()
                .any(|existing| existing.path == dest_str)
            {
                settings.configured_local_models.push(ConfiguredLocalModel {
                    id: model_id.clone(),
                    display_name: official_tier
                        .clone()
                        .unwrap_or_else(|| raw_stem.to_string()),
                    file_name: file_name.to_string(),
                    path: dest_str.to_string(),
                    size_bytes: header.as_ref().map(|h| h.size_bytes).unwrap_or(0),
                    source: LocalModelSource::Managed,
                    quantization: header
                        .as_ref()
                        .map(|h| h.quantization.clone())
                        .unwrap_or_else(|| "GGML".to_string()),
                    arch: header
                        .as_ref()
                        .map(|h| h.arch)
                        .unwrap_or(WhisperModelArch::Unknown),
                    official_tier: official_tier.clone(),
                });
            }
            settings.local_asr.model_path = Some(dest_str.to_string());
            settings.local_asr.model_name = official_tier.unwrap_or_else(|| raw_stem.to_string());
            // The first usable model becomes the mandatory fallback automatically.
            if settings.asr_fallback_model_ref.is_none() {
                settings.asr_fallback_model_ref = Some(format!("local:{model_id}"));
            }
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

/// Stable, filesystem-safe suffix for a pool id derived from a manifest asset id.
pub(crate) fn slugify_asset_id(asset_id: &str) -> String {
    let mut out = String::with_capacity(asset_id.len());
    for ch in asset_id.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "model".to_string()
    } else {
        trimmed
    }
}

/// Validates and registers a user-selected local `ffmpeg`, `ffprobe`, `whisper-cli`, or `.bin` model
/// path, auto-linking a sibling `ffprobe` when `ffmpeg` is imported.
#[tauri::command]
#[specta::specta]
pub async fn import_local_asset(
    state: State<'_, AppState>,
    asset_kind: String,
    source_path: String,
) -> Result<ImportAssetResultDto, CoreErrorPayload> {
    let result = import_local_asset_impl(&state, &asset_kind, &source_path).map_err(to_payload)?;
    if matches!(asset_kind.trim(), "ffmpeg" | "ffprobe") {
        let mut cache = state.ffmpeg_probe_cache.lock().await;
        *cache = None;
    }
    let engine_status = super::assets::engine_status_impl(&state)
        .await
        .map_err(to_payload)?;
    Ok(ImportAssetResultDto {
        engine_status,
        auto_linked_ffprobe: result.auto_linked_ffprobe,
    })
}

/// Internal import result carrying the auto-link flag before the engine status is re-detected.
#[derive(Debug)]
pub(crate) struct ImportOutcome {
    /// Registered absolute path (used by tests and diagnostics).
    #[allow(dead_code)]
    pub path: String,
    pub auto_linked_ffprobe: bool,
}

pub(crate) fn import_local_asset_impl(
    state: &AppState,
    asset_kind: &str,
    source_path: &str,
) -> mini_sub_core::CoreResult<ImportOutcome> {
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
    let mut auto_linked_ffprobe = false;
    match asset_kind.trim().to_ascii_lowercase().as_str() {
        "ffmpeg" => {
            settings.ffmpeg_path = Some(path_str.clone());
            // Importing ffmpeg from a release folder almost always ships ffprobe next to it.
            if ffprobe_is_missing_or_stale(&settings) {
                if let Some(sibling) = find_sibling_ffprobe(&path) {
                    settings.ffprobe_path = Some(sibling.to_string_lossy().into_owned());
                    auto_linked_ffprobe = true;
                }
            }
        }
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
    Ok(ImportOutcome {
        path: path_str,
        auto_linked_ffprobe,
    })
}

fn ffprobe_is_missing_or_stale(settings: &AppSettings) -> bool {
    settings
        .ffprobe_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|raw| !Path::new(raw).is_file())
        .unwrap_or(true)
}

fn find_sibling_ffprobe(ffmpeg_path: &Path) -> Option<PathBuf> {
    let dir = ffmpeg_path.parent()?;
    ["ffprobe", "ffprobe.exe"]
        .iter()
        .map(|name| dir.join(name))
        .find(|candidate| candidate.is_file())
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
    fn heal_local_asr_repairs_binaries_only_and_never_resurrects_models() {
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

        // A stray model file sits in the folder, but nothing may bind it implicitly.
        let model_dir = assets.join("models");
        std::fs::create_dir_all(&model_dir).unwrap();
        std::fs::write(model_dir.join("ggml-base-q5_1.bin"), b"stub").unwrap();

        let mut settings = AppSettings::default();
        assert!(heal_local_asr(&mut settings, &assets));
        assert_eq!(
            settings.local_asr.whisper_bin_path.as_deref(),
            Some(bin.to_string_lossy().as_ref())
        );
        assert_eq!(
            settings.local_asr.model_path, None,
            "scanning must never bind a model path"
        );
        assert!(
            settings.configured_local_models.is_empty(),
            "scanning must never populate the model pool"
        );
        assert!(
            !heal_local_asr(&mut settings, &assets),
            "heal must be idempotent"
        );

        // A path the user deleted stays deleted: heal is binary-only.
        settings.local_asr.model_path = Some("D:/gone/ggml-base-q5_1.bin".to_string());
        settings.local_asr.model_name = "base".to_string();
        assert!(!heal_local_asr(&mut settings, &assets));
        assert_eq!(
            settings.local_asr.model_path.as_deref(),
            Some("D:/gone/ggml-base-q5_1.bin")
        );
        assert_eq!(settings.local_asr.model_name, "base");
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
        // The official tier is the friendly model name, and the download joins the pool.
        assert_eq!(reloaded.local_asr.model_name, "small");
        assert_eq!(reloaded.configured_local_models.len(), 1);
        let registered = &reloaded.configured_local_models[0];
        assert_eq!(registered.official_tier.as_deref(), Some("small"));
        assert_eq!(
            reloaded.asr_fallback_model_ref.as_deref(),
            Some(format!("local:{}", registered.id).as_str()),
            "the first downloaded model must become the automatic fallback"
        );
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
        assert_eq!(registered.path, bin_file.to_string_lossy());
        assert!(
            !registered.auto_linked_ffprobe,
            "no sibling ffprobe present"
        );
        let settings = state.db.load_settings().unwrap();
        assert_eq!(
            settings.ffmpeg_path.as_deref(),
            Some(bin_file.to_string_lossy().as_ref())
        );
        assert_eq!(settings.ffprobe_path, None);
    }

    #[test]
    fn importing_ffmpeg_auto_links_a_sibling_ffprobe() {
        let tmp = tempfile::tempdir().unwrap();
        let state = AppState::init(
            tmp.path().join("app_data"),
            tmp.path().join("cache"),
            mini_sub_core::noop_event_sink(),
        )
        .unwrap();

        let ffmpeg = tmp.path().join("ffmpeg.exe");
        let ffprobe = tmp.path().join("ffprobe.exe");
        std::fs::write(&ffmpeg, b"stub").unwrap();
        std::fs::write(&ffprobe, b"stub").unwrap();

        let outcome = import_local_asset_impl(&state, "ffmpeg", &ffmpeg.to_string_lossy()).unwrap();
        assert!(outcome.auto_linked_ffprobe);

        let settings = state.db.load_settings().unwrap();
        assert_eq!(
            settings.ffprobe_path.as_deref(),
            Some(ffprobe.to_string_lossy().as_ref())
        );
    }

    #[test]
    fn importing_ffmpeg_keeps_an_existing_valid_ffprobe_path() {
        let tmp = tempfile::tempdir().unwrap();
        let state = AppState::init(
            tmp.path().join("app_data"),
            tmp.path().join("cache"),
            mini_sub_core::noop_event_sink(),
        )
        .unwrap();

        let existing = tmp.path().join("other/ffprobe.exe");
        std::fs::create_dir_all(existing.parent().unwrap()).unwrap();
        std::fs::write(&existing, b"stub").unwrap();
        let mut settings = state.db.load_settings().unwrap();
        settings.ffprobe_path = Some(existing.to_string_lossy().into_owned());
        state.db.save_settings(&settings).unwrap();

        let ffmpeg = tmp.path().join("ffmpeg.exe");
        std::fs::write(&ffmpeg, b"stub").unwrap();
        let sibling = tmp.path().join("ffprobe.exe");
        std::fs::write(&sibling, b"stub").unwrap();

        let outcome = import_local_asset_impl(&state, "ffmpeg", &ffmpeg.to_string_lossy()).unwrap();
        assert!(!outcome.auto_linked_ffprobe);
        let reloaded = state.db.load_settings().unwrap();
        assert_eq!(
            reloaded.ffprobe_path.as_deref(),
            Some(existing.to_string_lossy().as_ref())
        );
    }

    #[test]
    fn catalog_lists_platform_assets_with_tiers_and_quantization() {
        let tmp = tempfile::tempdir().unwrap();
        let state = AppState::init(
            tmp.path().join("app_data"),
            tmp.path().join("cache"),
            mini_sub_core::noop_event_sink(),
        )
        .unwrap();

        let catalog = list_downloadable_assets_impl(&state).unwrap();
        assert!(!catalog.is_empty(), "built-in catalog must not be empty");

        let ffmpeg = catalog
            .iter()
            .find(|a| a.kind == AssetKind::Ffmpeg)
            .expect("ffmpeg row must be listed for every platform");
        assert_eq!(ffmpeg.tier, "core");
        // Whether FFmpeg counts as installed is resolver-driven (explicit path, managed assets or
        // `PATH`), so a developer machine with a system ffmpeg legitimately reports `true` here.
        assert_eq!(ffmpeg.partial_bytes, 0);

        let models: Vec<_> = catalog
            .iter()
            .filter(|a| a.kind == AssetKind::WhisperModel)
            .collect();
        assert!(models.len() >= 3, "three main tiers must be offered");
        for tier in ["base", "medium", "large-v3"] {
            assert!(
                models.iter().any(|m| m.tier == tier),
                "missing tier '{tier}'"
            );
        }
        let medium = models.iter().find(|m| m.tier == "medium").unwrap();
        assert!(medium.recommended);
        assert_eq!(medium.quantization.as_deref(), Some("Q5_0"));
        assert_eq!(medium.slot.as_deref(), Some("balanced"));
        assert!(medium.featured);
        assert!(medium.params_label.is_some());
        assert!(medium.display_titles.contains_key("zh-CN"));
    }

    #[test]
    fn parse_whisper_cli_version_output_ignores_bare_integers() {
        assert_eq!(
            parse_whisper_cli_version_output(
                "ggml_cuda_init: found 1 CUDA devices:\nDevice 0: RTX 4070"
            ),
            None
        );
        assert_eq!(
            parse_whisper_cli_version_output("whisper-cli v1.7.4\nfound 1 CUDA devices"),
            Some("1.7.4".to_string())
        );
        assert_eq!(
            parse_whisper_cli_version_output("whisper.cpp 1.8.0-rc1"),
            Some("1.8.0-rc1".to_string())
        );
        assert_eq!(
            parse_whisper_cli_version_output(
                "Device 0: NVIDIA GeForce RTX 4070 Ti SUPER, compute capability 8.9, VMM: yes"
            ),
            None
        );
    }

    #[test]
    fn installed_engines_stay_installed_after_the_archive_is_deleted() {
        let tmp = tempfile::tempdir().unwrap();
        let state = AppState::init(
            tmp.path().join("app_data"),
            tmp.path().join("cache"),
            mini_sub_core::noop_event_sink(),
        )
        .unwrap();

        // Extraction deletes the `.zip`, so only the binaries remain on disk.
        let ffmpeg_dir = state.assets_dir.join("ffmpeg");
        let whisper_dir = state.assets_dir.join("whisper");
        std::fs::create_dir_all(&ffmpeg_dir).unwrap();
        std::fs::create_dir_all(&whisper_dir).unwrap();
        let bin = |dir: &Path, base: &str| {
            let name = if cfg!(windows) {
                format!("{base}.exe")
            } else {
                base.to_string()
            };
            dir.join(name)
        };
        let ffmpeg = bin(&ffmpeg_dir, "ffmpeg");
        let ffprobe = bin(&ffmpeg_dir, "ffprobe");
        let whisper = bin(&whisper_dir, "whisper-cli");
        for path in [&ffmpeg, &ffprobe, &whisper] {
            std::fs::write(path, b"stub").unwrap();
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for path in [&ffmpeg, &ffprobe, &whisper] {
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
        }

        let mut settings = state.db.load_settings().unwrap();
        settings.ffmpeg_path = Some(ffmpeg.to_string_lossy().into_owned());
        settings.ffprobe_path = Some(ffprobe.to_string_lossy().into_owned());
        settings.local_asr.whisper_bin_path = Some(whisper.to_string_lossy().into_owned());
        state.db.save_settings(&settings).unwrap();

        let catalog = list_downloadable_assets_impl(&state).unwrap();
        let ffmpeg_row = catalog
            .iter()
            .find(|a| a.kind == AssetKind::Ffmpeg)
            .expect("ffmpeg row");
        assert!(
            ffmpeg_row.already_installed,
            "extracted ffmpeg + ffprobe must count as installed even without the archive"
        );
        let whisper_row = catalog
            .iter()
            .find(|a| a.kind == AssetKind::WhisperCli)
            .expect("whisper-cli row");
        assert!(
            whisper_row.already_installed,
            "extracted whisper-cli must count as installed even without the archive"
        );

        // FFmpeg without a usable ffprobe must not be reported as installed (probing would fail).
        settings.ffprobe_path = Some(
            tmp.path()
                .join("missing-ffprobe.exe")
                .to_string_lossy()
                .into_owned(),
        );
        state.db.save_settings(&settings).unwrap();
        let catalog = list_downloadable_assets_impl(&state).unwrap();
        let ffmpeg_row = catalog
            .iter()
            .find(|a| a.kind == AssetKind::Ffmpeg)
            .expect("ffmpeg row");
        assert!(!ffmpeg_row.already_installed);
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

    #[test]
    fn classify_binary_source_distinguishes_managed_manual_system_and_none() {
        let assets_dir = Path::new(r"C:\Users\dev\AppData\Roaming\mini-sub-tran\assets");
        assert_eq!(classify_binary_source(None, None, assets_dir), None);
        assert_eq!(
            classify_binary_source(
                Some(Path::new(
                    r"C:\Users\dev\AppData\Roaming\mini-sub-tran\assets\ffmpeg\ffmpeg.exe"
                )),
                Some(r"C:\Users\dev\AppData\Roaming\mini-sub-tran\assets\ffmpeg\ffmpeg.exe"),
                assets_dir,
            ),
            Some(BinarySource::Managed)
        );
        assert_eq!(
            classify_binary_source(
                Some(Path::new(r"D:\Tools\ffmpeg\bin\ffmpeg.exe")),
                Some(r"D:\Tools\ffmpeg\bin\ffmpeg.exe"),
                assets_dir,
            ),
            Some(BinarySource::Manual)
        );
        assert_eq!(
            classify_binary_source(
                Some(Path::new(r"C:\Program Files\FFmpeg\bin\ffmpeg.exe")),
                None,
                assets_dir,
            ),
            Some(BinarySource::System)
        );
    }
}
