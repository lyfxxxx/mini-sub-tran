use mini_sub_core::{
    CoreError, CoreErrorPayload, HardwareEncoder, NodeRunRecord, NodeStatus, PipelineEvent,
    TaskCostSummary, TaskStatus, TokenUsage,
};
use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use tauri_specta::Event as _;

/// Task-level status & review-readiness notification emitted to the frontend.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, tauri_specta::Event)]
pub struct TaskProgressEvent {
    pub task_id: String,
    pub status: TaskStatus,
    pub awaiting_review: bool,
}

/// Step-level execution status, progress ratio, run telemetry, and sanitized error notification.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, tauri_specta::Event)]
pub struct NodeStatusEvent {
    pub task_id: String,
    pub node_id: String,
    pub step_index: Option<usize>,
    pub status: NodeStatus,
    pub progress: Option<f32>,
    pub completed_batches: Option<u32>,
    pub total_batches: Option<u32>,
    pub partial_usage: Option<TokenUsage>,
    pub record: Option<NodeRunRecord>,
    pub error: Option<CoreErrorPayload>,
}

/// Updated task cost and token telemetry notification emitted at pre-run, post-ASR, and completion.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, tauri_specta::Event)]
pub struct CostUpdatedEvent {
    pub task_id: String,
    pub cost_summary: TaskCostSummary,
}

/// Subtitle export / video synthesis job progress, completion, or failure notification.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, tauri_specta::Event)]
pub struct ExportProgressEvent {
    pub job_id: String,
    pub task_id: String,
    pub progress: f32,
    pub encoder: Option<HardwareEncoder>,
    pub completed: bool,
    pub output_path: Option<String>,
    pub error: Option<CoreErrorPayload>,
}

/// Lifecycle stage of a resumable asset download.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum DownloadPhase {
    Downloading,
    Verifying,
    Extracting,
    Completed,
    Paused,
    Cancelled,
    Failed,
}

/// Resumable asset download progress notification.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, tauri_specta::Event)]
pub struct DownloadProgressEvent {
    pub asset_id: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub completed: bool,
    pub phase: DownloadPhase,
    pub error: Option<CoreErrorPayload>,
}

/// Maps a core [`PipelineEvent`] onto the corresponding `tauri-specta` event on `app`.
pub fn forward_pipeline_event(app: &AppHandle, event: PipelineEvent) {
    match event {
        PipelineEvent::TaskStatusChanged { task_id, status } => {
            let _ = TaskProgressEvent {
                task_id,
                status,
                awaiting_review: status == TaskStatus::AwaitingReview,
            }
            .emit(app);
        }
        PipelineEvent::TaskAwaitingReview { task_id } => {
            let _ = TaskProgressEvent {
                task_id,
                status: TaskStatus::AwaitingReview,
                awaiting_review: true,
            }
            .emit(app);
        }
        PipelineEvent::NodeStarted {
            task_id,
            node_id,
            step_index,
        } => {
            let _ = NodeStatusEvent {
                task_id,
                node_id,
                step_index: Some(step_index),
                status: NodeStatus::Running,
                progress: Some(0.0),
                completed_batches: None,
                total_batches: None,
                partial_usage: None,
                record: None,
                error: None,
            }
            .emit(app);
        }
        PipelineEvent::NodeProgress {
            task_id,
            node_id,
            progress,
            completed_batches,
            total_batches,
            partial_usage,
        } => {
            let _ = NodeStatusEvent {
                task_id,
                node_id,
                step_index: None,
                status: NodeStatus::Running,
                progress: Some(progress),
                completed_batches,
                total_batches,
                partial_usage,
                record: None,
                error: None,
            }
            .emit(app);
        }
        PipelineEvent::NodeCompleted {
            task_id,
            node_id,
            record,
        } => {
            let status = record.status;
            let _ = NodeStatusEvent {
                task_id,
                node_id,
                step_index: None,
                status,
                progress: Some(1.0),
                completed_batches: None,
                total_batches: None,
                partial_usage: None,
                record: Some(record),
                error: None,
            }
            .emit(app);
        }
        PipelineEvent::NodeFailed {
            task_id,
            node_id,
            error,
        } => {
            let status = if error == CoreError::Cancelled {
                NodeStatus::Cancelled
            } else {
                NodeStatus::Failed
            };
            let _ = NodeStatusEvent {
                task_id,
                node_id,
                step_index: None,
                status,
                progress: None,
                completed_batches: None,
                total_batches: None,
                partial_usage: None,
                record: None,
                error: Some(error.to_payload()),
            }
            .emit(app);
        }
        PipelineEvent::CostUpdated {
            task_id,
            cost_summary,
        } => {
            let _ = CostUpdatedEvent {
                task_id,
                cost_summary,
            }
            .emit(app);
        }
        PipelineEvent::ExportProgress {
            job_id,
            task_id,
            progress,
            encoder,
        } => {
            let _ = ExportProgressEvent {
                job_id,
                task_id,
                progress,
                encoder,
                completed: false,
                output_path: None,
                error: None,
            }
            .emit(app);
        }
        PipelineEvent::ExportCompleted {
            job_id,
            task_id,
            output_path,
        } => {
            let _ = ExportProgressEvent {
                job_id,
                task_id,
                progress: 1.0,
                encoder: None,
                completed: true,
                output_path: Some(output_path.to_string_lossy().into_owned()),
                error: None,
            }
            .emit(app);
        }
        PipelineEvent::ExportFailed {
            job_id,
            task_id,
            error,
        } => {
            let _ = ExportProgressEvent {
                job_id,
                task_id,
                progress: 0.0,
                encoder: None,
                completed: false,
                output_path: None,
                error: Some(error.to_payload()),
            }
            .emit(app);
        }
    }
}
