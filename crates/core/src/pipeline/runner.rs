use super::hash::{
    compute_asr_routing_signature, compute_node_config_hash,
    compute_node_config_hash_with_asr_routing,
};
use crate::asr::{
    normalize_route_lang_key, resolve_asr_for_step, run_multi_point_pre_lid, select_probe_model,
    AsrEngine, AsrOutput, CloudAsrClient, LocalWhisperEngine,
};
use crate::cost::{
    aggregate_task_cost, compute_actual_asr_step_cost, compute_actual_step_cost,
    estimate_pre_run_with_context, refine_post_asr_with_context, AsrPricingMode, EstimateContext,
    PricingContext,
};
use crate::error::{sanitize_secret_text, CoreError, CoreResult};
use crate::llm::{
    run_smart_split_with_telemetry, LlmClient, NodeProgressUpdate, SmartSplitOutcome,
};
use crate::media::{
    extract_audio, probe_media, resolve_system_ffmpeg, resolve_system_ffprobe, HardwareEncoder,
};
use crate::models::{
    AppSettings, AsrMode, AsrProviderConfig, CostEstimateStage, InvalidationReason, LlmModelConfig,
    LlmProviderConfig, NodeKind, NodeRunRecord, NodeStatus, PipelineNode, StepCostSummary,
    SubtitleDocument, TaskCostSummary, TaskRecord, TaskStatus, TokenUsage,
};
use crate::storage::{AppDatabase, SecretStore, TaskCacheStore};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;

/// Real-time execution and export lifecycle event emitted by the pipeline runner and scheduler.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "event", content = "data")]
#[allow(clippy::large_enum_variant)]
pub enum PipelineEvent {
    NodeStarted {
        task_id: String,
        node_id: String,
        step_index: usize,
    },
    NodeProgress {
        task_id: String,
        node_id: String,
        progress: f32,
        completed_batches: Option<u32>,
        total_batches: Option<u32>,
        partial_usage: Option<TokenUsage>,
    },
    NodeCompleted {
        task_id: String,
        node_id: String,
        record: NodeRunRecord,
    },
    NodeFailed {
        task_id: String,
        node_id: String,
        error: CoreError,
    },
    CostUpdated {
        task_id: String,
        cost_summary: TaskCostSummary,
    },
    TaskStatusChanged {
        task_id: String,
        status: TaskStatus,
    },
    TaskAwaitingReview {
        task_id: String,
    },
    ExportProgress {
        job_id: String,
        task_id: String,
        progress: f32,
        encoder: Option<HardwareEncoder>,
    },
    ExportCompleted {
        job_id: String,
        task_id: String,
        output_path: PathBuf,
    },
    ExportFailed {
        job_id: String,
        task_id: String,
        error: CoreError,
    },
}

/// Thread-safe callback receiving real-time [`PipelineEvent`] updates.
pub type EventSink = Arc<dyn Fn(PipelineEvent) + Send + Sync>;

/// Returns a no-op [`EventSink`].
pub fn noop_event_sink() -> EventSink {
    Arc::new(|_| {})
}

/// Read-only inspection payload for a single pipeline step, including LLM input-vs-output docs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct StepDetailView {
    pub node_id: String,
    pub status: NodeStatus,
    pub record: Option<NodeRunRecord>,
    pub input_doc: Option<SubtitleDocument>,
    pub output_doc: Option<SubtitleDocument>,
    pub cache_path: Option<PathBuf>,
}

struct PreflightState {
    task: TaskRecord,
    existing_runs: Vec<NodeRunRecord>,
    invalidated_from: Option<usize>,
    invalidation_reason: Option<InvalidationReason>,
}

/// Result of evaluating whether a previously completed run can be reused.
///
/// `invalidated_from` is the earliest step that must rerun; `invalidation_reason` explains why,
/// distinguishing snapshot edits from global ASR routing drift, deleted cache artifacts and
/// incomplete prior runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreflightOutcome {
    pub invalidated_from: Option<usize>,
    pub invalidation_reason: Option<InvalidationReason>,
}

/// Throttled live telemetry for one running LLM step.
///
/// Emits at most one `NodeProgress` per 400ms (the final batch always passes) and pairs non-zero
/// accumulated usage with a partial `CostUpdated`, so running steps show live batches, tokens and
/// accrued spend without flashing `$0.00` before the first batch settles.
struct LlmTelemetryEmitter {
    task_id: String,
    node_id: String,
    node_name: String,
    model_override_id: Option<String>,
    model_id: String,
    pricing: PricingContext,
    preserved_step_costs: Vec<StepCostSummary>,
    emit: EventSink,
    last_emit: Mutex<Option<Instant>>,
}

impl LlmTelemetryEmitter {
    #[allow(clippy::too_many_arguments)]
    fn new(
        task_id: String,
        node_id: String,
        node_name: String,
        model_override_id: Option<String>,
        model_id: String,
        pricing: PricingContext,
        preserved_step_costs: Vec<StepCostSummary>,
        emit: EventSink,
    ) -> Self {
        Self {
            task_id,
            node_id,
            node_name,
            model_override_id,
            model_id,
            pricing,
            preserved_step_costs,
            emit,
            last_emit: Mutex::new(None),
        }
    }

    fn handle(&self, update: NodeProgressUpdate) {
        let is_final = update.progress >= 1.0
            || (update.total_batches > 0 && update.completed_batches >= update.total_batches);
        let should_emit = {
            let mut last = self
                .last_emit
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let due = last.is_none_or(|previous| previous.elapsed() >= Duration::from_millis(400));
            if is_final || due {
                *last = Some(Instant::now());
                true
            } else {
                false
            }
        };
        if !should_emit {
            return;
        }

        let accumulated = update.accumulated_usage;
        (self.emit)(PipelineEvent::NodeProgress {
            task_id: self.task_id.clone(),
            node_id: self.node_id.clone(),
            progress: update.progress,
            completed_batches: Some(update.completed_batches),
            total_batches: Some(update.total_batches),
            partial_usage: accumulated.clone(),
        });

        if let Some(usage) =
            accumulated.filter(|usage| usage.prompt_tokens > 0 || usage.completion_tokens > 0)
        {
            let (pricing, is_local_free) = resolve_node_pricing(
                &self.pricing,
                self.model_override_id.as_deref(),
                &self.model_id,
            );
            let step = compute_actual_step_cost(
                &self.node_id,
                &self.node_name,
                &usage,
                pricing,
                is_local_free,
            );
            let mut steps = self.preserved_step_costs.clone();
            steps.push(step);
            let summary = aggregate_task_cost(
                CostEstimateStage::PostAsr,
                steps,
                self.pricing.usd_to_cny_rate,
            );
            (self.emit)(PipelineEvent::CostUpdated {
                task_id: self.task_id.clone(),
                cost_summary: summary,
            });
        }
    }
}

/// Linear pipeline execution engine with SHA-256 config-hash cache invalidation,
/// cascade reruns, proofread overwrite protection, and 3-stage cost accounting.
#[derive(Clone)]
pub struct PipelineRunner {
    db: Arc<AppDatabase>,
    cache: Arc<TaskCacheStore>,
    secrets: Arc<dyn SecretStore>,
    local_whisper_sem: Arc<Semaphore>,
    cloud_task_sem: Arc<Semaphore>,
    cloud_asr_chunk_limit_bytes: Option<u64>,
    /// Managed `<app_data>/assets` directory; lets node-level model overrides resolve even when
    /// settings carry no `local_asr.model_path` (e.g. the app currently uses cloud ASR).
    assets_dir: Option<PathBuf>,
}

impl PipelineRunner {
    /// Creates a new [`PipelineRunner`] with default resource semaphores.
    pub fn new(
        db: Arc<AppDatabase>,
        cache: Arc<TaskCacheStore>,
        secrets: Arc<dyn SecretStore>,
    ) -> Self {
        Self {
            db,
            cache,
            secrets,
            local_whisper_sem: Arc::new(Semaphore::new(1)),
            cloud_task_sem: Arc::new(Semaphore::new(3)),
            cloud_asr_chunk_limit_bytes: None,
            assets_dir: None,
        }
    }

    /// Points the runner at the managed assets folder so ASR overrides can resolve model files.
    pub fn with_assets_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.assets_dir = Some(dir.into());
        self
    }

    /// Overrides the shared local-Whisper and cloud-concurrency semaphores (used by `JobScheduler`).
    pub fn with_semaphores(
        mut self,
        local_whisper_sem: Arc<Semaphore>,
        cloud_task_sem: Arc<Semaphore>,
    ) -> Self {
        self.local_whisper_sem = local_whisper_sem;
        self.cloud_task_sem = cloud_task_sem;
        self
    }

    /// Overrides the Cloud ASR multipart chunk size threshold for testing.
    pub fn with_cloud_asr_chunk_limit_bytes(mut self, limit: u64) -> Self {
        self.cloud_asr_chunk_limit_bytes = Some(limit.max(1));
        self
    }

    pub fn db(&self) -> &Arc<AppDatabase> {
        &self.db
    }

    pub fn cache(&self) -> &Arc<TaskCacheStore> {
        &self.cache
    }

    pub fn secrets(&self) -> &Arc<dyn SecretStore> {
        &self.secrets
    }

    /// Checks whether running `task_id` would overwrite manual proofread edits without confirmation.
    pub fn check_run_preflight(
        &self,
        task_id: &str,
        rerun_from: Option<usize>,
        allow_overwrite_proofread: bool,
    ) -> CoreResult<Option<usize>> {
        Ok(self
            .inspect_run_preflight(task_id, rerun_from, allow_overwrite_proofread)?
            .invalidated_from)
    }

    /// Evaluates a task's cached run, reporting both the rerun index and the invalidation reason.
    pub fn inspect_run_preflight(
        &self,
        task_id: &str,
        rerun_from: Option<usize>,
        allow_overwrite_proofread: bool,
    ) -> CoreResult<PreflightOutcome> {
        let state = self.compute_preflight(task_id, rerun_from, allow_overwrite_proofread)?;
        Ok(PreflightOutcome {
            invalidated_from: state.invalidated_from,
            invalidation_reason: state.invalidation_reason,
        })
    }

    /// Returns read-only step execution details, including input and output `SubtitleDocument`s.
    pub fn get_step_detail(&self, task_id: &str, node_id: &str) -> CoreResult<StepDetailView> {
        let task = self
            .db
            .get_task(task_id)?
            .ok_or_else(|| CoreError::Storage(format!("task not found: {task_id}")))?;
        let runs = self.db.list_node_runs(task_id)?;

        let node_pos = task
            .workflow_snapshot
            .nodes
            .iter()
            .position(|n| n.id == node_id);
        let record = runs.into_iter().find(|r| r.node_id == node_id);

        if node_pos.is_none() && record.is_none() {
            return Err(CoreError::Storage(format!(
                "node '{node_id}' not found in task '{task_id}'"
            )));
        }

        let node_kind = node_pos
            .map(|pos| task.workflow_snapshot.nodes[pos].kind)
            .or_else(|| record.as_ref().map(|r| r.node_kind))
            .unwrap_or(NodeKind::LlmTransform);

        let status = match (&record, node_pos) {
            (Some(rec), _) => rec.status,
            (None, Some(pos)) if !task.workflow_snapshot.nodes[pos].enabled => NodeStatus::Skipped,
            (None, _) => NodeStatus::Pending,
        };

        let output_doc = if node_kind == NodeKind::ExtractAudio {
            None
        } else {
            self.cache.read_step_doc(task_id, node_id)?
        };

        let input_doc = match node_kind {
            NodeKind::ExtractAudio | NodeKind::Asr => None,
            NodeKind::SmartSplit | NodeKind::LlmTransform => {
                self.resolve_step_input_doc(&task, node_pos, record.as_ref())?
            }
        };

        let cache_path = record
            .as_ref()
            .and_then(|r| r.output_cache_path.as_deref())
            .map(PathBuf::from)
            .or_else(|| {
                if node_kind == NodeKind::ExtractAudio {
                    let wav = self.audio_cache_path(task_id);
                    wav.is_file().then_some(wav)
                } else if output_doc.is_some() {
                    Some(
                        self.cache
                            .task_dir(task_id)
                            .join("steps")
                            .join(format!("{node_id}.json")),
                    )
                } else {
                    None
                }
            });

        Ok(StepDetailView {
            node_id: node_id.to_string(),
            status,
            record,
            input_doc,
            output_doc,
            cache_path,
        })
    }

    /// Executes the linear task pipeline from the earliest invalidated or requested step.
    pub async fn run_task(
        &self,
        task_id: &str,
        rerun_from: Option<usize>,
        allow_overwrite_proofread: bool,
        cancel: CancellationToken,
        emit: EventSink,
    ) -> CoreResult<()> {
        if cancel.is_cancelled() {
            if let Some(mut task) = self.db.get_task(task_id)? {
                return self.handle_task_level_error(&mut task, CoreError::Cancelled, &emit);
            }
            return Err(CoreError::Cancelled);
        }

        let preflight = self.compute_preflight(task_id, rerun_from, allow_overwrite_proofread)?;
        let mut task = preflight.task;
        let existing_runs = preflight.existing_runs;
        let settings = self.db.load_settings()?;
        let llm_providers = self.db.list_llm_providers()?;
        let asr_providers = self.db.list_asr_providers()?;
        let pricing_ctx =
            PricingContext::from_settings_and_providers(&settings, &llm_providers, &asr_providers);

        let Some(inv_idx) = preflight.invalidated_from else {
            if self.cache.read_proofread(task_id)?.is_none() {
                if let Some(doc) = self.find_last_cached_doc(&task)? {
                    self.cache.write_proofread(task_id, &doc, false)?;
                }
            }
            if task.status != TaskStatus::AwaitingReview {
                task.status = TaskStatus::AwaitingReview;
                task.error_summary = None;
                task.updated_at = Utc::now().to_rfc3339();
                self.db.update_task(&task)?;
                emit(PipelineEvent::TaskStatusChanged {
                    task_id: task_id.to_string(),
                    status: TaskStatus::AwaitingReview,
                });
            }
            emit(PipelineEvent::TaskAwaitingReview {
                task_id: task_id.to_string(),
            });
            return Ok(());
        };

        self.clear_invalidated_state(task_id, &task, &existing_runs, inv_idx)?;

        let completed_step_costs =
            collect_preserved_step_costs(&task.workflow_snapshot.nodes[..inv_idx], &existing_runs);
        let (current_wav, current_doc, last_doc_path) =
            self.load_preserved_artifacts(task_id, &task.workflow_snapshot.nodes[..inv_idx])?;

        let est_ctx = task_estimate_context(&task);
        task.cost_summary = if inv_idx == 0 {
            None
        } else if let Some(ref preserved_doc) = current_doc {
            Some(refine_post_asr_with_context(
                preserved_doc,
                &task.workflow_snapshot,
                &completed_step_costs,
                &pricing_ctx,
                &est_ctx,
            ))
        } else if let Some(ref probe) = task.media_probe {
            Some(estimate_pre_run_with_context(
                probe.duration_ms,
                &task.workflow_snapshot,
                &pricing_ctx,
                &est_ctx,
            ))
        } else {
            None
        };

        task.status = TaskStatus::Running;
        task.error_summary = None;
        task.updated_at = Utc::now().to_rfc3339();
        self.db.update_task(&task)?;
        emit(PipelineEvent::TaskStatusChanged {
            task_id: task_id.to_string(),
            status: TaskStatus::Running,
        });
        if let Some(ref summary) = task.cost_summary {
            emit(PipelineEvent::CostUpdated {
                task_id: task_id.to_string(),
                cost_summary: summary.clone(),
            });
        }

        let body_res = self
            .run_task_body(
                &mut task,
                inv_idx,
                completed_step_costs,
                current_wav,
                current_doc,
                last_doc_path,
                &settings,
                &asr_providers,
                &llm_providers,
                &pricing_ctx,
                &cancel,
                &emit,
            )
            .await;

        match body_res {
            Ok(()) => Ok(()),
            Err(err) => {
                if task.status == TaskStatus::Running {
                    self.handle_task_level_error(&mut task, err, &emit)
                } else {
                    Err(err)
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_task_body(
        &self,
        task: &mut TaskRecord,
        inv_idx: usize,
        mut completed_step_costs: Vec<StepCostSummary>,
        mut current_wav: Option<PathBuf>,
        mut current_doc: Option<SubtitleDocument>,
        mut last_doc_path: Option<PathBuf>,
        settings: &AppSettings,
        asr_providers: &[AsrProviderConfig],
        llm_providers: &[LlmProviderConfig],
        pricing_ctx: &PricingContext,
        cancel: &CancellationToken,
        emit: &EventSink,
    ) -> CoreResult<()> {
        if inv_idx == 0 {
            self.ensure_pre_run_probe_and_cost(task, settings, pricing_ctx, emit)
                .await?;
        }

        let total_nodes = task.workflow_snapshot.nodes.len();
        for step_index in inv_idx..total_nodes {
            if cancel.is_cancelled() {
                return Err(CoreError::Cancelled);
            }

            let node = task.workflow_snapshot.nodes[step_index].clone();
            let routing_sig = compute_asr_routing_signature(
                settings,
                node.asr_config.as_ref(),
                task.source_language.as_deref(),
            );
            let config_hash = compute_node_config_hash_with_asr_routing(
                &node,
                task.global_context.as_deref(),
                task.source_language.as_deref(),
                &task.target_language,
                task.selected_audio_track,
                routing_sig.as_deref(),
            );

            if !node.enabled {
                let record = build_skipped_record(&task.id, &node, config_hash, "disabled");
                self.db.upsert_node_run(&record)?;
                emit(PipelineEvent::NodeCompleted {
                    task_id: task.id.clone(),
                    node_id: node.id,
                    record,
                });
                continue;
            }

            match node.kind {
                NodeKind::ExtractAudio => {
                    let wav_path = self.audio_cache_path(&task.id);
                    let step_cost = self
                        .execute_extract_audio_step(
                            task,
                            &node,
                            step_index,
                            config_hash,
                            &wav_path,
                            settings,
                            cancel,
                            emit,
                        )
                        .await?;
                    current_wav = Some(wav_path);
                    completed_step_costs.push(step_cost);
                }
                NodeKind::Asr => {
                    let wav_path = self.resolve_audio_input_path(task, current_wav.as_ref())?;
                    let (doc, out_path, step_cost) = self
                        .execute_asr_step(
                            task,
                            &node,
                            step_index,
                            config_hash,
                            &wav_path,
                            settings,
                            asr_providers,
                            pricing_ctx,
                            cancel,
                            emit,
                        )
                        .await?;
                    completed_step_costs.push(step_cost);
                    self.update_post_step_cost_summary(
                        task,
                        step_index,
                        &doc,
                        &completed_step_costs,
                        pricing_ctx,
                        emit,
                    )?;
                    current_doc = Some(doc);
                    last_doc_path = Some(out_path);
                }
                NodeKind::SmartSplit | NodeKind::LlmTransform => {
                    let Some(input_doc) = current_doc.clone() else {
                        return Err(CoreError::InvalidWorkflow(format!(
                            "no subtitle document available before LLM step '{}'",
                            node.id
                        )));
                    };
                    let (out_doc, out_path, step_cost) = self
                        .execute_llm_step(
                            task,
                            &node,
                            step_index,
                            config_hash,
                            &input_doc,
                            last_doc_path.as_deref(),
                            settings,
                            llm_providers,
                            pricing_ctx,
                            &completed_step_costs,
                            cancel,
                            emit,
                        )
                        .await?;
                    completed_step_costs.push(step_cost);
                    self.update_post_step_cost_summary(
                        task,
                        step_index,
                        &out_doc,
                        &completed_step_costs,
                        pricing_ctx,
                        emit,
                    )?;
                    current_doc = Some(out_doc);
                    last_doc_path = Some(out_path);
                }
            }
        }

        if let Some(final_doc) = current_doc {
            self.cache.write_proofread(&task.id, &final_doc, false)?;
        }

        let final_cost = aggregate_task_cost(
            CostEstimateStage::Final,
            completed_step_costs,
            pricing_ctx.usd_to_cny_rate,
        );
        if task.cost_summary.as_ref() != Some(&final_cost) {
            task.cost_summary = Some(final_cost.clone());
            emit(PipelineEvent::CostUpdated {
                task_id: task.id.clone(),
                cost_summary: final_cost,
            });
        }

        task.status = TaskStatus::AwaitingReview;
        task.error_summary = None;
        task.updated_at = Utc::now().to_rfc3339();
        if let Err(err) = self.db.update_task(task) {
            task.status = TaskStatus::Running;
            return Err(err);
        }
        emit(PipelineEvent::TaskStatusChanged {
            task_id: task.id.clone(),
            status: TaskStatus::AwaitingReview,
        });
        emit(PipelineEvent::TaskAwaitingReview {
            task_id: task.id.clone(),
        });
        Ok(())
    }

    fn audio_cache_path(&self, task_id: &str) -> PathBuf {
        self.cache.task_dir(task_id).join("audio.wav")
    }

    fn compute_preflight(
        &self,
        task_id: &str,
        rerun_from: Option<usize>,
        allow_overwrite_proofread: bool,
    ) -> CoreResult<PreflightState> {
        let task = self
            .db
            .get_task(task_id)?
            .ok_or_else(|| CoreError::Storage(format!("task not found: {task_id}")))?;
        task.workflow_snapshot.validate()?;

        if let Some(idx) = rerun_from {
            if idx >= task.workflow_snapshot.nodes.len() {
                return Err(CoreError::InvalidWorkflow(format!(
                    "rerun step index {idx} out of bounds (len={})",
                    task.workflow_snapshot.nodes.len()
                )));
            }
        }

        let existing_runs = self.db.list_node_runs(task_id)?;
        let settings = self.db.load_settings()?;
        let runs_by_id: HashMap<&str, &NodeRunRecord> = existing_runs
            .iter()
            .map(|run| (run.node_id.as_str(), run))
            .collect();
        let task_node_ids: HashSet<&str> = task
            .workflow_snapshot
            .nodes
            .iter()
            .map(|node| node.id.as_str())
            .collect();
        let mut first_mismatch: Option<(usize, InvalidationReason)> = None;

        for (idx, node) in task.workflow_snapshot.nodes.iter().enumerate() {
            let routing_sig = compute_asr_routing_signature(
                &settings,
                node.asr_config.as_ref(),
                task.source_language.as_deref(),
            );
            let expected_hash = compute_node_config_hash_with_asr_routing(
                node,
                task.global_context.as_deref(),
                task.source_language.as_deref(),
                &task.target_language,
                task.selected_audio_track,
                routing_sig.as_deref(),
            );
            if let Some(reason) = self.classify_step_mismatch(
                &task,
                node,
                runs_by_id.get(node.id.as_str()).copied(),
                &expected_hash,
                &existing_runs,
            )? {
                first_mismatch = Some((idx, reason));
                break;
            }
        }

        // Leftover node runs that no longer exist in the snapshot mean the topology shrank.
        if first_mismatch.is_none()
            && existing_runs
                .iter()
                .any(|run| !task_node_ids.contains(run.node_id.as_str()))
        {
            first_mismatch = Some((
                task.workflow_snapshot.nodes.len(),
                InvalidationReason::TopologyChanged,
            ));
        }

        let invalidated_from = match (first_mismatch.map(|(idx, _)| idx), rerun_from) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };

        // An explicit rerun of an otherwise valid step must not surface a drift banner.
        let invalidation_reason = match first_mismatch {
            Some((mismatch_idx, reason))
                if rerun_from.is_none_or(|requested| mismatch_idx <= requested) =>
            {
                Some(reason)
            }
            _ => None,
        };

        if invalidated_from.is_some()
            && !allow_overwrite_proofread
            && self.cache.has_manual_proofread_edits(task_id)?
        {
            return Err(CoreError::ProofreadOverwriteRequiresConfirmation);
        }

        Ok(PreflightState {
            task,
            existing_runs,
            invalidated_from,
            invalidation_reason,
        })
    }

    /// Classifies why a step cannot be reused, following the deterministic preflight priority table.
    ///
    /// Returns `None` when the cached step, its config hash and its disk artifact are all valid.
    fn classify_step_mismatch(
        &self,
        task: &TaskRecord,
        node: &PipelineNode,
        prev_run: Option<&NodeRunRecord>,
        expected_hash: &str,
        existing_runs: &[NodeRunRecord],
    ) -> CoreResult<Option<InvalidationReason>> {
        // 1. No prior run for this node at all.
        let Some(prev) = prev_run else {
            return Ok(Some(
                if existing_runs.is_empty() || task.status == TaskStatus::Pending {
                    InvalidationReason::PreviousRunIncomplete
                } else {
                    InvalidationReason::TopologyChanged
                },
            ));
        };

        // 2. The node kind changed in place (a different step now occupies this slot).
        if prev.node_kind != node.kind {
            return Ok(Some(InvalidationReason::TopologyChanged));
        }

        // 3. Disabled nodes are valid only as a matching skip.
        if !node.enabled {
            if prev.status == NodeStatus::Skipped
                && prev.config_hash.as_deref() == Some(expected_hash)
            {
                return Ok(None);
            }
            return Ok(Some(match prev.status {
                NodeStatus::Completed | NodeStatus::Skipped => {
                    InvalidationReason::NodeConfigChanged
                }
                _ => InvalidationReason::PreviousRunIncomplete,
            }));
        }

        // 4. Enabled node whose prior run did not complete.
        if prev.status != NodeStatus::Completed {
            // An enabled SmartSplit skips naturally on missing word timestamps while still writing
            // its step document and hash, so it falls through to the hash/artifact checks.
            let natural_smart_split_skip =
                prev.status == NodeStatus::Skipped && node.kind == NodeKind::SmartSplit;
            if !natural_smart_split_skip {
                return Ok(Some(if prev.status == NodeStatus::Skipped {
                    InvalidationReason::NodeConfigChanged
                } else {
                    InvalidationReason::PreviousRunIncomplete
                }));
            }
        }

        // 5. Config hash drift.
        if prev.config_hash.as_deref() != Some(expected_hash) {
            let reason = match node.kind {
                NodeKind::ExtractAudio => InvalidationReason::TaskParamsChanged,
                NodeKind::Asr => {
                    // Routing signatures are appended as `"{intrinsic}:{sig}"`, so an unchanged
                    // intrinsic prefix with a no-op node override means only global ASR routing moved.
                    let prev_intrinsic = prev
                        .config_hash
                        .as_deref()
                        .and_then(|h| h.split(':').next());
                    let intrinsic_hash = compute_node_config_hash(
                        node,
                        task.global_context.as_deref(),
                        task.source_language.as_deref(),
                        &task.target_language,
                        task.selected_audio_track,
                    );
                    if prev_intrinsic == Some(intrinsic_hash.as_str())
                        && node.asr_config.as_ref().is_none_or(|cfg| cfg.is_noop())
                    {
                        InvalidationReason::GlobalAsrChanged
                    } else {
                        InvalidationReason::NodeConfigChanged
                    }
                }
                NodeKind::SmartSplit | NodeKind::LlmTransform => {
                    InvalidationReason::NodeConfigChanged
                }
            };
            return Ok(Some(reason));
        }

        // 6. Hash and status agree, but the required disk artifact is gone.
        if !self.is_step_artifact_present(&task.id, node)? {
            return Ok(Some(InvalidationReason::CacheMissing));
        }

        Ok(None)
    }

    /// `true` when the cached artifact a step depends on still exists on disk.
    fn is_step_artifact_present(&self, task_id: &str, node: &PipelineNode) -> CoreResult<bool> {
        match node.kind {
            NodeKind::ExtractAudio => Ok(self.audio_cache_path(task_id).is_file()),
            NodeKind::Asr | NodeKind::SmartSplit | NodeKind::LlmTransform => {
                Ok(self.cache.read_step_doc(task_id, &node.id)?.is_some())
            }
        }
    }

    fn clear_invalidated_state(
        &self,
        task_id: &str,
        task: &TaskRecord,
        existing_runs: &[NodeRunRecord],
        inv_idx: usize,
    ) -> CoreResult<()> {
        let keep_ids: Vec<&str> = task.workflow_snapshot.nodes[..inv_idx]
            .iter()
            .map(|n| n.id.as_str())
            .collect();
        self.db
            .delete_node_runs_for_task_except(task_id, &keep_ids)?;

        let mut clear_step_ids: Vec<String> = task.workflow_snapshot.nodes[inv_idx..]
            .iter()
            .filter(|n| n.kind != NodeKind::ExtractAudio)
            .map(|n| n.id.clone())
            .collect();
        for old_run in existing_runs {
            if !keep_ids.contains(&old_run.node_id.as_str())
                && old_run.node_kind != NodeKind::ExtractAudio
                && !clear_step_ids.contains(&old_run.node_id)
            {
                clear_step_ids.push(old_run.node_id.clone());
            }
        }
        let clear_refs: Vec<&str> = clear_step_ids.iter().map(String::as_str).collect();
        self.cache.delete_step_caches_from(task_id, &clear_refs)?;

        let extract_invalidated = task.workflow_snapshot.nodes[inv_idx..]
            .iter()
            .any(|n| n.kind == NodeKind::ExtractAudio);
        if extract_invalidated {
            let wav_path = self.audio_cache_path(task_id);
            match std::fs::remove_file(&wav_path) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(err.into()),
            }
        }
        Ok(())
    }

    fn load_preserved_artifacts(
        &self,
        task_id: &str,
        preserved_nodes: &[PipelineNode],
    ) -> CoreResult<(Option<PathBuf>, Option<SubtitleDocument>, Option<PathBuf>)> {
        let mut current_wav = None;
        let mut current_doc = None;
        let mut last_doc_path = None;

        for node in preserved_nodes {
            if !node.enabled {
                continue;
            }
            match node.kind {
                NodeKind::ExtractAudio => {
                    let wav = self.audio_cache_path(task_id);
                    if wav.is_file() {
                        current_wav = Some(wav);
                    }
                }
                NodeKind::Asr | NodeKind::SmartSplit | NodeKind::LlmTransform => {
                    if let Some(doc) = self.cache.read_step_doc(task_id, &node.id)? {
                        current_doc = Some(doc);
                        last_doc_path = Some(
                            self.cache
                                .task_dir(task_id)
                                .join("steps")
                                .join(format!("{}.json", node.id)),
                        );
                    }
                }
            }
        }

        Ok((current_wav, current_doc, last_doc_path))
    }

    fn find_last_cached_doc(&self, task: &TaskRecord) -> CoreResult<Option<SubtitleDocument>> {
        for node in task.workflow_snapshot.nodes.iter().rev() {
            if node.enabled && node.kind != NodeKind::ExtractAudio {
                if let Some(doc) = self.cache.read_step_doc(&task.id, &node.id)? {
                    return Ok(Some(doc));
                }
            }
        }
        Ok(None)
    }

    fn resolve_step_input_doc(
        &self,
        task: &TaskRecord,
        node_pos: Option<usize>,
        record: Option<&NodeRunRecord>,
    ) -> CoreResult<Option<SubtitleDocument>> {
        if let Some(input_path) = record.and_then(|r| r.input_cache_path.as_deref()) {
            let p = Path::new(input_path);
            if p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("json"))
                && p.is_file()
            {
                if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                    if let Ok(Some(doc)) = self.cache.read_step_doc(&task.id, stem) {
                        return Ok(Some(doc));
                    }
                }
            }
        }

        if let Some(pos) = node_pos {
            for prev in task.workflow_snapshot.nodes[..pos].iter().rev() {
                if prev.kind == NodeKind::ExtractAudio {
                    continue;
                }
                if prev.enabled {
                    if let Some(doc) = self.cache.read_step_doc(&task.id, &prev.id)? {
                        return Ok(Some(doc));
                    }
                }
            }
        }

        Ok(None)
    }

    async fn ensure_pre_run_probe_and_cost(
        &self,
        task: &mut TaskRecord,
        settings: &AppSettings,
        pricing_ctx: &PricingContext,
        emit: &EventSink,
    ) -> CoreResult<()> {
        if task.media_probe.is_none() {
            if let Some(ffprobe_bin) = resolve_ffprobe_bin_opt(settings) {
                let probe = probe_media(&ffprobe_bin, Path::new(&task.source_media_path)).await?;
                task.media_probe = Some(probe);
            }
        }

        if task.cost_summary.is_none() {
            if let Some(ref probe) = task.media_probe {
                let est_ctx = task_estimate_context(task);
                let pre = estimate_pre_run_with_context(
                    probe.duration_ms,
                    &task.workflow_snapshot,
                    pricing_ctx,
                    &est_ctx,
                );
                task.cost_summary = Some(pre.clone());
                self.db.update_task(task)?;
                emit(PipelineEvent::CostUpdated {
                    task_id: task.id.clone(),
                    cost_summary: pre,
                });
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_extract_audio_step(
        &self,
        task: &mut TaskRecord,
        node: &PipelineNode,
        step_index: usize,
        config_hash: String,
        wav_path: &Path,
        settings: &AppSettings,
        cancel: &CancellationToken,
        emit: &EventSink,
    ) -> CoreResult<StepCostSummary> {
        let started = Instant::now();
        let started_at = Some(Utc::now().to_rfc3339());
        let running = build_running_record(&task.id, node, &config_hash, Some("ffmpeg"), None);
        self.db.upsert_node_run(&running)?;
        emit(PipelineEvent::NodeStarted {
            task_id: task.id.clone(),
            node_id: node.id.clone(),
            step_index,
        });

        let ffmpeg_bin = match resolve_ffmpeg_bin(settings) {
            Ok(p) => p,
            Err(err) => {
                return self.record_node_failure(
                    task,
                    node,
                    config_hash,
                    None,
                    Some("ffmpeg".to_string()),
                    started.elapsed().as_millis() as u64,
                    started_at.as_deref(),
                    0,
                    0,
                    None,
                    Some(task.source_media_path.clone()),
                    err,
                    emit,
                );
            }
        };

        let task_id_owned = task.id.clone();
        let node_id_owned = node.id.clone();
        let emit_prog = Arc::clone(emit);
        let res = extract_audio(
            &ffmpeg_bin,
            Path::new(&task.source_media_path),
            task.selected_audio_track,
            wav_path,
            cancel.clone(),
            move |progress| {
                emit_prog(PipelineEvent::NodeProgress {
                    task_id: task_id_owned.clone(),
                    node_id: node_id_owned.clone(),
                    progress,
                    completed_batches: None,
                    total_batches: None,
                    partial_usage: None,
                });
            },
        )
        .await;

        let duration_ms = started.elapsed().as_millis() as u64;
        if let Err(err) = res {
            return self.record_node_failure(
                task,
                node,
                config_hash,
                None,
                Some("ffmpeg".to_string()),
                duration_ms,
                started_at.as_deref(),
                0,
                0,
                None,
                Some(task.source_media_path.clone()),
                err,
                emit,
            );
        }

        let step_cost =
            compute_actual_asr_step_cost(&node.id, &node.name, 0, &AsrPricingMode::LocalFree);
        let record = NodeRunRecord {
            task_id: task.id.clone(),
            node_id: node.id.clone(),
            node_name: node.name.clone(),
            node_kind: node.kind,
            status: NodeStatus::Completed,
            model_used: None,
            backend_used: Some("ffmpeg".to_string()),
            config_hash: Some(config_hash),
            duration_ms,
            batches: 1,
            retries: 0,
            usage: None,
            cost_summary: Some(step_cost.clone()),
            input_cache_path: Some(task.source_media_path.clone()),
            output_cache_path: Some(wav_path.to_string_lossy().into_owned()),
            log_summary: Some(format!("track={}", task.selected_audio_track)),
            sanitized_error: None,
            gpu_fallback_to_cpu: false,
            asr_trace: None,
            started_at: started_at.clone(),
            updated_at: Utc::now().to_rfc3339(),
        };
        self.db.upsert_node_run(&record)?;
        emit(PipelineEvent::NodeCompleted {
            task_id: task.id.clone(),
            node_id: node.id.clone(),
            record,
        });
        Ok(step_cost)
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_asr_step(
        &self,
        task: &mut TaskRecord,
        node: &PipelineNode,
        step_index: usize,
        config_hash: String,
        wav_path: &Path,
        settings: &AppSettings,
        asr_providers: &[AsrProviderConfig],
        _pricing_ctx: &PricingContext,
        cancel: &CancellationToken,
        emit: &EventSink,
    ) -> CoreResult<(SubtitleDocument, PathBuf, StepCostSummary)> {
        // Surface the node as started before the probe: the UI must show progress while the
        // (possibly seconds-long) language detection runs.
        let started = Instant::now();
        let started_at = Some(Utc::now().to_rfc3339());
        let running = build_running_record(&task.id, node, &config_hash, None, None);
        self.db.upsert_node_run(&running)?;
        emit(PipelineEvent::NodeStarted {
            task_id: task.id.clone(),
            node_id: node.id.clone(),
            step_index,
        });

        // AUTO pre-LID runs inside its own scope: the single local-Whisper permit is acquired and
        // dropped there, *before* the main transcription permit is requested, so a 1-permit
        // semaphore can never self-deadlock. The probe is best-effort: any failure degrades the
        // routing to plain AUTO instead of failing the task.
        let explicit_lang = task.source_language.as_deref();
        let mut pre_lid_report = None;
        if self.should_run_pre_lid(settings, node, explicit_lang) {
            if let (Some(assets_dir), Some(duration_ms)) = (
                self.assets_dir.as_deref(),
                crate::asr::parse_wav_duration_ms(wav_path),
            ) {
                if let Some(probe_model) = select_probe_model(settings, assets_dir) {
                    let work_dir = crate::asr::TempWorkDir::create("mini-sub-lid")?;
                    let report_res = {
                        let permit =
                            acquire_cancellable_permit(&self.local_whisper_sem, cancel).await?;
                        let res = run_multi_point_pre_lid(
                            settings,
                            &probe_model,
                            wav_path,
                            work_dir.path(),
                            duration_ms,
                            cancel,
                        )
                        .await;
                        // Explicit drop: the permit must be free before the main ASR acquire below.
                        drop(permit);
                        res
                    };
                    match report_res {
                        Ok(report) => pre_lid_report = Some(report),
                        Err(CoreError::Cancelled) => return Err(CoreError::Cancelled),
                        Err(_) => {}
                    }
                }
            }
        }

        // Three-layer routing: node override (hard error) > language route (fail-safe degrade) >
        // mandatory fallback model.
        let selection = resolve_asr_for_step(
            settings,
            asr_providers,
            node.asr_config.as_ref(),
            explicit_lang,
            pre_lid_report.as_ref().map(|report| &report.verdict),
            self.assets_dir.as_deref(),
        )?;
        let sem = match selection.mode {
            AsrMode::Local => &self.local_whisper_sem,
            AsrMode::Cloud => &self.cloud_task_sem,
        };
        let _permit = acquire_cancellable_permit(sem, cancel).await?;

        let (asr_res, model_used) = match selection.mode {
            AsrMode::Local => {
                let local_cfg = selection.local;
                let model_name = Some(local_cfg.model_name.clone());
                let engine = match LocalWhisperEngine::from_config(&local_cfg) {
                    Ok(e) => e,
                    Err(err) => {
                        return self.record_node_failure(
                            task,
                            node,
                            config_hash,
                            model_name,
                            None,
                            started.elapsed().as_millis() as u64,
                            started_at.as_deref(),
                            0,
                            0,
                            None,
                            Some(wav_path.to_string_lossy().into_owned()),
                            err,
                            emit,
                        );
                    }
                };
                let cb = make_asr_progress_cb(&task.id, &node.id, emit);
                let out = engine
                    .transcribe(
                        wav_path,
                        selection.language_arg.as_deref(),
                        cancel.clone(),
                        cb,
                    )
                    .await;
                (out, model_name)
            }
            AsrMode::Cloud => {
                let client_res = match selection.cloud_provider.as_ref() {
                    Some(provider) => self.build_cloud_asr_client(settings, provider),
                    None => Err(CoreError::InvalidWorkflow(
                        "no cloud ASR provider resolved for this step".to_string(),
                    )),
                };
                match client_res {
                    Ok((client, model_name)) => {
                        let cb = make_asr_progress_cb(&task.id, &node.id, emit);
                        let out = client
                            .transcribe(
                                wav_path,
                                selection.language_arg.as_deref(),
                                cancel.clone(),
                                cb,
                            )
                            .await;
                        (out, Some(model_name))
                    }
                    Err(err) => (Err(err), None),
                }
            }
        };

        let elapsed_ms = started.elapsed().as_millis() as u64;
        let asr_out: AsrOutput = match asr_res {
            Ok(out) => out,
            Err(err) => {
                return self.record_node_failure(
                    task,
                    node,
                    config_hash,
                    model_used,
                    None,
                    elapsed_ms,
                    started_at.as_deref(),
                    0,
                    0,
                    None,
                    Some(wav_path.to_string_lossy().into_owned()),
                    err,
                    emit,
                );
            }
        };

        let out_path = match self
            .cache
            .write_step_doc(&task.id, &node.id, &asr_out.document)
        {
            Ok(p) => p,
            Err(err) => {
                return self.record_node_failure(
                    task,
                    node,
                    config_hash,
                    model_used,
                    Some(asr_out.backend_used),
                    elapsed_ms,
                    started_at.as_deref(),
                    1,
                    0,
                    None,
                    Some(wav_path.to_string_lossy().into_owned()),
                    err,
                    emit,
                );
            }
        };
        // Bill exactly the engine that ran this step: a routed cloud provider must use its own
        // price instead of the globally active provider's.
        let step_pricing =
            AsrPricingMode::from_config(selection.mode, selection.cloud_provider.as_ref());
        let step_cost =
            compute_actual_asr_step_cost(&node.id, &node.name, asr_out.duration_ms, &step_pricing);
        let mut route_trace = selection.route_trace.clone();
        if let Some(report) = pre_lid_report.as_ref() {
            route_trace.samples = report.samples.clone();
        }
        let route_summary = route_decision_tag(route_trace.decision);
        let log_summary = Some(format!(
            "backend={} lang={} cues={} word_ts={} route={} ref={}",
            asr_out.backend_used,
            asr_out.detected_language.as_deref().unwrap_or("unknown"),
            asr_out.document.cues.len(),
            asr_out.document.has_word_timestamps,
            route_summary,
            route_trace.resolved_model_ref.as_deref().unwrap_or("none")
        ));

        let record = NodeRunRecord {
            task_id: task.id.clone(),
            node_id: node.id.clone(),
            node_name: node.name.clone(),
            node_kind: node.kind,
            status: NodeStatus::Completed,
            model_used,
            backend_used: Some(asr_out.backend_used),
            gpu_fallback_to_cpu: asr_out.gpu_fallback_to_cpu,
            config_hash: Some(config_hash),
            duration_ms: elapsed_ms,
            batches: 1,
            retries: 0,
            usage: None,
            cost_summary: Some(step_cost.clone()),
            input_cache_path: Some(wav_path.to_string_lossy().into_owned()),
            output_cache_path: Some(out_path.to_string_lossy().into_owned()),
            log_summary,
            sanitized_error: None,
            asr_trace: Some(route_trace),
            started_at: started_at.clone(),
            updated_at: Utc::now().to_rfc3339(),
        };
        self.db.upsert_node_run(&record)?;
        emit(PipelineEvent::NodeCompleted {
            task_id: task.id.clone(),
            node_id: node.id.clone(),
            record,
        });

        Ok((asr_out.document, out_path, step_cost))
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_llm_step(
        &self,
        task: &mut TaskRecord,
        node: &PipelineNode,
        step_index: usize,
        config_hash: String,
        input_doc: &SubtitleDocument,
        input_cache_path: Option<&Path>,
        settings: &AppSettings,
        llm_providers: &[LlmProviderConfig],
        pricing_ctx: &PricingContext,
        preserved_step_costs: &[StepCostSummary],
        cancel: &CancellationToken,
        emit: &EventSink,
    ) -> CoreResult<(SubtitleDocument, PathBuf, StepCostSummary)> {
        let _permit = acquire_cancellable_permit(&self.cloud_task_sem, cancel).await?;

        let started = Instant::now();
        let started_at = Some(Utc::now().to_rfc3339());
        let input_path_str = input_cache_path.map(|p| p.to_string_lossy().into_owned());
        let running = build_running_record(&task.id, node, &config_hash, Some("llm"), None);
        self.db.upsert_node_run(&running)?;
        emit(PipelineEvent::NodeStarted {
            task_id: task.id.clone(),
            node_id: node.id.clone(),
            step_index,
        });

        let Some(llm_cfg) = node.llm_config.as_ref() else {
            return self.record_node_failure(
                task,
                node,
                config_hash,
                None,
                Some("llm".to_string()),
                started.elapsed().as_millis() as u64,
                started_at.as_deref(),
                0,
                0,
                None,
                input_path_str,
                CoreError::InvalidWorkflow(format!("node '{}' missing llm_config", node.id)),
                emit,
            );
        };

        let client = match self.build_llm_client(
            settings,
            llm_providers,
            llm_cfg.model_override_id.as_deref(),
        ) {
            Ok(c) => c,
            Err(err) => {
                return self.record_node_failure(
                    task,
                    node,
                    config_hash,
                    llm_cfg.model_override_id.clone(),
                    Some("llm".to_string()),
                    started.elapsed().as_millis() as u64,
                    started_at.as_deref(),
                    0,
                    0,
                    None,
                    input_path_str,
                    err,
                    emit,
                );
            }
        };

        let task_id_owned = task.id.clone();
        let node_id_owned = node.id.clone();
        let node_name_owned = node.name.clone();
        let model_override_owned = llm_cfg.model_override_id.clone();
        let model_id_owned = client.model_id().to_string();
        let pricing_snapshot = pricing_ctx.clone();
        let preserved_costs = preserved_step_costs.to_vec();
        let telemetry_emitter = LlmTelemetryEmitter::new(
            task_id_owned,
            node_id_owned,
            node_name_owned,
            model_override_owned,
            model_id_owned,
            pricing_snapshot,
            preserved_costs,
            Arc::clone(emit),
        );
        let progress_cb = |update: NodeProgressUpdate| telemetry_emitter.handle(update);

        // Per-batch split decisions live next to the step caches so a cancelled or failed run can
        // resume without re-billing the batches that already succeeded.
        let split_cache_dir = self.cache.task_dir(&task.id).join("llm_batches");

        let (out_doc, node_status, telemetry_opt, log_summary) = match node.kind {
            NodeKind::SmartSplit => {
                match run_smart_split_with_telemetry(
                    input_doc,
                    llm_cfg,
                    &client,
                    task.global_context.as_deref(),
                    &task.target_language,
                    Some(split_cache_dir.as_path()),
                    cancel.clone(),
                    &progress_cb,
                )
                .await
                {
                    Ok((doc, outcome, tel)) => {
                        let (status, summary) = match outcome {
                            SmartSplitOutcome::Applied => (
                                NodeStatus::Completed,
                                Some(format!("cues={}", doc.cues.len())),
                            ),
                            SmartSplitOutcome::SkippedNoWordTimestamps => (
                                NodeStatus::Skipped,
                                Some("skipped: no word timestamps".to_string()),
                            ),
                        };
                        (doc, status, tel, summary)
                    }
                    Err(err) => {
                        return self.record_node_failure(
                            task,
                            node,
                            config_hash,
                            Some(client.model_id().to_string()),
                            Some("llm".to_string()),
                            started.elapsed().as_millis() as u64,
                            started_at.as_deref(),
                            0,
                            0,
                            None,
                            input_path_str,
                            err,
                            emit,
                        );
                    }
                }
            }
            NodeKind::LlmTransform => {
                match client
                    .execute_transform_node_with_telemetry(
                        input_doc,
                        llm_cfg,
                        task.global_context.as_deref(),
                        &task.target_language,
                        cancel.clone(),
                        &progress_cb,
                    )
                    .await
                {
                    Ok((doc, tel)) => {
                        let summary = Some(format!("cues={}", doc.cues.len()));
                        (doc, NodeStatus::Completed, Some(tel), summary)
                    }
                    Err(err) => {
                        return self.record_node_failure(
                            task,
                            node,
                            config_hash,
                            Some(client.model_id().to_string()),
                            Some("llm".to_string()),
                            started.elapsed().as_millis() as u64,
                            started_at.as_deref(),
                            0,
                            0,
                            None,
                            input_path_str,
                            err,
                            emit,
                        );
                    }
                }
            }
            NodeKind::ExtractAudio | NodeKind::Asr => unreachable!("handled in outer match"),
        };

        let elapsed_ms = started.elapsed().as_millis() as u64;
        let out_path = match self.cache.write_step_doc(&task.id, &node.id, &out_doc) {
            Ok(p) => p,
            Err(err) => {
                return self.record_node_failure(
                    task,
                    node,
                    config_hash,
                    Some(client.model_id().to_string()),
                    Some("llm".to_string()),
                    elapsed_ms,
                    started_at.as_deref(),
                    telemetry_opt.as_ref().map(|t| t.batches).unwrap_or(0),
                    telemetry_opt.as_ref().map(|t| t.retries).unwrap_or(0),
                    telemetry_opt.map(|t| t.usage),
                    input_path_str,
                    err,
                    emit,
                );
            }
        };

        let (step_cost, model_used, duration_ms, batches, retries, usage) = match telemetry_opt {
            Some(tel) => {
                let (pricing, is_local_free) = resolve_node_pricing(
                    pricing_ctx,
                    llm_cfg.model_override_id.as_deref(),
                    &tel.model_used,
                );
                let cost = compute_actual_step_cost(
                    &node.id,
                    &node.name,
                    &tel.usage,
                    pricing,
                    is_local_free,
                );
                (
                    cost,
                    Some(tel.model_used),
                    tel.duration_ms.max(elapsed_ms.min(1)),
                    tel.batches,
                    tel.retries,
                    Some(tel.usage),
                )
            }
            None => {
                let cost = compute_actual_asr_step_cost(
                    &node.id,
                    &node.name,
                    0,
                    &AsrPricingMode::LocalFree,
                );
                (cost, None, elapsed_ms, 0, 0, None)
            }
        };

        let record = NodeRunRecord {
            task_id: task.id.clone(),
            node_id: node.id.clone(),
            node_name: node.name.clone(),
            node_kind: node.kind,
            status: node_status,
            model_used,
            backend_used: Some("llm".to_string()),
            config_hash: Some(config_hash),
            duration_ms,
            batches,
            retries,
            usage,
            cost_summary: Some(step_cost.clone()),
            input_cache_path: input_path_str,
            output_cache_path: Some(out_path.to_string_lossy().into_owned()),
            log_summary,
            sanitized_error: None,
            gpu_fallback_to_cpu: false,
            asr_trace: None,
            started_at: started_at.clone(),
            updated_at: Utc::now().to_rfc3339(),
        };
        self.db.upsert_node_run(&record)?;
        emit(PipelineEvent::NodeCompleted {
            task_id: task.id.clone(),
            node_id: node.id.clone(),
            record,
        });

        Ok((out_doc, out_path, step_cost))
    }

    fn resolve_audio_input_path(
        &self,
        task: &TaskRecord,
        current_wav: Option<&PathBuf>,
    ) -> CoreResult<PathBuf> {
        if let Some(wav) = current_wav {
            if wav.is_file() {
                return Ok(wav.clone());
            }
        }
        let cached_wav = self.audio_cache_path(&task.id);
        if cached_wav.is_file() {
            return Ok(cached_wav);
        }
        let source = PathBuf::from(&task.source_media_path);
        if source
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("wav"))
            && source.is_file()
        {
            return Ok(source);
        }
        Err(CoreError::InvalidWorkflow(
            "extract_audio must run before ASR to produce WAV audio".to_string(),
        ))
    }

    fn resolve_optional_api_key(&self, api_key_secret_ref: &str) -> CoreResult<String> {
        if api_key_secret_ref.trim().is_empty() {
            return Ok(String::new());
        }
        Ok(self
            .secrets
            .get_secret(api_key_secret_ref)?
            .unwrap_or_default())
    }

    /// `true` when the AUTO 3-point probe is worth running for this step.
    ///
    /// Even when the answer is "no" (node override, explicit language, probe disabled, no enabled
    /// route, or no local probe model), the routing below still resolves a target, it just skips
    /// the detector and forwards AUTO untouched.
    fn should_run_pre_lid(
        &self,
        settings: &AppSettings,
        node: &PipelineNode,
        explicit_lang: Option<&str>,
    ) -> bool {
        if node.asr_config.as_ref().is_some_and(|cfg| !cfg.is_noop()) {
            return false;
        }
        if normalize_route_lang_key(explicit_lang).is_some() {
            return false;
        }
        if !settings.asr_auto_pre_detect {
            return false;
        }
        if self.assets_dir.is_none() {
            return false;
        }
        settings
            .asr_language_routes
            .values()
            .any(|route| route.enabled && !route.model_ref.trim().is_empty())
    }

    fn build_cloud_asr_client(
        &self,
        settings: &AppSettings,
        provider: &AsrProviderConfig,
    ) -> CoreResult<(CloudAsrClient, String)> {
        let api_key = self.resolve_optional_api_key(&provider.api_key_secret_ref)?;
        let ffmpeg_bin = resolve_ffmpeg_bin(settings)?;
        let mut client = CloudAsrClient::new(
            provider.clone(),
            api_key,
            ffmpeg_bin,
            settings.proxy_url.clone(),
        )?;
        if let Some(limit) = self.cloud_asr_chunk_limit_bytes {
            client = client.with_chunk_limit_bytes(limit);
        }
        Ok((client, provider.model.clone()))
    }

    fn build_llm_client(
        &self,
        settings: &AppSettings,
        llm_providers: &[LlmProviderConfig],
        model_override_id: Option<&str>,
    ) -> CoreResult<LlmClient> {
        let default_provider = match settings.default_llm_provider_id.as_deref() {
            Some(id) => llm_providers.iter().find(|p| p.id == id && p.enabled),
            None => llm_providers.iter().find(|p| p.enabled),
        };

        let (provider, model_id, supports_thinking) =
            if let Some(override_id) = model_override_id.map(str::trim).filter(|s| !s.is_empty()) {
                if let Some((p, m)) = default_provider
                    .and_then(|p| find_model_in_provider(p, override_id).map(|m| (p, m)))
                    .or_else(|| {
                        llm_providers
                            .iter()
                            .filter(|p| p.enabled)
                            .find_map(|p| find_model_in_provider(p, override_id).map(|m| (p, m)))
                    })
                {
                    (p, m.id.clone(), m.supports_thinking)
                } else if let Some(dp) = default_provider {
                    (dp, override_id.to_string(), false)
                } else {
                    return Err(CoreError::InvalidWorkflow(format!(
                        "no enabled LLM provider available for model '{override_id}'"
                    )));
                }
            } else {
                let dp = default_provider.ok_or_else(|| {
                    CoreError::InvalidWorkflow("no enabled default LLM provider configured".into())
                })?;
                let model_id = settings
                    .default_llm_model_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .or_else(|| {
                        dp.default_model_id
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToString::to_string)
                    })
                    .or_else(|| dp.models.first().map(|m| m.id.clone()))
                    .ok_or_else(|| {
                        CoreError::InvalidWorkflow("no LLM model id configured".to_string())
                    })?;
                let supports_thinking = find_model_in_provider(dp, &model_id)
                    .map(|m| m.supports_thinking)
                    .unwrap_or(false);
                (dp, model_id, supports_thinking)
            };

        let api_key = self.resolve_optional_api_key(&provider.api_key_secret_ref)?;
        LlmClient::new(
            provider.base_url.clone(),
            api_key,
            model_id,
            supports_thinking,
            settings.proxy_url.clone(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn record_node_failure<T>(
        &self,
        task: &mut TaskRecord,
        node: &PipelineNode,
        config_hash: String,
        model_used: Option<String>,
        backend_used: Option<String>,
        duration_ms: u64,
        started_at: Option<&str>,
        batches: u32,
        retries: u32,
        usage: Option<TokenUsage>,
        input_cache_path: Option<String>,
        err: CoreError,
        emit: &EventSink,
    ) -> CoreResult<T> {
        let is_cancel = err == CoreError::Cancelled;
        let sanitized_err_str = sanitize_secret_text(&err.to_string());
        let record = NodeRunRecord {
            task_id: task.id.clone(),
            node_id: node.id.clone(),
            node_name: node.name.clone(),
            node_kind: node.kind,
            status: if is_cancel {
                NodeStatus::Cancelled
            } else {
                NodeStatus::Failed
            },
            model_used,
            backend_used,
            config_hash: Some(config_hash),
            duration_ms,
            batches,
            retries,
            usage,
            cost_summary: None,
            input_cache_path,
            output_cache_path: None,
            log_summary: None,
            sanitized_error: (!is_cancel).then_some(sanitized_err_str.clone()),
            gpu_fallback_to_cpu: false,
            asr_trace: None,
            started_at: started_at.map(ToString::to_string),
            updated_at: Utc::now().to_rfc3339(),
        };
        self.db.upsert_node_run(&record)?;
        emit(PipelineEvent::NodeFailed {
            task_id: task.id.clone(),
            node_id: node.id.clone(),
            error: err.clone(),
        });

        self.handle_task_level_error(task, err, emit)
    }

    fn update_post_step_cost_summary(
        &self,
        task: &mut TaskRecord,
        step_index: usize,
        doc: &SubtitleDocument,
        completed_step_costs: &[StepCostSummary],
        pricing_ctx: &PricingContext,
        emit: &EventSink,
    ) -> CoreResult<()> {
        let has_remaining =
            has_remaining_enabled_nodes(&task.workflow_snapshot.nodes[step_index + 1..]);
        let summary = if has_remaining {
            let est_ctx = task_estimate_context(task);
            refine_post_asr_with_context(
                doc,
                &task.workflow_snapshot,
                completed_step_costs,
                pricing_ctx,
                &est_ctx,
            )
        } else {
            aggregate_task_cost(
                CostEstimateStage::Final,
                completed_step_costs.to_vec(),
                pricing_ctx.usd_to_cny_rate,
            )
        };
        task.cost_summary = Some(summary.clone());
        task.updated_at = Utc::now().to_rfc3339();
        self.db.update_task(task)?;
        emit(PipelineEvent::CostUpdated {
            task_id: task.id.clone(),
            cost_summary: summary,
        });
        Ok(())
    }

    fn handle_task_level_error<T>(
        &self,
        task: &mut TaskRecord,
        err: CoreError,
        emit: &EventSink,
    ) -> CoreResult<T> {
        let is_cancel = err == CoreError::Cancelled;
        let new_status = if is_cancel {
            TaskStatus::Cancelled
        } else {
            TaskStatus::Failed
        };
        task.status = new_status;
        task.error_summary = (!is_cancel).then_some(sanitize_secret_text(&err.to_string()));
        task.updated_at = Utc::now().to_rfc3339();
        let _ = self.db.update_task(task);
        emit(PipelineEvent::TaskStatusChanged {
            task_id: task.id.clone(),
            status: new_status,
        });
        Err(err)
    }
}

fn task_estimate_context(task: &TaskRecord) -> EstimateContext {
    EstimateContext::new(
        task.source_language.clone(),
        Some(task.target_language.clone()),
        task.global_context.clone(),
    )
}

/// Resolves the active `ffmpeg` binary path from settings or system `PATH`.
pub fn resolve_ffmpeg_bin(settings: &AppSettings) -> CoreResult<PathBuf> {
    if let Some(configured) = settings
        .ffmpeg_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let p = PathBuf::from(configured);
        if p.is_file() {
            return Ok(p);
        }
        return Err(CoreError::FfmpegMissing);
    }
    resolve_system_ffmpeg()
}

/// Resolves an optional `ffprobe` binary path from settings, sibling to `ffmpeg`, or system `PATH`.
pub fn resolve_ffprobe_bin_opt(settings: &AppSettings) -> Option<PathBuf> {
    if let Some(configured) = settings
        .ffprobe_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let p = PathBuf::from(configured);
        if p.is_file() {
            return Some(p);
        }
        return None;
    }
    if let Ok(ffmpeg_bin) = resolve_ffmpeg_bin(settings) {
        if let Some(dir) = ffmpeg_bin.parent() {
            for candidate in ["ffprobe.exe", "ffprobe"] {
                let p = dir.join(candidate);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    resolve_system_ffprobe().ok()
}

fn resolve_node_pricing<'a>(
    pricing_ctx: &'a PricingContext,
    model_override_id: Option<&str>,
    model_used: &str,
) -> (Option<&'a crate::models::ModelPricing>, bool) {
    if let Some(override_id) = model_override_id.map(str::trim).filter(|s| !s.is_empty()) {
        return pricing_ctx.resolve_llm_pricing(Some(override_id));
    }
    if pricing_ctx.default_model_id.is_some() {
        return pricing_ctx.resolve_llm_pricing(None);
    }
    pricing_ctx.resolve_llm_pricing(Some(model_used))
}

fn find_model_in_provider<'a>(
    provider: &'a LlmProviderConfig,
    model_id: &str,
) -> Option<&'a LlmModelConfig> {
    provider.models.iter().find(|m| m.id == model_id)
}

fn collect_preserved_step_costs(
    preserved_nodes: &[PipelineNode],
    existing_runs: &[NodeRunRecord],
) -> Vec<StepCostSummary> {
    let runs_by_id: HashMap<&str, &NodeRunRecord> = existing_runs
        .iter()
        .map(|run| (run.node_id.as_str(), run))
        .collect();
    preserved_nodes
        .iter()
        .filter_map(|node| {
            runs_by_id
                .get(node.id.as_str())
                .and_then(|run| run.cost_summary.clone())
        })
        .collect()
}

fn has_remaining_enabled_nodes(nodes: &[PipelineNode]) -> bool {
    nodes.iter().any(|n| n.enabled)
}

fn route_decision_tag(decision: crate::models::AsrRouteDecision) -> &'static str {
    use crate::models::AsrRouteDecision;
    match decision {
        AsrRouteDecision::NodeOverride => "node_override",
        AsrRouteDecision::LanguageRoute => "language_route",
        AsrRouteDecision::MixedFallback => "mixed_fallback",
        AsrRouteDecision::DegradedFallback => "degraded_fallback",
        AsrRouteDecision::DefaultFallback => "default_fallback",
    }
}

fn build_running_record(
    task_id: &str,
    node: &PipelineNode,
    config_hash: &str,
    backend_used: Option<&str>,
    model_used: Option<String>,
) -> NodeRunRecord {
    NodeRunRecord {
        task_id: task_id.to_string(),
        node_id: node.id.clone(),
        node_name: node.name.clone(),
        node_kind: node.kind,
        status: NodeStatus::Running,
        model_used,
        backend_used: backend_used.map(ToString::to_string),
        config_hash: Some(config_hash.to_string()),
        duration_ms: 0,
        batches: 0,
        retries: 0,
        usage: None,
        cost_summary: None,
        input_cache_path: None,
        output_cache_path: None,
        log_summary: None,
        sanitized_error: None,
        gpu_fallback_to_cpu: false,
        asr_trace: None,
        started_at: Some(Utc::now().to_rfc3339()),
        updated_at: Utc::now().to_rfc3339(),
    }
}

fn build_skipped_record(
    task_id: &str,
    node: &PipelineNode,
    config_hash: String,
    reason: &str,
) -> NodeRunRecord {
    NodeRunRecord {
        task_id: task_id.to_string(),
        node_id: node.id.clone(),
        node_name: node.name.clone(),
        node_kind: node.kind,
        status: NodeStatus::Skipped,
        model_used: None,
        backend_used: None,
        config_hash: Some(config_hash),
        duration_ms: 0,
        batches: 0,
        retries: 0,
        usage: None,
        cost_summary: None,
        input_cache_path: None,
        output_cache_path: None,
        log_summary: Some(reason.to_string()),
        sanitized_error: None,
        gpu_fallback_to_cpu: false,
        asr_trace: None,
        started_at: None,
        updated_at: Utc::now().to_rfc3339(),
    }
}

fn make_asr_progress_cb(
    task_id: &str,
    node_id: &str,
    emit: &EventSink,
) -> crate::asr::ProgressCallback {
    let tid = task_id.to_string();
    let nid = node_id.to_string();
    let sink = Arc::clone(emit);
    Arc::new(move |progress| {
        sink(PipelineEvent::NodeProgress {
            task_id: tid.clone(),
            node_id: nid.clone(),
            progress,
            completed_batches: None,
            total_batches: None,
            partial_usage: None,
        });
    })
}

async fn acquire_cancellable_permit(
    sem: &Arc<Semaphore>,
    cancel: &CancellationToken,
) -> CoreResult<OwnedSemaphorePermit> {
    if cancel.is_cancelled() {
        return Err(CoreError::Cancelled);
    }
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(CoreError::Cancelled),
        permit = Arc::clone(sem).acquire_owned() => permit.map_err(|_| CoreError::Other("scheduler semaphore closed".to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{SubtitleCue, WorkflowPreset, WorkflowSnapshot};
    use crate::pipeline::hash::compute_node_config_hash;
    use crate::storage::InMemorySecretStore;
    use std::sync::Mutex;

    #[test]
    fn pipeline_event_serializes_cleanly_and_step_detail_resolves_docs() {
        let ev = PipelineEvent::NodeStarted {
            task_id: "t1".into(),
            node_id: "asr".into(),
            step_index: 1,
        };
        let json = serde_json::to_string(&ev).unwrap();
        let decoded: PipelineEvent = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, ev);

        let tmp = tempfile::tempdir().unwrap();
        let db = Arc::new(AppDatabase::open_in_memory().unwrap());
        let cache = Arc::new(TaskCacheStore::new(tmp.path().join("cache")));
        let secrets = Arc::new(InMemorySecretStore::new());

        let preset = WorkflowPreset::builtin_presets()[1].clone();
        let task = TaskRecord::new_from_preset("t1", "clip.mp4", &preset);
        db.create_task(&task).unwrap();

        let asr_doc = SubtitleDocument {
            language: Some("en".into()),
            has_word_timestamps: false,
            cues: vec![SubtitleCue {
                id: 1,
                start_ms: 0,
                end_ms: 1000,
                source_text: "Hello".into(),
                target_text: None,
                words: None,
            }],
        };
        let proof_doc = SubtitleDocument {
            language: Some("en".into()),
            has_word_timestamps: false,
            cues: vec![SubtitleCue {
                id: 1,
                start_ms: 0,
                end_ms: 1000,
                source_text: "Hello!".into(),
                target_text: None,
                words: None,
            }],
        };
        let trans_doc = SubtitleDocument {
            language: Some("en".into()),
            has_word_timestamps: false,
            cues: vec![SubtitleCue {
                id: 1,
                start_ms: 0,
                end_ms: 1000,
                source_text: "Hello!".into(),
                target_text: Some("你好！".into()),
                words: None,
            }],
        };

        let asr_path = cache.write_step_doc("t1", "asr", &asr_doc).unwrap();
        let proof_path = cache
            .write_step_doc("t1", "proofread_source", &proof_doc)
            .unwrap();
        let trans_path = cache.write_step_doc("t1", "translate", &trans_doc).unwrap();

        // Mark smart_split as disabled/skipped so proofread_source reads from asr
        let mut updated = task.workflow_snapshot.clone();
        updated.nodes[2].enabled = false;
        db.update_task_snapshot("t1", &updated).unwrap();

        db.upsert_node_run(&NodeRunRecord {
            task_id: "t1".into(),
            node_id: "translate".into(),
            node_name: "Translate".into(),
            node_kind: NodeKind::LlmTransform,
            status: NodeStatus::Completed,
            model_used: Some("gpt-4o-mini".into()),
            backend_used: Some("llm".into()),
            config_hash: Some("h".into()),
            duration_ms: 120,
            batches: 1,
            retries: 0,
            usage: None,
            cost_summary: None,
            input_cache_path: Some(proof_path.to_string_lossy().into_owned()),
            output_cache_path: Some(trans_path.to_string_lossy().into_owned()),
            log_summary: None,
            sanitized_error: None,
            gpu_fallback_to_cpu: false,
            asr_trace: None,
            started_at: None,
            updated_at: "2026-11-28T10:00:00Z".into(),
        })
        .unwrap();

        let runner = PipelineRunner::new(db, cache, secrets);
        let proof_detail = runner.get_step_detail("t1", "proofread_source").unwrap();
        assert_eq!(proof_detail.status, NodeStatus::Pending);
        assert_eq!(proof_detail.input_doc, Some(asr_doc));
        assert_eq!(proof_detail.output_doc, Some(proof_doc.clone()));
        assert_eq!(proof_detail.cache_path, Some(proof_path));

        let trans_detail = runner.get_step_detail("t1", "translate").unwrap();
        assert_eq!(trans_detail.status, NodeStatus::Completed);
        assert_eq!(trans_detail.input_doc, Some(proof_doc));
        assert_eq!(trans_detail.output_doc, Some(trans_doc));
        assert_eq!(trans_detail.cache_path, Some(trans_path));
        let _ = asr_path;
    }

    #[tokio::test]
    async fn run_task_aborts_immediately_when_cancelled_and_guards_manual_proofread() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Arc::new(AppDatabase::open_in_memory().unwrap());
        let cache = Arc::new(TaskCacheStore::new(tmp.path().join("cache")));
        let secrets = Arc::new(InMemorySecretStore::new());
        let preset = WorkflowPreset::builtin_presets()[0].clone();
        let task = TaskRecord::new_from_preset("t-guard", "clip.mp4", &preset);
        db.create_task(&task).unwrap();

        cache
            .write_proofread("t-guard", &SubtitleDocument::sample_two_cues(), true)
            .unwrap();

        let runner = PipelineRunner::new(db, cache, secrets);
        let guard_err = runner
            .run_task(
                "t-guard",
                None,
                false,
                CancellationToken::new(),
                noop_event_sink(),
            )
            .await
            .unwrap_err();
        assert_eq!(guard_err, CoreError::ProofreadOverwriteRequiresConfirmation);

        let pre_cancel = CancellationToken::new();
        pre_cancel.cancel();
        let cancel_err = runner
            .run_task("t-guard", None, true, pre_cancel, noop_event_sink())
            .await
            .unwrap_err();
        assert_eq!(cancel_err, CoreError::Cancelled);
    }

    #[tokio::test]
    async fn pre_cancelled_run_task_persists_cancelled_status_and_emits_event() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Arc::new(AppDatabase::open_in_memory().unwrap());
        let cache = Arc::new(TaskCacheStore::new(tmp.path().join("cache")));
        let secrets = Arc::new(InMemorySecretStore::new());
        let preset = WorkflowPreset::builtin_presets()[0].clone();
        let task = TaskRecord::new_from_preset("t-precancel", "clip.mp4", &preset);
        db.create_task(&task).unwrap();

        let events = Arc::new(Mutex::new(Vec::new()));
        let events_sink = Arc::clone(&events);
        let emit: EventSink = Arc::new(move |ev| {
            events_sink.lock().unwrap().push(ev);
        });

        let runner = PipelineRunner::new(Arc::clone(&db), cache, secrets);
        let pre_cancel = CancellationToken::new();
        pre_cancel.cancel();

        let err = runner
            .run_task("t-precancel", None, false, pre_cancel, emit)
            .await
            .unwrap_err();
        assert_eq!(err, CoreError::Cancelled);

        let updated = db.get_task("t-precancel").unwrap().unwrap();
        assert_eq!(updated.status, TaskStatus::Cancelled);

        let captured = events.lock().unwrap();
        assert!(captured.iter().any(|ev| matches!(
            ev,
            PipelineEvent::TaskStatusChanged {
                task_id,
                status: TaskStatus::Cancelled,
            } if task_id == "t-precancel"
        )));
    }

    #[tokio::test]
    async fn post_step_cache_write_failure_transitions_running_task_to_failed() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Arc::new(AppDatabase::open_in_memory().unwrap());
        let cache = Arc::new(TaskCacheStore::new(tmp.path().join("cache")));
        let secrets = Arc::new(InMemorySecretStore::new());

        let asr_node = PipelineNode::asr_default();
        let mut disabled_translate = PipelineNode::default_translate();
        disabled_translate.enabled = false;

        let preset = WorkflowPreset::builtin_presets()[0].clone();
        let mut task = TaskRecord::new_from_preset("t-post-fail", "clip.mp4", &preset);
        task.workflow_snapshot =
            WorkflowSnapshot::with_nodes(vec![asr_node.clone(), disabled_translate]);
        db.create_task(&task).unwrap();

        let asr_hash = compute_node_config_hash(
            &asr_node,
            task.global_context.as_deref(),
            task.source_language.as_deref(),
            &task.target_language,
            task.selected_audio_track,
        );
        let asr_path = cache
            .write_step_doc(
                "t-post-fail",
                &asr_node.id,
                &SubtitleDocument::sample_two_cues(),
            )
            .unwrap();
        db.upsert_node_run(&NodeRunRecord {
            task_id: "t-post-fail".into(),
            node_id: asr_node.id.clone(),
            node_name: asr_node.name.clone(),
            node_kind: asr_node.kind,
            status: NodeStatus::Completed,
            model_used: Some("base".into()),
            backend_used: Some("local_whisper".into()),
            config_hash: Some(asr_hash),
            duration_ms: 50,
            batches: 1,
            retries: 0,
            usage: None,
            cost_summary: None,
            input_cache_path: None,
            output_cache_path: Some(asr_path.to_string_lossy().into_owned()),
            log_summary: None,
            sanitized_error: None,
            gpu_fallback_to_cpu: false,
            asr_trace: None,
            started_at: None,
            updated_at: "2026-11-28T10:00:00Z".into(),
        })
        .unwrap();

        // Block `write_proofread` post-execution by turning `proofread.json` into a non-empty directory.
        let blocking_dir = cache.task_dir("t-post-fail").join("proofread.json");
        std::fs::create_dir_all(&blocking_dir).unwrap();
        std::fs::write(blocking_dir.join("blocker.txt"), b"lock").unwrap();

        let events = Arc::new(Mutex::new(Vec::new()));
        let events_sink = Arc::clone(&events);
        let emit: EventSink = Arc::new(move |ev| {
            events_sink.lock().unwrap().push(ev);
        });

        let runner = PipelineRunner::new(Arc::clone(&db), cache, secrets);
        let res = runner
            .run_task("t-post-fail", None, true, CancellationToken::new(), emit)
            .await;
        assert!(res.is_err());

        let persisted = db.get_task("t-post-fail").unwrap().unwrap();
        assert_eq!(persisted.status, TaskStatus::Failed);
        assert!(persisted.error_summary.is_some());

        let captured = events.lock().unwrap();
        assert!(captured.iter().any(|ev| matches!(
            ev,
            PipelineEvent::TaskStatusChanged {
                task_id,
                status: TaskStatus::Running,
            } if task_id == "t-post-fail"
        )));
        assert!(captured.iter().any(|ev| matches!(
            ev,
            PipelineEvent::TaskStatusChanged {
                task_id,
                status: TaskStatus::Failed,
            } if task_id == "t-post-fail"
        )));
    }

    #[test]
    fn build_clients_allow_keyless_providers_with_empty_or_whitespace_secret_ref() {
        use crate::models::Currency;

        let tmp = tempfile::tempdir().unwrap();
        let fake_ffmpeg = tmp.path().join("ffmpeg.exe");
        std::fs::write(&fake_ffmpeg, b"").unwrap();

        let db = Arc::new(AppDatabase::open_in_memory().unwrap());
        let cache = Arc::new(TaskCacheStore::new(tmp.path().join("cache")));
        let secrets = Arc::new(InMemorySecretStore::new());
        let runner = PipelineRunner::new(db, cache, secrets);

        let mut settings = AppSettings {
            ffmpeg_path: Some(fake_ffmpeg.to_string_lossy().into_owned()),
            active_asr_mode: AsrMode::Cloud,
            active_cloud_asr_id: Some("local-whisper-http".into()),
            default_llm_provider_id: Some("ollama".into()),
            default_llm_model_id: Some("qwen2.5:14b".into()),
            ..AppSettings::default()
        };

        for empty_ref in ["", "   \t "] {
            let asr_provider = AsrProviderConfig {
                id: "local-whisper-http".into(),
                name: "Local Whisper Server".into(),
                base_url: "http://127.0.0.1:8080/v1".into(),
                model: "whisper-1".into(),
                api_key_secret_ref: empty_ref.into(),
                max_file_size_bytes: 24 * 1024 * 1024,
                price_per_minute: None,
                currency: Currency::Usd,
                enabled: true,
            };
            let (_asr_client, model_name) = runner
                .build_cloud_asr_client(&settings, &asr_provider)
                .expect("keyless cloud ASR client should build without secret lookup error");
            assert_eq!(model_name, "whisper-1");

            let llm_providers = vec![LlmProviderConfig {
                id: "ollama".into(),
                name: "Ollama".into(),
                base_url: "http://127.0.0.1:11434/v1".into(),
                api_key_secret_ref: empty_ref.into(),
                models: vec![LlmModelConfig {
                    id: "qwen2.5:14b".into(),
                    display_name: "Qwen 2.5 14B".into(),
                    supports_thinking: false,
                    pricing: None,
                    is_local_free: true,
                }],
                default_model_id: Some("qwen2.5:14b".into()),
                enabled: true,
            }];
            let llm_client = runner
                .build_llm_client(&settings, &llm_providers, None)
                .expect("keyless LLM client should build without secret lookup error");
            assert_eq!(llm_client.model_id(), "qwen2.5:14b");
        }

        // Non-empty invalid secret ref still delegates to SecretStore validation.
        settings.default_llm_provider_id = Some("bad-ref".into());
        let bad_llm = vec![LlmProviderConfig {
            id: "bad-ref".into(),
            name: "Bad Ref".into(),
            base_url: "http://127.0.0.1:11434/v1".into(),
            api_key_secret_ref: "../escape".into(),
            models: vec![LlmModelConfig {
                id: "m1".into(),
                display_name: "M1".into(),
                supports_thinking: false,
                pricing: None,
                is_local_free: true,
            }],
            default_model_id: Some("m1".into()),
            enabled: true,
        }];
        let err = runner
            .build_llm_client(&settings, &bad_llm, None)
            .unwrap_err();
        assert!(matches!(err, CoreError::Storage(_)));
    }

    /// Registers a real (stub) binary + model so routing resolves a local fallback target.
    fn configure_local_asr_fixture(settings: &mut AppSettings, dir: &Path) {
        let bin = dir.join(if cfg!(windows) {
            "whisper-cli.exe"
        } else {
            "whisper-cli"
        });
        let model = dir.join("ggml-small-q5_1.bin");
        std::fs::write(&bin, b"stub").unwrap();
        std::fs::write(&model, b"stub").unwrap();
        settings.local_asr.whisper_bin_path = Some(bin.to_string_lossy().into_owned());
        settings.local_asr.cpu_whisper_bin_path = Some(bin.to_string_lossy().into_owned());
        settings.local_asr.model_path = Some(model.to_string_lossy().into_owned());
        settings.configured_local_models = vec![crate::models::ConfiguredLocalModel {
            id: "local-test".into(),
            display_name: "small".into(),
            file_name: "ggml-small-q5_1.bin".into(),
            path: model.to_string_lossy().into_owned(),
            size_bytes: 4,
            source: crate::models::LocalModelSource::Managed,
            quantization: "Q5_1".into(),
            arch: crate::models::WhisperModelArch::Multilingual,
            official_tier: Some("small".into()),
        }];
        settings.asr_fallback_model_ref = Some("local:local-test".into());
    }

    #[tokio::test]
    async fn full_rerun_from_step_zero_clears_stale_final_cost_when_cancelled_before_asr() {
        use crate::models::{Currency, MediaProbe, ModelPricing, PriceState};

        let tmp = tempfile::tempdir().unwrap();
        let dummy_wav = tmp.path().join("clip.wav");
        std::fs::write(&dummy_wav, b"RIFF").unwrap();
        let dummy_wav_str = dummy_wav.to_string_lossy().into_owned();
        let db = Arc::new(AppDatabase::open_in_memory().unwrap());
        let cache = Arc::new(TaskCacheStore::new(tmp.path().join("cache")));
        let secrets = Arc::new(InMemorySecretStore::new());

        let mut settings = db.load_settings().unwrap();
        settings.ffprobe_path = Some(
            tmp.path()
                .join("missing-ffprobe.exe")
                .to_string_lossy()
                .into_owned(),
        );
        configure_local_asr_fixture(&mut settings, tmp.path());
        settings.default_llm_provider_id = Some("p1".into());
        settings.default_llm_model_id = Some("m1".into());
        db.save_settings(&settings).unwrap();

        db.upsert_llm_provider(&LlmProviderConfig {
            id: "p1".into(),
            name: "Mock".into(),
            base_url: "http://127.0.0.1:1/v1".into(),
            api_key_secret_ref: String::new(),
            models: vec![LlmModelConfig {
                id: "m1".into(),
                display_name: "M1".into(),
                supports_thinking: false,
                pricing: Some(ModelPricing {
                    input_per_million: 1.0,
                    cached_input_per_million: None,
                    output_per_million: 2.0,
                    currency: Currency::Usd,
                }),
                is_local_free: false,
            }],
            default_model_id: Some("m1".into()),
            enabled: true,
        })
        .unwrap();

        let mut extract_disabled = PipelineNode::extract_audio_default();
        extract_disabled.enabled = false;
        let asr_node = PipelineNode::asr_default();
        let translate_node = PipelineNode::default_translate();
        let snapshot =
            WorkflowSnapshot::with_nodes(vec![extract_disabled, asr_node, translate_node]);

        let stale_final = aggregate_task_cost(
            CostEstimateStage::Final,
            vec![StepCostSummary {
                node_id: "translate".into(),
                node_name: "Translate".into(),
                price_state: PriceState::Actual,
                currency: Some(Currency::Usd),
                estimated_tokens_min: None,
                estimated_tokens_max: None,
                usage: Some(TokenUsage {
                    prompt_tokens: 5_000,
                    completion_tokens: 1_000,
                    cached_tokens: None,
                    reasoning_tokens: None,
                }),
                actual_cost: Some(0.95),
                cache_hit_rate: None,
                cache_savings: None,
                estimated_duration_ms_min: None,
                estimated_duration_ms_max: None,
            }],
            None,
        );

        let preset = WorkflowPreset::builtin_presets()[0].clone();
        // Case A: no media_probe -> rerun_from=Some(0) cancelled before ASR leaves cost_summary = None.
        let mut task_no_probe =
            TaskRecord::new_from_preset("t-rerun0-none", &dummy_wav_str, &preset);
        task_no_probe.workflow_snapshot = snapshot.clone();
        task_no_probe.status = TaskStatus::Completed;
        task_no_probe.cost_summary = Some(stale_final.clone());
        db.create_task(&task_no_probe).unwrap();

        let runner = PipelineRunner::new(Arc::clone(&db), Arc::clone(&cache), secrets);
        let cancel_a = CancellationToken::new();
        let cancel_a_sink = cancel_a.clone();
        let emit_a: EventSink = Arc::new(move |ev| {
            if matches!(ev, PipelineEvent::NodeStarted { ref node_id, .. } if node_id == "asr") {
                cancel_a_sink.cancel();
            }
        });
        let err_a = runner
            .run_task("t-rerun0-none", Some(0), true, cancel_a, emit_a)
            .await
            .unwrap_err();
        assert_eq!(err_a, CoreError::Cancelled);
        let persisted_a = db.get_task("t-rerun0-none").unwrap().unwrap();
        assert_eq!(persisted_a.status, TaskStatus::Cancelled);
        assert_eq!(persisted_a.cost_summary, None);

        // Case B: with media_probe -> rerun_from=Some(0) recalculates PreRun and drops stale Final.
        let mut task_probed =
            TaskRecord::new_from_preset("t-rerun0-probe", &dummy_wav_str, &preset);
        task_probed.workflow_snapshot = snapshot;
        task_probed.media_probe = Some(MediaProbe {
            path: dummy_wav_str,
            format_name: "wav".into(),
            duration_ms: 120_000,
            width: 0,
            height: 0,
            size_bytes: 2048,
            video_codec: None,
            audio_tracks: vec![],
        });
        task_probed.status = TaskStatus::Completed;
        task_probed.cost_summary = Some(stale_final);
        db.create_task(&task_probed).unwrap();

        let cancel_b = CancellationToken::new();
        let cancel_b_sink = cancel_b.clone();
        let events_b = Arc::new(Mutex::new(Vec::new()));
        let events_b_sink = Arc::clone(&events_b);
        let emit_b: EventSink = Arc::new(move |ev| {
            events_b_sink.lock().unwrap().push(ev.clone());
            if matches!(ev, PipelineEvent::NodeStarted { ref node_id, .. } if node_id == "asr") {
                cancel_b_sink.cancel();
            }
        });
        let err_b = runner
            .run_task("t-rerun0-probe", Some(0), true, cancel_b, emit_b)
            .await
            .unwrap_err();
        assert_eq!(err_b, CoreError::Cancelled);
        let persisted_b = db.get_task("t-rerun0-probe").unwrap().unwrap();
        assert_eq!(persisted_b.status, TaskStatus::Cancelled);
        let summary_b = persisted_b.cost_summary.expect("PreRun cost summary");
        assert_eq!(summary_b.stage, CostEstimateStage::PreRun);
        assert_eq!(summary_b.total_usage, TokenUsage::default());
        assert!(events_b.lock().unwrap().iter().any(|ev| matches!(
            ev,
            PipelineEvent::CostUpdated { task_id, cost_summary }
            if task_id == "t-rerun0-probe" && cost_summary.stage == CostEstimateStage::PreRun
        )));
    }

    #[tokio::test]
    async fn partial_rerun_after_asr_persists_refreshed_post_asr_cost_on_cancel() {
        use crate::models::{Currency, ModelPricing, PriceState};

        let tmp = tempfile::tempdir().unwrap();
        let db = Arc::new(AppDatabase::open_in_memory().unwrap());
        let cache = Arc::new(TaskCacheStore::new(tmp.path().join("cache")));
        let secrets = Arc::new(InMemorySecretStore::new());

        let mut settings = db.load_settings().unwrap();
        settings.default_llm_provider_id = Some("p1".into());
        settings.default_llm_model_id = Some("m1".into());
        db.save_settings(&settings).unwrap();

        db.upsert_llm_provider(&LlmProviderConfig {
            id: "p1".into(),
            name: "Mock".into(),
            base_url: "http://127.0.0.1:1/v1".into(),
            api_key_secret_ref: String::new(),
            models: vec![LlmModelConfig {
                id: "m1".into(),
                display_name: "M1".into(),
                supports_thinking: false,
                pricing: Some(ModelPricing {
                    input_per_million: 1.0,
                    cached_input_per_million: None,
                    output_per_million: 2.0,
                    currency: Currency::Usd,
                }),
                is_local_free: false,
            }],
            default_model_id: Some("m1".into()),
            enabled: true,
        })
        .unwrap();

        let mut extract_disabled = PipelineNode::extract_audio_default();
        extract_disabled.enabled = false;
        let asr_node = PipelineNode::asr_default();
        let translate_node = PipelineNode::default_translate();
        let snapshot = WorkflowSnapshot::with_nodes(vec![
            extract_disabled.clone(),
            asr_node.clone(),
            translate_node.clone(),
        ]);

        let preset = WorkflowPreset::builtin_presets()[0].clone();
        let mut task = TaskRecord::new_from_preset("t-partial-cost", "clip.mp4", &preset);
        task.workflow_snapshot = snapshot;

        let extract_hash = compute_node_config_hash(
            &extract_disabled,
            task.global_context.as_deref(),
            task.source_language.as_deref(),
            &task.target_language,
            task.selected_audio_track,
        );
        let asr_hash = compute_node_config_hash(
            &asr_node,
            task.global_context.as_deref(),
            task.source_language.as_deref(),
            &task.target_language,
            task.selected_audio_track,
        );
        let translate_hash = compute_node_config_hash(
            &translate_node,
            task.global_context.as_deref(),
            task.source_language.as_deref(),
            &task.target_language,
            task.selected_audio_track,
        );

        let asr_step_cost = StepCostSummary {
            node_id: asr_node.id.clone(),
            node_name: asr_node.name.clone(),
            price_state: PriceState::Actual,
            currency: Some(Currency::Usd),
            estimated_tokens_min: None,
            estimated_tokens_max: None,
            usage: None,
            actual_cost: Some(0.05),
            cache_hit_rate: None,
            cache_savings: None,
            estimated_duration_ms_min: None,
            estimated_duration_ms_max: None,
        };
        let old_translate_cost = StepCostSummary {
            node_id: translate_node.id.clone(),
            node_name: translate_node.name.clone(),
            price_state: PriceState::Actual,
            currency: Some(Currency::Usd),
            estimated_tokens_min: None,
            estimated_tokens_max: None,
            usage: Some(TokenUsage {
                prompt_tokens: 4_000,
                completion_tokens: 1_000,
                cached_tokens: None,
                reasoning_tokens: None,
            }),
            actual_cost: Some(0.80),
            cache_hit_rate: None,
            cache_savings: None,
            estimated_duration_ms_min: None,
            estimated_duration_ms_max: None,
        };
        task.status = TaskStatus::Completed;
        task.cost_summary = Some(aggregate_task_cost(
            CostEstimateStage::Final,
            vec![asr_step_cost.clone(), old_translate_cost.clone()],
            None,
        ));
        db.create_task(&task).unwrap();

        let asr_path = cache
            .write_step_doc(
                "t-partial-cost",
                &asr_node.id,
                &SubtitleDocument::sample_two_cues(),
            )
            .unwrap();
        let trans_path = cache
            .write_step_doc(
                "t-partial-cost",
                &translate_node.id,
                &SubtitleDocument::sample_two_cues(),
            )
            .unwrap();

        db.upsert_node_run(&build_skipped_record(
            "t-partial-cost",
            &extract_disabled,
            extract_hash,
            "disabled",
        ))
        .unwrap();
        db.upsert_node_run(&NodeRunRecord {
            task_id: "t-partial-cost".into(),
            node_id: asr_node.id.clone(),
            node_name: asr_node.name.clone(),
            node_kind: asr_node.kind,
            status: NodeStatus::Completed,
            model_used: Some("whisper-1".into()),
            backend_used: Some("cloud".into()),
            config_hash: Some(asr_hash),
            duration_ms: 100,
            batches: 1,
            retries: 0,
            usage: None,
            cost_summary: Some(asr_step_cost),
            input_cache_path: None,
            output_cache_path: Some(asr_path.to_string_lossy().into_owned()),
            log_summary: None,
            sanitized_error: None,
            gpu_fallback_to_cpu: false,
            asr_trace: None,
            started_at: None,
            updated_at: "2026-11-28T10:00:00Z".into(),
        })
        .unwrap();
        db.upsert_node_run(&NodeRunRecord {
            task_id: "t-partial-cost".into(),
            node_id: translate_node.id.clone(),
            node_name: translate_node.name.clone(),
            node_kind: translate_node.kind,
            status: NodeStatus::Completed,
            model_used: Some("m1".into()),
            backend_used: Some("llm".into()),
            config_hash: Some(translate_hash),
            duration_ms: 100,
            batches: 1,
            retries: 0,
            usage: old_translate_cost.usage.clone(),
            cost_summary: Some(old_translate_cost),
            input_cache_path: Some(asr_path.to_string_lossy().into_owned()),
            output_cache_path: Some(trans_path.to_string_lossy().into_owned()),
            log_summary: None,
            sanitized_error: None,
            gpu_fallback_to_cpu: false,
            asr_trace: None,
            started_at: None,
            updated_at: "2026-11-28T10:00:01Z".into(),
        })
        .unwrap();

        let runner = PipelineRunner::new(Arc::clone(&db), cache, secrets);
        let cancel = CancellationToken::new();
        let cancel_sink = cancel.clone();
        let events = Arc::new(Mutex::new(Vec::new()));
        let events_sink = Arc::clone(&events);
        let emit: EventSink = Arc::new(move |ev| {
            events_sink.lock().unwrap().push(ev.clone());
            if matches!(ev, PipelineEvent::NodeStarted { ref node_id, .. } if node_id == "translate")
            {
                cancel_sink.cancel();
            }
        });

        let err = runner
            .run_task("t-partial-cost", Some(2), true, cancel, emit)
            .await
            .unwrap_err();
        assert_eq!(err, CoreError::Cancelled);

        let persisted = db.get_task("t-partial-cost").unwrap().unwrap();
        assert_eq!(persisted.status, TaskStatus::Cancelled);
        let summary = persisted.cost_summary.expect("PostAsr cost summary");
        assert_eq!(summary.stage, CostEstimateStage::PostAsr);
        assert_eq!(summary.total_usage, TokenUsage::default());
        assert_eq!(summary.steps.len(), 2);
        assert_eq!(summary.steps[0].node_id, "asr");
        assert_eq!(summary.steps[0].price_state, PriceState::Actual);
        assert_eq!(summary.steps[0].actual_cost, Some(0.05));
        assert_eq!(summary.steps[1].node_id, "translate");
        assert!(matches!(
            summary.steps[1].price_state,
            PriceState::EstimatedRange { .. }
        ));
        assert_eq!(summary.totals_by_currency[0].actual_spent, 0.05);

        let captured = events.lock().unwrap();
        let running_pos = captured
            .iter()
            .position(|ev| {
                matches!(
                    ev,
                    PipelineEvent::TaskStatusChanged {
                        task_id,
                        status: TaskStatus::Running,
                    } if task_id == "t-partial-cost"
                )
            })
            .expect("Running event");
        assert!(matches!(
            captured.get(running_pos + 1),
            Some(PipelineEvent::CostUpdated { task_id, cost_summary })
            if task_id == "t-partial-cost" && cost_summary.stage == CostEstimateStage::PostAsr
        ));
    }

    fn make_single_node_task(
        db: &AppDatabase,
        task_id: &str,
        node: PipelineNode,
        source_language: Option<&str>,
        audio_track: usize,
        status: TaskStatus,
    ) -> TaskRecord {
        let preset = WorkflowPreset::builtin_presets()[0].clone();
        let mut task = TaskRecord::new_from_preset(task_id, "clip.mp4", &preset);
        task.workflow_snapshot = WorkflowSnapshot::with_nodes(vec![node]);
        task.source_language = source_language.map(ToString::to_string);
        task.selected_audio_track = audio_track;
        task.status = status;
        db.create_task(&task).unwrap();
        task
    }

    fn insert_test_run(
        db: &AppDatabase,
        task_id: &str,
        node: &PipelineNode,
        node_kind: NodeKind,
        config_hash: String,
        status: NodeStatus,
    ) {
        db.upsert_node_run(&NodeRunRecord {
            task_id: task_id.to_string(),
            node_id: node.id.clone(),
            node_name: node.name.clone(),
            node_kind,
            status,
            model_used: None,
            backend_used: Some("test".to_string()),
            config_hash: Some(config_hash),
            duration_ms: 10,
            batches: 1,
            retries: 0,
            usage: None,
            cost_summary: None,
            input_cache_path: None,
            output_cache_path: None,
            log_summary: None,
            sanitized_error: None,
            gpu_fallback_to_cpu: false,
            asr_trace: None,
            started_at: None,
            updated_at: "2026-12-13T00:00:00Z".to_string(),
        })
        .unwrap();
    }

    fn test_runner_fixture() -> (
        Arc<AppDatabase>,
        Arc<TaskCacheStore>,
        PipelineRunner,
        tempfile::TempDir,
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let db = Arc::new(AppDatabase::open_in_memory().unwrap());
        let cache = Arc::new(TaskCacheStore::new(tmp.path().join("cache")));
        let secrets = Arc::new(InMemorySecretStore::new());
        let runner = PipelineRunner::new(
            Arc::clone(&db),
            Arc::clone(&cache),
            Arc::clone(&secrets) as Arc<dyn SecretStore>,
        );
        (db, cache, runner, tmp)
    }

    #[test]
    fn preflight_matches_node_runs_by_node_id_across_reorder_insert_and_delete() {
        let (db, cache, runner, _tmp) = test_runner_fixture();

        let asr_node = PipelineNode::asr_default();
        let translate_node = PipelineNode::default_translate();
        let snapshot = WorkflowSnapshot::with_nodes(vec![asr_node.clone(), translate_node.clone()]);

        let asr_hash = compute_node_config_hash(&asr_node, None, None, "zh-CN", 0);
        let translate_hash = compute_node_config_hash(&translate_node, None, None, "zh-CN", 0);

        // Runs stored in the opposite order of the snapshot nodes.
        let mut order_task = TaskRecord::new_from_preset(
            "t-order",
            "clip.mp4",
            &WorkflowPreset::builtin_presets()[0],
        );
        order_task.workflow_snapshot = snapshot.clone();
        order_task.status = TaskStatus::Completed;
        db.create_task(&order_task).unwrap();
        cache
            .write_step_doc(
                "t-order",
                &asr_node.id,
                &SubtitleDocument::sample_two_cues(),
            )
            .unwrap();
        cache
            .write_step_doc(
                "t-order",
                &translate_node.id,
                &SubtitleDocument::sample_two_cues(),
            )
            .unwrap();
        let asr_cost = compute_actual_asr_step_cost(
            &asr_node.id,
            &asr_node.name,
            1000,
            &AsrPricingMode::LocalFree,
        );
        let translate_cost = compute_actual_asr_step_cost(
            &translate_node.id,
            &translate_node.name,
            1000,
            &AsrPricingMode::LocalFree,
        );
        let mut translate_run_record = NodeRunRecord {
            task_id: "t-order".to_string(),
            node_id: translate_node.id.clone(),
            node_name: translate_node.name.clone(),
            node_kind: translate_node.kind,
            status: NodeStatus::Completed,
            model_used: None,
            backend_used: None,
            config_hash: Some(translate_hash.clone()),
            duration_ms: 10,
            batches: 1,
            retries: 0,
            usage: None,
            cost_summary: Some(translate_cost.clone()),
            input_cache_path: None,
            output_cache_path: None,
            log_summary: None,
            sanitized_error: None,
            gpu_fallback_to_cpu: false,
            asr_trace: None,
            started_at: None,
            updated_at: "2026-12-13T00:00:00Z".to_string(),
        };
        db.upsert_node_run(&translate_run_record).unwrap();
        translate_run_record.node_id = asr_node.id.clone();
        translate_run_record.node_name = asr_node.name.clone();
        translate_run_record.node_kind = asr_node.kind;
        translate_run_record.config_hash = Some(asr_hash.clone());
        translate_run_record.cost_summary = Some(asr_cost.clone());
        db.upsert_node_run(&translate_run_record).unwrap();

        let runs = db.list_node_runs("t-order").unwrap();
        let preserved =
            collect_preserved_step_costs(&order_task.workflow_snapshot.nodes[..1], &runs);
        assert_eq!(preserved.len(), 1);
        assert_eq!(
            preserved[0].node_id, "asr",
            "preserved costs must follow snapshot node ids, not run row order"
        );

        let outcome = runner.inspect_run_preflight("t-order", None, true).unwrap();
        assert_eq!(outcome.invalidated_from, None);
        assert_eq!(outcome.invalidation_reason, None);

        // Inserting a brand-new node in front invalidates at that index with `TopologyChanged`.
        let inserted_snapshot = WorkflowSnapshot::with_nodes(vec![
            PipelineNode::extract_audio_default(),
            asr_node.clone(),
            translate_node.clone(),
        ]);
        let mut insert_task = TaskRecord::new_from_preset(
            "t-insert",
            "clip.mp4",
            &WorkflowPreset::builtin_presets()[0],
        );
        insert_task.workflow_snapshot = inserted_snapshot;
        insert_task.status = TaskStatus::Completed;
        db.create_task(&insert_task).unwrap();
        insert_test_run(
            &db,
            "t-insert",
            &asr_node,
            NodeKind::Asr,
            asr_hash.clone(),
            NodeStatus::Completed,
        );
        insert_test_run(
            &db,
            "t-insert",
            &translate_node,
            NodeKind::LlmTransform,
            translate_hash.clone(),
            NodeStatus::Completed,
        );
        let inserted = runner
            .inspect_run_preflight("t-insert", None, true)
            .unwrap();
        assert_eq!(inserted.invalidated_from, Some(0));
        assert_eq!(
            inserted.invalidation_reason,
            Some(InvalidationReason::TopologyChanged)
        );

        // Deleting the trailing node leaves a harmless leftover run: invalidation at the end, not 0.
        let deleted_snapshot = WorkflowSnapshot::with_nodes(vec![asr_node.clone()]);
        let mut delete_task = TaskRecord::new_from_preset(
            "t-delete",
            "clip.mp4",
            &WorkflowPreset::builtin_presets()[0],
        );
        delete_task.workflow_snapshot = deleted_snapshot;
        delete_task.status = TaskStatus::Completed;
        db.create_task(&delete_task).unwrap();
        cache
            .write_step_doc(
                "t-delete",
                &asr_node.id,
                &SubtitleDocument::sample_two_cues(),
            )
            .unwrap();
        insert_test_run(
            &db,
            "t-delete",
            &asr_node,
            NodeKind::Asr,
            asr_hash,
            NodeStatus::Completed,
        );
        insert_test_run(
            &db,
            "t-delete",
            &translate_node,
            NodeKind::LlmTransform,
            translate_hash,
            NodeStatus::Completed,
        );
        let deleted = runner
            .inspect_run_preflight("t-delete", None, true)
            .unwrap();
        assert_eq!(deleted.invalidated_from, Some(1));
        assert_eq!(
            deleted.invalidation_reason,
            Some(InvalidationReason::TopologyChanged)
        );
    }

    #[test]
    fn preflight_classifies_distinct_invalidation_reasons() {
        let (db, cache, runner, _tmp) = test_runner_fixture();

        // A configured fallback gives the ASR node a routing signature suffix.
        let mut settings = db.load_settings().unwrap();
        settings.asr_fallback_model_ref = Some("local:probe-model".to_string());
        db.save_settings(&settings).unwrap();

        let asr_node = PipelineNode::asr_default();
        let intrinsic = compute_node_config_hash(&asr_node, None, None, "zh-CN", 0);
        let sig = crate::pipeline::hash::compute_asr_routing_signature(&settings, None, None);
        let expected_asr_hash = compute_node_config_hash_with_asr_routing(
            &asr_node,
            None,
            None,
            "zh-CN",
            0,
            sig.as_deref(),
        );

        // 1. Global ASR routing drift: same intrinsic prefix, different routing suffix.
        make_single_node_task(
            &db,
            "t-reason-global",
            asr_node.clone(),
            None,
            0,
            TaskStatus::Completed,
        );
        insert_test_run(
            &db,
            "t-reason-global",
            &asr_node,
            NodeKind::Asr,
            format!("{intrinsic}:stale-routing"),
            NodeStatus::Completed,
        );
        let global = runner
            .inspect_run_preflight("t-reason-global", None, true)
            .unwrap();
        assert_eq!(
            global.invalidation_reason,
            Some(InvalidationReason::GlobalAsrChanged)
        );
        assert_eq!(global.invalidated_from, Some(0));

        // 2. Node config edit: a different intrinsic digest on the same node.
        make_single_node_task(
            &db,
            "t-reason-node",
            asr_node.clone(),
            Some("ja"),
            0,
            TaskStatus::Completed,
        );
        let english_hash = compute_node_config_hash(&asr_node, None, Some("en"), "zh-CN", 0);
        insert_test_run(
            &db,
            "t-reason-node",
            &asr_node,
            NodeKind::Asr,
            english_hash,
            NodeStatus::Completed,
        );
        let node_edit = runner
            .inspect_run_preflight("t-reason-node", None, true)
            .unwrap();
        assert_eq!(
            node_edit.invalidation_reason,
            Some(InvalidationReason::NodeConfigChanged)
        );

        // 3. Task params edit: the selected audio track changed for extract_audio.
        let extract_node = PipelineNode::extract_audio_default();
        make_single_node_task(
            &db,
            "t-reason-params",
            extract_node.clone(),
            None,
            1,
            TaskStatus::Completed,
        );
        let track_zero_hash = compute_node_config_hash(&extract_node, None, None, "", 0);
        insert_test_run(
            &db,
            "t-reason-params",
            &extract_node,
            NodeKind::ExtractAudio,
            track_zero_hash,
            NodeStatus::Completed,
        );
        let params = runner
            .inspect_run_preflight("t-reason-params", None, true)
            .unwrap();
        assert_eq!(
            params.invalidation_reason,
            Some(InvalidationReason::TaskParamsChanged)
        );

        // 4. Cache artifact deleted while hash and status still match.
        make_single_node_task(
            &db,
            "t-reason-cache",
            asr_node.clone(),
            None,
            0,
            TaskStatus::Completed,
        );
        insert_test_run(
            &db,
            "t-reason-cache",
            &asr_node,
            NodeKind::Asr,
            expected_asr_hash.clone(),
            NodeStatus::Completed,
        );
        let missing = runner
            .inspect_run_preflight("t-reason-cache", None, true)
            .unwrap();
        assert_eq!(
            missing.invalidation_reason,
            Some(InvalidationReason::CacheMissing)
        );

        // 5. Prior run never completed (cancelled/failed row with a matching hash).
        make_single_node_task(
            &db,
            "t-reason-incomplete",
            asr_node.clone(),
            None,
            0,
            TaskStatus::Completed,
        );
        insert_test_run(
            &db,
            "t-reason-incomplete",
            &asr_node,
            NodeKind::Asr,
            intrinsic.clone(),
            NodeStatus::Cancelled,
        );
        let incomplete = runner
            .inspect_run_preflight("t-reason-incomplete", None, true)
            .unwrap();
        assert_eq!(
            incomplete.invalidation_reason,
            Some(InvalidationReason::PreviousRunIncomplete)
        );

        // 6. Topology change: the run occupying this node id has a different kind.
        make_single_node_task(
            &db,
            "t-reason-topology",
            asr_node.clone(),
            None,
            0,
            TaskStatus::Completed,
        );
        insert_test_run(
            &db,
            "t-reason-topology",
            &asr_node,
            NodeKind::LlmTransform,
            intrinsic.clone(),
            NodeStatus::Completed,
        );
        let topology = runner
            .inspect_run_preflight("t-reason-topology", None, true)
            .unwrap();
        assert_eq!(
            topology.invalidation_reason,
            Some(InvalidationReason::TopologyChanged)
        );

        // 7. A fully valid cache reports no reason at all.
        make_single_node_task(
            &db,
            "t-reason-valid",
            asr_node.clone(),
            None,
            0,
            TaskStatus::Completed,
        );
        cache
            .write_step_doc(
                "t-reason-valid",
                &asr_node.id,
                &SubtitleDocument::sample_two_cues(),
            )
            .unwrap();
        insert_test_run(
            &db,
            "t-reason-valid",
            &asr_node,
            NodeKind::Asr,
            expected_asr_hash,
            NodeStatus::Completed,
        );
        let valid = runner
            .inspect_run_preflight("t-reason-valid", None, true)
            .unwrap();
        assert_eq!(valid.invalidated_from, None);
        assert_eq!(valid.invalidation_reason, None);
    }

    #[test]
    fn llm_telemetry_emitter_throttles_progress_and_emits_partial_cost() {
        use crate::models::{Currency, ModelPricing, PriceState};

        let captured = Arc::new(Mutex::new(Vec::new()));
        let sink_captured = Arc::clone(&captured);
        let emit: EventSink = Arc::new(move |ev| {
            sink_captured.lock().unwrap().push(ev);
        });
        let pricing = PricingContext::new(AsrPricingMode::LocalFree).with_default_llm(
            Some("m1".to_string()),
            Some(ModelPricing {
                input_per_million: 1.0,
                cached_input_per_million: None,
                output_per_million: 2.0,
                currency: Currency::Usd,
            }),
            false,
        );
        let emitter = LlmTelemetryEmitter::new(
            "t-progress".to_string(),
            "translate".to_string(),
            "Translate".to_string(),
            None,
            "m1".to_string(),
            pricing,
            Vec::new(),
            emit,
        );

        let usage = |prompt_tokens: u64, completion_tokens: u64| TokenUsage {
            prompt_tokens,
            completion_tokens,
            cached_tokens: None,
            reasoning_tokens: None,
        };

        emitter.handle(NodeProgressUpdate {
            progress: 0.25,
            completed_batches: 1,
            total_batches: 4,
            accumulated_usage: Some(usage(1_000, 100)),
        });
        // Immediate follow-up inside the 400ms window is throttled.
        emitter.handle(NodeProgressUpdate {
            progress: 0.5,
            completed_batches: 2,
            total_batches: 4,
            accumulated_usage: Some(usage(2_000, 200)),
        });
        // Final batch always passes the throttle.
        emitter.handle(NodeProgressUpdate {
            progress: 1.0,
            completed_batches: 4,
            total_batches: 4,
            accumulated_usage: Some(usage(4_000, 400)),
        });

        let events = captured.lock().unwrap();
        let progress_updates: Vec<(Option<u32>, Option<u32>, Option<TokenUsage>)> = events
            .iter()
            .filter_map(|ev| match ev {
                PipelineEvent::NodeProgress {
                    completed_batches,
                    total_batches,
                    partial_usage,
                    ..
                } => Some((*completed_batches, *total_batches, partial_usage.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(
            progress_updates.len(),
            2,
            "intermediate update must be throttled"
        );
        assert_eq!(progress_updates[0].0, Some(1));
        assert_eq!(progress_updates[0].1, Some(4));
        assert_eq!(
            progress_updates[0].2.as_ref().map(|u| u.prompt_tokens),
            Some(1_000)
        );
        assert_eq!(progress_updates[1].0, Some(4));

        let cost_updates: Vec<TaskCostSummary> = events
            .iter()
            .filter_map(|ev| match ev {
                PipelineEvent::CostUpdated { cost_summary, .. } => Some(cost_summary.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(cost_updates.len(), 2);
        let live_step = cost_updates[0].steps.last().unwrap();
        assert_eq!(live_step.node_id, "translate");
        assert!(matches!(live_step.price_state, PriceState::Actual));
        assert!(live_step.actual_cost.unwrap_or(0.0) > 0.0);
    }
}
