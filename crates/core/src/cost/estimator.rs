use crate::llm::client::{
    build_batch_windows, WindowSecondColumn, MAX_BATCH_TEXT_TOKENS, PREV_CONTEXT_TAIL_CUES,
};
use crate::llm::prompt::{build_static_system_prefix, PromptPhase};
use crate::llm::smart_split::{
    build_smart_split_system_prompt, cue_text_from_words, plan_split_jobs, SplitJob,
    DEFAULT_MAX_LINE_CHARS, MIN_WORDS_PER_BATCH, SMART_SPLIT_SAFE_MAX_WORDS, WORDS_PER_BATCH_UNIT,
};
use crate::models::{
    AppSettings, AsrMode, AsrNodeConfig, AsrProviderConfig, BatchCostSummary, CostEstimateStage,
    Currency, CurrencyAmount, ExecutionStrategy, LlmNodeConfig, LlmProviderConfig, ModelPricing,
    NodeKind, PipelineNode, PriceState, StepCostSummary, SubtitleDocument, TaskCostSummary,
    TokenUsage, TransformIoMode, WorkflowSnapshot,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

const PRE_RUN_RAW_TOKENS_PER_MIN_MIN: f64 = 120.0;
const PRE_RUN_RAW_TOKENS_PER_MIN_MAX: f64 = 240.0;
const PRE_RUN_CUES_PER_MIN_MIN: f64 = 11.0;
const PRE_RUN_CUES_PER_MIN_MAX: f64 = 26.0;
const PRE_RUN_WORDS_PER_MIN_MIN: f64 = 110.0;
const PRE_RUN_WORDS_PER_MIN_MAX: f64 = 210.0;

/// FFmpeg demux speed factors used to estimate the extract-audio stage.
const EXTRACT_AUDIO_DEMUX_DIVISOR_MIN: u64 = 80;
const EXTRACT_AUDIO_DEMUX_DIVISOR_MAX: u64 = 30;
const EXTRACT_AUDIO_FLOOR_MS_MIN: u64 = 500;
const EXTRACT_AUDIO_FLOOR_MS_MAX: u64 = 1_500;

/// Local ASR realtime factors (`audio duration / processing time`).
const ASR_GPU_REALTIME_MIN: f64 = 6.0;
const ASR_GPU_REALTIME_MAX: f64 = 18.0;
const ASR_CPU_REALTIME_MIN: f64 = 0.8;
const ASR_CPU_REALTIME_MAX: f64 = 3.0;
const ASR_UNKNOWN_REALTIME_MIN: f64 = 1.5;
const ASR_UNKNOWN_REALTIME_MAX: f64 = 8.0;
const ASR_LOCAL_FLOOR_MS_MIN: u64 = 500;
const ASR_LOCAL_FLOOR_MS_MAX: u64 = 1_500;
/// Cloud ASR realtime factors plus per-request chunk/upload overhead.
const ASR_CLOUD_REALTIME_MIN: f64 = 15.0;
const ASR_CLOUD_REALTIME_MAX: f64 = 40.0;
const ASR_CLOUD_OVERHEAD_MS_MIN: u64 = 1_500;
const ASR_CLOUD_OVERHEAD_MS_MAX: u64 = 4_000;

/// LLM streaming throughput envelope, in output tokens per second per request.
const LLM_OUTPUT_TOKENS_PER_SEC_MIN: f64 = 30.0;
const LLM_OUTPUT_TOKENS_PER_SEC_MAX: f64 = 85.0;

const CHAT_MESSAGE_FRAMING_TOKENS: f64 = 8.0;
/// Compact protocol cost per cue. Each cue is one `"<n>":"<text>"` pair (batches renumber cues
/// 1..N), so only the short key, colon and comma remain on top of the text itself.
const CUE_IN_JSON_TOKENS: f64 = 2.6;
/// `"<n>":["<source>","<existing target>"]` adds the array brackets and separator.
const CUE_BILINGUAL_TARGET_JSON_TOKENS: f64 = 2.0;
/// `"<n>":["<source>","<pass-1 draft>"]` for the reflection pass.
const CUE_DRAFT_JSON_TOKENS: f64 = 2.0;
const CUE_OUT_JSON_MIN_TOKENS: f64 = 2.2;
const CUE_OUT_JSON_MAX_TOKENS: f64 = 3.2;
/// Incremental patch answers only list the cues that actually changed. Proofreading fixes a
/// minority of cues, refinement touches a slightly larger share of drafts.
const PROOFREAD_PATCH_RATIO_MIN: f64 = 0.15;
const PROOFREAD_PATCH_RATIO_MAX: f64 = 0.30;
const REFINE_PATCH_RATIO_MIN: f64 = 0.20;
const REFINE_PATCH_RATIO_MAX: f64 = 0.45;
/// Envelope cost of `{"c":{}}` for the first batch and `{"prev":[],"c":{}}` for later ones. The
/// compact protocol no longer repeats `task` / `io_mode` / `target_language` per request.
const BATCH_ENV_FIRST_TOKENS: f64 = 6.0;
const BATCH_ENV_CONT_TOKENS: f64 = 10.0;
const BATCH_OUT_ENV_TOKENS: f64 = 4.0;
const TRANSFORM_RETRY_MAX_FACTOR: f64 = 1.06;

const SPLIT_BOUNDARY_FILL_RATIO: f64 = 0.82;
const SPLIT_STREAM_TOKENS_PER_WORD_MIN: f64 = 1.95;
const SPLIT_STREAM_TOKENS_PER_WORD_MAX: f64 = 2.15;
const SPLIT_OUT_ENV_TOKENS: f64 = 5.0;
const SPLIT_LINE_BREAK_TOKENS_MIN: f64 = 1.6;
const SPLIT_LINE_BREAK_TOKENS_MAX: f64 = 2.4;
const SPLIT_RETRY_MAX_FACTOR: f64 = 1.10;

const THINKING_OUTPUT_MIN_MULTIPLIER: f64 = 1.5;
const THINKING_OUTPUT_MAX_MULTIPLIER: f64 = 2.8;
const CACHE_MIN_PREFIX_TOKENS: f64 = 64.0;
/// Warm-up sends the first batch alone, so the static prefix is cached for every later batch.
const WARM_CACHE_HIT_RATIO: f64 = 0.60;
/// Warm-up only triggers past this batch count (mirrors `WARMUP_MIN_BATCHES`).
const WARMUP_MIN_BATCHES: f64 = 6.0;
/// Share of words that still need the model after deterministic local pre-segmentation.
const SMART_SPLIT_LLM_SHARE_MIN: f64 = 0.25;
const SMART_SPLIT_LLM_SHARE_MAX: f64 = 0.50;
const TOKENS_PER_MILLION: f64 = 1_000_000.0;
const MS_PER_MINUTE: f64 = 60_000.0;
const MS_PER_HOUR: f64 = 3_600_000.0;

/// Optional task context used to size prompt prefixes, target expansion, and script rates.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EstimateContext {
    pub source_language: Option<String>,
    pub target_language: Option<String>,
    pub global_context: Option<String>,
}

impl EstimateContext {
    /// Creates an estimation context from optional source/target languages and global glossary.
    pub fn new(
        source_language: Option<String>,
        target_language: Option<String>,
        global_context: Option<String>,
    ) -> Self {
        Self {
            source_language,
            target_language,
            global_context,
        }
    }
}

/// Pricing mode for the ASR transcription step.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum AsrPricingMode {
    #[default]
    LocalFree,
    CloudPerHour {
        price_per_hour: f64,
        currency: Currency,
    },
    CloudUnconfigured,
}

impl AsrPricingMode {
    /// Builds an [`AsrPricingMode`] from an active [`AsrMode`] and optional cloud provider config.
    pub fn from_config(mode: AsrMode, cloud_provider: Option<&AsrProviderConfig>) -> Self {
        match mode {
            AsrMode::Local => Self::LocalFree,
            AsrMode::Cloud => match cloud_provider.and_then(|cfg| {
                cfg.price_per_minute
                    .filter(|ppm| ppm.is_finite() && *ppm >= 0.0)
                    .map(|ppm| (ppm * 60.0, cfg.currency))
            }) {
                Some((price_per_hour, currency)) => Self::CloudPerHour {
                    price_per_hour,
                    currency,
                },
                None => Self::CloudUnconfigured,
            },
        }
    }
}

/// Pricing entry for a single LLM model ID.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct LlmModelPricing {
    pub pricing: Option<ModelPricing>,
    pub is_local_free: bool,
}

/// Pricing lookup context for ASR and per-node/default LLM models.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct PricingContext {
    pub default_model_id: Option<String>,
    pub default_pricing: Option<ModelPricing>,
    pub default_is_local_free: bool,
    pub model_pricings: HashMap<String, LlmModelPricing>,
    pub asr_pricing: AsrPricingMode,
    /// Globally selected ASR mode, used when an `asr` node does not override it.
    pub asr_mode: AsrMode,
    /// Per-provider ASR pricing, so a node-level provider override bills the right endpoint.
    pub asr_provider_pricings: HashMap<String, AsrPricingMode>,
    /// Pricing of the mandatory fallback model (`asr_fallback_model_ref`).
    pub asr_fallback_pricing: AsrPricingMode,
    /// Per-language route pricing keyed by the normalized language key.
    pub asr_route_pricings: HashMap<String, AsrPricingMode>,
    /// Mirrors `AppSettings::asr_auto_pre_detect`; a dynamic AUTO route bills the fallback price.
    pub asr_auto_pre_detect: bool,
    pub usd_to_cny_rate: Option<f64>,
    /// `None` when the hardware profile was not detected yet; drives local ASR duration bounds.
    #[serde(default)]
    pub hardware_has_gpu: Option<bool>,
}

impl PricingContext {
    /// Creates a new pricing context with the given ASR pricing mode.
    pub fn new(asr_pricing: AsrPricingMode) -> Self {
        Self {
            asr_pricing,
            asr_mode: AsrMode::Local,
            asr_provider_pricings: HashMap::new(),
            ..Self::default()
        }
    }

    /// Sets the default LLM model pricing and local-free flag.
    pub fn with_default_llm(
        mut self,
        model_id: Option<String>,
        pricing: Option<ModelPricing>,
        is_local_free: bool,
    ) -> Self {
        self.default_model_id = model_id;
        self.default_pricing = pricing;
        self.default_is_local_free = is_local_free;
        self
    }

    /// Registers pricing metadata for a specific model ID.
    pub fn with_model_pricing(
        mut self,
        model_id: impl Into<String>,
        pricing: Option<ModelPricing>,
        is_local_free: bool,
    ) -> Self {
        self.model_pricings.insert(
            model_id.into(),
            LlmModelPricing {
                pricing,
                is_local_free,
            },
        );
        self
    }

    /// Sets the optional USD-to-CNY reference exchange rate.
    pub fn with_usd_to_cny_rate(mut self, rate: Option<f64>) -> Self {
        self.usd_to_cny_rate = rate;
        self
    }

    /// Records whether the detected hardware exposes GPU acceleration.
    ///
    /// Only a detected profile is trusted; an undetected profile leaves the duration estimate on
    /// the conservative "unknown hardware" path.
    pub fn with_hardware_profile(
        mut self,
        profile: Option<&crate::system::HardwareProfileDto>,
    ) -> Self {
        self.hardware_has_gpu = profile.filter(|p| p.detected).map(|p| p.has_gpu_accel);
        self
    }

    /// Builds a [`PricingContext`] from persisted settings and provider configurations.
    pub fn from_settings_and_providers(
        settings: &AppSettings,
        llm_providers: &[LlmProviderConfig],
        asr_providers: &[AsrProviderConfig],
    ) -> Self {
        let active_cloud_asr = settings
            .active_cloud_asr_id
            .as_deref()
            .and_then(|id| asr_providers.iter().find(|p| p.id == id && p.enabled));

        let fallback_ref = settings
            .asr_fallback_model_ref
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| match settings.active_asr_mode {
                AsrMode::Cloud => settings
                    .active_cloud_asr_id
                    .clone()
                    .map(|id| format!("cloud:{id}")),
                AsrMode::Local => settings.local_asr.model_path.as_deref().and_then(|path| {
                    settings
                        .configured_local_models
                        .iter()
                        .find(|m| m.path == path)
                        .map(|m| format!("local:{}", m.id))
                }),
            });

        let mut ctx = Self {
            asr_pricing: AsrPricingMode::from_config(settings.active_asr_mode, active_cloud_asr),
            asr_mode: settings.active_asr_mode,
            asr_auto_pre_detect: settings.asr_auto_pre_detect,
            asr_provider_pricings: asr_providers
                .iter()
                .filter(|p| p.enabled)
                .map(|p| {
                    (
                        p.id.clone(),
                        AsrPricingMode::from_config(AsrMode::Cloud, Some(p)),
                    )
                })
                .collect(),
            // Raw source currencies stay intact in `totals_by_currency`; the UI converts for
            // display with the live/manual exchange-rate snapshot instead.
            usd_to_cny_rate: None,
            ..Self::default()
        };

        ctx.asr_fallback_pricing = ctx.pricing_for_model_ref(fallback_ref.as_deref());
        ctx.asr_route_pricings = settings
            .asr_language_routes
            .iter()
            .filter(|(_, route)| route.enabled && !route.model_ref.trim().is_empty())
            .map(|(lang, route)| {
                (
                    lang.clone(),
                    ctx.pricing_for_model_ref(Some(route.model_ref.as_str())),
                )
            })
            .collect();

        for provider in llm_providers.iter().filter(|p| p.enabled) {
            for model in &provider.models {
                ctx.model_pricings.insert(
                    model.id.clone(),
                    LlmModelPricing {
                        pricing: model.pricing.clone(),
                        is_local_free: model.is_local_free,
                    },
                );
            }
        }

        let default_provider = settings
            .default_llm_provider_id
            .as_deref()
            .and_then(|id| llm_providers.iter().find(|p| p.id == id && p.enabled))
            .or_else(|| {
                // A single enabled provider is unambiguous: use it instead of making the
                // user hit "set as default" before estimates show any money.
                let mut enabled = llm_providers.iter().filter(|p| p.enabled);
                match (enabled.next(), enabled.next()) {
                    (Some(only), None) => Some(only),
                    _ => None,
                }
            });
        let resolved_model_id = settings.default_llm_model_id.clone().or_else(|| {
            default_provider.and_then(|p| {
                p.default_model_id.clone().or_else(|| {
                    // Provider with exactly one model: that model is the obvious default.
                    (p.models.len() == 1).then(|| p.models[0].id.clone())
                })
            })
        });

        if let Some(model_id) = resolved_model_id {
            if let Some(model) = default_provider
                .and_then(|p| p.models.iter().find(|m| m.id == model_id))
                .or_else(|| {
                    llm_providers
                        .iter()
                        .filter(|p| p.enabled)
                        .flat_map(|p| p.models.iter())
                        .find(|m| m.id == model_id)
                })
            {
                ctx.default_pricing = model.pricing.clone();
                ctx.default_is_local_free = model.is_local_free;
            }
            ctx.default_model_id = Some(model_id);
        }

        ctx
    }

    /// Resolves effective `(pricing, is_local_free)` for an optional node model override.
    pub fn resolve_llm_pricing(
        &self,
        model_override_id: Option<&str>,
    ) -> (Option<&ModelPricing>, bool) {
        if let Some(override_id) = model_override_id.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(entry) = self.model_pricings.get(override_id) {
                return (entry.pricing.as_ref(), entry.is_local_free);
            }
            if self.default_model_id.as_deref() == Some(override_id) {
                return (self.default_pricing.as_ref(), self.default_is_local_free);
            }
            // Do not silently inherit default model pricing for an unconfigured override model.
            return (None, false);
        }

        if let Some(default_id) = self.default_model_id.as_deref() {
            if let Some(entry) = self.model_pricings.get(default_id) {
                return (entry.pricing.as_ref(), entry.is_local_free);
            }
        }

        (self.default_pricing.as_ref(), self.default_is_local_free)
    }
}

/// Stage 1: Estimates pre-run task cost from media duration and workflow snapshot.
pub fn estimate_pre_run(
    duration_ms: u64,
    snapshot: &WorkflowSnapshot,
    pricing_ctx: &PricingContext,
) -> TaskCostSummary {
    estimate_pre_run_with_context(
        duration_ms,
        snapshot,
        pricing_ctx,
        &EstimateContext::default(),
    )
}

/// Stage 1: Estimates pre-run task cost using media duration, workflow snapshot, and task context.
pub fn estimate_pre_run_with_context(
    duration_ms: u64,
    snapshot: &WorkflowSnapshot,
    pricing_ctx: &PricingContext,
    context: &EstimateContext,
) -> TaskCostSummary {
    let mut steps = Vec::new();

    for node in snapshot.nodes.iter().filter(|n| n.enabled) {
        let step = match node.kind {
            NodeKind::ExtractAudio => extract_audio_step(&node.id, &node.name, duration_ms),
            NodeKind::Asr => {
                let pricing = asr_pricing_for_step(
                    node.asr_config.as_ref(),
                    pricing_ctx,
                    context.source_language.as_deref(),
                );
                estimate_asr_step(
                    &node.id,
                    &node.name,
                    duration_ms,
                    &pricing,
                    pricing_ctx.hardware_has_gpu,
                )
            }
            NodeKind::SmartSplit | NodeKind::LlmTransform => {
                let Some(cfg) = node.llm_config.as_ref() else {
                    steps.push(unconfigured_step(&node.id, &node.name));
                    continue;
                };
                estimate_llm_pre_run_step(node, cfg, duration_ms, pricing_ctx, context)
            }
        };
        steps.push(step);
    }

    aggregate_task_cost(
        CostEstimateStage::PreRun,
        steps,
        pricing_ctx.usd_to_cny_rate,
    )
}

/// Stage 2: Preserves completed actual step costs and refines remaining LLM estimates from ASR text.
pub fn refine_post_asr(
    doc: &SubtitleDocument,
    snapshot: &WorkflowSnapshot,
    completed_steps: &[StepCostSummary],
    pricing_ctx: &PricingContext,
) -> TaskCostSummary {
    refine_post_asr_with_context(
        doc,
        snapshot,
        completed_steps,
        pricing_ctx,
        &EstimateContext::default(),
    )
}

/// Stage 2: Preserves completed actual step costs and refines remaining LLM estimates from ASR text
/// and task context.
pub fn refine_post_asr_with_context(
    doc: &SubtitleDocument,
    snapshot: &WorkflowSnapshot,
    completed_steps: &[StepCostSummary],
    pricing_ctx: &PricingContext,
    context: &EstimateContext,
) -> TaskCostSummary {
    let completed_by_id: HashMap<&str, &StepCostSummary> = completed_steps
        .iter()
        .map(|s| (s.node_id.as_str(), s))
        .collect();
    let mut seen_ids = HashSet::new();
    let mut steps = Vec::new();
    let inferred_duration_ms = doc.cues.iter().map(|c| c.end_ms).max().unwrap_or(0);

    let projected_cues = snapshot.nodes.iter().find_map(|n| {
        if n.enabled
            && matches!(n.kind, NodeKind::SmartSplit)
            && !completed_by_id.contains_key(n.id.as_str())
            && doc.has_word_timestamps
        {
            let max_chars = n
                .llm_config
                .as_ref()
                .and_then(|c| c.max_line_chars)
                .unwrap_or(DEFAULT_MAX_LINE_CHARS)
                .max(1);
            Some(project_cues_after_smart_split(doc, max_chars))
        } else {
            None
        }
    });

    for node in &snapshot.nodes {
        if let Some(completed) = completed_by_id.get(node.id.as_str()) {
            seen_ids.insert(node.id.as_str());
            steps.push((*completed).clone());
            continue;
        }
        if !node.enabled {
            continue;
        }

        let step = match node.kind {
            NodeKind::ExtractAudio => {
                extract_audio_step(&node.id, &node.name, inferred_duration_ms)
            }
            NodeKind::Asr => {
                let pricing = asr_pricing_for_step(
                    node.asr_config.as_ref(),
                    pricing_ctx,
                    context.source_language.as_deref(),
                );
                estimate_asr_step(
                    &node.id,
                    &node.name,
                    inferred_duration_ms,
                    &pricing,
                    pricing_ctx.hardware_has_gpu,
                )
            }
            NodeKind::SmartSplit | NodeKind::LlmTransform => {
                let Some(cfg) = node.llm_config.as_ref() else {
                    steps.push(unconfigured_step(&node.id, &node.name));
                    continue;
                };
                estimate_llm_post_asr_step(node, cfg, doc, projected_cues, pricing_ctx, context)
            }
        };
        seen_ids.insert(node.id.as_str());
        steps.push(step);
    }

    for completed in completed_steps {
        if seen_ids.insert(completed.node_id.as_str()) {
            steps.push(completed.clone());
        }
    }

    aggregate_task_cost(
        CostEstimateStage::PostAsr,
        steps,
        pricing_ctx.usd_to_cny_rate,
    )
}

/// Stage 3: Computes actual token cost, prompt-cache hit rate, and cache savings for one LLM step.
pub fn compute_actual_step_cost(
    step_id: &str,
    step_name: &str,
    usage: &TokenUsage,
    pricing: Option<&ModelPricing>,
    is_local_free: bool,
) -> StepCostSummary {
    let clamped_cached = usage.cached_tokens.map(|c| c.min(usage.prompt_tokens));
    let sanitized_usage = TokenUsage {
        prompt_tokens: usage.prompt_tokens,
        completion_tokens: usage.completion_tokens,
        cached_tokens: clamped_cached,
        reasoning_tokens: usage.reasoning_tokens,
    };

    let cache_hit_rate = match clamped_cached {
        Some(cached) if usage.prompt_tokens > 0 => {
            Some((cached as f64 / usage.prompt_tokens as f64).clamp(0.0, 1.0))
        }
        _ => None,
    };

    if is_local_free {
        return StepCostSummary {
            node_id: step_id.to_string(),
            node_name: step_name.to_string(),
            price_state: PriceState::LocalFree,
            currency: None,
            estimated_tokens_min: None,
            estimated_tokens_max: None,
            usage: Some(sanitized_usage),
            actual_cost: Some(0.0),
            cache_hit_rate,
            cache_savings: None,
            estimated_duration_ms_min: None,
            estimated_duration_ms_max: None,
        };
    }

    let Some(pricing) = pricing else {
        return StepCostSummary {
            node_id: step_id.to_string(),
            node_name: step_name.to_string(),
            price_state: PriceState::Unconfigured,
            currency: None,
            estimated_tokens_min: None,
            estimated_tokens_max: None,
            usage: Some(sanitized_usage),
            actual_cost: None,
            cache_hit_rate,
            cache_savings: None,
            estimated_duration_ms_min: None,
            estimated_duration_ms_max: None,
        };
    };

    let input_price = sanitize_non_negative(pricing.input_per_million);
    let output_price = sanitize_non_negative(pricing.output_per_million);
    let cached_price = pricing
        .cached_input_per_million
        .map(sanitize_non_negative)
        .unwrap_or(input_price);

    let cached_tokens = clamped_cached.unwrap_or(0);
    let uncached_prompt_tokens = usage.prompt_tokens.saturating_sub(cached_tokens);

    let input_cost = ((uncached_prompt_tokens as f64) * input_price
        + (cached_tokens as f64) * cached_price)
        / TOKENS_PER_MILLION;
    let output_cost = ((usage.completion_tokens as f64) * output_price) / TOKENS_PER_MILLION;
    let actual_cost = sanitize_non_negative(input_cost + output_cost);

    let cache_savings = clamped_cached.map(|cached| {
        let per_million_delta = (input_price - cached_price).max(0.0);
        sanitize_non_negative(((cached as f64) * per_million_delta) / TOKENS_PER_MILLION)
    });

    StepCostSummary {
        node_id: step_id.to_string(),
        node_name: step_name.to_string(),
        price_state: PriceState::Actual,
        currency: Some(pricing.currency),
        estimated_tokens_min: None,
        estimated_tokens_max: None,
        usage: Some(sanitized_usage),
        actual_cost: Some(actual_cost),
        cache_hit_rate,
        cache_savings,
        estimated_duration_ms_min: None,
        estimated_duration_ms_max: None,
    }
}

/// Computes actual cost summary for an ASR transcription step from audio duration.
pub fn compute_actual_asr_step_cost(
    step_id: &str,
    step_name: &str,
    duration_ms: u64,
    asr_pricing: &AsrPricingMode,
) -> StepCostSummary {
    match asr_pricing {
        AsrPricingMode::LocalFree => local_free_step(step_id, step_name),
        AsrPricingMode::CloudPerHour {
            price_per_hour,
            currency,
        } => {
            let cost = compute_asr_cost(duration_ms, *price_per_hour);
            StepCostSummary {
                node_id: step_id.to_string(),
                node_name: step_name.to_string(),
                price_state: PriceState::Actual,
                currency: Some(*currency),
                estimated_tokens_min: None,
                estimated_tokens_max: None,
                usage: None,
                actual_cost: Some(cost),
                cache_hit_rate: None,
                cache_savings: None,
                estimated_duration_ms_min: None,
                estimated_duration_ms_max: None,
            }
        }
        AsrPricingMode::CloudUnconfigured => unconfigured_step(step_id, step_name),
    }
}

/// Aggregates step-level token usage, weighted prompt-cache hit rate, and currency totals for a task.
pub fn aggregate_task_cost(
    stage: CostEstimateStage,
    steps: Vec<StepCostSummary>,
    usd_to_cny_rate: Option<f64>,
) -> TaskCostSummary {
    let mut prompt_tokens = 0u64;
    let mut completion_tokens = 0u64;
    let mut cached_tokens_sum = 0u64;
    let mut any_cached_reported = false;
    let mut reasoning_tokens_sum = 0u64;
    let mut any_reasoning_reported = false;

    let mut cache_denom_prompt_tokens = 0u64;
    let mut cache_num_cached_tokens = 0u64;
    let mut has_unconfigured_pricing = false;

    let mut currency_acc = CurrencyAccumulator::default();
    let mut duration_min_sum = 0u64;
    let mut duration_max_sum = 0u64;
    let mut any_duration_reported = false;

    for step in &steps {
        if matches!(step.price_state, PriceState::Unconfigured) {
            has_unconfigured_pricing = true;
        }

        if step.estimated_duration_ms_min.is_some() || step.estimated_duration_ms_max.is_some() {
            any_duration_reported = true;
            duration_min_sum =
                duration_min_sum.saturating_add(step.estimated_duration_ms_min.unwrap_or(0));
            duration_max_sum =
                duration_max_sum.saturating_add(step.estimated_duration_ms_max.unwrap_or(0));
        }

        if let Some(usage) = &step.usage {
            prompt_tokens = prompt_tokens.saturating_add(usage.prompt_tokens);
            completion_tokens = completion_tokens.saturating_add(usage.completion_tokens);

            if let Some(cached) = usage.cached_tokens {
                let clamped = cached.min(usage.prompt_tokens);
                any_cached_reported = true;
                cached_tokens_sum = cached_tokens_sum.saturating_add(clamped);
                if usage.prompt_tokens > 0 {
                    cache_denom_prompt_tokens =
                        cache_denom_prompt_tokens.saturating_add(usage.prompt_tokens);
                    cache_num_cached_tokens = cache_num_cached_tokens.saturating_add(clamped);
                }
            }

            if let Some(reasoning) = usage.reasoning_tokens {
                any_reasoning_reported = true;
                reasoning_tokens_sum = reasoning_tokens_sum.saturating_add(reasoning);
            }
        }

        if let Some(currency) = step.currency {
            match step.price_state {
                PriceState::EstimatedRange { min, max } => {
                    let clean_min = sanitize_non_negative(min);
                    let clean_max = sanitize_non_negative(max).max(clean_min);
                    currency_acc.add_estimated(currency, clean_min, clean_max);
                }
                PriceState::Actual => {
                    let actual = sanitize_non_negative(step.actual_cost.unwrap_or(0.0));
                    let savings = sanitize_non_negative(step.cache_savings.unwrap_or(0.0));
                    currency_acc.add_actual(currency, actual, savings);
                }
                PriceState::LocalFree | PriceState::Unconfigured => {}
            }
        }
    }

    let overall_cache_hit_rate = if cache_denom_prompt_tokens > 0 {
        Some((cache_num_cached_tokens as f64 / cache_denom_prompt_tokens as f64).clamp(0.0, 1.0))
    } else {
        None
    };

    TaskCostSummary {
        stage,
        steps,
        total_usage: TokenUsage {
            prompt_tokens,
            completion_tokens,
            cached_tokens: any_cached_reported.then_some(cached_tokens_sum),
            reasoning_tokens: any_reasoning_reported.then_some(reasoning_tokens_sum),
        },
        overall_cache_hit_rate,
        totals_by_currency: currency_acc.into_vec(usd_to_cny_rate),
        has_unconfigured_pricing,
        estimated_total_duration_ms_min: any_duration_reported.then_some(duration_min_sum),
        estimated_total_duration_ms_max: any_duration_reported.then_some(duration_max_sum),
    }
}

/// Aggregates task cost summaries across a batch of tasks.
pub fn aggregate_batch_cost(
    tasks: &[TaskCostSummary],
    usd_to_cny_rate: Option<f64>,
) -> BatchCostSummary {
    let mut prompt_tokens = 0u64;
    let mut completion_tokens = 0u64;
    let mut cached_tokens_sum = 0u64;
    let mut any_cached_reported = false;
    let mut reasoning_tokens_sum = 0u64;
    let mut any_reasoning_reported = false;

    let mut cache_denom_prompt_tokens = 0u64;
    let mut cache_num_cached_tokens = 0u64;
    let mut has_unconfigured_pricing = false;

    let mut currency_acc = CurrencyAccumulator::default();

    for task in tasks {
        if task.has_unconfigured_pricing {
            has_unconfigured_pricing = true;
        }

        prompt_tokens = prompt_tokens.saturating_add(task.total_usage.prompt_tokens);
        completion_tokens = completion_tokens.saturating_add(task.total_usage.completion_tokens);

        if let Some(cached) = task.total_usage.cached_tokens {
            any_cached_reported = true;
            cached_tokens_sum =
                cached_tokens_sum.saturating_add(cached.min(task.total_usage.prompt_tokens));
        }
        if let Some(reasoning) = task.total_usage.reasoning_tokens {
            any_reasoning_reported = true;
            reasoning_tokens_sum = reasoning_tokens_sum.saturating_add(reasoning);
        }

        if task.steps.is_empty() {
            if let Some(cached) = task.total_usage.cached_tokens {
                if task.total_usage.prompt_tokens > 0 {
                    cache_denom_prompt_tokens =
                        cache_denom_prompt_tokens.saturating_add(task.total_usage.prompt_tokens);
                    cache_num_cached_tokens = cache_num_cached_tokens
                        .saturating_add(cached.min(task.total_usage.prompt_tokens));
                }
            }
        } else {
            for step in &task.steps {
                if let Some(usage) = &step.usage {
                    if let Some(cached) = usage.cached_tokens {
                        if usage.prompt_tokens > 0 {
                            cache_denom_prompt_tokens =
                                cache_denom_prompt_tokens.saturating_add(usage.prompt_tokens);
                            cache_num_cached_tokens = cache_num_cached_tokens
                                .saturating_add(cached.min(usage.prompt_tokens));
                        }
                    }
                }
            }
        }

        for amt in &task.totals_by_currency {
            currency_acc.add_amount(amt);
        }
    }

    let overall_cache_hit_rate = if cache_denom_prompt_tokens > 0 {
        Some((cache_num_cached_tokens as f64 / cache_denom_prompt_tokens as f64).clamp(0.0, 1.0))
    } else {
        None
    };

    BatchCostSummary {
        task_count: tasks.len(),
        total_usage: TokenUsage {
            prompt_tokens,
            completion_tokens,
            cached_tokens: any_cached_reported.then_some(cached_tokens_sum),
            reasoning_tokens: any_reasoning_reported.then_some(reasoning_tokens_sum),
        },
        overall_cache_hit_rate,
        totals_by_currency: currency_acc.into_vec(usd_to_cny_rate),
        has_unconfigured_pricing,
    }
}

fn estimate_asr_step(
    step_id: &str,
    step_name: &str,
    duration_ms: u64,
    asr_pricing: &AsrPricingMode,
    hardware_has_gpu: Option<bool>,
) -> StepCostSummary {
    match *asr_pricing {
        AsrPricingMode::LocalFree => {
            local_free_asr_step(step_id, step_name, duration_ms, hardware_has_gpu)
        }
        AsrPricingMode::CloudPerHour {
            price_per_hour,
            currency,
        } => {
            let cost = compute_asr_cost(duration_ms, price_per_hour);
            let (duration_min, duration_max) = cloud_asr_duration_bounds(duration_ms);
            StepCostSummary {
                node_id: step_id.to_string(),
                node_name: step_name.to_string(),
                price_state: PriceState::EstimatedRange {
                    min: cost,
                    max: cost,
                },
                currency: Some(currency),
                estimated_tokens_min: None,
                estimated_tokens_max: None,
                usage: None,
                actual_cost: None,
                cache_hit_rate: None,
                cache_savings: None,
                estimated_duration_ms_min: duration_min,
                estimated_duration_ms_max: duration_max,
            }
        }
        AsrPricingMode::CloudUnconfigured => unconfigured_step(step_id, step_name),
    }
}

impl PricingContext {
    /// Prices a `"local:<id>"` / `"cloud:<provider_id>"` reference.
    ///
    /// Unknown or malformed references are priced as the fallback model so an estimate never shows
    /// a cheaper engine than the one that will actually run.
    pub fn pricing_for_model_ref(&self, model_ref: Option<&str>) -> AsrPricingMode {
        let Some(raw) = model_ref.map(str::trim).filter(|s| !s.is_empty()) else {
            return AsrPricingMode::LocalFree;
        };
        let Some((kind, id)) = raw.split_once(':') else {
            return self.asr_fallback_pricing;
        };
        match kind {
            "local" => AsrPricingMode::LocalFree,
            "cloud" => self
                .asr_provider_pricings
                .get(id)
                .copied()
                .unwrap_or(AsrPricingMode::CloudUnconfigured),
            _ => self.asr_fallback_pricing,
        }
    }
}

/// Resolves the ASR pricing that a single step is expected to be billed with.
///
/// Priority mirrors the runner: a node override pins the engine, an explicit source language prices
/// that route, and everything else (including a dynamic AUTO route) prices the fallback model.
fn asr_pricing_for_step(
    asr_config: Option<&AsrNodeConfig>,
    pricing_ctx: &PricingContext,
    source_language: Option<&str>,
) -> AsrPricingMode {
    if asr_config.is_some_and(|cfg| !cfg.is_noop()) {
        return asr_pricing_for_node(asr_config, pricing_ctx);
    }
    match crate::asr::normalize_route_lang_key(source_language) {
        Some(lang) => pricing_ctx
            .asr_route_pricings
            .get(&lang)
            .copied()
            .unwrap_or(pricing_ctx.asr_fallback_pricing),
        // AUTO may be routed after the probe, so the mandatory fallback price is the safe estimate.
        None => pricing_ctx.asr_fallback_pricing,
    }
}

/// Resolves the ASR pricing that a single step will actually be billed with.
///
/// Local stays free regardless of global mode, a pinned cloud provider bills that provider's unit
/// price (or `CloudUnconfigured` when it has none), and everything else follows the global choice.
fn asr_pricing_for_node(
    asr_config: Option<&AsrNodeConfig>,
    pricing_ctx: &PricingContext,
) -> AsrPricingMode {
    let mode = asr_config
        .filter(|cfg| !cfg.is_noop())
        .and_then(|cfg| cfg.mode_override)
        .unwrap_or(pricing_ctx.asr_mode);

    if mode == AsrMode::Local {
        return AsrPricingMode::LocalFree;
    }

    let provider_id = asr_config
        .and_then(|cfg| cfg.cloud_provider_id_override.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match provider_id {
        Some(id) => pricing_ctx
            .asr_provider_pricings
            .get(id)
            .copied()
            .unwrap_or(AsrPricingMode::CloudUnconfigured),
        None => pricing_ctx.asr_pricing,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScriptFamily {
    Latin,
    Han,
    Kana,
    Hangul,
    Unknown,
}

#[derive(Debug, Clone, Copy)]
struct TransformWorkload {
    src_text_min: f64,
    src_text_max: f64,
    bilingual_target_min: f64,
    bilingual_target_max: f64,
    prev_payload_min: f64,
    prev_payload_max: f64,
    cues_min: f64,
    cues_max: f64,
    src_script: ScriptFamily,
    /// Real window count when the cue list is known; `None` falls back to `cues / batch_size`.
    batches: Option<(f64, f64)>,
}

fn effective_target_lang(context: &EstimateContext) -> &str {
    context
        .target_language
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("zh-CN")
}

fn effective_global_context(context: &EstimateContext) -> Option<&str> {
    context
        .global_context
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn effective_smart_split_batch_words(cfg: &LlmNodeConfig) -> usize {
    (cfg.batch_size.max(1) as usize * WORDS_PER_BATCH_UNIT)
        .clamp(MIN_WORDS_PER_BATCH, SMART_SPLIT_SAFE_MAX_WORDS)
}

fn estimate_llm_pre_run_step(
    node: &PipelineNode,
    cfg: &LlmNodeConfig,
    duration_ms: u64,
    pricing_ctx: &PricingContext,
    context: &EstimateContext,
) -> StepCostSummary {
    if duration_ms == 0 {
        return estimate_llm_step_from_volumes(node, cfg, 0.0, 0.0, 0.0, 0.0, 0.0, pricing_ctx);
    }

    let minutes = duration_ms as f64 / MS_PER_MINUTE;

    if matches!(node.kind, NodeKind::SmartSplit) {
        return estimate_smart_split_pre_run(node, cfg, minutes, pricing_ctx, context);
    }

    let src_text_min = minutes * PRE_RUN_RAW_TOKENS_PER_MIN_MIN;
    let src_text_max = minutes * PRE_RUN_RAW_TOKENS_PER_MIN_MAX;
    let cues_min = (minutes * PRE_RUN_CUES_PER_MIN_MIN).max(1.0);
    let cues_max = (minutes * PRE_RUN_CUES_PER_MIN_MAX).max(cues_min);
    let batch_size = cfg.batch_size.max(1) as f64;
    let prev_cues_min = (cues_min / batch_size).ceil().saturating_sub_f64(1.0)
        * (PREV_CONTEXT_TAIL_CUES as f64).min(batch_size);
    let prev_cues_max = (cues_max / batch_size).ceil().saturating_sub_f64(1.0)
        * (PREV_CONTEXT_TAIL_CUES as f64).min(batch_size);
    let avg_src_min = src_text_min / cues_min;
    let avg_src_max = src_text_max / cues_max;

    let (bi_min, bi_max) = if cfg.io_mode == TransformIoMode::BilingualToTarget {
        (src_text_min * 0.9, src_text_max * 1.15)
    } else {
        (0.0, 0.0)
    };
    let cin_min = CUE_IN_JSON_TOKENS;
    let cin_max = CUE_IN_JSON_TOKENS;
    let prev_payload_min = prev_cues_min * (avg_src_min + cin_min);
    let prev_payload_max = prev_cues_max * (avg_src_max + cin_max);

    let workload = TransformWorkload {
        src_text_min,
        src_text_max,
        bilingual_target_min: bi_min,
        bilingual_target_max: bi_max,
        prev_payload_min,
        prev_payload_max,
        cues_min,
        cues_max,
        src_script: script_from_language_hint(context.source_language.as_deref()),
        batches: None,
    };

    estimate_transform_step(node, cfg, workload, pricing_ctx, context)
}

fn estimate_llm_post_asr_step(
    node: &PipelineNode,
    cfg: &LlmNodeConfig,
    doc: &SubtitleDocument,
    projected_cues: Option<usize>,
    pricing_ctx: &PricingContext,
    context: &EstimateContext,
) -> StepCostSummary {
    if doc.cues.is_empty() {
        return estimate_llm_step_from_volumes(node, cfg, 0.0, 0.0, 0.0, 0.0, 0.0, pricing_ctx);
    }

    if matches!(node.kind, NodeKind::SmartSplit) {
        return estimate_smart_split_post_asr(node, cfg, doc, pricing_ctx, context);
    }

    let raw_src_tokens: f64 = doc
        .cues
        .iter()
        .map(|c| estimate_text_tokens_f64(&c.source_text))
        .sum();
    let src_text_min = raw_src_tokens * 0.88;
    let src_text_max = (raw_src_tokens * 1.15).max(src_text_min);

    let raw_bi_tokens: f64 = if cfg.io_mode == TransformIoMode::BilingualToTarget {
        doc.cues
            .iter()
            .filter_map(|c| c.target_text.as_deref())
            .map(estimate_text_tokens_f64)
            .sum()
    } else {
        0.0
    };
    let bi_min = raw_bi_tokens * 0.88;
    let bi_max = (raw_bi_tokens * 1.15).max(bi_min);

    let effective_cues = projected_cues.unwrap_or(doc.cues.len()).max(1);
    let batch_size = cfg.batch_size.max(1) as usize;
    let cin = CUE_IN_JSON_TOKENS;

    let windows = if projected_cues.is_none() {
        let second = if cfg.io_mode == TransformIoMode::BilingualToTarget {
            WindowSecondColumn::ExistingTarget
        } else {
            WindowSecondColumn::None
        };
        build_batch_windows(&doc.cues, second, batch_size, MAX_BATCH_TEXT_TOKENS)
    } else {
        Vec::new()
    };

    let (prev_payload_min, prev_payload_max) = if projected_cues.is_some() {
        let batches = effective_cues.div_ceil(batch_size) as f64;
        let prev_cues = (batches - 1.0).max(0.0) * (PREV_CONTEXT_TAIL_CUES.min(batch_size) as f64);
        let avg_src = raw_src_tokens / (effective_cues as f64);
        (
            prev_cues * (avg_src * 0.88 + cin),
            prev_cues * (avg_src * 1.15 + cin),
        )
    } else {
        let mut prev_tokens = 0.0_f64;
        let mut prev_count = 0usize;
        for (start, _) in &windows {
            let prev_start = start.saturating_sub(PREV_CONTEXT_TAIL_CUES);
            for cue in &doc.cues[prev_start..*start] {
                prev_count += 1;
                prev_tokens += estimate_text_tokens_f64(&cue.source_text);
                if let Some(target) = cue.target_text.as_deref() {
                    prev_tokens +=
                        estimate_text_tokens_f64(target) + CUE_BILINGUAL_TARGET_JSON_TOKENS;
                }
            }
        }
        let overhead = (prev_count as f64) * cin;
        (prev_tokens * 0.88 + overhead, prev_tokens * 1.15 + overhead)
    };

    let cues_f = effective_cues as f64;
    let batches = if projected_cues.is_none() {
        Some((windows.len().max(1) as f64, windows.len().max(1) as f64))
    } else {
        None
    };
    let workload = TransformWorkload {
        src_text_min,
        src_text_max,
        bilingual_target_min: bi_min,
        bilingual_target_max: bi_max,
        prev_payload_min,
        prev_payload_max,
        cues_min: cues_f,
        cues_max: cues_f,
        src_script: detect_document_script(doc, context.source_language.as_deref()),
        batches,
    };

    estimate_transform_step(node, cfg, workload, pricing_ctx, context)
}

fn estimate_smart_split_pre_run(
    node: &PipelineNode,
    cfg: &LlmNodeConfig,
    minutes: f64,
    pricing_ctx: &PricingContext,
    context: &EstimateContext,
) -> StepCostSummary {
    let max_batch_words =
        (effective_smart_split_batch_words(cfg) as f64) * SPLIT_BOUNDARY_FILL_RATIO;
    let words_min = minutes * PRE_RUN_WORDS_PER_MIN_MIN;
    let words_max = minutes * PRE_RUN_WORDS_PER_MIN_MAX;
    // No transcript yet: assume the documented share of words still needs the model after local
    // pre-segmentation. `estimate_smart_split_post_asr` replaces this with the exact plan.
    let batches_min =
        ((words_min / max_batch_words).ceil().max(1.0) * SMART_SPLIT_LLM_SHARE_MIN).max(1.0);
    let batches_max = ((words_max / max_batch_words).ceil().max(1.0) * SMART_SPLIT_LLM_SHARE_MAX)
        .max(batches_min);
    let lines_min =
        ((minutes * PRE_RUN_CUES_PER_MIN_MIN).max(1.0) * SMART_SPLIT_LLM_SHARE_MIN).max(1.0);
    let lines_max = ((minutes * PRE_RUN_CUES_PER_MIN_MAX).max(lines_min)
        * SMART_SPLIT_LLM_SHARE_MAX)
        .max(lines_min);

    estimate_smart_split_volumes(
        node,
        cfg,
        words_min * SPLIT_STREAM_TOKENS_PER_WORD_MIN * SMART_SPLIT_LLM_SHARE_MIN,
        words_max * SPLIT_STREAM_TOKENS_PER_WORD_MAX * SMART_SPLIT_LLM_SHARE_MAX,
        lines_min,
        lines_max,
        batches_min,
        batches_max,
        pricing_ctx,
        context,
    )
}

fn estimate_smart_split_post_asr(
    node: &PipelineNode,
    cfg: &LlmNodeConfig,
    doc: &SubtitleDocument,
    pricing_ctx: &PricingContext,
    context: &EstimateContext,
) -> StepCostSummary {
    let all_have_words = !doc.cues.is_empty()
        && doc
            .cues
            .iter()
            .all(|c| c.words.as_ref().is_some_and(|w| !w.is_empty()));
    if !doc.has_word_timestamps || !all_have_words {
        // The node skips itself without complete word timestamps, so it bills nothing.
        return StepCostSummary {
            node_id: node.id.clone(),
            node_name: node.name.clone(),
            price_state: PriceState::LocalFree,
            currency: None,
            estimated_tokens_min: Some(0),
            estimated_tokens_max: Some(0),
            usage: None,
            actual_cost: Some(0.0),
            cache_hit_rate: None,
            cache_savings: None,
            estimated_duration_ms_min: Some(0),
            estimated_duration_ms_max: Some(0),
        };
    }

    let max_line_chars = cfg.max_line_chars.unwrap_or(DEFAULT_MAX_LINE_CHARS).max(1);
    let max_batch_words = effective_smart_split_batch_words(cfg);
    let limit = max_line_chars as f64;
    let flat_words: Vec<_> = doc
        .cues
        .iter()
        .flat_map(|c| c.words.as_ref().into_iter().flat_map(|w| w.iter().cloned()))
        .collect();

    // Exact plan: deterministic local segmentation settles the short stretches for free, and only
    // the remaining long runs become requests. No share heuristic is needed here.
    let jobs = plan_split_jobs(&flat_words, max_line_chars, max_batch_words);
    let mut batches = 0.0_f64;
    let mut stream_tokens = 0.0_f64;
    let mut lines_min = 0.0_f64;
    let mut lines_max = 0.0_f64;
    for job in &jobs {
        let SplitJob::Llm(words) = job else {
            continue;
        };
        batches += 1.0;
        let words_tokens: f64 = words
            .iter()
            .map(|w| estimate_text_tokens_f64(&w.word).max(1.0))
            .sum();
        stream_tokens += words_tokens + words.len().saturating_sub(1) as f64;
        let chars = cue_text_from_words(words).chars().count() as f64;
        lines_min += (chars / limit).ceil().max(1.0);
        lines_max += (chars / (limit * 0.70)).ceil().max(1.0);
    }

    estimate_smart_split_volumes(
        node,
        cfg,
        stream_tokens * 0.95,
        (stream_tokens * 1.12).max(stream_tokens * 0.95),
        lines_min,
        lines_max.max(lines_min),
        batches,
        batches,
        pricing_ctx,
        context,
    )
}

#[allow(clippy::too_many_arguments)]
fn estimate_smart_split_volumes(
    node: &PipelineNode,
    cfg: &LlmNodeConfig,
    stream_tokens_min: f64,
    stream_tokens_max: f64,
    lines_min: f64,
    lines_max: f64,
    batches_min: f64,
    batches_max: f64,
    pricing_ctx: &PricingContext,
    context: &EstimateContext,
) -> StepCostSummary {
    let max_line_chars = cfg.max_line_chars.unwrap_or(DEFAULT_MAX_LINE_CHARS).max(1);
    let system_prompt = build_smart_split_system_prompt(
        cfg,
        effective_global_context(context),
        effective_target_lang(context),
        max_line_chars,
    );
    let sys_base = estimate_text_tokens_f64(&system_prompt) + CHAT_MESSAGE_FRAMING_TOKENS;
    let sys_min = sys_base * 0.90;
    let sys_max = sys_base * 1.08;

    let (think_min, think_max) = if cfg.thinking_enabled {
        (
            THINKING_OUTPUT_MIN_MULTIPLIER,
            THINKING_OUTPUT_MAX_MULTIPLIER,
        )
    } else {
        (1.0, 1.0)
    };

    let prompt_min = batches_min * (sys_min + BATCH_ENV_FIRST_TOKENS) + stream_tokens_min;
    let prompt_max = (batches_max * (sys_max + BATCH_ENV_FIRST_TOKENS) + stream_tokens_max)
        * SPLIT_RETRY_MAX_FACTOR;

    let completion_min =
        (batches_min * SPLIT_OUT_ENV_TOKENS + lines_min * SPLIT_LINE_BREAK_TOKENS_MIN) * think_min;
    let completion_max = (batches_max * SPLIT_OUT_ENV_TOKENS
        + lines_max * SPLIT_LINE_BREAK_TOKENS_MAX)
        * SPLIT_RETRY_MAX_FACTOR
        * think_max;

    let warm_cacheable_prompt_min =
        if sys_min >= CACHE_MIN_PREFIX_TOKENS && batches_min >= WARMUP_MIN_BATCHES {
            (batches_min - 1.0).max(0.0) * sys_min * WARM_CACHE_HIT_RATIO
        } else {
            0.0
        };

    estimate_llm_step_from_volumes(
        node,
        cfg,
        prompt_min,
        prompt_max.max(prompt_min),
        completion_min,
        completion_max.max(completion_min),
        warm_cacheable_prompt_min,
        pricing_ctx,
    )
}

fn estimate_transform_step(
    node: &PipelineNode,
    cfg: &LlmNodeConfig,
    w: TransformWorkload,
    pricing_ctx: &PricingContext,
    context: &EstimateContext,
) -> StepCostSummary {
    let target_lang = effective_target_lang(context);
    let global_ctx = effective_global_context(context);

    let sys1_base = estimate_text_tokens_f64(&build_static_system_prefix(
        cfg,
        global_ctx,
        target_lang,
        PromptPhase::Primary,
    )) + CHAT_MESSAGE_FRAMING_TOKENS;
    let sys2_base = estimate_text_tokens_f64(&build_static_system_prefix(
        cfg,
        global_ctx,
        target_lang,
        PromptPhase::ReflectionRefine,
    )) + CHAT_MESSAGE_FRAMING_TOKENS;

    let sys1_min = sys1_base * 0.90;
    let sys1_max = sys1_base * 1.08;
    let sys2_min = sys2_base * 0.90;
    let sys2_max = sys2_base * 1.08;

    let (batches_min, batches_max) = match w.batches {
        // Real cue list known: `build_batch_windows` already applied the token-budget cap.
        Some((min, max)) => (min.max(1.0), max.max(min.max(1.0))),
        None => {
            let batch_size = cfg.batch_size.max(1) as f64;
            let min = (w.cues_min / batch_size).ceil().max(1.0);
            (min, (w.cues_max / batch_size).ceil().max(min))
        }
    };
    let prev_batches_min = (batches_min - 1.0).max(0.0);
    let prev_batches_max = (batches_max - 1.0).max(0.0);

    let env_in_min = BATCH_ENV_FIRST_TOKENS + prev_batches_min * BATCH_ENV_CONT_TOKENS;
    let env_in_max = BATCH_ENV_FIRST_TOKENS + prev_batches_max * BATCH_ENV_CONT_TOKENS;

    let bi_overhead_min = if cfg.io_mode == TransformIoMode::BilingualToTarget {
        w.bilingual_target_min + w.cues_min * CUE_BILINGUAL_TARGET_JSON_TOKENS
    } else {
        0.0
    };
    let bi_overhead_max = if cfg.io_mode == TransformIoMode::BilingualToTarget {
        w.bilingual_target_max + w.cues_max * CUE_BILINGUAL_TARGET_JSON_TOKENS
    } else {
        0.0
    };

    let cin_min = CUE_IN_JSON_TOKENS;
    let cin_max = CUE_IN_JSON_TOKENS;
    let cout_min_per_cue = CUE_OUT_JSON_MIN_TOKENS;
    let cout_max_per_cue = CUE_OUT_JSON_MAX_TOKENS;

    let cues_in_min = w.src_text_min + w.cues_min * cin_min + bi_overhead_min;
    let cues_in_max = w.src_text_max + w.cues_max * cin_max + bi_overhead_max;

    let (ratio_min, ratio_max) = target_ratio_bounds(
        cfg.io_mode,
        w.src_script,
        context.target_language.as_deref(),
    );
    let tgt_text_min = w.src_text_min * ratio_min;
    let tgt_text_max = w.src_text_max * ratio_max;

    let (think_min, think_max) = if cfg.thinking_enabled {
        (
            THINKING_OUTPUT_MIN_MULTIPLIER,
            THINKING_OUTPUT_MAX_MULTIPLIER,
        )
    } else {
        (1.0, 1.0)
    };

    let p1_prompt_min = batches_min * sys1_min + env_in_min + w.prev_payload_min + cues_in_min;
    let p1_prompt_max = batches_max * sys1_max + env_in_max + w.prev_payload_max + cues_in_max;

    // Proofreading answers with a patch, so the billed completion is only the corrected cues.
    let (p1_keep_min, p1_keep_max) = if cfg.io_mode == TransformIoMode::SourceToSource {
        (PROOFREAD_PATCH_RATIO_MIN, PROOFREAD_PATCH_RATIO_MAX)
    } else {
        (1.0, 1.0)
    };
    let p1_comp_min = (batches_min * BATCH_OUT_ENV_TOKENS
        + (tgt_text_min + w.cues_min * cout_min_per_cue) * p1_keep_min)
        * think_min;
    let p1_comp_max = (batches_max * BATCH_OUT_ENV_TOKENS
        + (tgt_text_max + w.cues_max * cout_max_per_cue) * p1_keep_max)
        * think_max;

    let warm_batches_min = if batches_min >= WARMUP_MIN_BATCHES {
        // The first request is the only cold one; every later batch hits the warmed prefix.
        (batches_min - 1.0).max(0.0)
    } else {
        0.0
    };
    let p1_warm_cache = if sys1_min >= CACHE_MIN_PREFIX_TOKENS {
        warm_batches_min * sys1_min * WARM_CACHE_HIT_RATIO
    } else {
        0.0
    };

    let (prompt_min, prompt_max, completion_min, completion_max, warm_cache) = match cfg.strategy {
        ExecutionStrategy::SinglePass => (
            p1_prompt_min,
            p1_prompt_max * TRANSFORM_RETRY_MAX_FACTOR,
            p1_comp_min,
            p1_comp_max * TRANSFORM_RETRY_MAX_FACTOR,
            p1_warm_cache,
        ),
        ExecutionStrategy::TwoPassReflection => {
            let p2_prompt_min = batches_min * sys2_min
                + env_in_min
                + w.prev_payload_min
                + cues_in_min
                + tgt_text_min
                + w.cues_min * CUE_DRAFT_JSON_TOKENS;
            let p2_prompt_max = batches_max * sys2_max
                + env_in_max
                + w.prev_payload_max
                + cues_in_max
                + tgt_text_max
                + w.cues_max * CUE_DRAFT_JSON_TOKENS;
            // Pass 2 returns only the refined cues and never a critique blob.
            let p2_comp_min = (batches_min * BATCH_OUT_ENV_TOKENS
                + (tgt_text_min + w.cues_min * cout_min_per_cue) * REFINE_PATCH_RATIO_MIN)
                * think_min;
            let p2_comp_max = (batches_max * BATCH_OUT_ENV_TOKENS
                + (tgt_text_max + w.cues_max * cout_max_per_cue) * REFINE_PATCH_RATIO_MAX)
                * think_max;
            let p2_warm_cache = if sys2_min >= CACHE_MIN_PREFIX_TOKENS {
                // `warm_batches_min` already honours the minimum batch count.
                warm_batches_min * sys2_min * WARM_CACHE_HIT_RATIO
            } else {
                0.0
            };
            (
                p1_prompt_min + p2_prompt_min,
                (p1_prompt_max + p2_prompt_max) * TRANSFORM_RETRY_MAX_FACTOR,
                p1_comp_min + p2_comp_min,
                (p1_comp_max + p2_comp_max) * TRANSFORM_RETRY_MAX_FACTOR,
                p1_warm_cache + p2_warm_cache,
            )
        }
    };

    estimate_llm_step_from_volumes(
        node,
        cfg,
        prompt_min,
        prompt_max.max(prompt_min),
        completion_min,
        completion_max.max(completion_min),
        warm_cache,
        pricing_ctx,
    )
}

#[allow(clippy::too_many_arguments)]
fn estimate_llm_step_from_volumes(
    node: &PipelineNode,
    cfg: &LlmNodeConfig,
    prompt_min: f64,
    prompt_max: f64,
    completion_min: f64,
    completion_max: f64,
    warm_cacheable_prompt_min: f64,
    pricing_ctx: &PricingContext,
) -> StepCostSummary {
    let (pricing, is_local_free) =
        pricing_ctx.resolve_llm_pricing(cfg.model_override_id.as_deref());

    let est_tokens_min = (prompt_min + completion_min).round() as u64;
    let est_tokens_max = ((prompt_max + completion_max).round() as u64).max(est_tokens_min);
    let (estimate_duration_min, estimate_duration_max) =
        llm_duration_bounds(completion_min, completion_max, cfg.concurrency);

    if is_local_free {
        return StepCostSummary {
            node_id: node.id.clone(),
            node_name: node.name.clone(),
            price_state: PriceState::LocalFree,
            currency: None,
            estimated_tokens_min: Some(est_tokens_min),
            estimated_tokens_max: Some(est_tokens_max),
            usage: None,
            actual_cost: Some(0.0),
            cache_hit_rate: None,
            cache_savings: None,
            estimated_duration_ms_min: estimate_duration_min,
            estimated_duration_ms_max: estimate_duration_max,
        };
    }

    let Some(pricing) = pricing else {
        return StepCostSummary {
            node_id: node.id.clone(),
            node_name: node.name.clone(),
            price_state: PriceState::Unconfigured,
            currency: None,
            estimated_tokens_min: Some(est_tokens_min),
            estimated_tokens_max: Some(est_tokens_max),
            usage: None,
            actual_cost: None,
            cache_hit_rate: None,
            cache_savings: None,
            estimated_duration_ms_min: estimate_duration_min,
            estimated_duration_ms_max: estimate_duration_max,
        };
    };

    let in_price = sanitize_non_negative(pricing.input_per_million);
    let out_price = sanitize_non_negative(pricing.output_per_million);
    let min_input_cost = match pricing
        .cached_input_per_million
        .map(sanitize_non_negative)
        .filter(|&c| c < in_price)
    {
        Some(cached_price) => {
            let cached_min = warm_cacheable_prompt_min.max(0.0).min(prompt_min);
            let uncached_min = (prompt_min - cached_min).max(0.0);
            uncached_min * in_price + cached_min * cached_price
        }
        None => prompt_min * in_price,
    };
    let min_cost =
        sanitize_non_negative((min_input_cost + completion_min * out_price) / TOKENS_PER_MILLION);
    let max_cost = sanitize_non_negative(
        (prompt_max * in_price + completion_max * out_price) / TOKENS_PER_MILLION,
    )
    .max(min_cost);

    StepCostSummary {
        node_id: node.id.clone(),
        node_name: node.name.clone(),
        price_state: PriceState::EstimatedRange {
            min: min_cost,
            max: max_cost,
        },
        currency: Some(pricing.currency),
        estimated_tokens_min: Some(est_tokens_min),
        estimated_tokens_max: Some(est_tokens_max),
        usage: None,
        actual_cost: None,
        cache_hit_rate: None,
        cache_savings: None,
        estimated_duration_ms_min: estimate_duration_min,
        estimated_duration_ms_max: estimate_duration_max,
    }
}

trait F64SaturatingSubExt {
    fn saturating_sub_f64(self, rhs: f64) -> f64;
}

impl F64SaturatingSubExt for f64 {
    fn saturating_sub_f64(self, rhs: f64) -> f64 {
        (self - rhs).max(0.0)
    }
}

fn project_cues_after_smart_split(doc: &SubtitleDocument, max_line_chars: u32) -> usize {
    let total_chars: usize = doc
        .cues
        .iter()
        .map(|c| c.source_text.trim().chars().count())
        .sum();
    let eff_chars = (max_line_chars.max(1) as f64) * 0.70;
    ((total_chars as f64) / eff_chars).ceil().max(1.0) as usize
}

fn is_han_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}'
    )
}

/// Classifies the dominant script of a transcript from its actual characters, falling back to the
/// declared source language when the text is too short to tell.
fn detect_document_script(doc: &SubtitleDocument, source_language: Option<&str>) -> ScriptFamily {
    let mut han = 0usize;
    let mut kana = 0usize;
    let mut hangul = 0usize;
    let mut latin = 0usize;
    for cue in &doc.cues {
        for ch in cue.source_text.chars() {
            match ch {
                '\u{3040}'..='\u{30FF}' | '\u{31F0}'..='\u{31FF}' => kana += 1,
                '\u{AC00}'..='\u{D7AF}' | '\u{1100}'..='\u{11FF}' => hangul += 1,
                c if is_han_char(c) => han += 1,
                c if c.is_alphabetic() => latin += 1,
                _ => {}
            }
        }
    }
    if kana > 0 && kana * 2 >= latin {
        return ScriptFamily::Kana;
    }
    if hangul > 0 && hangul * 2 >= latin {
        return ScriptFamily::Hangul;
    }
    if han > 0 && han >= latin {
        return ScriptFamily::Han;
    }
    if latin > 0 {
        return ScriptFamily::Latin;
    }
    script_from_language_hint(source_language)
}

/// Maps a declared ISO-ish language tag onto its dominant script.
fn script_from_language_hint(lang: Option<&str>) -> ScriptFamily {
    let Some(lang) = lang.map(str::trim).filter(|s| !s.is_empty()) else {
        return ScriptFamily::Unknown;
    };
    let lower = lang.to_ascii_lowercase();
    if lower.starts_with("zh") || lower.starts_with("yue") {
        ScriptFamily::Han
    } else if lower.starts_with("ja") {
        ScriptFamily::Kana
    } else if lower.starts_with("ko") {
        ScriptFamily::Hangul
    } else if [
        "en", "es", "fr", "de", "pt", "it", "ru", "id", "vi", "tr", "nl", "pl",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix))
    {
        ScriptFamily::Latin
    } else {
        ScriptFamily::Unknown
    }
}

/// Target/source token ratio bounds for the declared IO mode and script pair.
fn target_ratio_bounds(
    io_mode: TransformIoMode,
    src_script: ScriptFamily,
    target_lang: Option<&str>,
) -> (f64, f64) {
    if io_mode == TransformIoMode::SourceToSource {
        return (0.90, 1.12);
    }
    let tgt = target_lang
        .map(str::trim)
        .unwrap_or("")
        .to_ascii_lowercase();
    if tgt.is_empty() {
        return (0.90, 1.35);
    }
    match src_script {
        ScriptFamily::Latin => {
            if tgt.starts_with("zh") {
                (0.80, 1.12)
            } else if tgt.starts_with("ja") || tgt.starts_with("ko") {
                (1.45, 2.15)
            } else if tgt.starts_with("es")
                || tgt.starts_with("fr")
                || tgt.starts_with("de")
                || tgt.starts_with("pt")
                || tgt.starts_with("it")
                || tgt.starts_with("ru")
            {
                (1.10, 1.50)
            } else {
                (0.90, 1.40)
            }
        }
        ScriptFamily::Han => {
            if tgt.starts_with("en") {
                (0.95, 1.35)
            } else if tgt.starts_with("ja") || tgt.starts_with("ko") {
                (1.05, 1.45)
            } else {
                (0.90, 1.35)
            }
        }
        ScriptFamily::Kana => {
            if tgt.starts_with("zh") {
                (0.70, 1.00)
            } else {
                (0.85, 1.25)
            }
        }
        ScriptFamily::Hangul | ScriptFamily::Unknown => (0.90, 1.35),
    }
}

fn estimate_text_tokens_f64(text: &str) -> f64 {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return 0.0;
    }
    let mut han = 0usize;
    let mut kana = 0usize;
    let mut hangul = 0usize;
    let mut cjk_punct = 0usize;
    let mut ascii_alpha_ws = 0usize;
    let mut ascii_digit = 0usize;
    let mut ascii_punct = 0usize;
    let mut other_non_ascii = 0usize;
    for ch in trimmed.chars() {
        match ch {
            '\u{4E00}'..='\u{9FFF}' | '\u{3400}'..='\u{4DBF}' | '\u{F900}'..='\u{FAFF}' => han += 1,
            '\u{3040}'..='\u{30FF}' | '\u{31F0}'..='\u{31FF}' => kana += 1,
            '\u{AC00}'..='\u{D7AF}' | '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}' => {
                hangul += 1
            }
            c if c >= '\u{2E80}' => cjk_punct += 1,
            c if c.is_ascii() => {
                if c.is_ascii_digit() {
                    ascii_digit += 1;
                } else if c.is_ascii_alphabetic() || c.is_ascii_whitespace() {
                    ascii_alpha_ws += 1;
                } else {
                    ascii_punct += 1;
                }
            }
            _ => other_non_ascii += 1,
        }
    }
    (han as f64) * 0.65
        + (kana as f64) * 0.72
        + (hangul as f64) * 0.82
        + (cjk_punct as f64) * 0.78
        + (ascii_alpha_ws as f64) / 4.7
        + (ascii_digit as f64) * 0.45
        + (ascii_punct as f64) * 0.65
        + (other_non_ascii as f64) / 2.8
}

/// Rough per-text prompt token estimate shared with the request windower.
pub(crate) fn estimate_text_tokens(text: &str) -> u64 {
    let estimate = estimate_text_tokens_f64(text);
    if estimate <= 0.0 {
        0
    } else {
        (estimate.ceil() as u64).max(1)
    }
}

fn compute_asr_cost(duration_ms: u64, price_per_hour: f64) -> f64 {
    let clean_rate = sanitize_non_negative(price_per_hour);
    let hours = (duration_ms as f64) / MS_PER_HOUR;
    sanitize_non_negative(hours * clean_rate)
}

fn local_free_step(step_id: &str, step_name: &str) -> StepCostSummary {
    StepCostSummary {
        node_id: step_id.to_string(),
        node_name: step_name.to_string(),
        price_state: PriceState::LocalFree,
        currency: None,
        estimated_tokens_min: None,
        estimated_tokens_max: None,
        usage: None,
        actual_cost: Some(0.0),
        cache_hit_rate: None,
        cache_savings: None,
        estimated_duration_ms_min: None,
        estimated_duration_ms_max: None,
    }
}

/// Local FFmpeg extract-audio step with a duration interval derived from the media length.
fn extract_audio_step(step_id: &str, step_name: &str, duration_ms: u64) -> StepCostSummary {
    let (duration_min, duration_max) = extract_audio_duration_bounds(duration_ms);
    StepCostSummary {
        node_id: step_id.to_string(),
        node_name: step_name.to_string(),
        price_state: PriceState::LocalFree,
        currency: None,
        estimated_tokens_min: None,
        estimated_tokens_max: None,
        usage: None,
        actual_cost: Some(0.0),
        cache_hit_rate: None,
        cache_savings: None,
        estimated_duration_ms_min: duration_min,
        estimated_duration_ms_max: duration_max,
    }
}

/// Local ASR step: free, but its duration depends on GPU acceleration availability.
fn local_free_asr_step(
    step_id: &str,
    step_name: &str,
    duration_ms: u64,
    hardware_has_gpu: Option<bool>,
) -> StepCostSummary {
    let (duration_min, duration_max) = local_asr_duration_bounds(duration_ms, hardware_has_gpu);
    StepCostSummary {
        node_id: step_id.to_string(),
        node_name: step_name.to_string(),
        price_state: PriceState::LocalFree,
        currency: None,
        estimated_tokens_min: None,
        estimated_tokens_max: None,
        usage: None,
        actual_cost: Some(0.0),
        cache_hit_rate: None,
        cache_savings: None,
        estimated_duration_ms_min: duration_min,
        estimated_duration_ms_max: duration_max,
    }
}

fn unconfigured_step(step_id: &str, step_name: &str) -> StepCostSummary {
    StepCostSummary {
        node_id: step_id.to_string(),
        node_name: step_name.to_string(),
        price_state: PriceState::Unconfigured,
        currency: None,
        estimated_tokens_min: None,
        estimated_tokens_max: None,
        usage: None,
        actual_cost: None,
        cache_hit_rate: None,
        cache_savings: None,
        estimated_duration_ms_min: None,
        estimated_duration_ms_max: None,
    }
}

/// Converts a media duration through a realtime-factor range into a `(min, max)` millisecond pair.
fn duration_bounds_from_realtime(
    duration_ms: u64,
    realtime_min: f64,
    realtime_max: f64,
) -> (u64, u64) {
    let media_ms = duration_ms as f64;
    let fastest = media_ms / realtime_max.max(f64::MIN_POSITIVE);
    let slowest = media_ms / realtime_min.max(f64::MIN_POSITIVE);
    let min = fastest.max(0.0).round() as u64;
    let max = slowest.max(0.0).round() as u64;
    (min.min(max), min.max(max))
}

/// Extract-audio duration interval; a zero-length input reports `0 / 0` instead of the floor.
fn extract_audio_duration_bounds(duration_ms: u64) -> (Option<u64>, Option<u64>) {
    if duration_ms == 0 {
        return (Some(0), Some(0));
    }
    let min = (duration_ms / EXTRACT_AUDIO_DEMUX_DIVISOR_MIN).max(EXTRACT_AUDIO_FLOOR_MS_MIN);
    let max = (duration_ms / EXTRACT_AUDIO_DEMUX_DIVISOR_MAX).max(EXTRACT_AUDIO_FLOOR_MS_MAX);
    (Some(min), Some(max.max(min)))
}

/// Local ASR duration interval, weighted by GPU acceleration availability.
fn local_asr_duration_bounds(
    duration_ms: u64,
    hardware_has_gpu: Option<bool>,
) -> (Option<u64>, Option<u64>) {
    if duration_ms == 0 {
        return (Some(0), Some(0));
    }
    let (realtime_min, realtime_max) = match hardware_has_gpu {
        Some(true) => (ASR_GPU_REALTIME_MIN, ASR_GPU_REALTIME_MAX),
        Some(false) => (ASR_CPU_REALTIME_MIN, ASR_CPU_REALTIME_MAX),
        None => (ASR_UNKNOWN_REALTIME_MIN, ASR_UNKNOWN_REALTIME_MAX),
    };
    let (min, max) = duration_bounds_from_realtime(duration_ms, realtime_min, realtime_max);
    let min = min.max(ASR_LOCAL_FLOOR_MS_MIN);
    let max = max.max(ASR_LOCAL_FLOOR_MS_MAX).max(min);
    (Some(min), Some(max))
}

/// Cloud ASR duration interval: fast realtime factor plus chunk/upload overhead.
fn cloud_asr_duration_bounds(duration_ms: u64) -> (Option<u64>, Option<u64>) {
    if duration_ms == 0 {
        return (Some(0), Some(0));
    }
    let (min, max) =
        duration_bounds_from_realtime(duration_ms, ASR_CLOUD_REALTIME_MIN, ASR_CLOUD_REALTIME_MAX);
    let min = min.saturating_add(ASR_CLOUD_OVERHEAD_MS_MIN);
    let max = max.saturating_add(ASR_CLOUD_OVERHEAD_MS_MAX).max(min);
    (Some(min), Some(max))
}

/// LLM stage duration interval derived from output tokens, throughput, and node concurrency.
///
/// `completion_*` already folds in `TwoPassReflection` (both passes) and `thinking_enabled`
/// multipliers, so the resulting interval tracks the billed generation work directly.
fn llm_duration_bounds(
    completion_min: f64,
    completion_max: f64,
    concurrency: u32,
) -> (Option<u64>, Option<u64>) {
    let lanes = concurrency.max(1) as f64;
    let min_ms = (completion_min.max(0.0) / (LLM_OUTPUT_TOKENS_PER_SEC_MAX * lanes)) * 1000.0;
    let max_ms = (completion_max.max(0.0) / (LLM_OUTPUT_TOKENS_PER_SEC_MIN * lanes)) * 1000.0;
    let min = min_ms.max(0.0).ceil() as u64;
    let max = (max_ms.max(0.0).ceil() as u64).max(min);
    (Some(min), Some(max))
}

fn sanitize_non_negative(value: f64) -> f64 {
    if value.is_finite() && value >= 0.0 {
        value
    } else {
        0.0
    }
}

#[derive(Default)]
struct CurrencyAccumulator {
    amounts: BTreeMap<Currency, CurrencyAmount>,
}

impl CurrencyAccumulator {
    fn entry_mut(&mut self, currency: Currency) -> &mut CurrencyAmount {
        self.amounts
            .entry(currency)
            .or_insert_with(|| CurrencyAmount {
                currency,
                estimated_min: 0.0,
                estimated_max: 0.0,
                actual_spent: 0.0,
                cache_savings: 0.0,
            })
    }

    fn add_estimated(&mut self, currency: Currency, min: f64, max: f64) {
        let entry = self.entry_mut(currency);
        entry.estimated_min += min;
        entry.estimated_max += max;
    }

    fn add_actual(&mut self, currency: Currency, actual: f64, savings: f64) {
        let entry = self.entry_mut(currency);
        entry.actual_spent += actual;
        entry.cache_savings += savings;
    }

    fn add_amount(&mut self, amt: &CurrencyAmount) {
        let entry = self.entry_mut(amt.currency);
        entry.estimated_min += sanitize_non_negative(amt.estimated_min);
        entry.estimated_max += sanitize_non_negative(amt.estimated_max);
        entry.actual_spent += sanitize_non_negative(amt.actual_spent);
        entry.cache_savings += sanitize_non_negative(amt.cache_savings);
    }

    /// Returns the accumulated amounts in deterministic [`Currency`] order.
    ///
    /// A finite positive `usd_to_cny_rate` keeps the legacy behaviour of folding USD into CNY for
    /// callers that explicitly opt into that single-currency view; every other currency stays as
    /// is. With `None` the raw source currencies are preserved for multi-currency display.
    fn into_vec(self, usd_to_cny_rate: Option<f64>) -> Vec<CurrencyAmount> {
        let mut amounts = self.amounts;
        if let Some(rate) = usd_to_cny_rate.filter(|r| r.is_finite() && *r > 0.0) {
            if let Some(usd) = amounts.remove(&Currency::Usd) {
                let entry = amounts
                    .entry(Currency::Cny)
                    .or_insert_with(|| CurrencyAmount {
                        currency: Currency::Cny,
                        estimated_min: 0.0,
                        estimated_max: 0.0,
                        actual_spent: 0.0,
                        cache_savings: 0.0,
                    });
                entry.estimated_min += usd.estimated_min * rate;
                entry.estimated_max += usd.estimated_max * rate;
                entry.actual_spent += usd.actual_spent * rate;
                entry.cache_savings += usd.cache_savings * rate;
            }
        }
        amounts.into_values().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{LlmModelConfig, SubtitleCue, WordTimestamp, WorkflowPreset};

    fn approx_eq(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }

    #[test]
    fn pre_run_bills_node_level_cloud_asr_override_even_when_global_mode_is_local() {
        use crate::models::AsrNodeConfig;

        let settings = AppSettings {
            active_asr_mode: AsrMode::Local,
            active_cloud_asr_id: None,
            ..AppSettings::default()
        };
        let asr_providers = vec![AsrProviderConfig {
            id: "groq".to_string(),
            name: "Groq".to_string(),
            base_url: "https://api.groq.com/openai/v1".to_string(),
            model: "whisper-large-v3-turbo".to_string(),
            api_key_secret_ref: "asr_groq".to_string(),
            max_file_size_bytes: 25 * 1024 * 1024,
            price_per_minute: Some(0.02),
            currency: Currency::Usd,
            enabled: true,
        }];
        let ctx = PricingContext::from_settings_and_providers(&settings, &[], &asr_providers);
        assert_eq!(ctx.asr_pricing, AsrPricingMode::LocalFree);

        // Global local mode, no override -> free step.
        let mut snapshot = WorkflowPreset::builtin_presets()[0].to_snapshot();
        let free = estimate_pre_run(600_000, &snapshot, &ctx);
        let free_asr = free
            .steps
            .iter()
            .find(|s| s.node_id == "asr")
            .expect("asr step present");
        assert_eq!(free_asr.price_state, PriceState::LocalFree);
        assert_eq!(free_asr.actual_cost, Some(0.0));

        // Same global settings, node pinned to cloud -> billed at 0.02/min for 10 minutes.
        snapshot.nodes[1].asr_config = Some(AsrNodeConfig {
            mode_override: Some(AsrMode::Cloud),
            cloud_provider_id_override: Some("groq".to_string()),
            local_model_override: None,
        });
        let billed = estimate_pre_run(600_000, &snapshot, &ctx);
        let billed_asr = billed
            .steps
            .iter()
            .find(|s| s.node_id == "asr")
            .expect("asr step present");
        assert_eq!(billed_asr.currency, Some(Currency::Usd));
        match billed_asr.price_state {
            PriceState::EstimatedRange { min, max } => {
                assert!(approx_eq(min, 0.2, 1e-9));
                assert!(approx_eq(max, 0.2, 1e-9));
            }
            other => panic!("expected estimated range, got {other:?}"),
        }
    }

    #[test]
    fn node_level_asr_override_without_pricing_reports_unconfigured_not_free() {
        use crate::models::AsrNodeConfig;

        let settings = AppSettings {
            active_asr_mode: AsrMode::Local,
            ..AppSettings::default()
        };
        let asr_providers = vec![AsrProviderConfig {
            id: "unpriced".to_string(),
            name: "Unpriced".to_string(),
            base_url: "https://example.com/v1".to_string(),
            model: "whisper-1".to_string(),
            api_key_secret_ref: "asr_unpriced".to_string(),
            max_file_size_bytes: 25 * 1024 * 1024,
            price_per_minute: None,
            currency: Currency::Usd,
            enabled: true,
        }];
        let ctx = PricingContext::from_settings_and_providers(&settings, &[], &asr_providers);

        let mut snapshot = WorkflowPreset::builtin_presets()[0].to_snapshot();
        snapshot.nodes[1].asr_config = Some(AsrNodeConfig {
            mode_override: Some(AsrMode::Cloud),
            cloud_provider_id_override: Some("unpriced".to_string()),
            local_model_override: None,
        });

        let estimate = estimate_pre_run(60_000, &snapshot, &ctx);
        let asr = estimate.steps.iter().find(|s| s.node_id == "asr").unwrap();
        assert_eq!(asr.price_state, PriceState::Unconfigured);
        assert!(estimate.has_unconfigured_pricing);
    }

    #[test]
    fn local_override_wins_over_global_cloud_mode() {
        use crate::models::AsrNodeConfig;

        let settings = AppSettings {
            active_asr_mode: AsrMode::Cloud,
            active_cloud_asr_id: Some("groq".to_string()),
            ..AppSettings::default()
        };
        let asr_providers = vec![AsrProviderConfig {
            id: "groq".to_string(),
            name: "Groq".to_string(),
            base_url: "https://api.groq.com/openai/v1".to_string(),
            model: "whisper-large-v3-turbo".to_string(),
            api_key_secret_ref: "asr_groq".to_string(),
            max_file_size_bytes: 25 * 1024 * 1024,
            price_per_minute: Some(0.02),
            currency: Currency::Usd,
            enabled: true,
        }];
        let ctx = PricingContext::from_settings_and_providers(&settings, &[], &asr_providers);

        let mut snapshot = WorkflowPreset::builtin_presets()[0].to_snapshot();
        snapshot.nodes[1].asr_config = Some(AsrNodeConfig {
            mode_override: Some(AsrMode::Local),
            cloud_provider_id_override: None,
            local_model_override: Some("ggml-medium-q5_0".to_string()),
        });

        let estimate = estimate_pre_run(600_000, &snapshot, &ctx);
        let asr = estimate.steps.iter().find(|s| s.node_id == "asr").unwrap();
        assert_eq!(asr.price_state, PriceState::LocalFree);
    }

    #[test]
    fn calculates_cache_hit_rate_savings_and_handles_missing_cache_or_price() {
        let pricing = ModelPricing {
            input_per_million: 2.0,
            cached_input_per_million: Some(0.5),
            output_per_million: 8.0,
            currency: Currency::Usd,
        };
        let usage = TokenUsage {
            prompt_tokens: 10_000,
            completion_tokens: 2_000,
            cached_tokens: Some(6_000),
            reasoning_tokens: Some(500),
        };

        let summary =
            compute_actual_step_cost("translate", "Translate", &usage, Some(&pricing), false);
        assert_eq!(summary.price_state, PriceState::Actual);
        assert_eq!(summary.currency, Some(Currency::Usd));
        assert!(approx_eq(summary.cache_hit_rate.unwrap(), 0.6, 1e-9));
        assert!(approx_eq(summary.actual_cost.unwrap(), 0.027, 1e-9));
        assert!(approx_eq(summary.cache_savings.unwrap(), 0.009, 1e-9));

        // Missing cached_tokens and missing pricing -> never fake 0% cache hit rate or $0.00!
        let no_cache_usage = TokenUsage {
            prompt_tokens: 4_000,
            completion_tokens: 1_000,
            cached_tokens: None,
            reasoning_tokens: None,
        };
        let unconfigured =
            compute_actual_step_cost("custom", "Custom", &no_cache_usage, None, false);
        assert_eq!(unconfigured.price_state, PriceState::Unconfigured);
        assert_eq!(unconfigured.currency, None);
        assert!(unconfigured.actual_cost.is_none());
        assert!(unconfigured.cache_hit_rate.is_none());
        assert!(unconfigured.cache_savings.is_none());

        // Local free model -> PriceState::LocalFree and cost 0.0
        let local =
            compute_actual_step_cost("ollama", "Ollama", &no_cache_usage, Some(&pricing), true);
        assert_eq!(local.price_state, PriceState::LocalFree);
        assert_eq!(local.actual_cost, Some(0.0));
        assert!(local.cache_hit_rate.is_none());
    }

    #[test]
    fn pre_run_estimate_scales_with_duration_disabled_nodes_and_reflection_multiplier() {
        let pricing = ModelPricing {
            input_per_million: 2.0,
            cached_input_per_million: Some(0.5),
            output_per_million: 8.0,
            currency: Currency::Usd,
        };
        let ctx = PricingContext::new(AsrPricingMode::CloudPerHour {
            price_per_hour: 0.36,
            currency: Currency::Usd,
        })
        .with_default_llm(Some("gpt-4o".to_string()), Some(pricing), false);

        let wf = WorkflowSnapshot::with_nodes(vec![
            PipelineNode::extract_audio_default(),
            PipelineNode::asr_default(),
            PipelineNode::default_proofread(),
            PipelineNode::default_translate(),
        ]);

        let est_10m = estimate_pre_run(10 * 60_000, &wf, &ctx);
        let est_60m = estimate_pre_run(60 * 60_000, &wf, &ctx);

        assert_eq!(est_10m.stage, CostEstimateStage::PreRun);
        assert_eq!(est_10m.totals_by_currency.len(), 1);
        let c10 = &est_10m.totals_by_currency[0];
        let c60 = &est_60m.totals_by_currency[0];
        assert!(c10.estimated_min > 0.0);
        assert!(c10.estimated_max >= c10.estimated_min);
        assert!(
            (5.0..=6.5).contains(&(c60.estimated_min / c10.estimated_min)),
            "60m/10m min ratio={}",
            c60.estimated_min / c10.estimated_min
        );
        assert!(approx_eq(c60.estimated_max / c10.estimated_max, 6.0, 0.25));

        // Toggling off proofread node reduces total estimate
        let mut wf_disabled = wf.clone();
        wf_disabled.nodes[2].enabled = false;
        let est_disabled = estimate_pre_run(10 * 60_000, &wf_disabled, &ctx);
        assert!(est_disabled.totals_by_currency[0].estimated_min < c10.estimated_min);
        assert!(est_disabled.totals_by_currency[0].estimated_max < c10.estimated_max);

        // TwoPassReflection models Pass 1 + Pass 2 (draft + source + critique), ~2.3x-2.8x SinglePass
        let llm_ctx = PricingContext::new(AsrPricingMode::LocalFree).with_default_llm(
            Some("gpt-4o".to_string()),
            Some(ModelPricing {
                input_per_million: 2.0,
                cached_input_per_million: Some(0.5),
                output_per_million: 8.0,
                currency: Currency::Usd,
            }),
            false,
        );
        let single_node = PipelineNode::default_translate();
        let mut reflect_node = single_node.clone();
        reflect_node.llm_config_mut().unwrap().strategy = ExecutionStrategy::TwoPassReflection;

        let single_est = estimate_pre_run(
            10 * 60_000,
            &WorkflowSnapshot::with_nodes(vec![single_node]),
            &llm_ctx,
        );
        let reflect_est = estimate_pre_run(
            10 * 60_000,
            &WorkflowSnapshot::with_nodes(vec![reflect_node]),
            &llm_ctx,
        );

        let s_tok_min = single_est.steps[0].estimated_tokens_min.unwrap() as f64;
        let r_tok_min = reflect_est.steps[0].estimated_tokens_min.unwrap() as f64;
        // Pass 2 now returns patches instead of a full re-emission plus critique, so the two-pass
        // node costs materially less than twice a single pass.
        assert!(
            (1.95..=2.35).contains(&(r_tok_min / s_tok_min)),
            "reflection/single token ratio={}",
            r_tok_min / s_tok_min
        );

        let s_cost = &single_est.totals_by_currency[0];
        let r_cost = &reflect_est.totals_by_currency[0];
        assert!(
            (1.45..=1.85).contains(&(r_cost.estimated_min / s_cost.estimated_min)),
            "reflection/single min cost ratio={}",
            r_cost.estimated_min / s_cost.estimated_min
        );
        assert!(
            (1.60..=1.95).contains(&(r_cost.estimated_max / s_cost.estimated_max)),
            "reflection/single max cost ratio={}",
            r_cost.estimated_max / s_cost.estimated_max
        );
    }

    #[test]
    fn refine_post_asr_keeps_completed_actuals_and_updates_remaining_estimates_from_real_text() {
        let pricing = ModelPricing {
            input_per_million: 2.0,
            cached_input_per_million: Some(0.5),
            output_per_million: 8.0,
            currency: Currency::Usd,
        };
        let ctx = PricingContext::new(AsrPricingMode::CloudPerHour {
            price_per_hour: 0.36,
            currency: Currency::Usd,
        })
        .with_default_llm(Some("gpt-4o".to_string()), Some(pricing), false);

        let wf = WorkflowSnapshot::with_nodes(vec![
            PipelineNode::extract_audio_default(),
            PipelineNode::asr_default(),
            PipelineNode::default_translate(),
        ]);

        let pre = estimate_pre_run(10 * 60_000, &wf, &ctx);
        let pre_translate = pre.steps.iter().find(|s| s.node_id == "translate").unwrap();
        let (pre_min, pre_max) = match pre_translate.price_state {
            PriceState::EstimatedRange { min, max } => (min, max),
            other => panic!("expected EstimatedRange, got {other:?}"),
        };

        let completed_extract = compute_actual_asr_step_cost(
            "extract_audio",
            "Extract Audio",
            0,
            &AsrPricingMode::LocalFree,
        );
        let completed_asr = compute_actual_asr_step_cost(
            "asr",
            "Speech Recognition",
            10 * 60_000,
            &ctx.asr_pricing,
        );
        let expected_asr_cost = completed_asr.actual_cost.unwrap();
        assert!(approx_eq(expected_asr_cost, 0.06, 1e-9));

        let doc = SubtitleDocument::sample_two_cues();
        let post = refine_post_asr(&doc, &wf, &[completed_extract, completed_asr], &ctx);

        assert_eq!(post.stage, CostEstimateStage::PostAsr);
        let post_asr = post.steps.iter().find(|s| s.node_id == "asr").unwrap();
        assert_eq!(post_asr.price_state, PriceState::Actual);
        assert!(approx_eq(
            post_asr.actual_cost.unwrap(),
            expected_asr_cost,
            1e-9
        ));

        let post_translate = post
            .steps
            .iter()
            .find(|s| s.node_id == "translate")
            .unwrap();
        let (post_min, post_max) = match post_translate.price_state {
            PriceState::EstimatedRange { min, max } => (min, max),
            other => panic!("expected EstimatedRange, got {other:?}"),
        };
        assert!(post_min < pre_min);
        assert!(post_max < pre_max);
        assert_eq!(post.totals_by_currency.len(), 1);
        assert!(approx_eq(
            post.totals_by_currency[0].actual_spent,
            expected_asr_cost,
            1e-9
        ));
        assert!(approx_eq(
            post.totals_by_currency[0].estimated_min,
            post_min,
            1e-9
        ));
    }

    #[test]
    fn aggregate_handles_mixed_currencies_and_batch_rollup() {
        let asr_usd = compute_actual_asr_step_cost(
            "asr",
            "Cloud ASR",
            3_600_000,
            &AsrPricingMode::CloudPerHour {
                price_per_hour: 1.0,
                currency: Currency::Usd,
            },
        );
        let llm_cny_pricing = ModelPricing {
            input_per_million: 2.0,
            cached_input_per_million: Some(0.5),
            output_per_million: 8.0,
            currency: Currency::Cny,
        };
        let llm_cny = compute_actual_step_cost(
            "translate",
            "DeepSeek Translate",
            &TokenUsage {
                prompt_tokens: 10_000,
                completion_tokens: 2_000,
                cached_tokens: Some(15_000), // intentionally > prompt_tokens; must clamp to 10_000
                reasoning_tokens: Some(100),
            },
            Some(&llm_cny_pricing),
            false,
        );
        assert!(approx_eq(llm_cny.cache_hit_rate.unwrap(), 1.0, 1e-9));

        // Zero prompt_tokens edge case + NaN/negative price sanitization
        let zero_prompt_nan_price = compute_actual_step_cost(
            "edge",
            "Edge",
            &TokenUsage {
                prompt_tokens: 0,
                completion_tokens: 100,
                cached_tokens: Some(50),
                reasoning_tokens: None,
            },
            Some(&ModelPricing {
                input_per_million: f64::NAN,
                cached_input_per_million: Some(-5.0),
                output_per_million: -2.0,
                currency: Currency::Usd,
            }),
            false,
        );
        assert!(zero_prompt_nan_price.cache_hit_rate.is_none());
        assert_eq!(zero_prompt_nan_price.actual_cost, Some(0.0));

        // Missing cache telemetry in another step must NOT dilute overall_cache_hit_rate to 0%
        let no_cache_step = compute_actual_step_cost(
            "proofread",
            "Proofread",
            &TokenUsage {
                prompt_tokens: 10_000,
                completion_tokens: 1_000,
                cached_tokens: None,
                reasoning_tokens: None,
            },
            Some(&llm_cny_pricing),
            false,
        );

        let mixed_task = aggregate_task_cost(
            CostEstimateStage::Final,
            vec![asr_usd, llm_cny, no_cache_step, zero_prompt_nan_price],
            None,
        );
        assert_eq!(mixed_task.totals_by_currency.len(), 2);
        let usd = mixed_task
            .totals_by_currency
            .iter()
            .find(|c| c.currency == Currency::Usd)
            .unwrap();
        let cny = mixed_task
            .totals_by_currency
            .iter()
            .find(|c| c.currency == Currency::Cny)
            .unwrap();
        assert!(approx_eq(usd.actual_spent, 1.0, 1e-9));
        // llm_cny: 10_000 cached @ 0.5/M = 0.005, 2_000 out @ 8.0/M = 0.016 => 0.021
        // no_cache_step: 10_000 in @ 2.0/M = 0.020, 1_000 out @ 8.0/M = 0.008 => 0.028
        // total CNY = 0.049
        assert!(approx_eq(cny.actual_spent, 0.049, 1e-9));
        assert!(approx_eq(
            mixed_task.overall_cache_hit_rate.unwrap(),
            1.0,
            1e-9
        ));
        assert_eq!(mixed_task.total_usage.prompt_tokens, 20_000);
        assert_eq!(mixed_task.total_usage.cached_tokens, Some(10_000));

        // Optional conversion with usd_to_cny_rate = 7.2
        let converted_task = aggregate_task_cost(
            CostEstimateStage::Final,
            mixed_task.steps.clone(),
            Some(7.2),
        );
        assert_eq!(converted_task.totals_by_currency.len(), 1);
        assert_eq!(converted_task.totals_by_currency[0].currency, Currency::Cny);
        assert!(approx_eq(
            converted_task.totals_by_currency[0].actual_spent,
            7.2 + 0.049,
            1e-9
        ));

        // Batch rollup across two tasks
        let batch_unconverted =
            aggregate_batch_cost(&[mixed_task.clone(), mixed_task.clone()], None);
        assert_eq!(batch_unconverted.task_count, 2);
        let batch_usd = batch_unconverted
            .totals_by_currency
            .iter()
            .find(|c| c.currency == Currency::Usd)
            .unwrap();
        let batch_cny = batch_unconverted
            .totals_by_currency
            .iter()
            .find(|c| c.currency == Currency::Cny)
            .unwrap();
        assert!(approx_eq(batch_usd.actual_spent, 2.0, 1e-9));
        assert!(approx_eq(batch_cny.actual_spent, 0.098, 1e-9));

        let batch_converted = aggregate_batch_cost(&[mixed_task.clone(), mixed_task], Some(7.2));
        assert_eq!(batch_converted.totals_by_currency.len(), 1);
        assert!(approx_eq(
            batch_converted.totals_by_currency[0].actual_spent,
            2.0 * (7.2 + 0.049),
            1e-9
        ));
    }

    #[test]
    fn single_enabled_provider_becomes_default_without_explicit_selection() {
        let settings = AppSettings::default();
        assert!(settings.default_llm_provider_id.is_none());
        assert!(settings.default_llm_model_id.is_none());

        let provider = LlmProviderConfig {
            id: "llm-1".to_string(),
            name: "DeepSeek".to_string(),
            base_url: "https://api.deepseek.com/v1".to_string(),
            api_key_secret_ref: "llm_llm-1".to_string(),
            default_model_id: Some("deepseek-flash".to_string()),
            enabled: true,
            models: vec![LlmModelConfig {
                id: "deepseek-flash".to_string(),
                display_name: "deepseek-flash".to_string(),
                supports_thinking: false,
                pricing: Some(ModelPricing {
                    input_per_million: 1.0,
                    cached_input_per_million: Some(0.02),
                    output_per_million: 4.0,
                    currency: Currency::Cny,
                }),
                is_local_free: false,
            }],
        };

        let ctx = PricingContext::from_settings_and_providers(
            &settings,
            std::slice::from_ref(&provider),
            &[],
        );
        assert_eq!(ctx.default_model_id.as_deref(), Some("deepseek-flash"));
        assert!(ctx.default_pricing.is_some());

        let wf = WorkflowSnapshot::with_nodes(vec![
            PipelineNode::asr_default(),
            PipelineNode::default_translate(),
        ]);
        let est = estimate_pre_run(10 * 60_000, &wf, &ctx);
        assert!(!est.has_unconfigured_pricing);
        assert_eq!(est.totals_by_currency.len(), 1);
        assert_eq!(est.totals_by_currency[0].currency, Currency::Cny);
        assert!(est.totals_by_currency[0].estimated_min > 0.0);
    }

    #[test]
    fn multiple_enabled_providers_without_default_stay_unconfigured() {
        let settings = AppSettings::default();
        let provider = |id: &str, model: &str| LlmProviderConfig {
            id: id.to_string(),
            name: id.to_string(),
            base_url: "https://example.com/v1".to_string(),
            api_key_secret_ref: String::new(),
            default_model_id: Some(model.to_string()),
            enabled: true,
            models: vec![LlmModelConfig {
                id: model.to_string(),
                display_name: model.to_string(),
                supports_thinking: false,
                pricing: Some(ModelPricing {
                    input_per_million: 1.0,
                    cached_input_per_million: None,
                    output_per_million: 2.0,
                    currency: Currency::Usd,
                }),
                is_local_free: false,
            }],
        };

        let ctx = PricingContext::from_settings_and_providers(
            &settings,
            &[provider("a", "m-a"), provider("b", "m-b")],
            &[],
        );
        assert!(ctx.default_model_id.is_none());
        assert!(ctx.default_pricing.is_none());

        let wf = WorkflowSnapshot::with_nodes(vec![PipelineNode::default_translate()]);
        let est = estimate_pre_run(10 * 60_000, &wf, &ctx);
        assert!(est.has_unconfigured_pricing);
        assert!(est.totals_by_currency.is_empty());
    }

    #[test]
    fn pricing_context_resolves_overrides_from_providers_and_marks_unknown_unconfigured() {
        let settings = AppSettings {
            active_asr_mode: AsrMode::Cloud,
            active_cloud_asr_id: Some("groq-asr".to_string()),
            default_llm_provider_id: Some("openai".to_string()),
            default_llm_model_id: Some("gpt-4o-mini".to_string()),
            usd_to_cny_rate: Some(7.2),
            ..AppSettings::default()
        };

        let llm_providers = vec![
            LlmProviderConfig {
                id: "openai".to_string(),
                name: "OpenAI".to_string(),
                base_url: "https://api.openai.com/v1".to_string(),
                api_key_secret_ref: "sec-openai".to_string(),
                default_model_id: Some("gpt-4o-mini".to_string()),
                enabled: true,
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
            },
            LlmProviderConfig {
                id: "ollama".to_string(),
                name: "Ollama".to_string(),
                base_url: "http://127.0.0.1:11434/v1".to_string(),
                api_key_secret_ref: String::new(),
                default_model_id: Some("qwen2.5:14b".to_string()),
                enabled: true,
                models: vec![LlmModelConfig {
                    id: "qwen2.5:14b".to_string(),
                    display_name: "Qwen 2.5 14B".to_string(),
                    supports_thinking: false,
                    pricing: None,
                    is_local_free: true,
                }],
            },
        ];

        let asr_providers = vec![AsrProviderConfig {
            id: "groq-asr".to_string(),
            name: "Groq Whisper".to_string(),
            base_url: "https://api.groq.com/openai/v1".to_string(),
            model: "whisper-large-v3-turbo".to_string(),
            api_key_secret_ref: "sec-groq".to_string(),
            max_file_size_bytes: 25 * 1024 * 1024,
            price_per_minute: Some(0.00067),
            currency: Currency::Usd,
            enabled: true,
        }];

        let ctx =
            PricingContext::from_settings_and_providers(&settings, &llm_providers, &asr_providers);

        let mut proofread = PipelineNode::default_proofread();
        proofread.llm_config_mut().unwrap().model_override_id = Some("qwen2.5:14b".to_string());
        let mut custom = PipelineNode::default_translate();
        custom.llm_config_mut().unwrap().model_override_id = Some("unknown-custom".to_string());
        let mut disabled_unconfigured =
            PipelineNode::llm_transform("disabled", TransformIoMode::SourceToTarget);
        disabled_unconfigured.enabled = false;
        disabled_unconfigured
            .llm_config_mut()
            .unwrap()
            .model_override_id = Some("unknown-custom".to_string());

        let wf = WorkflowSnapshot::with_nodes(vec![
            PipelineNode::asr_default(),
            proofread,
            custom,
            disabled_unconfigured,
        ]);

        let est = estimate_pre_run(10 * 60_000, &wf, &ctx);
        assert!(est.has_unconfigured_pricing);
        assert_eq!(est.steps.len(), 3);
        assert_eq!(est.steps[1].price_state, PriceState::LocalFree);
        assert_eq!(est.steps[2].price_state, PriceState::Unconfigured);
        assert!(est.steps[2].estimated_tokens_min.unwrap() > 0);
    }

    fn cjk_doc(cues: usize, chars_per_cue: usize) -> SubtitleDocument {
        SubtitleDocument {
            language: Some("zh".to_string()),
            has_word_timestamps: true,
            cues: (1..=cues as u32)
                .map(|id| SubtitleCue {
                    id,
                    start_ms: (id as u64 - 1) * 3000,
                    end_ms: id as u64 * 3000,
                    source_text: "字".repeat(chars_per_cue),
                    target_text: None,
                    words: None,
                })
                .collect(),
        }
    }

    fn cjk_word_doc(cues: usize, chars_per_cue: usize, words_per_cue: usize) -> SubtitleDocument {
        let chars_per_word = (chars_per_cue / words_per_cue).max(1);
        SubtitleDocument {
            language: Some("zh".to_string()),
            has_word_timestamps: true,
            cues: (1..=cues as u32)
                .map(|id| {
                    let cue_start = (id as u64 - 1) * 3000;
                    let words: Vec<WordTimestamp> = (0..words_per_cue)
                        .map(|w| {
                            let start = cue_start + (w as u64) * 700;
                            let mut text = "字".repeat(chars_per_word);
                            if w + 1 == words_per_cue {
                                text.push('。');
                            }
                            WordTimestamp {
                                word: text,
                                start_ms: start,
                                end_ms: start + 600,
                            }
                        })
                        .collect();
                    SubtitleCue {
                        id,
                        start_ms: cue_start,
                        end_ms: cue_start + 3000,
                        source_text: "字".repeat(chars_per_cue) + "。",
                        target_text: None,
                        words: Some(words),
                    }
                })
                .collect(),
        }
    }

    #[test]
    fn smart_split_estimate_models_stream_input_and_break_only_output() {
        let pricing = ModelPricing {
            input_per_million: 1.0,
            cached_input_per_million: Some(0.02),
            output_per_million: 4.0,
            currency: Currency::Cny,
        };
        let ctx = PricingContext::new(AsrPricingMode::LocalFree).with_default_llm(
            Some("deepseek-flash".to_string()),
            Some(pricing.clone()),
            false,
        );
        // Word timestamps are required: without them the node skips itself for free.
        let doc = cjk_word_doc(100, 60, 4);

        let skipped = refine_post_asr(
            &cjk_doc(200, 60),
            &WorkflowSnapshot::with_nodes(vec![PipelineNode::smart_split_default()]),
            &[],
            &ctx,
        );
        assert_eq!(
            skipped.steps[0].price_state,
            PriceState::LocalFree,
            "a document without word timestamps must not be billed"
        );

        let split_wf = WorkflowSnapshot::with_nodes(vec![PipelineNode::smart_split_default()]);
        let split_est = refine_post_asr(&doc, &split_wf, &[], &ctx);
        let (split_cost_min, split_cost_max) = match split_est.steps[0].price_state {
            PriceState::EstimatedRange { min, max } => (min, max),
            other => panic!("expected EstimatedRange, got {other:?}"),
        };
        assert!(split_cost_min > 0.0 && split_cost_max >= split_cost_min);

        // And it must stay far cheaper than translation over the same text.
        let translate_wf = WorkflowSnapshot::with_nodes(vec![PipelineNode::default_translate()]);
        let translate_est = refine_post_asr(&doc, &translate_wf, &[], &ctx);
        let (translate_cost_min, translate_cost_max) = match translate_est.steps[0].price_state {
            PriceState::EstimatedRange { min, max } => (min, max),
            other => panic!("expected EstimatedRange, got {other:?}"),
        };
        assert!(
            split_cost_min < translate_cost_min && split_cost_max < translate_cost_max,
            "smart split ({split_cost_min}..{split_cost_max}) should be cheaper than translate ({translate_cost_min}..{translate_cost_max})"
        );
    }

    #[test]
    fn smart_split_pre_run_estimate_stays_finite_without_media_probe() {
        let ctx = PricingContext::new(AsrPricingMode::LocalFree).with_default_llm(
            Some("deepseek-flash".to_string()),
            Some(ModelPricing {
                input_per_million: 1.0,
                cached_input_per_million: Some(0.02),
                output_per_million: 4.0,
                currency: Currency::Cny,
            }),
            false,
        );
        let wf = WorkflowSnapshot::with_nodes(vec![PipelineNode::smart_split_default()]);
        let ten = estimate_pre_run(10 * 60_000, &wf, &ctx);
        let zero = estimate_pre_run(0, &wf, &ctx);
        assert!(!ten.has_unconfigured_pricing);
        assert!(ten.totals_by_currency[0].estimated_min > 0.0);
        assert_eq!(zero.steps[0].estimated_tokens_min, Some(0));
    }

    #[test]
    fn post_asr_brackets_live_deepseek_multilang_actuals() {
        #[derive(Deserialize)]
        struct GoldenDataset {
            cases: Vec<GoldenCase>,
        }
        #[derive(Deserialize)]
        struct GoldenCase {
            id: String,
            source_language: String,
            target_language: String,
            global_context: String,
            seed_cues: Vec<GoldenCue>,
        }
        #[derive(Deserialize)]
        struct GoldenCue {
            id: u32,
            start_ms: u64,
            end_ms: u64,
            source_text: String,
        }

        let dataset: GoldenDataset = serde_json::from_str(include_str!(
            "../../../../assets/eval/golden_multilang.json"
        ))
        .expect("golden_multilang.json must parse");
        let pricing = ModelPricing {
            input_per_million: 1.0,
            cached_input_per_million: Some(0.02),
            output_per_million: 4.0,
            currency: Currency::Cny,
        };
        let ctx = PricingContext::new(AsrPricingMode::LocalFree).with_default_llm(
            Some("deepseek-flash".to_string()),
            Some(pricing),
            false,
        );

        // Actuals recorded from target/live-e2e-artifacts/20261129-150345-multilang/report.md
        let actuals: HashMap<&str, [(u64, f64); 3]> = HashMap::from([
            (
                "en-zh",
                [(527, 0.000827), (449, 0.000752), (1119, 0.001893)],
            ),
            (
                "ja-zh",
                [(616, 0.000997), (525, 0.000846), (1248, 0.001983)],
            ),
            (
                "zh-en",
                [(558, 0.000906), (487, 0.000856), (1232, 0.002183)],
            ),
            (
                "en-ja",
                [(529, 0.000847), (507, 0.000993), (1298, 0.002441)],
            ),
            (
                "en-ko",
                [(517, 0.000820), (502, 0.000991), (1265, 0.002363)],
            ),
            (
                "en-es",
                [(524, 0.000824), (477, 0.000879), (1202, 0.002162)],
            ),
        ]);

        let workflows = [
            (
                "proofread",
                WorkflowSnapshot::with_nodes(vec![PipelineNode::default_proofread()]),
            ),
            (
                "single",
                WorkflowSnapshot::with_nodes(vec![PipelineNode::default_translate()]),
            ),
            (
                "reflect",
                WorkflowSnapshot::with_nodes(vec![PipelineNode::default_reflection_translate()]),
            ),
        ];

        for case in &dataset.cases {
            let doc = SubtitleDocument {
                language: Some(case.source_language.clone()),
                has_word_timestamps: false,
                cues: case
                    .seed_cues
                    .iter()
                    .map(|c| SubtitleCue {
                        id: c.id,
                        start_ms: c.start_ms,
                        end_ms: c.end_ms,
                        source_text: c.source_text.clone(),
                        target_text: None,
                        words: None,
                    })
                    .collect(),
            };
            let est_ctx = EstimateContext::new(
                Some(case.source_language.clone()),
                Some(case.target_language.clone()),
                Some(case.global_context.clone()),
            );
            let expected = actuals.get(case.id.as_str()).expect("case actuals");
            for (idx, (label, wf)) in workflows.iter().enumerate() {
                let (actual_tok, actual_cost) = expected[idx];
                let est = refine_post_asr_with_context(&doc, wf, &[], &ctx, &est_ctx);
                let step = &est.steps[0];
                let t_min = step.estimated_tokens_min.unwrap();
                let t_max = step.estimated_tokens_max.unwrap();
                let (c_min, c_max) = match step.price_state {
                    PriceState::EstimatedRange { min, max } => (min, max),
                    other => panic!("expected EstimatedRange, got {other:?}"),
                };
                // The recorded actuals were produced by the pre-optimization protocol. On these
                // small samples the static prefix dominates, so the compact protocol mainly shows up
                // as a lower cost: tokens may still land near the baseline, cost must not exceed it.
                let tok_mid = (t_min + t_max) as f64 / 2.0;
                assert!(
                    (0.60..=1.10).contains(&(tok_mid / actual_tok as f64)),
                    "{} {}: estimated token midpoint {} vs baseline {}",
                    case.id,
                    label,
                    tok_mid,
                    actual_tok
                );
                let cost_mid = (c_min + c_max) / 2.0;
                assert!(
                    (0.30..=1.10).contains(&(cost_mid / actual_cost)),
                    "{} {}: estimated cost midpoint {:.6} is off the pre-optimization baseline {:.6}",
                    case.id,
                    label,
                    cost_mid,
                    actual_cost
                );
                assert!(
                    c_min >= actual_cost * 0.35,
                    "{} {}: estimate min {:.6} collapsed below a plausible range of {:.6}",
                    case.id,
                    label,
                    c_min,
                    actual_cost
                );
            }
        }
    }

    #[test]
    fn smart_split_skips_when_no_word_timestamps_and_honors_batch_size_with_words() {
        let pricing = ModelPricing {
            input_per_million: 1.0,
            cached_input_per_million: Some(0.02),
            output_per_million: 4.0,
            currency: Currency::Cny,
        };
        let ctx = PricingContext::new(AsrPricingMode::LocalFree).with_default_llm(
            Some("deepseek-flash".to_string()),
            Some(pricing),
            false,
        );

        let no_words_doc = SubtitleDocument {
            language: Some("en".to_string()),
            has_word_timestamps: false,
            cues: vec![SubtitleCue {
                id: 1,
                start_ms: 0,
                end_ms: 4000,
                source_text: "Hello world from whisper without word timestamps.".to_string(),
                target_text: None,
                words: None,
            }],
        };
        let wf = WorkflowSnapshot::with_nodes(vec![PipelineNode::smart_split_default()]);
        let skipped = refine_post_asr(&no_words_doc, &wf, &[], &ctx);
        assert_eq!(skipped.steps[0].price_state, PriceState::LocalFree);
        assert_eq!(skipped.steps[0].estimated_tokens_min, Some(0));
        assert_eq!(skipped.steps[0].estimated_tokens_max, Some(0));

        // With real word timestamps, smaller batch_size increases batch count and prompt overhead.
        let words: Vec<WordTimestamp> = (0..600)
            .map(|i| WordTimestamp {
                word: "word".to_string(),
                start_ms: i * 100,
                end_ms: i * 100 + 80,
            })
            .collect();
        let word_doc = SubtitleDocument {
            language: Some("en".to_string()),
            has_word_timestamps: true,
            cues: vec![SubtitleCue {
                id: 1,
                start_ms: 0,
                end_ms: 60_000,
                source_text: "word ".repeat(600),
                target_text: None,
                words: Some(words),
            }],
        };
        let large_batch_est = refine_post_asr(&word_doc, &wf, &[], &ctx);
        let mut small_batch_node = PipelineNode::smart_split_default();
        small_batch_node.llm_config_mut().unwrap().batch_size = 5; // 100 words/batch -> 6x batches
        let small_batch_est = refine_post_asr(
            &word_doc,
            &WorkflowSnapshot::with_nodes(vec![small_batch_node]),
            &[],
            &ctx,
        );
        assert!(
            small_batch_est.steps[0].estimated_tokens_min.unwrap()
                > large_batch_est.steps[0].estimated_tokens_min.unwrap()
        );
    }

    #[test]
    fn pending_smart_split_projects_downstream_cues_for_long_asr_segments() {
        let pricing = ModelPricing {
            input_per_million: 1.0,
            cached_input_per_million: Some(0.02),
            output_per_million: 4.0,
            currency: Currency::Cny,
        };
        let ctx = PricingContext::new(AsrPricingMode::LocalFree).with_default_llm(
            Some("deepseek-flash".to_string()),
            Some(pricing),
            false,
        );
        // 100 long Whisper segments (~180 chars each) with word timestamps enabled.
        let long_text = "This is a long unsegmented whisper transcript sentence that spans multiple subtitle lines in the final output.";
        let doc = SubtitleDocument {
            language: Some("en".to_string()),
            has_word_timestamps: true,
            cues: (1..=100u32)
                .map(|id| SubtitleCue {
                    id,
                    start_ms: (id as u64 - 1) * 10_000,
                    end_ms: id as u64 * 10_000,
                    source_text: long_text.to_string(),
                    target_text: None,
                    words: None,
                })
                .collect(),
        };

        let with_split = WorkflowSnapshot::with_nodes(vec![
            PipelineNode::smart_split_default(),
            PipelineNode::default_translate(),
        ]);
        let without_split = WorkflowSnapshot::with_nodes(vec![PipelineNode::default_translate()]);

        let est_with = refine_post_asr(&doc, &with_split, &[], &ctx);
        let est_without = refine_post_asr(&doc, &without_split, &[], &ctx);

        let tr_with = est_with
            .steps
            .iter()
            .find(|s| s.node_id == "translate")
            .unwrap()
            .estimated_tokens_min
            .unwrap();
        let tr_without = est_without.steps[0].estimated_tokens_min.unwrap();
        // Compact per-cue overhead shrinks the absolute inflation, but splitting a long ASR segment
        // into subtitle-sized cues must still raise the downstream estimate.
        assert!(
            tr_with > tr_without * 7 / 5,
            "projected downstream translate ({tr_with}) should exceed unsplit ({tr_without}) by >1.4x"
        );
    }

    #[test]
    fn large_volume_reflects_global_context_and_prompt_cache_discount() {
        let pricing = ModelPricing {
            input_per_million: 1.0,
            cached_input_per_million: Some(0.02),
            output_per_million: 4.0,
            currency: Currency::Cny,
        };
        let ctx = PricingContext::new(AsrPricingMode::LocalFree).with_default_llm(
            Some("deepseek-flash".to_string()),
            Some(pricing),
            false,
        );
        let wf = WorkflowSnapshot::with_nodes(vec![PipelineNode::default_translate()]);

        let no_ctx = EstimateContext::new(Some("en".into()), Some("zh-CN".into()), None);
        let big_glossary = "Technical glossary: ".to_string() + &"Kubernetes=K8s, ".repeat(60);
        let with_ctx =
            EstimateContext::new(Some("en".into()), Some("zh-CN".into()), Some(big_glossary));

        let est_no_ctx = estimate_pre_run_with_context(60 * 60_000, &wf, &ctx, &no_ctx);
        let est_with_ctx = estimate_pre_run_with_context(60 * 60_000, &wf, &ctx, &with_ctx);
        // The glossary is re-sent with every batch prefix, so a 60 minute job pays it tens of times.
        let no_ctx_tokens = est_no_ctx.steps[0].estimated_tokens_min.unwrap();
        let with_ctx_tokens = est_with_ctx.steps[0].estimated_tokens_min.unwrap();
        assert!(
            with_ctx_tokens > no_ctx_tokens + 1_500,
            "glossary must raise the prompt estimate: {with_ctx_tokens} vs {no_ctx_tokens}"
        );

        // Prompt cache discount makes min cost materially lower than uncached pricing.
        let uncached_pricing = ModelPricing {
            input_per_million: 1.0,
            cached_input_per_million: None,
            output_per_million: 4.0,
            currency: Currency::Cny,
        };
        let uncached_ctx = PricingContext::new(AsrPricingMode::LocalFree).with_default_llm(
            Some("deepseek-flash".to_string()),
            Some(uncached_pricing),
            false,
        );
        let est_uncached =
            estimate_pre_run_with_context(60 * 60_000, &wf, &uncached_ctx, &with_ctx);
        assert!(
            est_with_ctx.totals_by_currency[0].estimated_min
                < est_uncached.totals_by_currency[0].estimated_min
        );
    }

    #[test]
    fn thinking_enabled_scales_completion_realistically() {
        let ctx = PricingContext::new(AsrPricingMode::LocalFree).with_default_llm(
            Some("deepseek-r1".to_string()),
            Some(ModelPricing {
                input_per_million: 1.0,
                cached_input_per_million: Some(0.02),
                output_per_million: 4.0,
                currency: Currency::Cny,
            }),
            false,
        );
        let mut thinking_node = PipelineNode::default_translate();
        thinking_node.llm_config_mut().unwrap().thinking_enabled = true;

        let off = estimate_pre_run(
            30 * 60_000,
            &WorkflowSnapshot::with_nodes(vec![PipelineNode::default_translate()]),
            &ctx,
        );
        let on = estimate_pre_run(
            30 * 60_000,
            &WorkflowSnapshot::with_nodes(vec![thinking_node]),
            &ctx,
        );
        let ratio =
            on.totals_by_currency[0].estimated_max / off.totals_by_currency[0].estimated_max;
        assert!(
            ratio > 1.35,
            "thinking_enabled should increase max cost by >1.35x, got {ratio:.2}x"
        );
    }

    #[test]
    fn large_conversational_transcripts_bracket_measured_production_profiles() {
        let pricing = ModelPricing {
            input_per_million: 1.0,
            cached_input_per_million: Some(0.02),
            output_per_million: 4.0,
            currency: Currency::Cny,
        };
        let ctx = PricingContext::new(AsrPricingMode::LocalFree).with_default_llm(
            Some("deepseek-flash".to_string()),
            Some(pricing),
            false,
        );
        let est_ctx = EstimateContext::new(None, Some("zh-CN".to_string()), None);

        let build_doc = |count: usize, text: &str, dur_ms: u64| SubtitleDocument {
            language: Some("en".to_string()),
            has_word_timestamps: true,
            cues: (1..=count as u32)
                .map(|id| SubtitleCue {
                    id,
                    start_ms: ((id as u64 - 1) * dur_ms) / count as u64,
                    end_ms: (id as u64 * dur_ms) / count as u64,
                    source_text: text.to_string(),
                    target_text: None,
                    words: None,
                })
                .collect(),
        };

        // Bands are relative to the measured pre-optimization baseline: the compact protocol plus
        // deterministic local splitting is expected to bill ~40-55% of the tokens for proofreading
        // and ~45-70% for translation, with a matching cost reduction.
        let proof_bands = ((0.38, 0.55), (0.22, 0.40));
        let translate_bands = ((0.45, 0.70), (0.45, 0.72));
        let assert_bands = |label: &str,
                            step: &StepCostSummary,
                            act_tok: u64,
                            act_cost: f64,
                            bands: ((f64, f64), (f64, f64))| {
            let t_min = step.estimated_tokens_min.unwrap();
            let t_max = step.estimated_tokens_max.unwrap();
            let (c_min, c_max) = match step.price_state {
                PriceState::EstimatedRange { min, max } => (min, max),
                other => panic!("{label}: expected EstimatedRange, got {other:?}"),
            };
            let tok_ratio = ((t_min + t_max) as f64 / 2.0) / act_tok as f64;
            let cost_ratio = ((c_min + c_max) / 2.0) / act_cost;
            let (tok_band, cost_band) = bands;
            assert!(
                (tok_band.0..=tok_band.1).contains(&tok_ratio),
                "{label}: token ratio {tok_ratio:.3} outside {tok_band:?}"
            );
            assert!(
                (cost_band.0..=cost_band.1).contains(&cost_ratio),
                "{label}: cost ratio {cost_ratio:.3} outside {cost_band:?}"
            );
            assert!(
                c_max <= act_cost,
                "{label}: estimate max {c_max:.6} must not exceed the pre-optimization baseline {act_cost:.6}"
            );
        };

        // Profile A: 61.6 min conversational video (1,671 short raw ASR cues -> 1,124 split cues)
        let prof_a_raw = build_doc(1671, "Okay, so I'm going to", 3_697_040);
        let prof_a_proj = project_cues_after_smart_split(&prof_a_raw, 42);
        assert!(
            (1100..=1250).contains(&prof_a_proj),
            "Profile A stream projection should be ~1,100..1,250, got {prof_a_proj}"
        );
        let prof_a_split = build_doc(1124, "Okay, so I'm going to show you.", 3_697_040);
        let wf_proof = WorkflowSnapshot::with_nodes(vec![PipelineNode::default_proofread()]);
        let wf_trans = WorkflowSnapshot::with_nodes(vec![PipelineNode::default_translate()]);
        let a_proof = refine_post_asr_with_context(&prof_a_split, &wf_proof, &[], &ctx, &est_ctx);
        let a_trans = refine_post_asr_with_context(&prof_a_split, &wf_trans, &[], &ctx, &est_ctx);
        assert_bands(
            "Profile A proofread",
            &a_proof.steps[0],
            58_329,
            0.1093,
            proof_bands,
        );
        assert_bands(
            "Profile A translate",
            &a_trans.steps[0],
            53_019,
            0.1042,
            translate_bands,
        );

        // Profile B: 48.9 min conversational video (492 long raw ASR cues -> 1,499 split cues)
        let prof_b_raw = build_doc(
            492,
            "we have our next session now and then we move into the main studio with two cameras",
            2_936_303,
        );
        let prof_b_proj = project_cues_after_smart_split(&prof_b_raw, 42);
        assert!(
            (1350..=1550).contains(&prof_b_proj),
            "Profile B stream projection should be ~1,350..1,550, got {prof_b_proj}"
        );
        let prof_b_split = build_doc(1499, "we have our next session now", 2_936_303);
        let b_proof = refine_post_asr_with_context(&prof_b_split, &wf_proof, &[], &ctx, &est_ctx);
        let b_trans = refine_post_asr_with_context(&prof_b_split, &wf_trans, &[], &ctx, &est_ctx);
        assert_bands(
            "Profile B proofread",
            &b_proof.steps[0],
            68_028,
            0.1347,
            proof_bands,
        );
        assert_bands(
            "Profile B translate",
            &b_trans.steps[0],
            64_695,
            0.1281,
            translate_bands,
        );
    }

    #[test]
    fn pricing_context_prices_fallback_and_language_routes_by_engine() {
        use crate::models::{AppSettings, AsrLanguageRoute, AsrProviderConfig, Currency};

        let provider = AsrProviderConfig {
            id: "groq".to_string(),
            name: "Groq".to_string(),
            base_url: "https://api.groq.com/openai/v1".to_string(),
            model: "whisper-large-v3".to_string(),
            api_key_secret_ref: "asr:groq".to_string(),
            max_file_size_bytes: 25 * 1024 * 1024,
            price_per_minute: Some(0.02),
            currency: Currency::Usd,
            enabled: true,
        };
        let mut settings = AppSettings {
            asr_fallback_model_ref: Some("local:medium-1".to_string()),
            ..AppSettings::default()
        };
        settings.asr_language_routes.insert(
            "ja".to_string(),
            AsrLanguageRoute {
                model_ref: "cloud:groq".to_string(),
                lock_detected_language: true,
                enabled: true,
            },
        );

        let ctx = PricingContext::from_settings_and_providers(&settings, &[], &[provider]);
        assert_eq!(ctx.asr_fallback_pricing, AsrPricingMode::LocalFree);
        assert_eq!(
            ctx.asr_route_pricings.get("ja"),
            Some(&AsrPricingMode::CloudPerHour {
                price_per_hour: 1.2,
                currency: Currency::Usd,
            })
        );
        assert!(ctx.asr_auto_pre_detect);

        // A local pool entry prices as free and an unknown cloud id prices as unconfigured.
        assert_eq!(
            ctx.pricing_for_model_ref(Some("local:whatever")),
            AsrPricingMode::LocalFree
        );
        assert_eq!(
            ctx.pricing_for_model_ref(Some("cloud:missing")),
            AsrPricingMode::CloudUnconfigured
        );
        assert_eq!(ctx.pricing_for_model_ref(None), AsrPricingMode::LocalFree);

        // The pre-run estimate for an explicit Japanese task bills the routed cloud provider.
        let snapshot = crate::models::WorkflowSnapshot::with_nodes(vec![
            crate::models::PipelineNode::extract_audio_default(),
            crate::models::PipelineNode::asr_default(),
        ]);
        let ja = estimate_pre_run_with_context(
            60_000,
            &snapshot,
            &ctx,
            &EstimateContext::new(Some("ja-JP".to_string()), Some("zh-CN".to_string()), None),
        );
        let asr_step = ja.steps.iter().find(|s| s.node_id == "asr").unwrap();
        assert_eq!(asr_step.currency, Some(Currency::Usd));
        assert!(
            matches!(ja.steps[0].price_state, PriceState::EstimatedRange { .. })
                || ja.totals_by_currency.iter().any(|t| t.estimated_min > 0.0),
            "routed Japanese ASR must not estimate as free: {:?}",
            ja.totals_by_currency
        );

        // An English task without a route falls back to the free local model.
        let en = estimate_pre_run_with_context(
            60_000,
            &snapshot,
            &ctx,
            &EstimateContext::new(Some("en".to_string()), Some("zh-CN".to_string()), None),
        );
        let asr_step = en.steps.iter().find(|s| s.node_id == "asr").unwrap();
        assert_eq!(asr_step.price_state, PriceState::LocalFree);
        assert_eq!(asr_step.actual_cost, Some(0.0));
    }

    fn actual_step_in(currency: Currency) -> StepCostSummary {
        compute_actual_step_cost(
            "step",
            "Step",
            &TokenUsage {
                prompt_tokens: 1_000_000,
                completion_tokens: 0,
                cached_tokens: None,
                reasoning_tokens: None,
            },
            Some(&ModelPricing {
                input_per_million: 1.0,
                cached_input_per_million: None,
                output_per_million: 0.0,
                currency,
            }),
            false,
        )
    }

    #[test]
    fn aggregate_task_cost_accumulates_all_eleven_currencies() {
        let steps = vec![
            actual_step_in(Currency::Eur),
            actual_step_in(Currency::Jpy),
            actual_step_in(Currency::Twd),
            actual_step_in(Currency::Krw),
            actual_step_in(Currency::Sgd),
        ];
        let task = aggregate_task_cost(CostEstimateStage::Final, steps.clone(), None);

        // Deterministic `Currency` declaration order, no USD/CNY-only collapse.
        let codes: Vec<Currency> = task.totals_by_currency.iter().map(|c| c.currency).collect();
        assert_eq!(
            codes,
            vec![
                Currency::Eur,
                Currency::Jpy,
                Currency::Twd,
                Currency::Krw,
                Currency::Sgd
            ]
        );
        for amount in &task.totals_by_currency {
            assert!(approx_eq(amount.actual_spent, 1.0, 1e-9));
        }

        // Legacy explicit rate still folds USD into CNY while keeping the other currencies.
        let with_usd = aggregate_task_cost(
            CostEstimateStage::Final,
            vec![actual_step_in(Currency::Usd), actual_step_in(Currency::Eur)],
            Some(7.2),
        );
        assert_eq!(with_usd.totals_by_currency.len(), 2);
        let cny = with_usd
            .totals_by_currency
            .iter()
            .find(|c| c.currency == Currency::Cny)
            .expect("USD must be folded into CNY");
        assert!(approx_eq(cny.actual_spent, 7.2, 1e-9));
        assert!(with_usd
            .totals_by_currency
            .iter()
            .any(|c| c.currency == Currency::Eur));
    }

    fn hardware_profile(detected: bool, has_gpu_accel: bool) -> crate::system::HardwareProfileDto {
        crate::system::HardwareProfileDto {
            detected,
            tier_label: String::new(),
            cpu_model: "test-cpu".to_string(),
            cpu_cores: 8,
            gpu_summary: String::new(),
            vram_mb: None,
            has_gpu_accel,
            total_ram_mb: 16_384,
            recommended_slot: None,
        }
    }

    #[test]
    fn duration_bounds_rank_gpu_faster_than_cpu_and_cloud_above_local() {
        let ten_minutes = 10 * 60_000;
        let gpu = local_asr_duration_bounds(ten_minutes, Some(true));
        let cpu = local_asr_duration_bounds(ten_minutes, Some(false));
        let unknown = local_asr_duration_bounds(ten_minutes, None);
        assert!(gpu.0.unwrap() < cpu.0.unwrap());
        assert!(gpu.1.unwrap() < cpu.1.unwrap());
        assert!(gpu.0.unwrap() < unknown.0.unwrap());
        assert!(unknown.0.unwrap() < cpu.0.unwrap());
        assert!(gpu.1.unwrap() >= gpu.0.unwrap());

        let cloud = cloud_asr_duration_bounds(ten_minutes);
        assert!(cloud.0.unwrap() < cloud.1.unwrap());
        assert!(cloud.0.unwrap() < gpu.0.unwrap());
        assert!(cloud.0.unwrap() >= ASR_CLOUD_OVERHEAD_MS_MIN);

        // A zero-length input never fabricates the stage floor.
        assert_eq!(local_asr_duration_bounds(0, Some(true)), (Some(0), Some(0)));
        assert_eq!(cloud_asr_duration_bounds(0), (Some(0), Some(0)));
        assert_eq!(extract_audio_duration_bounds(0), (Some(0), Some(0)));
    }

    #[test]
    fn pre_run_estimate_reports_hardware_aware_stage_and_total_durations() {
        let pricing = ModelPricing {
            input_per_million: 2.0,
            cached_input_per_million: Some(0.5),
            output_per_million: 8.0,
            currency: Currency::Usd,
        };
        let gpu_ctx = PricingContext::new(AsrPricingMode::LocalFree)
            .with_default_llm(Some("gpt-4o".to_string()), Some(pricing.clone()), false)
            .with_hardware_profile(Some(&hardware_profile(true, true)));
        let cpu_ctx = gpu_ctx
            .clone()
            .with_hardware_profile(Some(&hardware_profile(true, false)));
        let unknown_ctx = gpu_ctx
            .clone()
            .with_hardware_profile(Some(&hardware_profile(false, true)));
        assert_eq!(gpu_ctx.hardware_has_gpu, Some(true));
        assert_eq!(cpu_ctx.hardware_has_gpu, Some(false));
        assert_eq!(unknown_ctx.hardware_has_gpu, None);

        let wf = WorkflowSnapshot::with_nodes(vec![
            PipelineNode::extract_audio_default(),
            PipelineNode::asr_default(),
            PipelineNode::default_translate(),
        ]);
        let duration = 10 * 60_000;

        let gpu_est = estimate_pre_run(duration, &wf, &gpu_ctx);
        let cpu_est = estimate_pre_run(duration, &wf, &cpu_ctx);

        let extract = gpu_est
            .steps
            .iter()
            .find(|s| s.node_id == "extract_audio")
            .unwrap();
        assert_eq!(
            extract.estimated_duration_ms_min,
            Some((duration / 80).max(500))
        );
        assert_eq!(
            extract.estimated_duration_ms_max,
            Some((duration / 30).max(1_500))
        );

        let gpu_asr = gpu_est.steps.iter().find(|s| s.node_id == "asr").unwrap();
        let cpu_asr = cpu_est.steps.iter().find(|s| s.node_id == "asr").unwrap();
        assert!(
            gpu_asr.estimated_duration_ms_min.unwrap() < cpu_asr.estimated_duration_ms_min.unwrap()
        );
        assert!(
            gpu_asr.estimated_duration_ms_max.unwrap() < cpu_asr.estimated_duration_ms_max.unwrap()
        );

        let translate = gpu_est
            .steps
            .iter()
            .find(|s| s.node_id == "translate")
            .unwrap();
        assert!(translate.estimated_duration_ms_min.unwrap() > 0);
        assert!(
            translate.estimated_duration_ms_max.unwrap()
                >= translate.estimated_duration_ms_min.unwrap()
        );

        // Totals sum the per-step intervals across the whole workflow.
        let total_min = gpu_est.estimated_total_duration_ms_min.unwrap();
        let total_max = gpu_est.estimated_total_duration_ms_max.unwrap();
        let step_min_sum: u64 = gpu_est
            .steps
            .iter()
            .map(|s| s.estimated_duration_ms_min.unwrap_or(0))
            .sum();
        let step_max_sum: u64 = gpu_est
            .steps
            .iter()
            .map(|s| s.estimated_duration_ms_max.unwrap_or(0))
            .sum();
        assert_eq!(total_min, step_min_sum);
        assert_eq!(total_max, step_max_sum);
        assert!(total_max > total_min);

        // Actual-cost summaries never invent durations.
        let actual =
            compute_actual_asr_step_cost("asr", "ASR", duration, &AsrPricingMode::LocalFree);
        assert_eq!(actual.estimated_duration_ms_min, None);
        assert_eq!(actual.estimated_duration_ms_max, None);
        let empty = aggregate_task_cost(CostEstimateStage::Final, vec![actual], None);
        assert_eq!(empty.estimated_total_duration_ms_min, None);
        assert_eq!(empty.estimated_total_duration_ms_max, None);
    }
}
