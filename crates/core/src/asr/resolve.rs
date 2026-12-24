use crate::error::{CoreError, CoreResult};
use crate::models::{
    AppSettings, AsrMode, AsrNodeConfig, AsrProviderConfig, AsrRouteDecision, AsrRouteTrace,
    ConfiguredLocalModel, LocalAsrConfig, PreLidSample, WhisperModelArch,
};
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
    resolve_whisper_assets_with_dirs(cfg, assets_dir, &[], assets_dir, home_dir().as_deref())
}

/// Settings-aware variant that also scans `whisper_cli_download_dir` / `model_download_dir`.
///
/// The plain [`resolve_whisper_assets`] keeps its signature for the model-path dropdown helpers;
/// every runtime/UI caller that holds [`AppSettings`] should prefer this one so a user-configured
/// download directory is searched for `whisper-cli` too.
pub fn resolve_whisper_assets_with_settings(
    settings: &AppSettings,
    assets_dir: &Path,
) -> ResolvedWhisperAssets {
    resolve_whisper_assets_with_settings_and_home(settings, assets_dir, home_dir().as_deref())
}

/// Testable core of [`resolve_whisper_assets_with_settings`] with an injectable home directory.
pub fn resolve_whisper_assets_with_settings_and_home(
    settings: &AppSettings,
    assets_dir: &Path,
    home: Option<&Path>,
) -> ResolvedWhisperAssets {
    let cli_dir = effective_whisper_cli_dir(settings, assets_dir);
    let extra = if cli_dir == assets_dir.join("whisper") {
        Vec::new()
    } else {
        vec![cli_dir]
    };
    let models_dir = effective_models_dir(settings, assets_dir);
    resolve_whisper_assets_with_dirs(&settings.local_asr, assets_dir, &extra, &models_dir, home)
}

/// Testable core of [`resolve_whisper_assets`] with injectable extra search dirs and home.
///
/// `extra_cli_dirs` (typically `whisper_cli_download_dir`) is searched **before** the managed
/// assets folder so an explicit user directory always wins.
fn resolve_whisper_assets_with_dirs(
    cfg: &LocalAsrConfig,
    assets_dir: &Path,
    extra_cli_dirs: &[PathBuf],
    models_dir: &Path,
    home: Option<&Path>,
) -> ResolvedWhisperAssets {
    // Extra dirs are searched verbatim (they ARE the whisper dir), unlike the managed layout
    // where binaries live under `<assets>/whisper`.
    let mut dir_hits = extra_cli_dirs
        .iter()
        .flat_map(|dir| {
            sort_by_backend_keeping_name_priority(dedup_keep_order(discover_binaries_with_subdirs(
                dir,
            )))
        })
        .collect::<Vec<_>>();
    dir_hits.extend(discover_whisper_binaries(assets_dir, home));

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

    let (model_path, model_name) = resolve_model(cfg, models_dir);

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
    /// Mode actually used by this step (`node.asr_config` overrides the fallback/route model).
    pub mode: AsrMode,
    /// Local whisper config with the routed model already baked into `model_path`/`model_name`.
    pub local: LocalAsrConfig,
    /// Cloud provider resolved for this step; always `None` when `mode == Local`.
    pub cloud_provider: Option<AsrProviderConfig>,
    /// Language argument handed to the engine; `None` means AUTO.
    pub language_arg: Option<String>,
    /// Routing provenance persisted with the node run.
    pub route_trace: AsrRouteTrace,
}

/// The concrete engine target a `"local:<id>"` / `"cloud:<id>"` reference resolves to.
#[derive(Debug, Clone, PartialEq)]
struct ModelTarget {
    mode: AsrMode,
    local: LocalAsrConfig,
    cloud: Option<AsrProviderConfig>,
    engine_display: String,
    engine_path: String,
}

/// Parsed kind of a `"local:<id>"` / `"cloud:<id>"` reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelRefKind {
    Local,
    Cloud,
}

/// Extracts the kind of a model reference, ignoring empty or malformed values.
pub fn model_ref_kind(model_ref: Option<&str>) -> Option<ModelRefKind> {
    let raw = model_ref?.trim();
    if raw.is_empty() {
        return None;
    }
    let (kind, id) = raw.split_once(':')?;
    if id.trim().is_empty() {
        return None;
    }
    match kind {
        "local" => Some(ModelRefKind::Local),
        "cloud" => Some(ModelRefKind::Cloud),
        _ => None,
    }
}

/// Effective download directory for `whisper-cli` binaries.
///
/// An explicit `whisper_cli_download_dir` always wins so users can keep binaries on a fast disk;
/// otherwise the managed `<assets>/whisper` folder is used.
pub fn effective_whisper_cli_dir(settings: &AppSettings, assets_dir: &Path) -> PathBuf {
    non_empty_path(settings.whisper_cli_download_dir.as_deref())
        .unwrap_or_else(|| assets_dir.join("whisper"))
}

/// Effective download directory for GGML models (mirrors [`effective_whisper_cli_dir`]).
pub fn effective_models_dir(settings: &AppSettings, assets_dir: &Path) -> PathBuf {
    non_empty_path(settings.model_download_dir.as_deref())
        .unwrap_or_else(|| assets_dir.join("models"))
}

/// Effective download directory for the dedicated AUTO language-probe model.
///
/// Defaults to `{effective_models_dir}/probe` when no explicit override is configured.
pub fn effective_probe_dir(settings: &AppSettings, assets_dir: &Path) -> PathBuf {
    non_empty_path(settings.probe_download_dir.as_deref())
        .unwrap_or_else(|| effective_models_dir(settings, assets_dir).join("probe"))
}

fn non_empty_path(raw: Option<&str>) -> Option<PathBuf> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

/// Normalizes a language tag into the routing key (`zh-CN` → `zh`, `auto` → `None`).
pub fn normalize_route_lang_key(raw: Option<&str>) -> Option<String> {
    let trimmed = raw.map(str::trim).filter(|s| !s.is_empty())?;
    if trimmed.eq_ignore_ascii_case("auto") {
        return None;
    }
    let normalized = trimmed.replace('_', "-").to_ascii_lowercase();
    let base = normalized.split('-').next().unwrap_or(&normalized);
    (!base.is_empty()).then(|| base.to_string())
}

/// Pre-LID outcome handed to [`resolve_asr_for_step`].
#[derive(Debug, Clone, PartialEq)]
pub enum PreLidOutcome {
    /// One language detected with enough confidence.
    Single { lang: String, avg_prob: f32 },
    /// Two or more languages detected: fall back instead of guessing.
    Mixed { langs: Vec<String> },
    /// Detection was unusable; fall back with AUTO.
    Uncertain,
}

impl PreLidOutcome {
    /// Short human-readable summary persisted in `asr_trace.pre_lid_summary`.
    pub fn summary(&self) -> String {
        match self {
            Self::Single { lang, avg_prob } => format!("single {lang} p={avg_prob:.2}"),
            Self::Mixed { langs } => format!("mixed [{}]", langs.join(",")),
            Self::Uncertain => "uncertain".to_string(),
        }
    }
}

/// Resolves the ASR engine for one step using the three-layer priority:
/// node override (hard error) > language route (fail-safe degrade) > mandatory fallback.
///
/// `explicit_source_lang` is the user-declared language; when it is `None` the caller may pass a
/// [`PreLidOutcome`] collected from the local 3-point probe, otherwise AUTO is forwarded untouched.
#[allow(clippy::too_many_arguments)]
pub fn resolve_asr_for_step(
    settings: &AppSettings,
    asr_providers: &[AsrProviderConfig],
    asr_config: Option<&AsrNodeConfig>,
    explicit_source_lang: Option<&str>,
    pre_lid: Option<&PreLidOutcome>,
    assets_dir: Option<&Path>,
) -> CoreResult<EffectiveAsrSelection> {
    let pre_lid_summary = match (normalize_route_lang_key(explicit_source_lang), pre_lid) {
        (Some(lang), _) => format!("explicit {lang}"),
        (None, Some(outcome)) => outcome.summary(),
        (None, None) => "auto (no probe)".to_string(),
    };
    let pre_lid_samples: Vec<PreLidSample> = Vec::new();

    let trimmed_override = asr_config.filter(|cfg| !cfg.is_noop());
    if let Some(cfg) = trimmed_override {
        return resolve_node_override(
            settings,
            asr_providers,
            cfg,
            explicit_source_lang,
            assets_dir,
            pre_lid_summary,
        );
    }

    let Some(fallback_ref) = fallback_model_ref(settings) else {
        return Err(CoreError::InvalidWorkflow(
            "no ASR fallback model configured; set a fallback model before running tasks"
                .to_string(),
        ));
    };

    let explicit_key = normalize_route_lang_key(explicit_source_lang);
    let mut degraded_reason: Option<String> = None;
    let mut decision = AsrRouteDecision::DefaultFallback;
    let mut routed_lang: Option<String> = None;

    if let Some(lang) = explicit_key.clone() {
        match route_for_lang(settings, &lang) {
            Some(route) => {
                routed_lang = Some(lang.clone());
                match resolve_model_ref(settings, asr_providers, &route.model_ref, assets_dir) {
                    Ok(target) => {
                        // `lock_detected_language` only governs the AUTO Pre-LID lane; an
                        // explicitly declared language is always forwarded to the engine.
                        let language_arg = Some(lang.clone());
                        return Ok(EffectiveAsrSelection {
                            mode: target.mode,
                            local: target.local,
                            cloud_provider: target.cloud,
                            language_arg: language_arg.clone(),
                            route_trace: AsrRouteTrace {
                                decision: AsrRouteDecision::LanguageRoute,
                                resolved_model_ref: Some(route.model_ref.clone()),
                                engine_display: target.engine_display,
                                engine_path: target.engine_path,
                                lang_param: language_arg,
                                pre_lid_summary,
                                degraded_reason: None,
                                samples: pre_lid_samples,
                            },
                        });
                    }
                    Err(err) => {
                        degraded_reason = Some(sanitize_route_error(&err, &route.model_ref));
                        decision = AsrRouteDecision::DegradedFallback;
                    }
                }
            }
            None => decision = AsrRouteDecision::DefaultFallback,
        }
    } else if let Some(outcome) = pre_lid {
        match outcome {
            PreLidOutcome::Single { lang, .. } => match route_for_lang(settings, lang) {
                Some(route) => {
                    routed_lang = Some(lang.clone());
                    match resolve_model_ref(settings, asr_providers, &route.model_ref, assets_dir) {
                        Ok(target) => {
                            // AUTO probe hit: forwarding the language is what `lock_detected_language`
                            // controls; otherwise the engine re-detects per file.
                            let language_arg =
                                lock_language(route.lock_detected_language, Some(lang.as_str()));
                            return Ok(EffectiveAsrSelection {
                                mode: target.mode,
                                local: target.local,
                                cloud_provider: target.cloud,
                                language_arg: language_arg.clone(),
                                route_trace: AsrRouteTrace {
                                    decision: AsrRouteDecision::LanguageRoute,
                                    resolved_model_ref: Some(route.model_ref.clone()),
                                    engine_display: target.engine_display,
                                    engine_path: target.engine_path,
                                    lang_param: language_arg,
                                    pre_lid_summary: outcome.summary(),
                                    degraded_reason: None,
                                    samples: pre_lid_samples,
                                },
                            });
                        }
                        Err(err) => {
                            degraded_reason = Some(sanitize_route_error(&err, &route.model_ref));
                            decision = AsrRouteDecision::DegradedFallback;
                        }
                    }
                }
                // A confidently single language with no rule is simply an unconfigured language:
                // run the fallback, do not scare the user with a degraded badge.
                None => decision = AsrRouteDecision::DefaultFallback,
            },
            PreLidOutcome::Mixed { .. } | PreLidOutcome::Uncertain => {
                decision = AsrRouteDecision::MixedFallback;
            }
        }
    }

    // Fail-safe path: always run the mandatory fallback model with AUTO unless the caller gave an
    // explicit language (then that language stays pinned).
    let target = resolve_model_ref(settings, asr_providers, &fallback_ref, assets_dir)?;
    let language_arg = explicit_key.clone();
    let degraded_reason = degraded_reason
        .or_else(|| routed_lang.map(|lang| format!("route for '{lang}' is not usable")));
    Ok(EffectiveAsrSelection {
        mode: target.mode,
        local: target.local,
        cloud_provider: target.cloud,
        language_arg: language_arg.clone(),
        route_trace: AsrRouteTrace {
            decision,
            resolved_model_ref: Some(fallback_ref),
            engine_display: target.engine_display,
            engine_path: target.engine_path,
            lang_param: language_arg,
            pre_lid_summary,
            degraded_reason,
            samples: pre_lid_samples,
        },
    })
}

fn sanitize_route_error(err: &CoreError, model_ref: &str) -> String {
    let message = match err {
        CoreError::InvalidWorkflow(msg) => msg.clone(),
        other => other.to_string(),
    };
    crate::error::sanitize_secret_text(&format!("{model_ref}: {message}"))
}

/// Returns the effective fallback reference, deriving one from the legacy fields when missing.
///
/// Fresh installs always carry `asr_fallback_model_ref`; the legacy branch only keeps pre-migration
/// settings (or a hand-written JSON fixture) runnable and is never persisted.
pub fn fallback_model_ref(settings: &AppSettings) -> Option<String> {
    if let Some(raw) = settings
        .asr_fallback_model_ref
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(raw.to_string());
    }
    match settings.active_asr_mode {
        AsrMode::Cloud => settings
            .active_cloud_asr_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|id| format!("cloud:{id}")),
        AsrMode::Local => {
            let path = settings.local_asr.model_path.as_deref()?.trim();
            settings
                .configured_local_models
                .iter()
                .find(|m| m.path == path)
                .map(|m| format!("local:{}", m.id))
        }
    }
}

fn route_for_lang<'a>(
    settings: &'a AppSettings,
    lang: &str,
) -> Option<&'a crate::models::AsrLanguageRoute> {
    settings
        .asr_language_routes
        .get(lang)
        .filter(|route| route.enabled && !route.model_ref.trim().is_empty())
}

fn lock_language(lock: bool, lang: Option<&str>) -> Option<String> {
    match (lock, lang) {
        (true, Some(lang)) => Some(lang.to_string()),
        _ => None,
    }
}

fn resolve_node_override(
    settings: &AppSettings,
    asr_providers: &[AsrProviderConfig],
    cfg: &AsrNodeConfig,
    explicit_source_lang: Option<&str>,
    assets_dir: Option<&Path>,
    pre_lid_summary: String,
) -> CoreResult<EffectiveAsrSelection> {
    // Priority: explicit mode_override > the engine kind implied by whichever resource the node
    // pins > the mandatory fallback model's kind. A local model override must never be executed
    // through the cloud path just because the global fallback happens to be a cloud provider.
    let mode = cfg.mode_override.unwrap_or_else(|| {
        if override_value(cfg.local_model_override.as_deref()).is_some() {
            return AsrMode::Local;
        }
        if override_value(cfg.cloud_provider_id_override.as_deref()).is_some() {
            return AsrMode::Cloud;
        }
        match model_ref_kind(fallback_model_ref(settings).as_deref()) {
            Some(ModelRefKind::Local) | None => AsrMode::Local,
            Some(ModelRefKind::Cloud) => AsrMode::Cloud,
        }
    });
    let mut local = settings.local_asr.clone();
    let mut engine_display;
    let mut engine_path;

    if let Some(raw) = override_value(cfg.local_model_override.as_deref()) {
        // `NodeParamsForm` writes `ConfiguredLocalModel.id`; resolve that pool id first so a
        // renamed/moved pool entry keeps working, then fall back to path/stem matching.
        let (path, name) = resolve_local_model_override(settings, &local, raw, assets_dir)?;
        local.model_path = Some(path.clone());
        if let Some(name) = name.clone() {
            local.model_name = name;
        }
        engine_display = format!("whisper.cpp ({})", name.unwrap_or_else(|| raw.to_string()));
        engine_path = path;
    } else {
        let model = settings
            .configured_local_models
            .iter()
            .find(|m| Some(m.path.as_str()) == local.model_path.as_deref());
        engine_display = format!(
            "whisper.cpp ({})",
            model
                .map(|m| m.display_name.clone())
                .unwrap_or_else(|| local.model_name.clone())
        );
        engine_path = local.model_path.clone().unwrap_or_default();
    }

    let cloud_provider = match mode {
        AsrMode::Local => None,
        AsrMode::Cloud => {
            let requested = override_value(cfg.cloud_provider_id_override.as_deref());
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
            engine_display = format!("{} ({})", provider.name, provider.model);
            engine_path = provider.base_url.clone();
            Some(provider)
        }
    };

    // A node override is authoritative: the language is pinned exactly as configured.
    let language_arg = normalize_route_lang_key(explicit_source_lang);
    Ok(EffectiveAsrSelection {
        mode,
        local,
        cloud_provider,
        language_arg: language_arg.clone(),
        route_trace: AsrRouteTrace {
            decision: AsrRouteDecision::NodeOverride,
            resolved_model_ref: cfg
                .local_model_override
                .clone()
                .map(|raw| format!("local:{raw}"))
                .or_else(|| {
                    cfg.cloud_provider_id_override
                        .clone()
                        .map(|id| format!("cloud:{id}"))
                }),
            engine_display,
            engine_path,
            lang_param: language_arg,
            pre_lid_summary,
            degraded_reason: None,
            samples: Vec::new(),
        },
    })
}

/// Resolves a `"local:<id>"` / `"cloud:<provider_id>"` reference into a runnable target.
///
/// Local targets require both an installed `whisper-cli` and an existing model file; cloud targets
/// require an enabled provider with a usable base URL and model. Any failure is surfaced as an
/// `InvalidWorkflow` error so the caller can degrade to the fallback instead of billing elsewhere.
fn resolve_model_ref(
    settings: &AppSettings,
    asr_providers: &[AsrProviderConfig],
    model_ref: &str,
    assets_dir: Option<&Path>,
) -> CoreResult<ModelTarget> {
    let (kind, id) = model_ref.split_once(':').ok_or_else(|| {
        CoreError::InvalidWorkflow(format!("invalid ASR model ref '{model_ref}'"))
    })?;
    match kind {
        "local" => {
            let model = find_configured_model(settings, id).ok_or_else(|| {
                CoreError::InvalidWorkflow(format!("local model '{id}' is not configured"))
            })?;
            ensure_local_engine_available(settings, assets_dir)?;
            if !Path::new(&model.path).is_file() {
                return Err(CoreError::InvalidWorkflow(format!(
                    "local model '{}' file is missing",
                    model.display_name
                )));
            }
            let mut local = settings.local_asr.clone();
            local.model_path = Some(model.path.clone());
            local.model_name = crate::asr::infer_model_name_from_file(Path::new(&model.path))
                .unwrap_or_else(|| model.display_name.clone());
            Ok(ModelTarget {
                mode: AsrMode::Local,
                local,
                cloud: None,
                engine_display: format!("whisper.cpp ({})", model.display_name),
                engine_path: model.path.clone(),
            })
        }
        "cloud" => {
            let provider = asr_providers.iter().find(|p| p.id == id).ok_or_else(|| {
                CoreError::InvalidWorkflow(format!("cloud ASR provider '{id}' is not configured"))
            })?;
            if !provider.enabled {
                return Err(CoreError::InvalidWorkflow(format!(
                    "cloud ASR provider '{id}' is disabled"
                )));
            }
            if provider.base_url.trim().is_empty()
                || provider.model.trim().is_empty()
                || provider.api_key_secret_ref.trim().is_empty()
            {
                return Err(CoreError::InvalidWorkflow(format!(
                    "cloud ASR provider '{id}' is missing base_url, model, or api key"
                )));
            }
            Ok(ModelTarget {
                mode: AsrMode::Cloud,
                local: settings.local_asr.clone(),
                cloud: Some(provider.clone()),
                engine_display: format!("{} ({})", provider.name, provider.model),
                engine_path: provider.base_url.clone(),
            })
        }
        other => Err(CoreError::InvalidWorkflow(format!(
            "unsupported ASR model ref kind '{other}'"
        ))),
    }
}

fn find_configured_model<'a>(
    settings: &'a AppSettings,
    id: &str,
) -> Option<&'a ConfiguredLocalModel> {
    settings.configured_local_models.iter().find(|m| m.id == id)
}

/// `true` when a `whisper-cli` binary is configured and present on disk.
pub fn local_engine_available(settings: &AppSettings) -> bool {
    ["whisper_bin_path", "cpu_whisper_bin_path"]
        .iter()
        .filter_map(|field| match *field {
            "whisper_bin_path" => settings.local_asr.whisper_bin_path.as_deref(),
            _ => settings.local_asr.cpu_whisper_bin_path.as_deref(),
        })
        .any(|raw| raw.trim() != "" && Path::new(raw.trim()).is_file())
}

fn ensure_local_engine_available(
    settings: &AppSettings,
    assets_dir: Option<&Path>,
) -> CoreResult<()> {
    if local_engine_available(settings) {
        return Ok(());
    }
    let discovered = assets_dir.map(|dir| {
        let resolved = resolve_whisper_assets(&settings.local_asr, dir);
        resolved.accel_bin.is_some() || resolved.cpu_bin.is_some()
    });
    if discovered == Some(true) {
        Ok(())
    } else {
        Err(CoreError::InvalidWorkflow(
            "whisper-cli is not installed; local ASR routes are unavailable".to_string(),
        ))
    }
}

/// Returns the local models that can serve as the AUTO probe (official base/small multilingual).
///
/// Community fine-tunes and unknown imported `.bin` files are deliberately excluded: probing with
/// an untiered model would produce unpredictable languages and billing surprises.
pub fn probe_candidate_models<'a>(
    settings: &'a AppSettings,
    _assets_dir: &Path,
) -> Vec<&'a ConfiguredLocalModel> {
    let mut candidates: Vec<&ConfiguredLocalModel> = settings
        .configured_local_models
        .iter()
        .filter(|model| {
            model.arch == WhisperModelArch::Multilingual
                && matches!(model.official_tier.as_deref(), Some("base") | Some("small"))
                && Path::new(&model.path).is_file()
        })
        .collect();
    candidates.sort_by_key(|model| model.size_bytes);
    candidates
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
    settings: &AppSettings,
    current: &LocalAsrConfig,
    raw: &str,
    assets_dir: Option<&Path>,
) -> CoreResult<(String, Option<String>)> {
    // 1. Exact `ConfiguredLocalModel.id` hit from the explicit pool (what the form writes).
    if let Some(model) = settings
        .configured_local_models
        .iter()
        .find(|model| model.id == raw)
    {
        if Path::new(&model.path).is_file() {
            let name = infer_model_name_from_file(Path::new(&model.path))
                .or_else(|| model.official_tier.clone())
                .unwrap_or_else(|| model.display_name.clone());
            return Ok((model.path.clone(), Some(name)));
        }
        return Err(CoreError::InvalidWorkflow(format!(
            "local ASR model override '{raw}' exists in the pool but its file is missing"
        )));
    }

    // 2. Legacy absolute path (kept for templates written before the pool existed).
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
        // Honor the configured download directory too, not only the managed assets layout.
        let models = effective_models_dir(settings, assets);
        if !dirs.iter().any(|dir| dir == &models) {
            dirs.push(models);
        }
        let legacy = assets.join("models");
        if !dirs.iter().any(|dir| dir == &legacy) {
            dirs.push(legacy);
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

fn resolve_model(cfg: &LocalAsrConfig, models_dir: &Path) -> (Option<PathBuf>, Option<String>) {
    if let Some(configured) = existing_file(cfg.model_path.as_deref()) {
        let name = infer_model_name_from_file(&configured);
        return (Some(configured), name);
    }
    match discover_model_in_dir(models_dir, &cfg.model_name) {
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

        let resolved = resolve_whisper_assets_with_dirs(
            &cfg("small"),
            assets,
            &[],
            &assets.join("models"),
            None,
        );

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

        let resolved =
            resolve_whisper_assets_with_dirs(&c, assets, &[], &assets.join("models"), None);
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

        let resolved = resolve_whisper_assets_with_dirs(
            &cfg("large-v3-turbo"),
            tmp.path(),
            &[],
            &tmp.path().join("models"),
            None,
        );
        assert_eq!(
            resolved.model_path,
            Some(tmp.path().join("models").join("ggml-medium-q5_0.bin"))
        );
        assert_eq!(resolved.model_name.as_deref(), Some("medium"));
    }

    #[test]
    fn custom_download_dirs_are_searched_for_binaries_and_models() {
        let tmp = tempfile::tempdir().unwrap();
        let assets = tmp.path().join("assets");
        let cli_dir = tmp.path().join("custom-cli");
        let models_dir = tmp.path().join("custom-models");
        std::fs::create_dir_all(&cli_dir).unwrap();
        std::fs::create_dir_all(&models_dir).unwrap();

        let bin_name = if cfg!(windows) {
            "whisper-cli.exe"
        } else {
            "whisper-cli"
        };
        let bin = cli_dir.join(bin_name);
        touch(&bin);
        let model = models_dir.join("ggml-medium-q5_0.bin");
        std::fs::write(&model, b"stub").unwrap();

        let settings = AppSettings {
            whisper_cli_download_dir: Some(cli_dir.to_string_lossy().into_owned()),
            model_download_dir: Some(models_dir.to_string_lossy().into_owned()),
            local_asr: LocalAsrConfig {
                model_name: "medium".to_string(),
                ..LocalAsrConfig::default()
            },
            ..AppSettings::default()
        };

        let resolved = resolve_whisper_assets_with_settings_and_home(&settings, &assets, None);
        assert_eq!(resolved.accel_bin.as_deref(), Some(bin.as_path()));
        assert_eq!(resolved.cpu_bin.as_deref(), Some(bin.as_path()));
        assert_eq!(resolved.model_path.as_deref(), Some(model.as_path()));
        assert_eq!(resolved.model_name.as_deref(), Some("medium"));

        // Legacy semantics (no settings): the custom dirs are invisible.
        let legacy = resolve_whisper_assets_with_dirs(
            &settings.local_asr,
            &assets,
            &[],
            &assets.join("models"),
            None,
        );
        assert_eq!(legacy.accel_bin, None);
        assert_eq!(legacy.model_path, None);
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

        let resolved = resolve_whisper_assets_with_dirs(
            &cfg("small"),
            &home.join("app/assets"),
            &[],
            &home.join("app/assets/models"),
            Some(home),
        );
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

        let resolved = resolve_whisper_assets_with_dirs(
            &cfg("small"),
            &home.join("assets"),
            &[],
            &home.join("assets/models"),
            Some(home),
        );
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

        let resolved = resolve_whisper_assets_with_dirs(
            &cfg("small"),
            &home.join("assets"),
            &[],
            &home.join("assets/models"),
            Some(home),
        );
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

    fn whisper_stub(dir: &Path) -> PathBuf {
        let bin = dir.join(if cfg!(windows) {
            "whisper-cli.exe"
        } else {
            "whisper-cli"
        });
        touch(&bin);
        bin
    }

    fn local_model(id: &str, path: &Path, tier: Option<&str>) -> ConfiguredLocalModel {
        ConfiguredLocalModel {
            id: id.to_string(),
            display_name: tier.unwrap_or(id).to_string(),
            file_name: path.file_name().unwrap().to_string_lossy().into_owned(),
            path: path.to_string_lossy().into_owned(),
            size_bytes: std::fs::metadata(path).map(|m| m.len()).unwrap_or(0),
            source: crate::models::LocalModelSource::Managed,
            quantization: "Q5_0".to_string(),
            arch: WhisperModelArch::Multilingual,
            official_tier: tier.map(ToString::to_string),
        }
    }

    struct Fixture {
        _tmp: tempfile::TempDir,
        settings: AppSettings,
        models_dir: PathBuf,
        medium: ConfiguredLocalModel,
    }

    fn fixture() -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let assets = tmp.path().join("assets");
        let models_dir = assets.join("models");
        std::fs::create_dir_all(&models_dir).unwrap();
        let base_path = models_dir.join("ggml-base-q5_1.bin");
        let medium_path = models_dir.join("ggml-medium-q5_0.bin");
        std::fs::write(&base_path, b"base").unwrap();
        std::fs::write(&medium_path, b"medium").unwrap();

        let bin = whisper_stub(&assets.join("whisper"));
        let base = local_model("base-1", &base_path, Some("base"));
        let medium = local_model("medium-1", &medium_path, Some("medium"));

        let mut settings = AppSettings::default();
        settings.local_asr.whisper_bin_path = Some(bin.to_string_lossy().into_owned());
        settings.local_asr.cpu_whisper_bin_path = Some(bin.to_string_lossy().into_owned());
        settings.local_asr.model_path = Some(medium_path.to_string_lossy().into_owned());
        settings.local_asr.model_name = "medium".to_string();
        settings.configured_local_models = vec![base, medium.clone()];
        settings.asr_fallback_model_ref = Some("local:medium-1".to_string());

        Fixture {
            _tmp: tmp,
            settings,
            models_dir,
            medium,
        }
    }

    fn assets_of(fixture: &Fixture) -> PathBuf {
        fixture.models_dir.parent().unwrap().to_path_buf()
    }

    #[test]
    fn resolve_asr_for_step_defaults_to_the_mandatory_fallback_model() {
        let fx = fixture();
        let selection =
            resolve_asr_for_step(&fx.settings, &[], None, None, None, Some(&assets_of(&fx)))
                .unwrap();

        assert_eq!(selection.mode, AsrMode::Local);
        assert_eq!(
            selection.route_trace.decision,
            AsrRouteDecision::DefaultFallback
        );
        assert_eq!(
            selection.route_trace.resolved_model_ref.as_deref(),
            Some("local:medium-1")
        );
        assert_eq!(selection.language_arg, None);
        assert!(selection.route_trace.engine_display.contains("medium"));
        assert!(selection.route_trace.degraded_reason.is_none());
        assert_eq!(selection.local.model_name, "medium");
    }

    #[test]
    fn resolve_asr_for_step_honors_explicit_language_routes_and_lock_flags() {
        let mut fx = fixture();
        fx.settings.asr_language_routes.insert(
            "ja".to_string(),
            crate::models::AsrLanguageRoute {
                model_ref: "local:base-1".to_string(),
                lock_detected_language: true,
                enabled: true,
            },
        );

        let ja = resolve_asr_for_step(
            &fx.settings,
            &[],
            None,
            Some("ja-JP"),
            None,
            Some(&assets_of(&fx)),
        )
        .unwrap();
        assert_eq!(ja.route_trace.decision, AsrRouteDecision::LanguageRoute);
        assert_eq!(
            ja.route_trace.resolved_model_ref.as_deref(),
            Some("local:base-1")
        );
        assert_eq!(ja.language_arg.as_deref(), Some("ja"));
        assert_eq!(ja.local.model_name, "base");

        // `lock_detected_language` only governs the AUTO Pre-LID lane: an explicitly declared
        // language is always forwarded to the engine no matter the flag.
        fx.settings
            .asr_language_routes
            .get_mut("ja")
            .unwrap()
            .lock_detected_language = false;
        let unlocked = resolve_asr_for_step(
            &fx.settings,
            &[],
            None,
            Some("ja"),
            None,
            Some(&assets_of(&fx)),
        )
        .unwrap();
        assert_eq!(unlocked.language_arg.as_deref(), Some("ja"));
        assert_eq!(unlocked.route_trace.lang_param.as_deref(), Some("ja"));

        // AUTO Pre-LID with lock=false forwards AUTO so the engine re-detects per file.
        let auto_unlocked = resolve_asr_for_step(
            &fx.settings,
            &[],
            None,
            None,
            Some(&PreLidOutcome::Single {
                lang: "ja".to_string(),
                avg_prob: 0.96,
            }),
            Some(&assets_of(&fx)),
        )
        .unwrap();
        assert_eq!(auto_unlocked.language_arg, None);
        assert_eq!(auto_unlocked.route_trace.lang_param, None);

        // An unconfigured language falls back to the mandatory model while keeping the pin.
        let ko = resolve_asr_for_step(
            &fx.settings,
            &[],
            None,
            Some("ko"),
            None,
            Some(&assets_of(&fx)),
        )
        .unwrap();
        assert_eq!(ko.route_trace.decision, AsrRouteDecision::DefaultFallback);
        assert_eq!(ko.language_arg.as_deref(), Some("ko"));

        // Disabled routes never apply.
        fx.settings
            .asr_language_routes
            .get_mut("ja")
            .unwrap()
            .enabled = false;
        let disabled = resolve_asr_for_step(
            &fx.settings,
            &[],
            None,
            Some("ja"),
            None,
            Some(&assets_of(&fx)),
        )
        .unwrap();
        assert_eq!(
            disabled.route_trace.decision,
            AsrRouteDecision::DefaultFallback
        );
    }

    #[test]
    fn resolve_asr_for_step_degrades_safely_when_the_route_target_is_unusable() {
        let mut fx = fixture();
        // Route to a cloud provider that exists but is disabled: the fallback must take over.
        fx.settings.asr_language_routes.insert(
            "ja".to_string(),
            crate::models::AsrLanguageRoute {
                model_ref: "cloud:off".to_string(),
                lock_detected_language: true,
                enabled: true,
            },
        );
        let providers = vec![asr_provider("off", false)];

        let selection = resolve_asr_for_step(
            &fx.settings,
            &providers,
            None,
            Some("ja"),
            None,
            Some(&assets_of(&fx)),
        )
        .unwrap();

        assert_eq!(
            selection.route_trace.decision,
            AsrRouteDecision::DegradedFallback
        );
        assert_eq!(selection.mode, AsrMode::Local);
        assert_eq!(
            selection.route_trace.resolved_model_ref.as_deref(),
            Some("local:medium-1")
        );
        let reason = selection.route_trace.degraded_reason.unwrap();
        assert!(
            reason.contains("off"),
            "reason must name the provider: {reason}"
        );
        assert!(
            reason.contains("disabled"),
            "reason must explain why: {reason}"
        );

        // A missing local model file degrades too instead of silently failing at runtime.
        std::fs::remove_file(&fx.medium.path).unwrap();
        fx.settings.asr_language_routes.insert(
            "ja".to_string(),
            crate::models::AsrLanguageRoute {
                model_ref: "local:medium-1".to_string(),
                lock_detected_language: true,
                enabled: true,
            },
        );
        let missing = resolve_asr_for_step(
            &fx.settings,
            &[],
            None,
            Some("ja"),
            None,
            Some(&assets_of(&fx)),
        )
        .unwrap_err();
        assert!(matches!(missing, CoreError::InvalidWorkflow(_)));
    }

    #[test]
    fn resolve_asr_for_step_handles_auto_pre_lid_verdicts() {
        let mut fx = fixture();
        fx.settings.asr_language_routes.insert(
            "ja".to_string(),
            crate::models::AsrLanguageRoute {
                model_ref: "local:base-1".to_string(),
                lock_detected_language: true,
                enabled: true,
            },
        );
        let assets = assets_of(&fx);

        let single = resolve_asr_for_step(
            &fx.settings,
            &[],
            None,
            None,
            Some(&PreLidOutcome::Single {
                lang: "ja".to_string(),
                avg_prob: 0.96,
            }),
            Some(&assets),
        )
        .unwrap();
        assert_eq!(single.route_trace.decision, AsrRouteDecision::LanguageRoute);
        assert_eq!(single.language_arg.as_deref(), Some("ja"));
        assert!(single.route_trace.pre_lid_summary.contains("ja"));
        assert!(single.route_trace.pre_lid_summary.contains("0.96"));

        for outcome in [
            PreLidOutcome::Mixed {
                langs: vec!["zh".to_string(), "en".to_string()],
            },
            PreLidOutcome::Uncertain,
        ] {
            let selection =
                resolve_asr_for_step(&fx.settings, &[], None, None, Some(&outcome), Some(&assets))
                    .unwrap();
            assert_eq!(
                selection.route_trace.decision,
                AsrRouteDecision::MixedFallback
            );
            assert_eq!(
                selection.language_arg, None,
                "mixed/uncertain must stay AUTO"
            );
            assert_eq!(
                selection.route_trace.resolved_model_ref.as_deref(),
                Some("local:medium-1")
            );
        }

        // AUTO without a probe never runs the detector at all.
        let no_probe =
            resolve_asr_for_step(&fx.settings, &[], None, None, None, Some(&assets)).unwrap();
        assert_eq!(
            no_probe.route_trace.decision,
            AsrRouteDecision::DefaultFallback
        );
        assert!(no_probe.route_trace.pre_lid_summary.contains("no probe"));
    }

    #[test]
    fn resolve_asr_for_step_node_override_wins_and_fails_hard_on_bad_targets() {
        let fx = fixture();
        let providers = vec![asr_provider("groq", true), asr_provider("off", false)];
        let assets = assets_of(&fx);

        let cloud_override = AsrNodeConfig {
            mode_override: Some(AsrMode::Cloud),
            cloud_provider_id_override: Some("groq".to_string()),
            local_model_override: None,
        };
        let cloud = resolve_asr_for_step(
            &fx.settings,
            &providers,
            Some(&cloud_override),
            Some("ja"),
            None,
            Some(&assets),
        )
        .unwrap();
        assert_eq!(cloud.route_trace.decision, AsrRouteDecision::NodeOverride);
        assert_eq!(cloud.mode, AsrMode::Cloud);
        assert_eq!(cloud.cloud_provider.unwrap().id, "groq");
        assert_eq!(cloud.language_arg.as_deref(), Some("ja"));
        assert!(cloud.route_trace.engine_display.contains("whisper-1"));

        for id in ["missing", "off"] {
            let cfg = AsrNodeConfig {
                mode_override: Some(AsrMode::Cloud),
                cloud_provider_id_override: Some(id.to_string()),
                local_model_override: None,
            };
            let err = resolve_asr_for_step(
                &fx.settings,
                &providers,
                Some(&cfg),
                None,
                None,
                Some(&assets),
            )
            .unwrap_err();
            assert!(
                matches!(err, CoreError::InvalidWorkflow(ref msg) if msg.contains(id)),
                "expected hard error naming '{id}', got {err:?}"
            );
        }
    }

    #[test]
    fn resolve_asr_for_step_local_override_resolves_names_paths_and_quantizations() {
        let fx = fixture();
        let assets = assets_of(&fx);
        let by_name = AsrNodeConfig {
            mode_override: Some(AsrMode::Local),
            cloud_provider_id_override: None,
            local_model_override: Some("ggml-base-q5_1".to_string()),
        };
        let selection =
            resolve_asr_for_step(&fx.settings, &[], Some(&by_name), None, None, Some(&assets))
                .unwrap();
        assert_eq!(selection.local.model_name, "base");
        assert_eq!(
            selection.route_trace.decision,
            AsrRouteDecision::NodeOverride
        );

        let outside = assets.join("elsewhere.bin");
        std::fs::write(&outside, b"stub").unwrap();
        let by_path = AsrNodeConfig {
            mode_override: Some(AsrMode::Local),
            cloud_provider_id_override: None,
            local_model_override: Some(outside.to_string_lossy().into_owned()),
        };
        let selection =
            resolve_asr_for_step(&fx.settings, &[], Some(&by_path), None, None, Some(&assets))
                .unwrap();
        assert_eq!(
            selection.local.model_path.as_deref(),
            Some(outside.to_string_lossy().as_ref())
        );

        let missing = AsrNodeConfig {
            mode_override: Some(AsrMode::Local),
            cloud_provider_id_override: None,
            local_model_override: Some("ggml-large-v3-q5_0".to_string()),
        };
        assert!(matches!(
            resolve_asr_for_step(&fx.settings, &[], Some(&missing), None, None, Some(&assets)),
            Err(CoreError::InvalidWorkflow(_))
        ));
    }

    #[test]
    fn node_override_resolves_pool_ids_end_to_end_and_derives_mode() {
        let fx = fixture();
        let assets = assets_of(&fx);

        // Exactly what `NodeParamsForm` writes: `ConfiguredLocalModel.id` with no mode_override.
        let by_id = AsrNodeConfig {
            mode_override: None,
            cloud_provider_id_override: None,
            local_model_override: Some("base-1".to_string()),
        };
        let selection = resolve_asr_for_step(
            &fx.settings,
            &[],
            Some(&by_id),
            Some("ja"),
            None,
            Some(&assets),
        )
        .unwrap();
        assert_eq!(selection.mode, AsrMode::Local);
        assert_eq!(
            selection.local.model_path.as_deref(),
            Some(
                fx.settings
                    .configured_local_models
                    .iter()
                    .find(|m| m.id == "base-1")
                    .unwrap()
                    .path
                    .as_str()
            )
        );
        assert_eq!(selection.local.model_name, "base");
        assert_eq!(
            selection.route_trace.decision,
            AsrRouteDecision::NodeOverride
        );
        assert_eq!(
            selection.route_trace.resolved_model_ref.as_deref(),
            Some("local:base-1")
        );

        // A deleted pool file is a hard error instead of a silent fallback to the global model.
        let mut missing_file = fx.settings.clone();
        missing_file
            .configured_local_models
            .retain(|m| m.id != "base-1");
        assert!(matches!(
            resolve_asr_for_step(&missing_file, &[], Some(&by_id), None, None, Some(&assets)),
            Err(CoreError::InvalidWorkflow(_))
        ));

        // Mode derivation: a cloud fallback does not flip a local override to cloud.
        let mut cloud_fallback = fx.settings.clone();
        cloud_fallback.asr_fallback_model_ref = Some("cloud:groq".to_string());
        let selection = resolve_asr_for_step(
            &cloud_fallback,
            &[asr_provider("groq", true)],
            Some(&by_id),
            None,
            None,
            Some(&assets),
        )
        .unwrap();
        assert_eq!(selection.mode, AsrMode::Local);

        // ...and vice versa: a cloud provider override stays cloud with a local fallback.
        let cloud_cfg = AsrNodeConfig {
            mode_override: None,
            cloud_provider_id_override: Some("groq".to_string()),
            local_model_override: None,
        };
        let selection = resolve_asr_for_step(
            &fx.settings,
            &[asr_provider("groq", true)],
            Some(&cloud_cfg),
            None,
            None,
            Some(&assets),
        )
        .unwrap();
        assert_eq!(selection.mode, AsrMode::Cloud);
    }

    #[test]
    fn resolve_asr_for_step_requires_a_fallback_model() {
        let settings = AppSettings {
            asr_fallback_model_ref: None,
            active_asr_mode: AsrMode::Local,
            local_asr: LocalAsrConfig {
                model_path: None,
                ..LocalAsrConfig::default()
            },
            ..AppSettings::default()
        };

        let err = resolve_asr_for_step(&settings, &[], None, None, None, None).unwrap_err();
        assert!(
            matches!(err, CoreError::InvalidWorkflow(ref msg) if msg.contains("fallback")),
            "unexpected error: {err:?}"
        );
    }

    #[test]
    fn fallback_model_ref_derives_from_legacy_fields_when_missing() {
        let mut settings = AppSettings {
            active_asr_mode: AsrMode::Cloud,
            active_cloud_asr_id: Some("groq".to_string()),
            ..AppSettings::default()
        };
        assert_eq!(fallback_model_ref(&settings).as_deref(), Some("cloud:groq"));

        settings.active_asr_mode = AsrMode::Local;
        settings.local_asr.model_path = Some("/models/ggml-base-q5_1.bin".to_string());
        settings.configured_local_models = vec![ConfiguredLocalModel {
            id: "base-1".to_string(),
            display_name: "base".to_string(),
            file_name: "ggml-base-q5_1.bin".to_string(),
            path: "/models/ggml-base-q5_1.bin".to_string(),
            size_bytes: 10,
            source: crate::models::LocalModelSource::Managed,
            quantization: "Q5_1".to_string(),
            arch: WhisperModelArch::Multilingual,
            official_tier: Some("base".to_string()),
        }];
        assert_eq!(
            fallback_model_ref(&settings).as_deref(),
            Some("local:base-1")
        );

        settings.configured_local_models.clear();
        assert_eq!(fallback_model_ref(&settings), None);

        // An explicit ref always wins over the legacy fields.
        settings.asr_fallback_model_ref = Some("cloud:other".to_string());
        assert_eq!(
            fallback_model_ref(&settings).as_deref(),
            Some("cloud:other")
        );
    }

    #[test]
    fn route_language_keys_normalize_regions_and_auto() {
        assert_eq!(
            normalize_route_lang_key(Some("zh-CN")).as_deref(),
            Some("zh")
        );
        assert_eq!(
            normalize_route_lang_key(Some("zh_TW")).as_deref(),
            Some("zh")
        );
        assert_eq!(
            normalize_route_lang_key(Some("ja-JP")).as_deref(),
            Some("ja")
        );
        assert_eq!(
            normalize_route_lang_key(Some(" EN ")).as_deref(),
            Some("en")
        );
        assert_eq!(normalize_route_lang_key(Some("auto")), None);
        assert_eq!(normalize_route_lang_key(Some("   ")), None);
        assert_eq!(normalize_route_lang_key(None), None);
    }

    #[test]
    fn probe_candidates_only_include_official_light_multilingual_models() {
        let tmp = tempfile::tempdir().unwrap();
        let models = tmp.path().join("models");
        std::fs::create_dir_all(&models).unwrap();
        let base = models.join("ggml-base-q5_1.bin");
        let medium = models.join("ggml-medium-q5_0.bin");
        let kotoba = models.join("ggml-kotoba-whisper-bilingual-v1.bin");
        for path in [&base, &medium, &kotoba] {
            std::fs::write(path, b"stub").unwrap();
        }

        let settings = AppSettings {
            configured_local_models: vec![
                local_model("base-1", &base, Some("base")),
                local_model("medium-1", &medium, Some("medium")),
                local_model("kotoba-1", &kotoba, None),
                ConfiguredLocalModel {
                    arch: WhisperModelArch::EnglishOnly,
                    ..local_model("small-en", &base, Some("small"))
                },
            ],
            ..AppSettings::default()
        };

        let candidates = probe_candidate_models(&settings, tmp.path());
        let ids: Vec<&str> = candidates.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["base-1"],
            "only the official base model qualifies"
        );

        // A deleted file removes the candidate without touching the pool.
        std::fs::remove_file(&base).unwrap();
        assert!(probe_candidate_models(&settings, tmp.path()).is_empty());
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
