use super::provider::Currency;
use serde::{Deserialize, Serialize};

/// Token telemetry reported by or estimated for an LLM step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct TokenUsage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub cached_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
}

/// Pricing precision/availability state for a pipeline step.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum PriceState {
    EstimatedRange {
        min: f64,
        max: f64,
    },
    Actual,
    LocalFree,
    #[default]
    Unconfigured,
}

/// Cost estimation progression stage for a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum CostEstimateStage {
    #[default]
    PreRun,
    PostAsr,
    Final,
}

/// Per-node token, prompt-cache, and cost summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct StepCostSummary {
    pub node_id: String,
    pub node_name: String,
    pub price_state: PriceState,
    pub currency: Option<Currency>,
    pub estimated_tokens_min: Option<u64>,
    pub estimated_tokens_max: Option<u64>,
    pub usage: Option<TokenUsage>,
    pub actual_cost: Option<f64>,
    pub cache_hit_rate: Option<f64>,
    pub cache_savings: Option<f64>,
}

/// Aggregated cost figures in a single currency.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct CurrencyAmount {
    pub currency: Currency,
    pub estimated_min: f64,
    pub estimated_max: f64,
    pub actual_spent: f64,
    pub cache_savings: f64,
}

/// Full cost and token summary across all steps of one task.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct TaskCostSummary {
    pub stage: CostEstimateStage,
    pub steps: Vec<StepCostSummary>,
    pub total_usage: TokenUsage,
    pub overall_cache_hit_rate: Option<f64>,
    pub totals_by_currency: Vec<CurrencyAmount>,
    pub has_unconfigured_pricing: bool,
}

/// Aggregated cost summary across a batch of tasks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct BatchCostSummary {
    pub task_count: usize,
    pub total_usage: TokenUsage,
    pub overall_cache_hit_rate: Option<f64>,
    pub totals_by_currency: Vec<CurrencyAmount>,
    pub has_unconfigured_pricing: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn price_state_and_cost_summary_roundtrip_json() {
        let summary = StepCostSummary {
            node_id: "translate".to_string(),
            node_name: "Translate".to_string(),
            price_state: PriceState::EstimatedRange {
                min: 0.01,
                max: 0.03,
            },
            currency: Some(Currency::Usd),
            estimated_tokens_min: Some(1000),
            estimated_tokens_max: Some(3000),
            usage: None,
            actual_cost: None,
            cache_hit_rate: None,
            cache_savings: None,
        };
        let json = serde_json::to_string(&summary).unwrap();
        let decoded: StepCostSummary = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, summary);
    }
}
