use super::cost::{StepCostSummary, TaskCostSummary, TokenUsage};
use super::workflow::{NodeKind, WorkflowPreset, WorkflowSnapshot};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Lifecycle state of a subtitle generation task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    #[default]
    Pending,
    Running,
    Paused,
    AwaitingReview,
    Completed,
    Failed,
    Cancelled,
}

/// Lifecycle state of an individual pipeline node execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum NodeStatus {
    #[default]
    Pending,
    Running,
    Completed,
    Skipped,
    Failed,
    Cancelled,
    Invalidated,
}

/// Why a previously completed pipeline run is no longer reusable.
///
/// The variant distinguishes snapshot edits from global ASR routing drift, deleted local cache
/// artifacts, and incomplete prior runs so the UI can render the right recovery hint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum InvalidationReason {
    NodeConfigChanged,
    GlobalAsrChanged,
    TaskParamsChanged,
    TopologyChanged,
    CacheMissing,
    PreviousRunIncomplete,
}

/// Metadata for a single audio stream inside a media container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct AudioTrackInfo {
    /// 0-based index among audio streams (used for `-map 0:a:<index>`).
    pub index: usize,
    /// Container stream index reported by `ffprobe`.
    pub stream_index: usize,
    pub codec_name: String,
    pub language: Option<String>,
    pub title: Option<String>,
    pub channels: u32,
    pub sample_rate: u32,
}

/// `ffprobe` inspection result for an input video/audio file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct MediaProbe {
    pub path: String,
    pub format_name: String,
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub size_bytes: u64,
    pub video_codec: Option<String>,
    pub audio_tracks: Vec<AudioTrackInfo>,
}

/// Persisted execution telemetry and cost details for one pipeline step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct NodeRunRecord {
    pub task_id: String,
    pub node_id: String,
    pub node_name: String,
    pub node_kind: NodeKind,
    pub status: NodeStatus,
    pub model_used: Option<String>,
    pub backend_used: Option<String>,
    pub config_hash: Option<String>,
    pub duration_ms: u64,
    pub batches: u32,
    pub retries: u32,
    pub usage: Option<TokenUsage>,
    pub cost_summary: Option<StepCostSummary>,
    pub input_cache_path: Option<String>,
    pub output_cache_path: Option<String>,
    pub log_summary: Option<String>,
    pub sanitized_error: Option<String>,
    /// `true` when the local ASR node degraded from a GPU build to the CPU build.
    ///
    /// This is a **runtime-only notification marker**: it rides along on `NodeStatusEvent` so the
    /// UI can raise a one-off toast. It is intentionally not persisted to SQLite (no schema
    /// migration) and therefore reads back as `false` after an app restart. `#[serde(default)]`
    /// keeps historical rows and JSON fixtures deserializing.
    #[serde(default)]
    pub gpu_fallback_to_cpu: bool,
    /// ASR routing provenance (decision, engine, forwarded language, Pre-LID samples).
    #[serde(default)]
    pub asr_trace: Option<AsrRouteTrace>,
    /// RFC 3339 timestamp captured when the node started running (`None` for historical rows).
    #[serde(default)]
    pub started_at: Option<String>,
    pub updated_at: String,
}

/// One probe window evaluated by the AUTO 3-point language detector.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct PreLidSample {
    /// Human-readable position label (`middle`, `15%`, `50%`, `80%`).
    pub position_label: String,
    pub start_ms: u64,
    pub end_ms: u64,
    /// Language code reported by `whisper-cli -dl`.
    pub detected_lang: String,
    pub probability: f32,
    /// Loudness of the used window in dBFS; silence windows slide before probing.
    pub rms_dbfs: f32,
    /// `true` when the window had to slide to escape a silent gap.
    pub shifted: bool,
}

/// Why the runner picked the engine it did for one ASR step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum AsrRouteDecision {
    /// A `PipelineNode::asr_config` override decided (never silently degraded).
    NodeOverride,
    /// An explicit or AUTO-detected language hit an enabled route.
    LanguageRoute,
    /// AUTO detection produced `Mixed` / `Uncertain`: fall back to the fallback model.
    MixedFallback,
    /// A route matched but its target was unusable, so the fallback model took over.
    DegradedFallback,
    /// No route applied; the mandatory fallback model ran.
    DefaultFallback,
}

/// Persisted ASR routing provenance attached to a node run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct AsrRouteTrace {
    pub decision: AsrRouteDecision,
    pub resolved_model_ref: Option<String>,
    /// Friendly engine label (`whisper.cpp (medium)` / `Groq whisper-large-v3`).
    pub engine_display: String,
    /// Local binary/index path or cloud endpoint URL.
    pub engine_path: String,
    /// Language argument forwarded to the engine (`None` means AUTO).
    pub lang_param: Option<String>,
    pub pre_lid_summary: String,
    pub degraded_reason: Option<String>,
    #[serde(default)]
    pub samples: Vec<PreLidSample>,
}

/// Batch grouping metadata for tasks created together.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct BatchRecord {
    pub id: String,
    pub name: String,
    pub task_ids: Vec<String>,
    pub created_at: String,
}

impl BatchRecord {
    /// Creates a new batch record with a generated UUID v4 identifier.
    pub fn new(name: impl Into<String>, task_ids: Vec<String>) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.into(),
            task_ids,
            created_at: Utc::now().to_rfc3339(),
        }
    }
}

/// Persisted subtitle task record holding an isolated `WorkflowSnapshot`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct TaskRecord {
    pub id: String,
    pub batch_id: Option<String>,
    pub title: String,
    pub source_media_path: String,
    pub media_probe: Option<MediaProbe>,
    pub selected_audio_track: usize,
    pub source_language: Option<String>,
    pub target_language: String,
    pub global_context: Option<String>,
    pub workflow_snapshot: WorkflowSnapshot,
    pub style_template_id: Option<String>,
    pub status: TaskStatus,
    pub cost_summary: Option<TaskCostSummary>,
    pub error_summary: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl TaskRecord {
    /// Creates a new task record by deep-cloning `preset` into an isolated snapshot.
    pub fn new_from_preset(
        id: impl Into<String>,
        source_media_path: impl Into<String>,
        preset: &WorkflowPreset,
    ) -> Self {
        let path_str = source_media_path.into();
        let title = Path::new(&path_str)
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .unwrap_or(&path_str)
            .to_string();
        let now = Utc::now().to_rfc3339();
        Self {
            id: id.into(),
            batch_id: None,
            title,
            source_media_path: path_str,
            media_probe: None,
            selected_audio_track: 0,
            source_language: None,
            target_language: "zh-CN".to_string(),
            global_context: None,
            workflow_snapshot: preset.to_snapshot(),
            style_template_id: None,
            status: TaskStatus::Pending,
            cost_summary: None,
            error_summary: None,
            created_at: now.clone(),
            updated_at: now,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_record_new_from_preset_isolates_workflow_snapshot() {
        let mut preset = WorkflowPreset::builtin_presets()[1].clone();
        let task = TaskRecord::new_from_preset("t1", "D:/videos/demo.mp4", &preset);
        assert_eq!(task.title, "demo.mp4");
        assert_eq!(task.workflow_snapshot.nodes.len(), preset.nodes.len());

        preset.nodes.pop();
        assert_eq!(task.workflow_snapshot.nodes.len(), 5);
    }

    #[test]
    fn batch_record_new_generates_unique_id() {
        let b1 = BatchRecord::new("batch-1", vec!["t1".to_string(), "t2".to_string()]);
        let b2 = BatchRecord::new("batch-1", vec!["t1".to_string()]);
        assert_ne!(b1.id, b2.id);
        assert_eq!(b1.task_ids.len(), 2);
    }
}
