use crate::error::{CoreError, CoreResult};
use crate::models::{AppSettings, AsrMode, AsrNodeConfig, AsrProviderConfig, LocalAsrConfig};
use std::path::{Path, PathBuf};

/// Paths discovered for local `whisper-cli` execution and its GGML model.
///
/// `accel_bin` is the GPU-accelerated binary (Vulkan / Metal / whatever the user
/// dropped in), `cpu_bin` is the CPU fallback. Either may be `None` when nothing
/// usable is found on disk or in `PATH`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ResolvedWhisperAssets {
    pub accel_bin: Option<PathBuf>,
    pub cpu_bin: Option<PathBuf>,
    pub model_path: Option<PathBuf>,
    pub model_name: Option<String>,
}

/// Resolves usable `whisper-cli` binaries and a GGML model for `cfg`.
///
/// Binary search order:
/// 1. the path explicitly configured in `cfg` (only when it is an existing file);
/// 2. the managed `{assets_dir}/whisper/` directory;
/// 3. well-known whisper.cpp install layouts under the user's home directory
///    (`~/whisper.cpp/bin/{cuda,vulkan,cpu}`, `~/whisper.cpp/build/bin`, `~/.local/bin`, …);
/// 4. the process `PATH`.
///
/// The first GPU-capable binary wins (`cuda` > `vulkan` > `metal` > unknown > `cpu`).
/// Model resolution: the configured `model_path` when it exists, otherwise a
/// `ggml-*.bin` file under `{assets_dir}/models/` matching `cfg.model_name`, and
/// finally a sole `ggml-*.bin` file if exactly one candidate exists.
pub fn resolve_whisper_assets(cfg: &LocalAsrConfig, assets_dir: &Path) -> ResolvedWhisperAssets {
    resolve_whisper_assets_with(cfg, assets_dir, home_dir().as_deref())
}

/// Testable core of [`resolve_whisper_assets`] with an injectable home directory.
fn resolve_whisper_assets_with(
    cfg: &LocalAsrConfig,
    assets_dir: &Path,
    home: Option<&Path>,
) -> ResolvedWhisperAssets {
    let dir_hits = discover_whisper_binaries(assets_dir, home);

    let configured_accel = existing_file(cfg.whisper_bin_path.as_deref());
    let configured_cpu = existing_file(cfg.cpu_whisper_bin_path.as_deref());

    let dir_accel = dir_hits.iter().find(|p| !is_cpu_binary(p)).cloned();
    let dir_cpu = dir_hits.iter().find(|p| is_cpu_binary(p)).cloned();
    let path_bin = find_whisper_in_path();

    // A single discovered binary serves as both accelerated attempt and CPU fallback.
    let accel_bin = configured_accel
        .or_else(|| dir_accel.clone())
        .or_else(|| path_bin.clone())
        .or_else(|| dir_cpu.clone());
    let cpu_bin = configured_cpu
        .or(dir_cpu)
        .or_else(|| dir_accel.clone())
        .or_else(|| path_bin.clone())
        .or_else(|| accel_bin.clone());

    let (model_path, model_name) = resolve_model(cfg, assets_dir);

    ResolvedWhisperAssets {
        accel_bin,
        cpu_bin,
        model_path,
        model_name,
    }
}

/// Effective ASR routing for a single pipeline step after node-level overrides are applied.
#[derive(Debug, Clone, PartialEq)]
pub struct EffectiveAsrSelection {
    /// Mode actually used by this step (`node.asr_config` overrides `settings.active_asr_mode`).
    pub mode: AsrMode,
    /// Local whisper config with `local_model_override` already baked into `model_path`/`model_name`.
    pub local: LocalAsrConfig,
    /// Cloud provider resolved for this step; always `None` when `mode == Local`.
    pub cloud_provider: Option<AsrProviderConfig>,
}

/// Resolves the ASR engine for one step, honoring `PipelineNode::asr_config` overrides.
///
/// A `None` (or no-op) `asr_config` reproduces the legacy global resolution exactly. A cloud
/// override naming an unknown or disabled provider is a hard error instead of a silent fallback,
/// so a mis-typed template cannot bill the wrong endpoint.
///
/// `assets_dir` is the managed `<app_data>/assets` folder. It is only consulted when a local model
/// override has to be mapped to a file and the globally configured `model_path` is unset (for
/// example while the app runs in cloud ASR mode), so a template can still pin a downloaded model.
pub fn resolve_asr_for_node(
    settings: &AppSettings,
    asr_providers: &[AsrProviderConfig],
    asr_config: Option<&AsrNodeConfig>,
    assets_dir: Option<&Path>,
) -> CoreResult<EffectiveAsrSelection> {
    let trimmed_override = asr_config.filter(|cfg| !cfg.is_noop());
    let mode = trimmed_override
        .and_then(|cfg| cfg.mode_override)
        .unwrap_or(settings.active_asr_mode);

    let mut local = settings.local_asr.clone();
    if let Some(raw) =
        override_value(trimmed_override.and_then(|c| c.local_model_override.as_deref()))
    {
        let (path, name) = resolve_local_model_override(&local, raw, assets_dir)?;
        local.model_path = Some(path);
        if let Some(name) = name {
            local.model_name = name;
        }
    }

    match mode {
        AsrMode::Local => Ok(EffectiveAsrSelection {
            mode,
            local,
            cloud_provider: None,
        }),
        AsrMode::Cloud => {
            let requested = override_value(
                trimmed_override.and_then(|c| c.cloud_provider_id_override.as_deref()),
            );
            let provider = match requested {
                Some(id) => asr_providers
                    .iter()
                    .find(|p| p.id == id && p.enabled)
                    .cloned()
                    .ok_or_else(|| {
                        CoreError::InvalidWorkflow(format!(
                            "asr node override provider '{id}' not found or disabled"
                        ))
                    })?,
                None => resolve_active_cloud_provider(settings, asr_providers)?,
            };
            Ok(EffectiveAsrSelection {
                mode,
                local,
                cloud_provider: Some(provider),
            })
        }
    }
}

/// Resolves the globally active cloud provider (explicit id first, then the only enabled one).
pub fn resolve_active_cloud_provider(
    settings: &AppSettings,
    asr_providers: &[AsrProviderConfig],
) -> CoreResult<AsrProviderConfig> {
    match settings
        .active_cloud_asr_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(id) => asr_providers
            .iter()
            .find(|p| p.id == id && p.enabled)
            .cloned()
            .ok_or_else(|| {
                CoreError::InvalidWorkflow(format!(
                    "active cloud ASR provider '{id}' not found or disabled"
                ))
            }),
        None => asr_providers
            .iter()
            .find(|p| p.enabled)
            .cloned()
            .ok_or_else(|| {
                CoreError::InvalidWorkflow("no enabled cloud ASR provider configured".to_string())
            }),
    }
}

fn override_value(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|s| !s.is_empty())
}

/// Resolves a node-level model override to an on-disk GGML file.
///
/// Accepts an explicit existing path, an exact file stem (`ggml-large-v3` never matches
/// `ggml-large-v3-q5_0`), or a friendly model name (`medium`, `ggml-medium-q5_0`) found next to the
/// globally configured model or under the managed `{assets_dir}/models` directory.
///
/// Unlike the lenient discovery used for dropdown syncing, this never falls back to "the only file
/// on disk", so an override cannot silently pick another model.
fn resolve_local_model_override(
    current: &LocalAsrConfig,
    raw: &str,
    assets_dir: Option<&Path>,
) -> CoreResult<(String, Option<String>)> {
    let direct = PathBuf::from(raw);
    if direct.is_file() {
        let name = infer_model_name_from_file(&direct);
        return Ok((direct.to_string_lossy().into_owned(), name));
    }

    let configured_dir = current
        .model_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .and_then(|p| p.parent().map(Path::to_path_buf));

    // Search the configured model folder first, then the managed assets folder: a template must
    // still resolve when the app currently runs in cloud mode and has no `model_path` at all.
    let mut dirs: Vec<PathBuf> = configured_dir.into_iter().collect();
    if let Some(assets) = assets_dir {
        let models = assets.join("models");
        if !dirs.iter().any(|dir| dir == &models) {
            dirs.push(models);
        }
    }

    for dir in dirs {
        if let Some(found) = search_model_by_name(&dir, raw) {
            let name = infer_model_name_from_file(&found);
            return Ok((found.to_string_lossy().into_owned(), name));
        }
    }

    Err(CoreError::InvalidWorkflow(format!(
        "local ASR model override '{raw}' is not available on disk"
    )))
}

/// Strict `ggml-*.bin` lookup inside `dir`.
///
/// Exact file-stem matches win so `ggml-large-v3` cannot be resolved to `ggml-large-v3-q5_0`
/// (both share the normalized key `large-v3`). Only when no stem matches do we fall back to
/// normalized-name matching, and an ambiguous normalized hit prefers the unquantized file.
fn search_model_by_name(dir: &Path, model_name: &str) -> Option<PathBuf> {
    let raw = model_name.trim();
    if raw.is_empty() {
        return None;
    }
    let entries = std::fs::read_dir(dir).ok()?;
    let mut candidates: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("bin"))
                .unwrap_or(false)
        })
        .collect();
    candidates.sort();

    let wanted_stem = normalize_file_stem(raw);
    if let Some(hit) = candidates
        .iter()
        .find(|p| file_stem_matches(p, &wanted_stem))
    {
        return Some(hit.clone());
    }

    let wanted = normalize_model_key(raw);
    if wanted.is_empty() {
        return None;
    }
    let mut normalized_hits: Vec<&PathBuf> = candidates
        .iter()
        .filter(|p| file_key_matches(p, &wanted))
        .collect();
    if normalized_hits.is_empty() {
        return None;
    }
    if normalized_hits.len() > 1 {
        // e.g. `large-v3` matches both `-q5_0` and the full-precision file: prefer the latter.
        if let Some(unquantized) = normalized_hits
            .iter()
            .find(|p| model_quantization_suffix(p).is_none())
        {
            return Some((*unquantized).clone());
        }
    }
    normalized_hits.sort();
    normalized_hits.first().map(|p| (*p).clone())
}

/// Lower-cased stem with a trailing `.bin` removed.
fn normalize_file_stem(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    lower
        .strip_suffix(".bin")
        .unwrap_or(lower.as_str())
        .trim()
        .to_string()
}

fn file_stem_matches(path: &Path, wanted_stem: &str) -> bool {
    path.file_stem()
        .and_then(|s| s.to_str())
        .map(|stem| stem.eq_ignore_ascii_case(wanted_stem))
        .unwrap_or(false)
}

/// Returns the `-q5_0` / `-q8_0` style suffix when the file is quantized.
fn model_quantization_suffix(path: &Path) -> Option<String> {
    let stem = path.file_stem().and_then(|s| s.to_str())?;
    let lower = stem.to_ascii_lowercase();
    let idx = lower.rfind("-q")?;
    let tail = &lower[idx + 1..];
    tail.strip_prefix('q')
        .is_some_and(|rest| {
            !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit() || c == '_')
        })
        .then(|| tail.to_string())
}

fn file_key_matches(path: &Path, wanted: &str) -> bool {
    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
        return false;
    };
    normalize_model_key(stem) == wanted
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
}

/// Collects binaries from the managed assets dir and conventional whisper.cpp
/// install locations, best backend first.
///
/// Assets-dir hits always precede home-dir hits: an explicit managed install must
/// not be shadowed by a stray `~/whisper.cpp` build that happens to be GPU-enabled.
fn discover_whisper_binaries(assets_dir: &Path, home: Option<&Path>) -> Vec<PathBuf> {
    let managed = dedup_keep_order(discover_binaries_with_subdirs(&assets_dir.join("whisper")));
    let mut managed = sort_by_backend_keeping_name_priority(managed);

    let mut home_hits = Vec::new();
    if let Some(home) = home {
        let whisper_cpp = home.join("whisper.cpp");
        for dir in [
            whisper_cpp.join("bin"),
            whisper_cpp.join("build").join("bin"),
            whisper_cpp.clone(),
            home.join(".local").join("bin"),
        ] {
            home_hits.extend(discover_binaries_with_subdirs(&dir));
        }
    }
    let home_hits = sort_by_backend_keeping_name_priority(dedup_keep_order(home_hits));

    for hit in home_hits {
        if !managed.contains(&hit) {
            managed.push(hit);
        }
    }
    managed
}

/// De-duplicates without disturbing discovery order (which already prefers
/// `whisper-cli` over the legacy `main` compatibility shim).
fn dedup_keep_order(items: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    items
        .into_iter()
        .filter(|p| seen.insert(p.clone()))
        .collect()
}

/// Stable sort: backend preference first, discovery order second.
fn sort_by_backend_keeping_name_priority(mut items: Vec<PathBuf>) -> Vec<PathBuf> {
    items.sort_by_key(|p| backend_rank(p));
    items
}

/// Scans `dir` plus its immediate subdirectories (e.g. `bin/cuda/`, `bin/cpu/`).
fn discover_binaries_with_subdirs(dir: &Path) -> Vec<PathBuf> {
    let mut found = discover_binaries_in_dir(dir);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return found;
    };
    let mut subdirs: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .map(|e| e.path())
        .collect();
    subdirs.sort();
    for sub in subdirs {
        found.extend(discover_binaries_in_dir(&sub));
    }
    found
}

/// Lower-cased `filename/parent-dir` key: `bin\cuda\whisper-cli.exe` -> `whisper-cli.exe/cuda`.
fn path_key(path: &Path) -> String {
    let mut key = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if let Some(parent) = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
    {
        key.push('/');
        key.push_str(&parent.to_ascii_lowercase());
    }
    key
}

fn backend_rank(path: &Path) -> u8 {
    let key = path_key(path);
    if key.contains("cuda") {
        0
    } else if key.contains("vulkan") {
        1
    } else if key.contains("metal") {
        2
    } else if key.contains("cpu") {
        4
    } else {
        3
    }
}

fn resolve_model(cfg: &LocalAsrConfig, assets_dir: &Path) -> (Option<PathBuf>, Option<String>) {
    if let Some(configured) = existing_file(cfg.model_path.as_deref()) {
        let name = infer_model_name_from_file(&configured);
        return (Some(configured), name);
    }
    let model_dir = assets_dir.join("models");
    match discover_model_in_dir(&model_dir, &cfg.model_name) {
        Some(path) => {
            let name = infer_model_name_from_file(&path);
            (Some(path), name)
        }
        None => (None, None),
    }
}

/// Looks up a `ggml-*.bin` model matching `model_name` under `{assets_dir}/models`.
///
/// Used when the user switches the model dropdown so `model_path` follows the
/// selection instead of silently keeping the previously configured file.
pub fn find_model_by_name(assets_dir: &Path, model_name: &str) -> Option<PathBuf> {
    discover_model_in_dir(&assets_dir.join("models"), model_name)
}

fn existing_file(raw: Option<&str>) -> Option<PathBuf> {
    let trimmed = raw.map(str::trim).filter(|s| !s.is_empty())?;
    let path = PathBuf::from(trimmed);
    path.is_file().then_some(path)
}

/// Collects candidate `whisper-cli` binaries from a directory, newest-looking
/// names first (`whisper-cli` before `whisper`).
fn discover_binaries_in_dir(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut exact = Vec::new();
    let mut prefixed = Vec::new();
    let mut bare = Vec::new();

    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let lower = stem.to_ascii_lowercase();
        if !is_executable_candidate(&path) {
            continue;
        }
        if lower == "whisper-cli" {
            exact.push(path);
        } else if lower.starts_with("whisper-cli-") || lower.starts_with("whisper_cli") {
            prefixed.push(path);
        } else if lower == "whisper" || lower == "main" {
            bare.push(path);
        }
    }

    exact.sort();
    prefixed.sort();
    bare.sort();
    exact.extend(prefixed);
    exact.extend(bare);
    exact
}

#[cfg(windows)]
fn is_executable_candidate(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            let lower = e.to_ascii_lowercase();
            lower == "exe" || lower == "cmd" || lower == "bat"
        })
        .unwrap_or(false)
}

#[cfg(not(windows))]
fn is_executable_candidate(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|meta| meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

fn is_cpu_binary(path: &Path) -> bool {
    // `bin\cpu\whisper-cli.exe` and `bin\cuda\whisper-cli.exe` share a file name,
    // so the parent directory has to participate in the check.
    path_key(path).contains("cpu")
}

fn find_whisper_in_path() -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    let pathext = std::env::var_os("PATHEXT");
    for name in ["whisper-cli", "whisper"] {
        if let Ok(found) =
            crate::media::resolve_binary_in_path_env(name, Some(&path_var), pathext.as_deref())
        {
            return Some(found);
        }
    }
    None
}

/// Finds a `ggml-*.bin` file matching `model_name` inside `dir`.
fn discover_model_in_dir(dir: &Path, model_name: &str) -> Option<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return None;
    };
    let mut candidates: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("bin"))
                .unwrap_or(false)
        })
        .collect();
    candidates.sort();

    // An exact file stem always wins: `ggml-large-v3` must never select `ggml-large-v3-q5_0`.
    let exact_stem = normalize_file_stem(model_name);
    if !exact_stem.is_empty() {
        if let Some(hit) = candidates
            .iter()
            .find(|p| file_stem_matches(p, &exact_stem))
            .cloned()
        {
            return Some(hit);
        }
    }

    let wanted = normalize_model_key(model_name);
    if !wanted.is_empty() {
        let hits: Vec<&PathBuf> = candidates
            .iter()
            .filter(|p| file_key_contains(p, &wanted))
            .collect();
        if let Some(hit) = hits.first() {
            // Ambiguous normalized hits (dual large-v3 quantizations) prefer full precision.
            if hits.len() > 1 {
                if let Some(unquantized) =
                    hits.iter().find(|p| model_quantization_suffix(p).is_none())
                {
                    return Some((*unquantized).clone());
                }
            }
            return Some((*hit).clone());
        }
    }

    // Fall back to the only available model so a single downloaded file just works.
    (candidates.len() == 1).then(|| candidates.remove(0))
}

fn file_key_contains(path: &Path, wanted: &str) -> bool {
    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
        return false;
    };
    let key = normalize_model_key(stem);
    key.contains(wanted) || wanted.contains(&key)
}

/// Normalizes `ggml-small-q5_1`, `small`, `ggml-large-v3-turbo-q8_0` to a
/// comparable core token (`small`, `large-v3-turbo`).
fn normalize_model_key(raw: &str) -> String {
    let mut key = raw.trim().to_ascii_lowercase().replace('_', "-");
    if let Some(rest) = key.strip_prefix("ggml-") {
        key = rest.to_string();
    }
    if let Some(idx) = key.rfind("-q") {
        let tail = &key[idx + 2..];
        if !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit() || c == '-') {
            key.truncate(idx);
        }
    }
    key.trim_matches('-').to_string()
}

/// Derives a display model name (e.g. `small`) from `ggml-small-q5_1.bin`.
pub fn infer_model_name_from_file(path: &Path) -> Option<String> {
    let stem = path.file_stem().and_then(|s| s.to_str())?;
    let name = normalize_model_key(stem);
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::LocalAsrBackend;

    fn cfg(model_name: &str) -> LocalAsrConfig {
        LocalAsrConfig {
            whisper_bin_path: None,
            cpu_whisper_bin_path: None,
            model_path: None,
            model_name: model_name.to_string(),
            backend: LocalAsrBackend::Auto,
            threads: 4,
        }
    }

    #[cfg(windows)]
    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"stub").unwrap();
    }

    #[cfg(not(windows))]
    fn touch(path: &Path) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(windows)]
    fn bin_name(base: &str) -> String {
        format!("{base}.exe")
    }

    #[cfg(not(windows))]
    fn bin_name(base: &str) -> String {
        base.to_string()
    }

    #[test]
    fn resolves_binaries_and_models_from_asset_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let assets = tmp.path();

        touch(&assets.join("whisper").join(bin_name("whisper-cli")));
        touch(&assets.join("whisper").join(bin_name("whisper-cli-cpu")));
        touch(&assets.join("models").join("ggml-small-q5_1.bin"));

        let resolved = resolve_whisper_assets_with(&cfg("small"), assets, None);

        assert_eq!(
            resolved.accel_bin,
            Some(assets.join("whisper").join(bin_name("whisper-cli")))
        );
        assert_eq!(
            resolved.cpu_bin,
            Some(assets.join("whisper").join(bin_name("whisper-cli-cpu")))
        );
        assert_eq!(
            resolved.model_path,
            Some(assets.join("models").join("ggml-small-q5_1.bin"))
        );
        assert_eq!(resolved.model_name.as_deref(), Some("small"));
    }

    #[test]
    fn configured_paths_win_and_missing_paths_fall_back_to_assets() {
        let tmp = tempfile::tempdir().unwrap();
        let assets = tmp.path();
        touch(&assets.join("models").join("ggml-base-q5_1.bin"));
        touch(&assets.join("models").join("ggml-small-q5_1.bin"));

        let mut c = cfg("base");
        c.model_path = Some(assets.join("missing.bin").to_string_lossy().into_owned());
        c.whisper_bin_path = Some(assets.join("nope").to_string_lossy().into_owned());

        let resolved = resolve_whisper_assets_with(&c, assets, None);
        assert_eq!(
            resolved.model_path,
            Some(assets.join("models").join("ggml-base-q5_1.bin"))
        );
        // No binaries anywhere: both stay unresolved instead of pointing at a missing file.
        assert_eq!(resolved.accel_bin, None);
        assert_eq!(resolved.cpu_bin, None);
    }

    #[test]
    fn single_model_file_is_used_even_when_name_differs() {
        let tmp = tempfile::tempdir().unwrap();
        touch(&tmp.path().join("models").join("ggml-medium-q5_0.bin"));

        let resolved = resolve_whisper_assets_with(&cfg("large-v3-turbo"), tmp.path(), None);
        assert_eq!(
            resolved.model_path,
            Some(tmp.path().join("models").join("ggml-medium-q5_0.bin"))
        );
        assert_eq!(resolved.model_name.as_deref(), Some("medium"));
    }

    #[test]
    fn auto_detects_whisper_cpp_layout_under_home() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();

        // Same layout the real machine has: <home>/whisper.cpp/bin/{cuda,cpu}/whisper-cli
        let cuda = home
            .join("whisper.cpp")
            .join("bin")
            .join("cuda")
            .join(bin_name("whisper-cli"));
        let cpu = home
            .join("whisper.cpp")
            .join("bin")
            .join("cpu")
            .join(bin_name("whisper-cli"));
        touch(&cuda);
        touch(&cpu);

        let resolved =
            resolve_whisper_assets_with(&cfg("small"), &home.join("app/assets"), Some(home));
        assert_eq!(resolved.accel_bin, Some(cuda), "cuda build must win");
        assert_eq!(resolved.cpu_bin, Some(cpu));
    }

    #[test]
    fn home_scan_orders_cuda_before_vulkan_and_cpu() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let vulkan = home
            .join("whisper.cpp")
            .join("bin")
            .join("whisper-cli-vulkan.exe");
        let cpu = home
            .join("whisper.cpp")
            .join("bin")
            .join("cpu")
            .join("whisper-cli.exe");
        touch(&vulkan);
        touch(&cpu);

        let resolved = resolve_whisper_assets_with(&cfg("small"), &home.join("assets"), Some(home));
        assert_eq!(resolved.accel_bin, Some(vulkan));
        assert_eq!(resolved.cpu_bin, Some(cpu));
    }

    #[test]
    fn prefers_whisper_cli_over_legacy_main_shim() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let dir = home.join("whisper.cpp").join("bin").join("cuda");
        touch(&dir.join(bin_name("main")));
        touch(&dir.join(bin_name("whisper-cli")));

        let resolved = resolve_whisper_assets_with(&cfg("small"), &home.join("assets"), Some(home));
        assert_eq!(resolved.accel_bin, Some(dir.join(bin_name("whisper-cli"))));
    }

    #[test]
    fn normalize_model_key_strips_prefix_and_quantization() {
        assert_eq!(normalize_model_key("ggml-small-q5_1"), "small");
        assert_eq!(
            normalize_model_key("ggml-large-v3-turbo-q8_0"),
            "large-v3-turbo"
        );
        assert_eq!(normalize_model_key("small"), "small");
        assert_eq!(normalize_model_key("  GGML-Base  "), "base");
    }

    fn asr_provider(id: &str, enabled: bool) -> AsrProviderConfig {
        AsrProviderConfig {
            id: id.to_string(),
            name: id.to_string(),
            base_url: "https://example.com/v1".to_string(),
            model: "whisper-1".to_string(),
            api_key_secret_ref: format!("asr_{id}"),
            max_file_size_bytes: 10 * 1024 * 1024,
            price_per_minute: Some(0.001),
            currency: crate::models::Currency::Usd,
            enabled,
        }
    }

    #[test]
    fn resolve_asr_for_node_follows_global_settings_when_no_override() {
        let settings = AppSettings {
            active_asr_mode: AsrMode::Cloud,
            active_cloud_asr_id: Some("groq".to_string()),
            ..AppSettings::default()
        };
        let providers = vec![asr_provider("groq", true), asr_provider("other", true)];

        let resolved = resolve_asr_for_node(&settings, &providers, None, None).unwrap();
        assert_eq!(resolved.mode, AsrMode::Cloud);
        assert_eq!(resolved.cloud_provider.unwrap().id, "groq");
        assert_eq!(resolved.local, settings.local_asr);

        // A no-op override object must behave exactly like `None`.
        let noop = AsrNodeConfig::default();
        let resolved = resolve_asr_for_node(&settings, &providers, Some(&noop), None).unwrap();
        assert_eq!(resolved.mode, AsrMode::Cloud);
        assert_eq!(resolved.cloud_provider.unwrap().id, "groq");
    }

    #[test]
    fn resolve_asr_for_node_applies_mode_and_provider_overrides() {
        let settings = AppSettings::default();
        let providers = vec![asr_provider("groq", true), asr_provider("other", true)];

        let override_cloud = AsrNodeConfig {
            mode_override: Some(AsrMode::Cloud),
            cloud_provider_id_override: Some("other".to_string()),
            local_model_override: None,
        };
        let resolved =
            resolve_asr_for_node(&settings, &providers, Some(&override_cloud), None).unwrap();
        assert_eq!(resolved.mode, AsrMode::Cloud);
        assert_eq!(resolved.cloud_provider.unwrap().id, "other");
    }

    #[test]
    fn resolve_asr_for_node_rejects_unknown_disabled_provider_instead_of_falling_back() {
        let settings = AppSettings::default();
        let providers = vec![asr_provider("groq", true), asr_provider("off", false)];

        for id in ["missing", "off"] {
            let cfg = AsrNodeConfig {
                mode_override: Some(AsrMode::Cloud),
                cloud_provider_id_override: Some(id.to_string()),
                local_model_override: None,
            };
            let err = resolve_asr_for_node(&settings, &providers, Some(&cfg), None).unwrap_err();
            assert!(
                matches!(err, CoreError::InvalidWorkflow(ref msg) if msg.contains(id)),
                "expected hard error naming '{id}', got {err:?}"
            );
        }
    }

    #[test]
    fn resolve_asr_for_node_overrides_local_model_by_name_and_path() {
        let tmp = tempfile::tempdir().unwrap();
        let models = tmp.path().join("models");
        std::fs::create_dir_all(&models).unwrap();
        let base = models.join("ggml-base-q5_1.bin");
        let medium = models.join("ggml-medium-q5_0.bin");
        std::fs::write(&base, b"stub").unwrap();
        std::fs::write(&medium, b"stub").unwrap();

        let mut settings = AppSettings::default();
        settings.local_asr.model_path = Some(base.to_string_lossy().into_owned());
        settings.local_asr.model_name = "base".to_string();

        // By friendly name.
        let by_name = AsrNodeConfig {
            mode_override: None,
            cloud_provider_id_override: None,
            local_model_override: Some("ggml-medium-q5_0".to_string()),
        };
        let resolved = resolve_asr_for_node(&settings, &[], Some(&by_name), None).unwrap();
        assert_eq!(resolved.mode, AsrMode::Local);
        assert_eq!(resolved.local.model_name, "medium");
        assert_eq!(
            resolved.local.model_path.as_deref(),
            Some(medium.to_string_lossy().as_ref())
        );

        // By explicit absolute path, even outside the configured model directory.
        let outside = tmp.path().join("elsewhere.bin");
        std::fs::write(&outside, b"stub").unwrap();
        let by_path = AsrNodeConfig {
            mode_override: None,
            cloud_provider_id_override: None,
            local_model_override: Some(outside.to_string_lossy().into_owned()),
        };
        let resolved = resolve_asr_for_node(&settings, &[], Some(&by_path), None).unwrap();
        assert_eq!(
            resolved.local.model_path.as_deref(),
            Some(outside.to_string_lossy().as_ref())
        );

        // Unknown name must not silently reuse the currently configured model.
        let missing = AsrNodeConfig {
            mode_override: None,
            cloud_provider_id_override: None,
            local_model_override: Some("ggml-large-v3-q5_0".to_string()),
        };
        let err = resolve_asr_for_node(&settings, &[], Some(&missing), None).unwrap_err();
        assert!(matches!(err, CoreError::InvalidWorkflow(_)));
    }

    #[test]
    fn resolve_asr_for_node_falls_back_to_assets_models_when_global_model_path_is_unset() {
        let tmp = tempfile::tempdir().unwrap();
        let assets = tmp.path().join("assets");
        let models = assets.join("models");
        std::fs::create_dir_all(&models).unwrap();
        let medium = models.join("ggml-medium-q5_0.bin");
        std::fs::write(&medium, b"stub").unwrap();

        // Cloud mode globally: no `model_path` anywhere in settings.
        let settings = AppSettings {
            active_asr_mode: AsrMode::Cloud,
            active_cloud_asr_id: Some("groq".to_string()),
            ..AppSettings::default()
        };
        assert_eq!(settings.local_asr.model_path, None);

        let pin_local = AsrNodeConfig {
            mode_override: Some(AsrMode::Local),
            cloud_provider_id_override: None,
            local_model_override: Some("ggml-medium-q5_0".to_string()),
        };
        let resolved =
            resolve_asr_for_node(&settings, &[], Some(&pin_local), Some(assets.as_path())).unwrap();
        assert_eq!(resolved.mode, AsrMode::Local);
        assert_eq!(resolved.local.model_name, "medium");
        assert_eq!(
            resolved.local.model_path.as_deref(),
            Some(medium.to_string_lossy().as_ref())
        );

        // Without the assets dir the same override is unresolvable instead of silently reusing
        // the cloud provider.
        let err = resolve_asr_for_node(&settings, &[], Some(&pin_local), None).unwrap_err();
        assert!(matches!(err, CoreError::InvalidWorkflow(_)));
    }

    #[test]
    fn resolve_local_model_override_distinguishes_dual_large_v3_quantizations() {
        let tmp = tempfile::tempdir().unwrap();
        let models = tmp.path().join("models");
        std::fs::create_dir_all(&models).unwrap();
        let quantized = models.join("ggml-large-v3-q5_0.bin");
        let full = models.join("ggml-large-v3.bin");
        std::fs::write(&quantized, b"stub").unwrap();
        std::fs::write(&full, b"stub").unwrap();

        let settings = AppSettings::default();
        let pin = |name: &str| AsrNodeConfig {
            mode_override: Some(AsrMode::Local),
            cloud_provider_id_override: None,
            local_model_override: Some(name.to_string()),
        };

        // Exact stems must map to their own file, never to the sibling quantization.
        let exact_full = resolve_asr_for_node(
            &settings,
            &[],
            Some(&pin("ggml-large-v3")),
            Some(tmp.path()),
        )
        .unwrap();
        assert_eq!(
            exact_full.local.model_path.as_deref(),
            Some(full.to_string_lossy().as_ref())
        );

        let exact_quant = resolve_asr_for_node(
            &settings,
            &[],
            Some(&pin("ggml-large-v3-q5_0")),
            Some(tmp.path()),
        )
        .unwrap();
        assert_eq!(
            exact_quant.local.model_path.as_deref(),
            Some(quantized.to_string_lossy().as_ref())
        );

        // The friendly tier name is ambiguous; the unquantized file wins deterministically.
        let by_tier =
            resolve_asr_for_node(&settings, &[], Some(&pin("large-v3")), Some(tmp.path())).unwrap();
        assert_eq!(
            by_tier.local.model_path.as_deref(),
            Some(full.to_string_lossy().as_ref())
        );
    }

    #[test]
    fn find_model_by_name_prefers_the_exact_file_stem_over_shared_tier() {
        let tmp = tempfile::tempdir().unwrap();
        let assets = tmp.path().join("assets");
        let models = assets.join("models");
        std::fs::create_dir_all(&models).unwrap();
        let quantized = models.join("ggml-large-v3-q5_0.bin");
        let full = models.join("ggml-large-v3.bin");
        std::fs::write(&quantized, b"stub").unwrap();
        std::fs::write(&full, b"stub").unwrap();

        assert_eq!(
            find_model_by_name(&assets, "ggml-large-v3-q5_0"),
            Some(quantized.clone())
        );
        assert_eq!(find_model_by_name(&assets, "ggml-large-v3"), Some(full));
        // Friendly tier names still resolve, deterministically preferring full precision.
        assert_eq!(
            find_model_by_name(&assets, "large-v3"),
            Some(models.join("ggml-large-v3.bin"))
        );
    }

    #[test]
    fn resolve_active_cloud_provider_prefers_configured_then_single_enabled() {
        let settings = AppSettings::default();
        let providers = vec![asr_provider("only", true), asr_provider("off", false)];
        assert_eq!(
            resolve_active_cloud_provider(&settings, &providers)
                .unwrap()
                .id,
            "only"
        );

        let err = resolve_active_cloud_provider(&settings, &[]).unwrap_err();
        assert!(matches!(err, CoreError::InvalidWorkflow(_)));

        let disabled = AppSettings {
            active_cloud_asr_id: Some("off".to_string()),
            ..AppSettings::default()
        };
        assert!(resolve_active_cloud_provider(&disabled, &providers).is_err());
    }
}
