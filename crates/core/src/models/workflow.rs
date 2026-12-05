use crate::error::{CoreError, CoreResult};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Discriminator for linear pipeline steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    ExtractAudio,
    Asr,
    SmartSplit,
    LlmTransform,
}

/// Read/write column semantics for an LLM subtitle step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum TransformIoMode {
    SourceToSource,
    SourceToTarget,
    BilingualToTarget,
}

/// Execution strategy for LLM transform nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum ExecutionStrategy {
    #[default]
    SinglePass,
    TwoPassReflection,
}

/// Cue count per LLM request used by the built-in transform presets. Larger batches halve the
/// number of repeated system prefixes and `prev` context payloads while long batches are still
/// capped by the token-budget windower.
pub(crate) const DEFAULT_BATCH_SIZE: u32 = 40;
/// `batch_size` that shipped with schema v1; the v1 -> v2 migration upgrades exactly this value.
pub(crate) const LEGACY_DEFAULT_BATCH_SIZE: u32 = 20;

/// Configuration for `SmartSplit` and `LlmTransform` pipeline nodes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct LlmNodeConfig {
    pub io_mode: TransformIoMode,
    pub strategy: ExecutionStrategy,
    pub prompt_template: String,
    pub model_override_id: Option<String>,
    pub temperature: f32,
    pub batch_size: u32,
    pub concurrency: u32,
    pub max_line_chars: Option<u32>,
    pub thinking_enabled: bool,
}

impl Default for LlmNodeConfig {
    fn default() -> Self {
        Self {
            io_mode: TransformIoMode::SourceToTarget,
            strategy: ExecutionStrategy::SinglePass,
            prompt_template: String::new(),
            model_override_id: None,
            temperature: 0.3,
            batch_size: DEFAULT_BATCH_SIZE,
            concurrency: 3,
            max_line_chars: None,
            thinking_enabled: false,
        }
    }
}

/// A single linear step in a workflow preset or task snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct PipelineNode {
    pub id: String,
    pub name: String,
    pub i18n_key: Option<String>,
    pub kind: NodeKind,
    pub enabled: bool,
    pub llm_config: Option<LlmNodeConfig>,
}

impl PipelineNode {
    /// Fixed audio extraction step.
    pub fn extract_audio_default() -> Self {
        Self {
            id: "extract_audio".to_string(),
            name: "Extract Audio".to_string(),
            i18n_key: Some("workflow.node.extract_audio".to_string()),
            kind: NodeKind::ExtractAudio,
            enabled: true,
            llm_config: None,
        }
    }

    /// Fixed ASR transcription step.
    pub fn asr_default() -> Self {
        Self {
            id: "asr".to_string(),
            name: "Speech Recognition".to_string(),
            i18n_key: Some("workflow.node.asr".to_string()),
            kind: NodeKind::Asr,
            enabled: true,
            llm_config: None,
        }
    }

    /// Built-in semantic re-segmentation node using word timestamps (non-thinking, low temp).
    pub fn smart_split_default() -> Self {
        Self {
            id: "smart_split".to_string(),
            name: "Smart Split".to_string(),
            i18n_key: Some("workflow.node.smart_split".to_string()),
            kind: NodeKind::SmartSplit,
            enabled: true,
            llm_config: Some(LlmNodeConfig {
                io_mode: TransformIoMode::SourceToSource,
                strategy: ExecutionStrategy::SinglePass,
                prompt_template: "Split long transcripts into natural, readable subtitle segments along punctuation and semantic boundaries without altering words. {{context}}".to_string(),
                model_override_id: None,
                temperature: 0.1,
                batch_size: 30,
                concurrency: 3,
                max_line_chars: Some(42),
                thinking_enabled: false,
            }),
        }
    }

    /// Default source-text proofreading/denoising node (non-thinking, low temperature).
    pub fn default_proofread() -> Self {
        Self {
            id: "proofread_source".to_string(),
            name: "Source Proofread".to_string(),
            i18n_key: Some("workflow.node.proofread".to_string()),
            kind: NodeKind::LlmTransform,
            enabled: true,
            llm_config: Some(LlmNodeConfig {
                io_mode: TransformIoMode::SourceToSource,
                strategy: ExecutionStrategy::SinglePass,
                prompt_template: "Fix ASR typos, punctuation and capitalization in the source subtitles; keep the exact cue meaning and the original language, and correct real-word homophones that are clearly wrong in context. {{context}}".to_string(),
                model_override_id: None,
                temperature: 0.1,
                batch_size: DEFAULT_BATCH_SIZE,
                concurrency: 3,
                max_line_chars: None,
                thinking_enabled: false,
            }),
        }
    }

    /// Default single-pass subtitle translation node (non-thinking).
    pub fn default_translate() -> Self {
        Self {
            id: "translate".to_string(),
            name: "Translate".to_string(),
            i18n_key: Some("workflow.node.translate".to_string()),
            kind: NodeKind::LlmTransform,
            enabled: true,
            llm_config: Some(LlmNodeConfig {
                io_mode: TransformIoMode::SourceToTarget,
                strategy: ExecutionStrategy::SinglePass,
                prompt_template: "Translate each subtitle cue concisely and naturally into {{target_language}}. {{context}}".to_string(),
                model_override_id: None,
                temperature: 0.3,
                batch_size: DEFAULT_BATCH_SIZE,
                concurrency: 3,
                max_line_chars: None,
                thinking_enabled: false,
            }),
        }
    }

    /// Two-pass reflection translation node (draft -> critique -> refine).
    pub fn default_reflection_translate() -> Self {
        Self {
            id: "reflection_translate".to_string(),
            name: "Reflection Translate".to_string(),
            i18n_key: Some("workflow.node.reflection_translate".to_string()),
            kind: NodeKind::LlmTransform,
            enabled: true,
            llm_config: Some(LlmNodeConfig {
                io_mode: TransformIoMode::SourceToTarget,
                strategy: ExecutionStrategy::TwoPassReflection,
                prompt_template: "Translate each subtitle cue into {{target_language}} with faithful terminology, then critique and polish phrasing for natural subtitle readability. {{context}}".to_string(),
                model_override_id: None,
                temperature: 0.3,
                batch_size: DEFAULT_BATCH_SIZE,
                concurrency: 3,
                max_line_chars: None,
                thinking_enabled: false,
            }),
        }
    }

    /// Helper to construct a custom 1-to-1 LLM transform node with safe defaults.
    pub fn llm_transform(name: impl Into<String>, io_mode: TransformIoMode) -> Self {
        let name_str = name.into();
        let slug = name_str
            .to_ascii_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect::<String>();
        let temperature = match io_mode {
            TransformIoMode::SourceToSource => 0.1,
            TransformIoMode::SourceToTarget | TransformIoMode::BilingualToTarget => 0.3,
        };
        Self {
            id: if slug.is_empty() {
                "custom_llm".to_string()
            } else {
                slug
            },
            name: name_str,
            i18n_key: None,
            kind: NodeKind::LlmTransform,
            enabled: true,
            llm_config: Some(LlmNodeConfig {
                io_mode,
                temperature,
                ..LlmNodeConfig::default()
            }),
        }
    }

    /// Returns a shared reference to the LLM node config if this node uses an LLM.
    pub fn llm_config(&self) -> Option<&LlmNodeConfig> {
        self.llm_config.as_ref()
    }

    /// Returns a mutable reference to the LLM node config if this node uses an LLM.
    pub fn llm_config_mut(&mut self) -> Option<&mut LlmNodeConfig> {
        self.llm_config.as_mut()
    }
}

/// Task-local immutable/isolated snapshot of the linear workflow pipeline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct WorkflowSnapshot {
    pub preset_id: Option<String>,
    pub preset_name: Option<String>,
    pub nodes: Vec<PipelineNode>,
}

impl WorkflowSnapshot {
    /// Creates an ad-hoc workflow snapshot from an explicit node list.
    pub fn with_nodes(nodes: Vec<PipelineNode>) -> Self {
        Self {
            preset_id: None,
            preset_name: None,
            nodes,
        }
    }

    /// Validates structural invariants required by the linear execution engine.
    pub fn validate(&self) -> CoreResult<()> {
        if self.nodes.is_empty() {
            return Err(CoreError::InvalidWorkflow(
                "workflow must contain at least one node".to_string(),
            ));
        }

        let mut seen_ids = HashSet::new();
        let mut seen_asr = false;
        let mut seen_smart_split = false;
        let mut seen_llm_transform = false;
        let mut extract_count = 0usize;
        let mut asr_count = 0usize;
        let mut smart_split_count = 0usize;

        for node in &self.nodes {
            if node.id.trim().is_empty() {
                return Err(CoreError::InvalidWorkflow(
                    "pipeline node id cannot be empty".to_string(),
                ));
            }
            if !seen_ids.insert(node.id.as_str()) {
                return Err(CoreError::InvalidWorkflow(format!(
                    "duplicate pipeline node id: {}",
                    node.id
                )));
            }

            match node.kind {
                NodeKind::ExtractAudio => {
                    extract_count += 1;
                    if extract_count > 1 || seen_asr || seen_smart_split || seen_llm_transform {
                        return Err(CoreError::InvalidWorkflow(
                            "extract_audio must appear once before asr and LLM steps".to_string(),
                        ));
                    }
                    if node.llm_config.is_some() {
                        return Err(CoreError::InvalidWorkflow(
                            "extract_audio must not carry llm_config".to_string(),
                        ));
                    }
                }
                NodeKind::Asr => {
                    asr_count += 1;
                    seen_asr = true;
                    if asr_count > 1 || seen_smart_split || seen_llm_transform {
                        return Err(CoreError::InvalidWorkflow(
                            "asr must appear once before smart_split and llm_transform steps"
                                .to_string(),
                        ));
                    }
                    if node.llm_config.is_some() {
                        return Err(CoreError::InvalidWorkflow(
                            "asr must not carry llm_config".to_string(),
                        ));
                    }
                }
                NodeKind::SmartSplit => {
                    smart_split_count += 1;
                    if smart_split_count > 1 {
                        return Err(CoreError::InvalidWorkflow(
                            "workflow can contain at most one smart_split node".to_string(),
                        ));
                    }
                    if seen_llm_transform {
                        return Err(CoreError::InvalidWorkflow(
                            "smart_split must be placed before all llm_transform nodes".to_string(),
                        ));
                    }
                    let Some(cfg) = node.llm_config.as_ref() else {
                        return Err(CoreError::InvalidWorkflow(
                            "smart_split node requires llm_config".to_string(),
                        ));
                    };
                    validate_llm_node_config(&node.id, cfg)?;
                    seen_smart_split = true;
                }
                NodeKind::LlmTransform => {
                    let Some(cfg) = node.llm_config.as_ref() else {
                        return Err(CoreError::InvalidWorkflow(format!(
                            "llm_transform node '{}' requires llm_config",
                            node.id
                        )));
                    };
                    validate_llm_node_config(&node.id, cfg)?;
                    seen_llm_transform = true;
                }
            }
        }

        Ok(())
    }
}

fn validate_llm_node_config(node_id: &str, cfg: &LlmNodeConfig) -> CoreResult<()> {
    if cfg.batch_size < 1 {
        return Err(CoreError::InvalidWorkflow(format!(
            "llm node '{node_id}' batch_size must be >= 1"
        )));
    }
    if cfg.concurrency < 1 {
        return Err(CoreError::InvalidWorkflow(format!(
            "llm node '{node_id}' concurrency must be >= 1"
        )));
    }
    if !cfg.temperature.is_finite() || !(0.0..=2.0).contains(&cfg.temperature) {
        return Err(CoreError::InvalidWorkflow(format!(
            "llm node '{node_id}' temperature must be finite and within 0.0..=2.0"
        )));
    }
    if cfg.max_line_chars == Some(0) {
        return Err(CoreError::InvalidWorkflow(format!(
            "llm node '{node_id}' max_line_chars must be >= 1 when set"
        )));
    }
    Ok(())
}

/// Reusable global workflow template managed in the sidebar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct WorkflowPreset {
    pub id: String,
    pub name: String,
    pub i18n_key: Option<String>,
    pub description: Option<String>,
    pub is_builtin: bool,
    pub nodes: Vec<PipelineNode>,
    pub created_at: String,
}

impl WorkflowPreset {
    /// Returns the 3 built-in workflow templates:
    /// 1. `极速直译` (`preset-fast`)
    /// 2. `默认精翻` (`preset-default`)
    /// 3. `高质量反思精翻` (`preset-reflection`)
    pub fn builtin_presets() -> Vec<Self> {
        let builtin_ts = "2026-01-01T00:00:00Z".to_string();
        vec![
            Self {
                id: "preset-fast".to_string(),
                name: "极速直译".to_string(),
                i18n_key: Some("workflow.preset.fast".to_string()),
                description: Some(
                    "Extract audio, transcribe, and translate directly in a single pass."
                        .to_string(),
                ),
                is_builtin: true,
                nodes: vec![
                    PipelineNode::extract_audio_default(),
                    PipelineNode::asr_default(),
                    PipelineNode::default_translate(),
                ],
                created_at: builtin_ts.clone(),
            },
            Self {
                id: "preset-default".to_string(),
                name: "默认精翻".to_string(),
                i18n_key: Some("workflow.preset.default".to_string()),
                description: Some(
                    "Smart split + source proofreading + single-pass translation.".to_string(),
                ),
                is_builtin: true,
                nodes: vec![
                    PipelineNode::extract_audio_default(),
                    PipelineNode::asr_default(),
                    PipelineNode::smart_split_default(),
                    PipelineNode::default_proofread(),
                    PipelineNode::default_translate(),
                ],
                created_at: builtin_ts.clone(),
            },
            Self {
                id: "preset-reflection".to_string(),
                name: "高质量反思精翻".to_string(),
                i18n_key: Some("workflow.preset.reflection".to_string()),
                description: Some(
                    "Smart split + source proofreading + two-pass reflection translation."
                        .to_string(),
                ),
                is_builtin: true,
                nodes: vec![
                    PipelineNode::extract_audio_default(),
                    PipelineNode::asr_default(),
                    PipelineNode::smart_split_default(),
                    PipelineNode::default_proofread(),
                    PipelineNode::default_reflection_translate(),
                ],
                created_at: builtin_ts,
            },
        ]
    }

    /// Deep-copies this preset into an isolated task workflow snapshot.
    pub fn to_snapshot(&self) -> WorkflowSnapshot {
        WorkflowSnapshot {
            preset_id: Some(self.id.clone()),
            preset_name: Some(self.name.clone()),
            nodes: self.nodes.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::CoreError;

    #[test]
    fn smart_split_after_llm_transform_is_rejected() {
        let wf = WorkflowSnapshot::with_nodes(vec![
            PipelineNode::llm_transform("translate", TransformIoMode::SourceToTarget),
            PipelineNode::smart_split_default(),
        ]);
        assert!(matches!(wf.validate(), Err(CoreError::InvalidWorkflow(_))));
    }

    #[test]
    fn default_llm_node_disables_thinking_mode_and_uses_low_temp_for_proofread() {
        let split = PipelineNode::smart_split_default();
        let proofread = PipelineNode::default_proofread();
        let translate = PipelineNode::default_translate();
        assert!(!split.llm_config().unwrap().thinking_enabled);
        assert!(!proofread.llm_config().unwrap().thinking_enabled);
        assert!(!translate.llm_config().unwrap().thinking_enabled);
        assert!(proofread.llm_config().unwrap().temperature <= 0.2);
    }

    #[test]
    fn builtin_presets_include_fast_default_and_reflection_and_validate_cleanly() {
        let presets = WorkflowPreset::builtin_presets();
        assert_eq!(presets.len(), 3);
        for p in presets {
            assert!(p.to_snapshot().validate().is_ok());
        }
    }

    #[test]
    fn workflow_validation_rejects_empty_and_duplicate_ids() {
        let empty = WorkflowSnapshot::with_nodes(vec![]);
        assert!(matches!(
            empty.validate(),
            Err(CoreError::InvalidWorkflow(_))
        ));

        let dup = WorkflowSnapshot::with_nodes(vec![
            PipelineNode::llm_transform("step", TransformIoMode::SourceToSource),
            PipelineNode::llm_transform("step", TransformIoMode::SourceToTarget),
        ]);
        assert!(matches!(dup.validate(), Err(CoreError::InvalidWorkflow(_))));
    }

    #[test]
    fn workflow_validation_enforces_llm_node_config_bounds() {
        let mut zero_batch = PipelineNode::default_translate();
        zero_batch.llm_config_mut().unwrap().batch_size = 0;
        assert!(matches!(
            WorkflowSnapshot::with_nodes(vec![zero_batch]).validate(),
            Err(CoreError::InvalidWorkflow(_))
        ));

        let mut zero_concurrency = PipelineNode::default_translate();
        zero_concurrency.llm_config_mut().unwrap().concurrency = 0;
        assert!(matches!(
            WorkflowSnapshot::with_nodes(vec![zero_concurrency]).validate(),
            Err(CoreError::InvalidWorkflow(_))
        ));

        let mut zero_max_chars = PipelineNode::smart_split_default();
        zero_max_chars.llm_config_mut().unwrap().max_line_chars = Some(0);
        assert!(matches!(
            WorkflowSnapshot::with_nodes(vec![zero_max_chars]).validate(),
            Err(CoreError::InvalidWorkflow(_))
        ));

        for bad_temp in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.01, 2.01] {
            let mut node = PipelineNode::default_translate();
            node.llm_config_mut().unwrap().temperature = bad_temp;
            assert!(
                matches!(
                    WorkflowSnapshot::with_nodes(vec![node]).validate(),
                    Err(CoreError::InvalidWorkflow(_))
                ),
                "expected temperature {bad_temp:?} to be rejected"
            );
        }

        for good_temp in [0.0, 1.0, 2.0] {
            let mut node = PipelineNode::default_translate();
            let cfg = node.llm_config_mut().unwrap();
            cfg.temperature = good_temp;
            cfg.batch_size = 1;
            cfg.concurrency = 1;
            cfg.max_line_chars = Some(1);
            assert!(WorkflowSnapshot::with_nodes(vec![node]).validate().is_ok());
        }
    }
}
