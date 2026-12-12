use super::{clean_opt_str, clean_source_lang, load_task_or_err, to_payload};
use crate::state::AppState;
use chrono::Utc;
use mini_sub_core::{
    estimate_pre_run_with_context, probe_media, resolve_ffprobe_bin_opt, BatchRecord, CoreError,
    CoreErrorPayload, EstimateContext, MediaProbe, NodeRunRecord, PricingContext, StepDetailView,
    TaskCostSummary, TaskHistoryItem, TaskRecord, TaskStatus, WorkflowSnapshot,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tauri::State;

/// Input descriptor for creating one subtitle task.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct CreateTaskRequest {
    pub source_media_path: String,
    pub media_probe: Option<MediaProbe>,
    pub selected_audio_track: usize,
    pub source_language: Option<String>,
    pub target_language: String,
    pub global_context: Option<String>,
    pub workflow_snapshot: WorkflowSnapshot,
    pub style_template_id: Option<String>,
    pub title: Option<String>,
}

/// Response returned after creating one or more tasks (and optional batch group).
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct CreateTasksResponse {
    pub batch_id: Option<String>,
    pub task_ids: Vec<String>,
    pub tasks: Vec<TaskRecord>,
}

/// Full task detail payload for the single-task workspace view.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct TaskDetailDto {
    pub task: TaskRecord,
    pub node_runs: Vec<NodeRunRecord>,
    pub has_manual_proofread_edits: bool,
    pub invalidated_from: Option<usize>,
}

/// Editable task snapshot and execution parameters payload.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct UpdateTaskSnapshotRequest {
    pub task_id: String,
    pub workflow_snapshot: WorkflowSnapshot,
    pub source_language: Option<String>,
    pub target_language: Option<String>,
    pub global_context: Option<String>,
    pub selected_audio_track: Option<usize>,
    pub style_template_id: Option<String>,
}

/// Probes one or more local media files with `ffprobe`, rejecting DRM/encrypted or audio-less files.
#[tauri::command]
#[specta::specta]
pub async fn probe_files(
    state: State<'_, AppState>,
    paths: Vec<String>,
) -> Result<Vec<MediaProbe>, CoreErrorPayload> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let settings = state.db.load_settings().map_err(to_payload)?;
    let ffprobe_bin =
        resolve_ffprobe_bin_opt(&settings).unwrap_or_else(|| PathBuf::from("ffprobe_missing"));

    let mut probes = Vec::with_capacity(paths.len());
    for raw_path in paths {
        let probe = probe_media(&ffprobe_bin, Path::new(&raw_path))
            .await
            .map_err(to_payload)?;
        probes.push(probe);
    }
    Ok(probes)
}

/// Computes Stage-1 pre-run token and currency cost estimates from duration and workflow snapshot.
#[tauri::command]
#[specta::specta]
pub async fn estimate_task_cost(
    state: State<'_, AppState>,
    duration_ms: u64,
    snapshot: WorkflowSnapshot,
    source_language: Option<String>,
) -> Result<TaskCostSummary, CoreErrorPayload> {
    snapshot.validate().map_err(to_payload)?;
    let settings = state.db.load_settings().map_err(to_payload)?;
    let llm_providers = state.db.list_llm_providers().map_err(to_payload)?;
    let asr_providers = state.db.list_asr_providers().map_err(to_payload)?;
    let pricing_ctx =
        PricingContext::from_settings_and_providers(&settings, &llm_providers, &asr_providers);
    // The source language scopes the ASR estimate: an explicit language may hit a routed (possibly
    // paid) provider, while AUTO is priced against the mandatory fallback model.
    let source_language = source_language
        .map(|lang| lang.trim().to_string())
        .filter(|lang| !lang.is_empty() && !lang.eq_ignore_ascii_case("auto"));
    let est_ctx = EstimateContext::new(
        source_language,
        Some(settings.default_target_language.clone()),
        None,
    );
    Ok(estimate_pre_run_with_context(
        duration_ms,
        &snapshot,
        &pricing_ctx,
        &est_ctx,
    ))
}

/// Persists one or more tasks (grouping multi-file uploads into a `BatchRecord`) and optionally starts execution.
#[tauri::command]
#[specta::specta]
pub async fn create_tasks(
    state: State<'_, AppState>,
    requests: Vec<CreateTaskRequest>,
    batch_name: Option<String>,
    auto_start: bool,
) -> Result<CreateTasksResponse, CoreErrorPayload> {
    create_tasks_impl(&state, requests, batch_name, auto_start).map_err(to_payload)
}

pub(crate) fn create_tasks_impl(
    state: &AppState,
    requests: Vec<CreateTaskRequest>,
    batch_name: Option<String>,
    auto_start: bool,
) -> mini_sub_core::CoreResult<CreateTasksResponse> {
    if requests.is_empty() {
        return Err(CoreError::InvalidWorkflow(
            "create_tasks requires at least one task request".to_string(),
        ));
    }

    for req in &requests {
        req.workflow_snapshot.validate()?;
    }

    let settings = state.db.load_settings()?;
    let llm_providers = state.db.list_llm_providers()?;
    let asr_providers = state.db.list_asr_providers()?;
    let pricing_ctx =
        PricingContext::from_settings_and_providers(&settings, &llm_providers, &asr_providers);

    let task_ids: Vec<String> = (0..requests.len())
        .map(|_| uuid::Uuid::new_v4().to_string())
        .collect();

    let clean_batch_name = clean_opt_str(batch_name);
    let create_batch = requests.len() > 1 || clean_batch_name.is_some();
    let batch = if create_batch {
        let name = clean_batch_name.unwrap_or_else(|| format!("Batch ({})", requests.len()));
        let record = BatchRecord::new(name, task_ids.clone());
        state.db.create_batch(&record)?;
        Some(record)
    } else {
        None
    };

    let now = Utc::now().to_rfc3339();
    let mut tasks = Vec::with_capacity(requests.len());

    for (req, task_id) in requests.into_iter().zip(task_ids.iter()) {
        let default_title = Path::new(&req.source_media_path)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
            .unwrap_or(&req.source_media_path)
            .to_string();
        let title = clean_opt_str(req.title).unwrap_or(default_title);
        let target_language = clean_opt_str(Some(req.target_language))
            .unwrap_or_else(|| settings.default_target_language.clone());
        let source_language = clean_source_lang(req.source_language);
        let global_context = clean_opt_str(req.global_context);
        let est_ctx = EstimateContext::new(
            source_language.clone(),
            Some(target_language.clone()),
            global_context.clone(),
        );
        let cost_summary = req.media_probe.as_ref().map(|probe| {
            estimate_pre_run_with_context(
                probe.duration_ms,
                &req.workflow_snapshot,
                &pricing_ctx,
                &est_ctx,
            )
        });

        let task = TaskRecord {
            id: task_id.clone(),
            batch_id: batch.as_ref().map(|b| b.id.clone()),
            title,
            source_media_path: req.source_media_path,
            media_probe: req.media_probe,
            selected_audio_track: req.selected_audio_track,
            source_language,
            target_language,
            global_context,
            workflow_snapshot: req.workflow_snapshot,
            style_template_id: clean_opt_str(req.style_template_id),
            status: TaskStatus::Pending,
            cost_summary,
            error_summary: None,
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        state.db.create_task(&task)?;
        tasks.push(task);
    }

    if auto_start {
        let _handles = state.scheduler.submit_batch(&task_ids)?;
    }

    Ok(CreateTasksResponse {
        batch_id: batch.map(|b| b.id),
        task_ids,
        tasks,
    })
}

/// Lists lightweight sidebar history entries ordered most-recently-updated first.
#[tauri::command]
#[specta::specta]
pub async fn list_history(
    state: State<'_, AppState>,
) -> Result<Vec<TaskHistoryItem>, CoreErrorPayload> {
    state.db.list_history_summary().map_err(to_payload)
}

/// Loads full task record, node execution records, manual proofread status, and cache invalidation index.
#[tauri::command]
#[specta::specta]
pub async fn get_task_detail(
    state: State<'_, AppState>,
    task_id: String,
) -> Result<TaskDetailDto, CoreErrorPayload> {
    get_task_detail_impl(&state, &task_id).map_err(to_payload)
}

pub(crate) fn get_task_detail_impl(
    state: &AppState,
    task_id: &str,
) -> mini_sub_core::CoreResult<TaskDetailDto> {
    let task = load_task_or_err(&state.db, task_id)?;
    let node_runs = state.db.list_node_runs(task_id)?;
    let has_manual_proofread_edits = state.cache.has_manual_proofread_edits(task_id)?;
    let invalidated_from = state
        .scheduler
        .runner()
        .check_run_preflight(task_id, None, true)?;

    Ok(TaskDetailDto {
        task,
        node_runs,
        has_manual_proofread_edits,
        invalidated_from,
    })
}

/// Returns read-only execution details and input/output subtitle snapshots for a single node.
#[tauri::command]
#[specta::specta]
pub async fn get_step_detail(
    state: State<'_, AppState>,
    task_id: String,
    node_id: String,
) -> Result<StepDetailView, CoreErrorPayload> {
    state
        .scheduler
        .runner()
        .get_step_detail(&task_id, &node_id)
        .map_err(to_payload)
}

/// Updates an idle task's isolated workflow snapshot and parameters (rejected while running).
#[tauri::command]
#[specta::specta]
pub async fn update_task_snapshot(
    state: State<'_, AppState>,
    request: UpdateTaskSnapshotRequest,
) -> Result<TaskRecord, CoreErrorPayload> {
    update_task_snapshot_impl(&state, request).map_err(to_payload)
}

pub(crate) fn update_task_snapshot_impl(
    state: &AppState,
    request: UpdateTaskSnapshotRequest,
) -> mini_sub_core::CoreResult<TaskRecord> {
    let mut task = load_task_or_err(&state.db, &request.task_id)?;
    if task.status == TaskStatus::Running {
        return Err(CoreError::InvalidWorkflow(
            "cannot update task snapshot while task is running".to_string(),
        ));
    }

    request.workflow_snapshot.validate()?;
    task.workflow_snapshot = request.workflow_snapshot;

    if let Some(src_lang) = request.source_language {
        task.source_language = clean_source_lang(Some(src_lang));
    }
    if let Some(tgt_lang) = request.target_language {
        if let Some(clean_tgt) = clean_opt_str(Some(tgt_lang)) {
            task.target_language = clean_tgt;
        }
    }
    if let Some(ctx) = request.global_context {
        task.global_context = clean_opt_str(Some(ctx));
    }
    if let Some(track) = request.selected_audio_track {
        task.selected_audio_track = track;
    }
    if let Some(style_id) = request.style_template_id {
        task.style_template_id = clean_opt_str(Some(style_id));
    }

    if task.status == TaskStatus::Pending {
        if let Some(ref probe) = task.media_probe {
            let settings = state.db.load_settings()?;
            let llm_providers = state.db.list_llm_providers()?;
            let asr_providers = state.db.list_asr_providers()?;
            let pricing_ctx = PricingContext::from_settings_and_providers(
                &settings,
                &llm_providers,
                &asr_providers,
            );
            let est_ctx = EstimateContext::new(
                task.source_language.clone(),
                Some(task.target_language.clone()),
                task.global_context.clone(),
            );
            task.cost_summary = Some(estimate_pre_run_with_context(
                probe.duration_ms,
                &task.workflow_snapshot,
                &pricing_ctx,
                &est_ctx,
            ));
        }
    }

    task.updated_at = Utc::now().to_rfc3339();
    state.db.update_task(&task)?;
    Ok(task)
}

/// Signals cancellation/pause on an active task pipeline or export job.
#[tauri::command]
#[specta::specta]
pub async fn pause_task(
    state: State<'_, AppState>,
    task_id: String,
) -> Result<bool, CoreErrorPayload> {
    Ok(state.scheduler.cancel_task(&task_id))
}

/// Validates preflight proofread protection synchronously and launches cascade rerun from `step_index`.
#[tauri::command]
#[specta::specta]
pub async fn rerun_from_step(
    state: State<'_, AppState>,
    task_id: String,
    step_index: Option<usize>,
    allow_overwrite_proofread: bool,
) -> Result<(), CoreErrorPayload> {
    let _handle = state
        .scheduler
        .submit_task(task_id, step_index, allow_overwrite_proofread)
        .map_err(to_payload)?;
    Ok(())
}
