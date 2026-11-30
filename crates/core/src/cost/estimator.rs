use crate::models::{
    AppSettings, AsrMode, AsrProviderConfig, BatchCostSummary, CostEstimateStage, Currency,
    CurrencyAmount, ExecutionStrategy, LlmNodeConfig, LlmProviderConfig, ModelPricing, NodeKind,
    PipelineNode, PriceState, StepCostSummary, SubtitleDocument, TaskCostSummary, TokenUsage,
    TransformIoMode, WorkflowSnapshot,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

const PRE_RUN_TOKENS_PER_MIN_MIN: f64 = 180.0;
const PRE_RUN_TOKENS_PER_MIN_MAX: f64 = 260.0;
const PRE_RUN_AVG_CUES_PER_MIN: f64 = 12.0;
const STATIC_SYSTEM_PREFIX_TOKENS: f64 = 350.0;
/// Smart split sends the word stream as one separator-delimited string, which costs the plain
/// transcript tokens plus roughly one separator token per word (~1.7x of the text token estimate
/// for both CJK and space-delimited scripts).
const SPLIT_STREAM_TOKEN_FACTOR: f64 = 1.7;
const SPLIT_WORDS_PER_BATCH: f64 = 600.0;
/// Average content tokens per produced subtitle line, used to size the break-only output.
const SPLIT_TOKENS_PER_LINE: f64 = 15.0;
/// `{"counts":[n,n,...]}` costs ~6-8 tokens per line including punctuation and spacing.
const SPLIT_LINE_JSON_TOKENS: f64 = 8.0;
const SPLIT_RETRY_FACTOR: f64 = 1.15;
const REFLECTION_MULTIPLIER: f64 = 2.2;
const THINKING_OUTPUT_MULTIPLIER: f64 = 1.25;
const TOKENS_PER_MILLION: f64 = 1_000_000.0;
const MS_PER_MINUTE: f64 = 60_000.0;
const MS_PER_HOUR: f64 = 3_600_000.0;
const CUE_JSON_OVERHEAD_TOKENS: u64 = 6;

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
    pub usd_to_cny_rate: Option<f64>,
}

impl PricingContext {
    /// Creates a new pricing context with the given ASR pricing mode.
    pub fn new(asr_pricing: AsrPricingMode) -> Self {
        Self {
            asr_pricing,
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

        let mut ctx = Self {
            asr_pricing: AsrPricingMode::from_config(settings.active_asr_mode, active_cloud_asr),
            usd_to_cny_rate: settings.usd_to_cny_rate,
            ..Self::default()
        };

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
    let mut steps = Vec::new();

    for node in snapshot.nodes.iter().filter(|n| n.enabled) {
        let step = match node.kind {
            NodeKind::ExtractAudio => local_free_step(&node.id, &node.name),
            NodeKind::Asr => estimate_asr_step(&node.id, &node.name, duration_ms, pricing_ctx),
            NodeKind::SmartSplit | NodeKind::LlmTransform => {
                let Some(cfg) = node.llm_config.as_ref() else {
                    steps.push(unconfigured_step(&node.id, &node.name));
                    continue;
                };
                estimate_llm_pre_run_step(node, cfg, duration_ms, pricing_ctx)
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
    let completed_by_id: HashMap<&str, &StepCostSummary> = completed_steps
        .iter()
        .map(|s| (s.node_id.as_str(), s))
        .collect();
    let mut seen_ids = HashSet::new();
    let mut steps = Vec::new();
    let inferred_duration_ms = doc.cues.iter().map(|c| c.end_ms).max().unwrap_or(0);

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
            NodeKind::ExtractAudio => local_free_step(&node.id, &node.name),
            NodeKind::Asr => {
                estimate_asr_step(&node.id, &node.name, inferred_duration_ms, pricing_ctx)
            }
            NodeKind::SmartSplit | NodeKind::LlmTransform => {
                let Some(cfg) = node.llm_config.as_ref() else {
                    steps.push(unconfigured_step(&node.id, &node.name));
                    continue;
                };
                estimate_llm_post_asr_step(node, cfg, doc, pricing_ctx)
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

    for step in &steps {
        if matches!(step.price_state, PriceState::Unconfigured) {
            has_unconfigured_pricing = true;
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
    pricing_ctx: &PricingContext,
) -> StepCostSummary {
    match pricing_ctx.asr_pricing {
        AsrPricingMode::LocalFree => local_free_step(step_id, step_name),
        AsrPricingMode::CloudPerHour {
            price_per_hour,
            currency,
        } => {
            let cost = compute_asr_cost(duration_ms, price_per_hour);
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
            }
        }
        AsrPricingMode::CloudUnconfigured => unconfigured_step(step_id, step_name),
    }
}

fn estimate_llm_pre_run_step(
    node: &PipelineNode,
    cfg: &LlmNodeConfig,
    duration_ms: u64,
    pricing_ctx: &PricingContext,
) -> StepCostSummary {
    if duration_ms == 0 {
        return estimate_llm_step_from_tokens(node, cfg, 0.0, 0.0, 0.0, 1.0, pricing_ctx);
    }

    let minutes = duration_ms as f64 / MS_PER_MINUTE;
    let content_min = minutes * PRE_RUN_TOKENS_PER_MIN_MIN;
    let content_max = minutes * PRE_RUN_TOKENS_PER_MIN_MAX;

    if matches!(node.kind, NodeKind::SmartSplit) {
        return estimate_smart_split_step(node, cfg, content_min, content_max, pricing_ctx);
    }

    let estimated_cues = (minutes * PRE_RUN_AVG_CUES_PER_MIN).max(1.0);
    let batch_size = cfg.batch_size.max(1) as f64;
    let batches = (estimated_cues / batch_size).ceil().max(1.0);
    let io_input_factor = match cfg.io_mode {
        TransformIoMode::BilingualToTarget => 1.5,
        TransformIoMode::SourceToSource | TransformIoMode::SourceToTarget => 1.0,
    };

    estimate_llm_step_from_tokens(
        node,
        cfg,
        content_min,
        content_max,
        batches,
        io_input_factor,
        pricing_ctx,
    )
}

fn estimate_llm_post_asr_step(
    node: &PipelineNode,
    cfg: &LlmNodeConfig,
    doc: &SubtitleDocument,
    pricing_ctx: &PricingContext,
) -> StepCostSummary {
    if doc.cues.is_empty() {
        return estimate_llm_step_from_tokens(node, cfg, 0.0, 0.0, 0.0, 1.0, pricing_ctx);
    }

    let base_tokens = estimate_document_content_tokens(doc, cfg.io_mode) as f64;
    let content_min = base_tokens * 0.9;
    let content_max = (base_tokens * 1.15).max(content_min);

    if matches!(node.kind, NodeKind::SmartSplit) {
        return estimate_smart_split_step(node, cfg, content_min, content_max, pricing_ctx);
    }

    let batches = doc.cues.len().div_ceil(cfg.batch_size.max(1) as usize) as f64;

    estimate_llm_step_from_tokens(
        node,
        cfg,
        content_min,
        content_max,
        batches,
        1.0,
        pricing_ctx,
    )
}

/// Estimates a smart split step: prompt carries the whole word stream plus one system prefix per
/// batch, while the completion only carries per-line break counts instead of the transcript text.
fn estimate_smart_split_step(
    node: &PipelineNode,
    cfg: &LlmNodeConfig,
    content_min: f64,
    content_max: f64,
    pricing_ctx: &PricingContext,
) -> StepCostSummary {
    let batches_min = (content_min / SPLIT_WORDS_PER_BATCH).ceil().max(1.0);
    let batches_max = (content_max / SPLIT_WORDS_PER_BATCH).ceil().max(1.0);
    let lines_min = (content_min / SPLIT_TOKENS_PER_LINE).ceil().max(1.0);
    let lines_max = (content_max / SPLIT_TOKENS_PER_LINE).ceil().max(1.0);

    let prompt_min = (content_min * SPLIT_STREAM_TOKEN_FACTOR
        + batches_min * STATIC_SYSTEM_PREFIX_TOKENS)
        * SPLIT_RETRY_FACTOR;
    let prompt_max = (content_max * SPLIT_STREAM_TOKEN_FACTOR
        + batches_max * STATIC_SYSTEM_PREFIX_TOKENS)
        * SPLIT_RETRY_FACTOR;
    let completion_min = lines_min * SPLIT_LINE_JSON_TOKENS;
    let completion_max = lines_max * SPLIT_LINE_JSON_TOKENS * SPLIT_RETRY_FACTOR;

    estimate_llm_step_from_volumes(
        node,
        cfg,
        prompt_min,
        prompt_max.max(prompt_min),
        completion_min,
        completion_max.max(completion_min),
        pricing_ctx,
    )
}

fn estimate_llm_step_from_tokens(
    node: &PipelineNode,
    cfg: &LlmNodeConfig,
    content_tokens_min: f64,
    content_tokens_max: f64,
    batches: f64,
    io_input_factor: f64,
    pricing_ctx: &PricingContext,
) -> StepCostSummary {
    let reflection_factor = match cfg.strategy {
        ExecutionStrategy::SinglePass => 1.0,
        ExecutionStrategy::TwoPassReflection => REFLECTION_MULTIPLIER,
    };
    let thinking_factor = if cfg.thinking_enabled {
        THINKING_OUTPUT_MULTIPLIER
    } else {
        1.0
    };

    let prefix_tokens = batches * STATIC_SYSTEM_PREFIX_TOKENS;
    let prompt_min = (content_tokens_min * io_input_factor + prefix_tokens) * reflection_factor;
    let prompt_max = (content_tokens_max * io_input_factor + prefix_tokens) * reflection_factor;
    let completion_min = content_tokens_min * thinking_factor * reflection_factor;
    let completion_max = content_tokens_max * thinking_factor * reflection_factor;

    estimate_llm_step_from_volumes(
        node,
        cfg,
        prompt_min,
        prompt_max,
        completion_min,
        completion_max,
        pricing_ctx,
    )
}

fn estimate_llm_step_from_volumes(
    node: &PipelineNode,
    cfg: &LlmNodeConfig,
    prompt_min: f64,
    prompt_max: f64,
    completion_min: f64,
    completion_max: f64,
    pricing_ctx: &PricingContext,
) -> StepCostSummary {
    let (pricing, is_local_free) =
        pricing_ctx.resolve_llm_pricing(cfg.model_override_id.as_deref());

    let est_tokens_min = (prompt_min + completion_min).round() as u64;
    let est_tokens_max = ((prompt_max + completion_max).round() as u64).max(est_tokens_min);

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
        };
    };

    let in_price = sanitize_non_negative(pricing.input_per_million);
    let out_price = sanitize_non_negative(pricing.output_per_million);
    let min_cost = sanitize_non_negative(
        (prompt_min * in_price + completion_min * out_price) / TOKENS_PER_MILLION,
    );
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
    }
}

fn estimate_document_content_tokens(doc: &SubtitleDocument, io_mode: TransformIoMode) -> u64 {
    let mut total = 0u64;
    for cue in &doc.cues {
        total = total
            .saturating_add(estimate_text_tokens(&cue.source_text))
            .saturating_add(CUE_JSON_OVERHEAD_TOKENS);
        if io_mode == TransformIoMode::BilingualToTarget {
            if let Some(target) = cue.target_text.as_deref() {
                total = total.saturating_add(estimate_text_tokens(target));
            }
        }
    }
    total
}

fn estimate_text_tokens(text: &str) -> u64 {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return 0;
    }
    let mut cjk_chars = 0usize;
    let mut other_chars = 0usize;
    for ch in trimmed.chars() {
        if ch >= '\u{2E80}' {
            cjk_chars += 1;
        } else {
            other_chars += 1;
        }
    }
    let estimate = (cjk_chars as f64) * 1.2 + (other_chars as f64) / 3.8;
    (estimate.ceil() as u64).max(1)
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
    }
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
    usd: Option<CurrencyAmount>,
    cny: Option<CurrencyAmount>,
}

impl CurrencyAccumulator {
    fn entry_mut(&mut self, currency: Currency) -> &mut CurrencyAmount {
        let slot = match currency {
            Currency::Usd => &mut self.usd,
            Currency::Cny => &mut self.cny,
        };
        slot.get_or_insert_with(|| CurrencyAmount {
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

    fn into_vec(self, usd_to_cny_rate: Option<f64>) -> Vec<CurrencyAmount> {
        let valid_rate = usd_to_cny_rate.filter(|r| r.is_finite() && *r > 0.0);
        if let Some(rate) = valid_rate {
            let mut combined: Option<CurrencyAmount> = self.cny;
            if let Some(usd) = self.usd {
                let converted = CurrencyAmount {
                    currency: Currency::Cny,
                    estimated_min: usd.estimated_min * rate,
                    estimated_max: usd.estimated_max * rate,
                    actual_spent: usd.actual_spent * rate,
                    cache_savings: usd.cache_savings * rate,
                };
                match &mut combined {
                    Some(cny) => {
                        cny.estimated_min += converted.estimated_min;
                        cny.estimated_max += converted.estimated_max;
                        cny.actual_spent += converted.actual_spent;
                        cny.cache_savings += converted.cache_savings;
                    }
                    None => combined = Some(converted),
                }
            }
            return combined.into_iter().collect();
        }

        let mut out = Vec::new();
        if let Some(usd) = self.usd {
            out.push(usd);
        }
        if let Some(cny) = self.cny {
            out.push(cny);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{LlmModelConfig, SubtitleCue};

    fn approx_eq(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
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
        assert!(approx_eq(c60.estimated_min / c10.estimated_min, 6.0, 0.05));
        assert!(approx_eq(c60.estimated_max / c10.estimated_max, 6.0, 0.05));

        // Toggling off proofread node reduces total estimate
        let mut wf_disabled = wf.clone();
        wf_disabled.nodes[2].enabled = false;
        let est_disabled = estimate_pre_run(10 * 60_000, &wf_disabled, &ctx);
        assert!(est_disabled.totals_by_currency[0].estimated_min < c10.estimated_min);
        assert!(est_disabled.totals_by_currency[0].estimated_max < c10.estimated_max);

        // TwoPassReflection produces ~2.2x cost/tokens compared to SinglePass for the same node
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
        assert!(approx_eq(r_tok_min / s_tok_min, 2.2, 0.05));

        let s_cost = &single_est.totals_by_currency[0];
        let r_cost = &reflect_est.totals_by_currency[0];
        assert!(approx_eq(
            r_cost.estimated_min / s_cost.estimated_min,
            2.2,
            0.05
        ));
        assert!(approx_eq(
            r_cost.estimated_max / s_cost.estimated_max,
            2.2,
            0.05
        ));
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
        let doc = cjk_doc(200, 60);
        let content = estimate_document_content_tokens(&doc, TransformIoMode::SourceToSource) as f64;

        let split_wf = WorkflowSnapshot::with_nodes(vec![PipelineNode::smart_split_default()]);
        let split_est = refine_post_asr(&doc, &split_wf, &[], &ctx);
        let split_cost = match split_est.steps[0].price_state {
            PriceState::EstimatedRange { min, .. } => min,
            other => panic!("expected EstimatedRange, got {other:?}"),
        };

        // Pin the shape: stream-sized prompt plus per-line break counts, not a full text echo.
        let batches = (content * 0.9 / SPLIT_WORDS_PER_BATCH).ceil().max(1.0);
        let prompt_min = (content * 0.9 * SPLIT_STREAM_TOKEN_FACTOR
            + batches * STATIC_SYSTEM_PREFIX_TOKENS)
            * SPLIT_RETRY_FACTOR;
        let completion_min = (content * 0.9 / SPLIT_TOKENS_PER_LINE).ceil().max(1.0)
            * SPLIT_LINE_JSON_TOKENS;
        let expected_min = (prompt_min + completion_min * pricing.output_per_million)
            / TOKENS_PER_MILLION;
        assert!(
            approx_eq(split_cost, expected_min, 1e-9),
            "split estimate drifted from the break-only model: {split_cost} vs {expected_min}"
        );

        // Echoing the transcript back (the previous protocol) would cost far more.
        let legacy_prompt = content * 0.9 * 4.2 + 2450.0;
        let legacy_cost =
            (legacy_prompt + completion_min * 10.0 * pricing.output_per_million) / TOKENS_PER_MILLION;
        assert!(split_cost < legacy_cost * 0.6);

        // And it must no longer be the priciest node next to a translation over the same text.
        let translate_wf = WorkflowSnapshot::with_nodes(vec![PipelineNode::default_translate()]);
        let translate_est = refine_post_asr(&doc, &translate_wf, &[], &ctx);
        let translate_cost = match translate_est.steps[0].price_state {
            PriceState::EstimatedRange { min, .. } => min,
            other => panic!("expected EstimatedRange, got {other:?}"),
        };
        assert!(
            split_cost < translate_cost,
            "smart split ({split_cost}) should be cheaper than translate ({translate_cost})"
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
}
