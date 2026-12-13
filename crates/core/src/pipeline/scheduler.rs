use super::runner::{
    resolve_ffmpeg_bin, resolve_ffprobe_bin_opt, EventSink, PipelineEvent, PipelineRunner,
};
use crate::error::{CoreError, CoreResult};
use crate::media::{burn_hardsub, detect_available_encoders, mux_softsub, probe_media};
use crate::models::{
    ExportFormat, NodeKind, SubtitleDocument, SubtitleStyleTemplate, SynthesisMode, TaskRecord,
    TaskStatus,
};
use crate::storage::{
    atomic_write_bytes, validate_path_segment, AppDatabase, SecretStore, TaskCacheStore,
};
use crate::subtitle::{serialize_ass, serialize_srt};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::Semaphore;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

type TaskTokenMap = HashMap<String, CancellationToken>;
type ExportTokenMap = HashMap<String, Vec<(String, CancellationToken)>>;
type LockedTokenMaps<'a> = (MutexGuard<'a, TaskTokenMap>, MutexGuard<'a, ExportTokenMap>);

/// Default maximum number of concurrent cloud ASR / LLM tasks.
pub const DEFAULT_CLOUD_CONCURRENCY: u32 = 3;

/// Output target specification for a queued export or video synthesis job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case", tag = "kind")]
#[allow(clippy::large_enum_variant)]
pub enum ExportJobKind {
    SubtitleFile {
        format: ExportFormat,
        /// Resolved at queue time so a style picked in the export dialog is honored even when it
        /// differs from the task's saved default.
        style: SubtitleStyleTemplate,
    },
    VideoSynthesis {
        mode: SynthesisMode,
        style: SubtitleStyleTemplate,
        fonts_dir: Option<PathBuf>,
    },
}

/// Queued subtitle export or video synthesis request executed by [`JobScheduler`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct ExportJob {
    pub job_id: String,
    pub task_id: String,
    pub output_path: PathBuf,
    pub kind: ExportJobKind,
}

struct ActiveJobGuard {
    active_jobs: Arc<AtomicUsize>,
    cleanup: Option<Box<dyn FnOnce() + Send>>,
}

impl ActiveJobGuard {
    fn new(active_jobs: Arc<AtomicUsize>, cleanup: impl FnOnce() + Send + 'static) -> Self {
        Self {
            active_jobs,
            cleanup: Some(Box::new(cleanup)),
        }
    }
}

impl Drop for ActiveJobGuard {
    fn drop(&mut self) {
        if let Some(f) = self.cleanup.take() {
            f();
        }
        self.active_jobs.fetch_sub(1, Ordering::SeqCst);
    }
}

struct TempSubFileGuard {
    path: PathBuf,
}

impl Drop for TempSubFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Resource-isolated background task and export scheduler.
///
/// Enforces single-slot serialization (`Semaphore(1)`) for Local Whisper ASR and FFmpeg hard-subtitle
/// burn-in while permitting bounded concurrency for Cloud ASR / LLM pipelines.
#[derive(Clone)]
pub struct JobScheduler {
    runner: PipelineRunner,
    local_whisper_sem: Arc<Semaphore>,
    hardsub_sem: Arc<Semaphore>,
    cloud_task_sem: Arc<Semaphore>,
    emit: EventSink,
    active_jobs: Arc<AtomicUsize>,
    task_tokens: Arc<Mutex<HashMap<String, CancellationToken>>>,
    export_tokens_by_task: Arc<Mutex<ExportTokenMap>>,
}

impl JobScheduler {
    /// Creates a [`JobScheduler`] wrapping `runner` with isolated resource semaphores.
    pub fn new(runner: PipelineRunner, cloud_concurrency: u32, emit: EventSink) -> Self {
        let local_whisper_sem = Arc::new(Semaphore::new(1));
        let hardsub_sem = Arc::new(Semaphore::new(1));
        let cloud_task_sem = Arc::new(Semaphore::new(cloud_concurrency.max(1) as usize));
        let runner =
            runner.with_semaphores(Arc::clone(&local_whisper_sem), Arc::clone(&cloud_task_sem));
        Self {
            runner,
            local_whisper_sem,
            hardsub_sem,
            cloud_task_sem,
            emit,
            active_jobs: Arc::new(AtomicUsize::new(0)),
            task_tokens: Arc::new(Mutex::new(HashMap::new())),
            export_tokens_by_task: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Convenience constructor building an internal [`PipelineRunner`] from shared storage handles.
    pub fn from_deps(
        db: Arc<AppDatabase>,
        cache: Arc<TaskCacheStore>,
        secrets: Arc<dyn SecretStore>,
        cloud_concurrency: u32,
        emit: EventSink,
    ) -> Self {
        Self::new(
            PipelineRunner::new(db, cache, secrets),
            cloud_concurrency,
            emit,
        )
    }

    pub fn runner(&self) -> &PipelineRunner {
        &self.runner
    }

    /// Forwards the managed assets folder to the internal runner (see `PipelineRunner::with_assets_dir`).
    pub fn with_assets_dir(mut self, dir: impl Into<std::path::PathBuf>) -> Self {
        self.runner = self.runner.with_assets_dir(dir);
        self
    }

    pub fn local_whisper_permits(&self) -> usize {
        self.local_whisper_sem.available_permits()
    }

    pub fn hardsub_permits(&self) -> usize {
        self.hardsub_sem.available_permits()
    }

    pub fn cloud_task_permits(&self) -> usize {
        self.cloud_task_sem.available_permits()
    }

    fn lock_tokens(&self) -> CoreResult<LockedTokenMaps<'_>> {
        let task_tokens = self
            .task_tokens
            .lock()
            .map_err(|_| CoreError::Other("scheduler token lock poisoned".to_string()))?;
        let export_tokens = self
            .export_tokens_by_task
            .lock()
            .map_err(|_| CoreError::Other("scheduler export token lock poisoned".to_string()))?;
        Ok((task_tokens, export_tokens))
    }

    fn ensure_task_idle_for_pipeline(
        task_id: &str,
        task_tokens: &TaskTokenMap,
        export_tokens: &ExportTokenMap,
    ) -> CoreResult<()> {
        if task_tokens.contains_key(task_id) {
            return Err(CoreError::InvalidWorkflow(format!(
                "task '{task_id}' is already running"
            )));
        }
        if export_tokens.contains_key(task_id) {
            return Err(CoreError::InvalidWorkflow(format!(
                "task '{task_id}' has active export jobs"
            )));
        }
        Ok(())
    }

    /// Submits a single task pipeline run in the background after preflight proofread validation.
    pub fn submit_task(
        &self,
        task_id: impl Into<String>,
        rerun_from: Option<usize>,
        allow_overwrite_proofread: bool,
    ) -> CoreResult<JoinHandle<CoreResult<()>>> {
        let task_id = task_id.into();
        self.runner
            .check_run_preflight(&task_id, rerun_from, allow_overwrite_proofread)?;

        let cancel = CancellationToken::new();
        {
            let (mut task_tokens, export_tokens) = self.lock_tokens()?;
            Self::ensure_task_idle_for_pipeline(&task_id, &task_tokens, &export_tokens)?;
            task_tokens.insert(task_id.clone(), cancel.clone());
        }

        Ok(self.spawn_reserved_task(task_id, rerun_from, allow_overwrite_proofread, cancel))
    }

    /// Submits multiple tasks to execute concurrently under resource isolation constraints.
    pub fn submit_batch<I, S>(&self, task_ids: I) -> CoreResult<Vec<JoinHandle<CoreResult<()>>>>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let ids: Vec<String> = task_ids
            .into_iter()
            .map(|s| s.as_ref().to_string())
            .collect();
        let mut seen = HashSet::with_capacity(ids.len());
        for id in &ids {
            if !seen.insert(id.as_str()) {
                return Err(CoreError::InvalidWorkflow(format!(
                    "duplicate task id '{id}' in batch"
                )));
            }
            self.runner.check_run_preflight(id, None, false)?;
        }

        let mut reserved = Vec::with_capacity(ids.len());
        {
            let (mut task_tokens, export_tokens) = self.lock_tokens()?;
            for id in &ids {
                Self::ensure_task_idle_for_pipeline(id, &task_tokens, &export_tokens)?;
            }
            for id in ids {
                let cancel = CancellationToken::new();
                task_tokens.insert(id.clone(), cancel.clone());
                reserved.push((id, cancel));
            }
        }

        Ok(reserved
            .into_iter()
            .map(|(id, cancel)| self.spawn_reserved_task(id, None, false, cancel))
            .collect())
    }

    fn spawn_reserved_task(
        &self,
        task_id: String,
        rerun_from: Option<usize>,
        allow_overwrite_proofread: bool,
        cancel: CancellationToken,
    ) -> JoinHandle<CoreResult<()>> {
        self.active_jobs.fetch_add(1, Ordering::SeqCst);
        let active_jobs = Arc::clone(&self.active_jobs);
        let task_tokens = Arc::clone(&self.task_tokens);
        let runner = self.runner.clone();
        let emit = Arc::clone(&self.emit);
        let tid_cleanup = task_id.clone();

        tokio::spawn(async move {
            let _guard = ActiveJobGuard::new(active_jobs, move || {
                if let Ok(mut map) = task_tokens.lock() {
                    map.remove(&tid_cleanup);
                }
            });
            runner
                .run_task(
                    &task_id,
                    rerun_from,
                    allow_overwrite_proofread,
                    cancel,
                    emit,
                )
                .await
        })
    }

    /// Submits export and/or video synthesis jobs, strictly serializing `HardSubMp4` burn-in.
    pub fn submit_export_jobs(
        &self,
        jobs: Vec<ExportJob>,
    ) -> CoreResult<Vec<JoinHandle<CoreResult<()>>>> {
        let mut seen_pairs = HashSet::with_capacity(jobs.len());
        for job in &jobs {
            validate_path_segment("job_id", &job.job_id)?;
            validate_path_segment("task_id", &job.task_id)?;
            if !seen_pairs.insert((job.task_id.as_str(), job.job_id.as_str())) {
                return Err(CoreError::InvalidWorkflow(format!(
                    "duplicate export job '{}' for task '{}'",
                    job.job_id, job.task_id
                )));
            }
        }

        let mut reserved = Vec::with_capacity(jobs.len());
        {
            let (task_tokens, mut export_tokens) = self.lock_tokens()?;
            for job in &jobs {
                if task_tokens.contains_key(&job.task_id) {
                    return Err(CoreError::InvalidWorkflow(format!(
                        "cannot export task '{}' while pipeline is running",
                        job.task_id
                    )));
                }
                if export_tokens
                    .get(&job.task_id)
                    .is_some_and(|entries| entries.iter().any(|(jid, _)| jid == &job.job_id))
                {
                    return Err(CoreError::InvalidWorkflow(format!(
                        "export job '{}' is already active for task '{}'",
                        job.job_id, job.task_id
                    )));
                }
            }

            for job in jobs {
                let cancel = CancellationToken::new();
                export_tokens
                    .entry(job.task_id.clone())
                    .or_default()
                    .push((job.job_id.clone(), cancel.clone()));
                reserved.push((job, cancel));
            }
        }

        let mut handles = Vec::with_capacity(reserved.len());
        for (job, cancel) in reserved {
            self.active_jobs.fetch_add(1, Ordering::SeqCst);
            let active_jobs = Arc::clone(&self.active_jobs);
            let export_tokens = Arc::clone(&self.export_tokens_by_task);
            let runner = self.runner.clone();
            let hardsub_sem = Arc::clone(&self.hardsub_sem);
            let emit = Arc::clone(&self.emit);
            let tid_cleanup = job.task_id.clone();
            let jid_cleanup = job.job_id.clone();

            handles.push(tokio::spawn(async move {
                let _guard = ActiveJobGuard::new(active_jobs, move || {
                    if let Ok(mut map) = export_tokens.lock() {
                        if let Some(entries) = map.get_mut(&tid_cleanup) {
                            entries.retain(|(jid, _)| jid != &jid_cleanup);
                            if entries.is_empty() {
                                map.remove(&tid_cleanup);
                            }
                        }
                    }
                });
                execute_export_job(runner, hardsub_sem, job, cancel, emit).await
            }));
        }
        Ok(handles)
    }

    /// Cancels any active pipeline run and export jobs associated with `task_id`.
    pub fn cancel_task(&self, task_id: &str) -> bool {
        let mut cancelled_any = false;
        if let Ok(tokens) = self.task_tokens.lock() {
            if let Some(tok) = tokens.get(task_id) {
                tok.cancel();
                cancelled_any = true;
            }
        }
        if let Ok(export_map) = self.export_tokens_by_task.lock() {
            if let Some(entries) = export_map.get(task_id) {
                for (_, tok) in entries {
                    tok.cancel();
                    cancelled_any = true;
                }
            }
        }
        cancelled_any
    }

    /// Returns `true` while a pipeline run or export job is still registered for `task_id`.
    pub fn is_task_active(&self, task_id: &str) -> bool {
        if let Ok(tokens) = self.task_tokens.lock() {
            if tokens.contains_key(task_id) {
                return true;
            }
        }
        if let Ok(export_map) = self.export_tokens_by_task.lock() {
            if export_map
                .get(task_id)
                .is_some_and(|entries| !entries.is_empty())
            {
                return true;
            }
        }
        false
    }

    /// Cancels every handle for `task_id` and waits up to `timeout` for them to deregister.
    ///
    /// Windows keeps file handles open until the cancelled jobs unregister, so callers wait here
    /// before deleting a task's cache directory. Returns `true` once nothing remains registered.
    pub async fn cancel_and_wait_task(&self, task_id: &str, timeout: std::time::Duration) -> bool {
        self.cancel_task(task_id);
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if !self.is_task_active(task_id) {
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        !self.is_task_active(task_id)
    }

    /// Returns `true` while any submitted pipeline task or export job is still running.
    pub fn has_active_jobs(&self) -> bool {
        self.active_jobs.load(Ordering::SeqCst) > 0
    }
}

async fn execute_export_job(
    runner: PipelineRunner,
    hardsub_sem: Arc<Semaphore>,
    job: ExportJob,
    cancel: CancellationToken,
    emit: EventSink,
) -> CoreResult<()> {
    let res = execute_export_job_inner(&runner, &hardsub_sem, &job, &cancel, &emit).await;
    match res {
        Ok(()) => Ok(()),
        Err(err) => {
            emit(PipelineEvent::ExportFailed {
                job_id: job.job_id,
                task_id: job.task_id,
                error: err.clone(),
            });
            Err(err)
        }
    }
}

async fn execute_export_job_inner(
    runner: &PipelineRunner,
    hardsub_sem: &Arc<Semaphore>,
    job: &ExportJob,
    cancel: &CancellationToken,
    emit: &EventSink,
) -> CoreResult<()> {
    if cancel.is_cancelled() {
        return Err(CoreError::Cancelled);
    }
    validate_path_segment("job_id", &job.job_id)?;

    let task = runner
        .db()
        .get_task(&job.task_id)?
        .ok_or_else(|| CoreError::Storage(format!("task not found: {}", job.task_id)))?;
    let settings = runner.db().load_settings()?;
    let doc = load_export_subtitle_doc(runner, &task)?;

    match &job.kind {
        ExportJobKind::SubtitleFile { format, style } => {
            let content = match format {
                ExportFormat::Srt => serialize_srt(&doc, style.bilingual_order),
                ExportFormat::Ass => {
                    let (res_x, res_y) = resolve_play_res(&task, &settings).await;
                    serialize_ass(&doc, style, res_x, res_y)
                }
            };

            let out_path = job.output_path.clone();
            tokio::task::spawn_blocking(move || {
                atomic_write_bytes(&out_path, content.as_bytes(), false)
            })
            .await
            .map_err(|e| CoreError::Storage(format!("export write join failed: {e}")))??;

            emit(PipelineEvent::ExportProgress {
                job_id: job.job_id.clone(),
                task_id: job.task_id.clone(),
                progress: 1.0,
                encoder: None,
            });
            emit(PipelineEvent::ExportCompleted {
                job_id: job.job_id.clone(),
                task_id: job.task_id.clone(),
                output_path: job.output_path.clone(),
            });
        }
        ExportJobKind::VideoSynthesis {
            mode,
            style,
            fonts_dir,
        } => {
            let ffmpeg_bin = resolve_ffmpeg_bin(&settings)?;
            let (res_x, res_y) = resolve_play_res(&task, &settings).await;
            let (sub_ext, sub_content) = match mode {
                SynthesisMode::SoftSubMp4 => ("srt", serialize_srt(&doc, style.bilingual_order)),
                SynthesisMode::SoftSubMkv | SynthesisMode::HardSubMp4 => {
                    ("ass", serialize_ass(&doc, style, res_x, res_y))
                }
            };

            let temp_sub_path = runner
                .cache()
                .task_dir(&job.task_id)
                .join(format!("export_{}.{sub_ext}", job.job_id));
            let temp_sub_write = temp_sub_path.clone();
            tokio::task::spawn_blocking(move || {
                atomic_write_bytes(&temp_sub_write, sub_content.as_bytes(), false)
            })
            .await
            .map_err(|e| CoreError::Storage(format!("temp subtitle write failed: {e}")))??;
            let _temp_guard = TempSubFileGuard {
                path: temp_sub_path.clone(),
            };

            match mode {
                SynthesisMode::SoftSubMkv | SynthesisMode::SoftSubMp4 => {
                    emit(PipelineEvent::ExportProgress {
                        job_id: job.job_id.clone(),
                        task_id: job.task_id.clone(),
                        progress: 0.0,
                        encoder: None,
                    });
                    mux_softsub(
                        &ffmpeg_bin,
                        Path::new(&task.source_media_path),
                        &temp_sub_path,
                        &job.output_path,
                        *mode,
                        cancel.clone(),
                    )
                    .await?;
                    emit(PipelineEvent::ExportProgress {
                        job_id: job.job_id.clone(),
                        task_id: job.task_id.clone(),
                        progress: 1.0,
                        encoder: None,
                    });
                    emit(PipelineEvent::ExportCompleted {
                        job_id: job.job_id.clone(),
                        task_id: job.task_id.clone(),
                        output_path: job.output_path.clone(),
                    });
                }
                SynthesisMode::HardSubMp4 => {
                    let _permit = tokio::select! {
                        biased;
                        _ = cancel.cancelled() => return Err(CoreError::Cancelled),
                        permit = Arc::clone(hardsub_sem).acquire_owned() => {
                            permit.map_err(|_| CoreError::Other("hardsub semaphore closed".to_string()))?
                        }
                    };
                    if cancel.is_cancelled() {
                        return Err(CoreError::Cancelled);
                    }

                    emit(PipelineEvent::ExportProgress {
                        job_id: job.job_id.clone(),
                        task_id: job.task_id.clone(),
                        progress: 0.0,
                        encoder: None,
                    });
                    let preferred_encoders = detect_available_encoders(&ffmpeg_bin).await;
                    let jid = job.job_id.clone();
                    let tid = job.task_id.clone();
                    let emit_prog = Arc::clone(emit);
                    burn_hardsub(
                        &ffmpeg_bin,
                        Path::new(&task.source_media_path),
                        &temp_sub_path,
                        fonts_dir.as_deref(),
                        &job.output_path,
                        &preferred_encoders,
                        cancel.clone(),
                        move |progress, encoder| {
                            emit_prog(PipelineEvent::ExportProgress {
                                job_id: jid.clone(),
                                task_id: tid.clone(),
                                progress,
                                encoder: Some(encoder),
                            });
                        },
                    )
                    .await?;

                    emit(PipelineEvent::ExportCompleted {
                        job_id: job.job_id.clone(),
                        task_id: job.task_id.clone(),
                        output_path: job.output_path.clone(),
                    });
                }
            }
        }
    }

    if runner.db().transition_task_status_if(
        &task.id,
        TaskStatus::AwaitingReview,
        TaskStatus::Completed,
    )? {
        emit(PipelineEvent::TaskStatusChanged {
            task_id: task.id.clone(),
            status: TaskStatus::Completed,
        });
    }

    Ok(())
}

fn load_export_subtitle_doc(
    runner: &PipelineRunner,
    task: &TaskRecord,
) -> CoreResult<SubtitleDocument> {
    if let Some(doc) = runner.cache().read_proofread(&task.id)? {
        return Ok(doc);
    }
    for node in task.workflow_snapshot.nodes.iter().rev() {
        if node.enabled && node.kind != NodeKind::ExtractAudio {
            if let Some(doc) = runner.cache().read_step_doc(&task.id, &node.id)? {
                return Ok(doc);
            }
        }
    }
    Err(CoreError::Storage(format!(
        "no subtitle document available to export for task '{}'",
        task.id
    )))
}

async fn resolve_play_res(task: &TaskRecord, settings: &crate::models::AppSettings) -> (u32, u32) {
    if let Some(ref probe) = task.media_probe {
        if probe.width > 0 && probe.height > 0 {
            return (probe.width, probe.height);
        }
    }
    if let Some(ffprobe_bin) = resolve_ffprobe_bin_opt(settings) {
        if let Ok(probe) = probe_media(&ffprobe_bin, Path::new(&task.source_media_path)).await {
            if probe.width > 0 && probe.height > 0 {
                return (probe.width, probe.height);
            }
        }
    }
    (1920, 1080)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{SubtitleDocument, WorkflowPreset};
    use crate::pipeline::noop_event_sink;
    use crate::storage::{AppDatabase, InMemorySecretStore, TaskCacheStore};
    use std::fs;

    #[test]
    fn scheduler_initializes_isolated_semaphores_and_idle_state() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Arc::new(AppDatabase::open_in_memory().unwrap());
        let cache = Arc::new(TaskCacheStore::new(tmp.path().join("cache")));
        let secrets = Arc::new(InMemorySecretStore::new());
        let scheduler = JobScheduler::from_deps(
            db,
            cache,
            secrets,
            DEFAULT_CLOUD_CONCURRENCY,
            noop_event_sink(),
        );

        assert_eq!(scheduler.local_whisper_permits(), 1);
        assert_eq!(scheduler.hardsub_permits(), 1);
        assert_eq!(scheduler.cloud_task_permits(), 3);
        assert!(!scheduler.has_active_jobs());
        assert!(!scheduler.cancel_task("nonexistent"));
        assert!(!scheduler.is_task_active("nonexistent"));
    }

    #[tokio::test]
    async fn cancel_and_wait_task_tracks_registration_and_waits_for_cleanup() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Arc::new(AppDatabase::open_in_memory().unwrap());
        let cache = Arc::new(TaskCacheStore::new(tmp.path().join("cache")));
        let secrets = Arc::new(InMemorySecretStore::new());
        let scheduler = JobScheduler::from_deps(
            db,
            cache,
            secrets,
            DEFAULT_CLOUD_CONCURRENCY,
            noop_event_sink(),
        );

        // Nothing registered yet: an inactive task resolves immediately.
        assert!(
            scheduler
                .cancel_and_wait_task("t-idle", std::time::Duration::from_millis(50))
                .await
        );
        assert!(!scheduler.is_task_active("t-idle"));

        let pipeline_token = CancellationToken::new();
        let export_token = CancellationToken::new();
        scheduler
            .task_tokens
            .lock()
            .unwrap()
            .insert("t-busy".to_string(), pipeline_token.clone());
        scheduler.export_tokens_by_task.lock().unwrap().insert(
            "t-busy".to_string(),
            vec![("j1".to_string(), export_token.clone())],
        );
        assert!(scheduler.is_task_active("t-busy"));

        // Timed-out wait still cancels both handles but reports the task as active.
        assert!(
            !scheduler
                .cancel_and_wait_task("t-busy", std::time::Duration::from_millis(40))
                .await
        );
        assert!(pipeline_token.is_cancelled());
        assert!(export_token.is_cancelled());
        assert!(scheduler.is_task_active("t-busy"));

        // Simulate the job guards deregistering their handles once cancellation lands.
        let task_tokens = Arc::clone(&scheduler.task_tokens);
        let export_tokens = Arc::clone(&scheduler.export_tokens_by_task);
        let cleanup = tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            task_tokens.lock().unwrap().remove("t-busy");
            export_tokens.lock().unwrap().remove("t-busy");
        });

        assert!(
            scheduler
                .cancel_and_wait_task("t-busy", std::time::Duration::from_secs(2))
                .await
        );
        cleanup.await.unwrap();
        assert!(!scheduler.is_task_active("t-busy"));
    }

    #[tokio::test]
    async fn exported_ass_uses_the_style_chosen_at_queue_time() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Arc::new(AppDatabase::open_in_memory().unwrap());
        let cache = Arc::new(TaskCacheStore::new(tmp.path().join("cache")));
        let secrets = Arc::new(InMemorySecretStore::new());
        let preset = WorkflowPreset::builtin_presets()[0].clone();
        let mut task = TaskRecord::new_from_preset("t-style", "clip.mp4", &preset);
        task.status = TaskStatus::AwaitingReview;
        db.create_task(&task).unwrap();
        cache
            .write_proofread("t-style", &SubtitleDocument::sample_two_cues(), true)
            .unwrap();

        let scheduler = JobScheduler::from_deps(
            db,
            cache,
            secrets,
            DEFAULT_CLOUD_CONCURRENCY,
            noop_event_sink(),
        );

        // Pick a template that differs from the task default, then tweak its font size.
        let mut style = SubtitleStyleTemplate::builtin_templates()[1].clone();
        style.primary.font_size = 64;
        let out = tmp.path().join("styled.ass");
        let handles = scheduler
            .submit_export_jobs(vec![ExportJob {
                job_id: "j-styled".into(),
                task_id: "t-style".into(),
                output_path: out.clone(),
                kind: ExportJobKind::SubtitleFile {
                    format: ExportFormat::Ass,
                    style: style.clone(),
                },
            }])
            .unwrap();
        for h in handles {
            h.await.unwrap().unwrap();
        }

        let ass = fs::read_to_string(&out).unwrap();
        let expected_style_prefix = format!("Style: Primary,{},64,", style.primary.font_name);
        assert!(
            ass.contains(&expected_style_prefix),
            "exported ASS ignored the requested style: {ass}"
        );
        // #FACC15 -> ASS &HBBGGRR
        assert!(ass.contains("&H0015CCFA"));
    }

    #[tokio::test]
    async fn scheduler_exports_srt_and_ass_from_proofread_and_guards_manual_edits() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Arc::new(AppDatabase::open_in_memory().unwrap());
        let cache = Arc::new(TaskCacheStore::new(tmp.path().join("cache")));
        let secrets = Arc::new(InMemorySecretStore::new());

        let preset = WorkflowPreset::builtin_presets()[0].clone();
        let mut task = TaskRecord::new_from_preset("t-exp", "clip.mp4", &preset);
        task.status = TaskStatus::AwaitingReview;
        db.create_task(&task).unwrap();
        cache
            .write_proofread("t-exp", &SubtitleDocument::sample_two_cues(), true)
            .unwrap();

        let scheduler = JobScheduler::from_deps(
            Arc::clone(&db),
            Arc::clone(&cache),
            secrets,
            DEFAULT_CLOUD_CONCURRENCY,
            noop_event_sink(),
        );

        assert_eq!(
            scheduler.submit_task("t-exp", None, false).unwrap_err(),
            CoreError::ProofreadOverwriteRequiresConfirmation
        );
        assert!(!scheduler.has_active_jobs());

        let srt_out = tmp.path().join("exports").join("out.srt");
        let ass_out = tmp.path().join("exports").join("out.ass");
        let handles = scheduler
            .submit_export_jobs(vec![
                ExportJob {
                    job_id: "j-srt".into(),
                    task_id: "t-exp".into(),
                    output_path: srt_out.clone(),
                    kind: ExportJobKind::SubtitleFile {
                        format: ExportFormat::Srt,
                        style: SubtitleStyleTemplate::builtin_templates()[0].clone(),
                    },
                },
                ExportJob {
                    job_id: "j-ass".into(),
                    task_id: "t-exp".into(),
                    output_path: ass_out.clone(),
                    kind: ExportJobKind::SubtitleFile {
                        format: ExportFormat::Ass,
                        style: SubtitleStyleTemplate::builtin_templates()[0].clone(),
                    },
                },
            ])
            .unwrap();
        for h in handles {
            h.await.unwrap().unwrap();
        }
        assert!(!scheduler.has_active_jobs());
        assert!(fs::read_to_string(&srt_out).unwrap().contains("你好世界"));
        assert!(fs::read_to_string(&ass_out)
            .unwrap()
            .contains("Dialogue: 0,"));
        assert_eq!(
            db.get_task("t-exp").unwrap().unwrap().status,
            TaskStatus::Completed
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn export_jobs_race_transitions_awaiting_review_once_and_preserves_concurrent_edits() {
        use crate::pipeline::PipelineEvent;
        use std::sync::Condvar;
        use std::time::Duration;

        let tmp = tempfile::tempdir().unwrap();
        let db = Arc::new(AppDatabase::open_in_memory().unwrap());
        let cache = Arc::new(TaskCacheStore::new(tmp.path().join("cache")));
        let secrets = Arc::new(InMemorySecretStore::new());

        let preset = WorkflowPreset::builtin_presets()[0].clone();
        let mut task = TaskRecord::new_from_preset("t-exp-race", "clip.mp4", &preset);
        task.status = TaskStatus::AwaitingReview;
        db.create_task(&task).unwrap();
        cache
            .write_proofread("t-exp-race", &SubtitleDocument::sample_two_cues(), true)
            .unwrap();

        let events = Arc::new(Mutex::new(Vec::new()));
        let barrier = Arc::new((Mutex::new((0usize, false)), Condvar::new()));

        let events_sink = Arc::clone(&events);
        let barrier_sink = Arc::clone(&barrier);
        let db_sink = Arc::clone(&db);
        let emit: EventSink = Arc::new(move |ev| {
            events_sink.lock().unwrap().push(ev.clone());
            if let PipelineEvent::ExportProgress { progress, .. } = ev {
                if progress >= 1.0 {
                    let (lock, cvar) = &*barrier_sink;
                    let mut state = lock.lock().unwrap();
                    state.0 += 1;
                    if state.0 == 2 {
                        let mut edited = db_sink.get_task("t-exp-race").unwrap().unwrap();
                        edited.title = "User Renamed During Export".to_string();
                        db_sink.update_task(&edited).unwrap();
                        state.1 = true;
                        cvar.notify_all();
                    } else {
                        while !state.1 {
                            let (next, res) =
                                cvar.wait_timeout(state, Duration::from_secs(3)).unwrap();
                            state = next;
                            if res.timed_out() {
                                break;
                            }
                        }
                    }
                }
            }
        });

        let scheduler = JobScheduler::from_deps(
            Arc::clone(&db),
            Arc::clone(&cache),
            secrets,
            DEFAULT_CLOUD_CONCURRENCY,
            emit,
        );

        let srt_out = tmp.path().join("exports").join("race.srt");
        let ass_out = tmp.path().join("exports").join("race.ass");
        let handles = scheduler
            .submit_export_jobs(vec![
                ExportJob {
                    job_id: "j-race-srt".into(),
                    task_id: "t-exp-race".into(),
                    output_path: srt_out,
                    kind: ExportJobKind::SubtitleFile {
                        format: ExportFormat::Srt,
                        style: SubtitleStyleTemplate::builtin_templates()[0].clone(),
                    },
                },
                ExportJob {
                    job_id: "j-race-ass".into(),
                    task_id: "t-exp-race".into(),
                    output_path: ass_out,
                    kind: ExportJobKind::SubtitleFile {
                        format: ExportFormat::Ass,
                        style: SubtitleStyleTemplate::builtin_templates()[0].clone(),
                    },
                },
            ])
            .unwrap();

        for h in handles {
            h.await.unwrap().unwrap();
        }
        assert!(!scheduler.has_active_jobs());

        let completed_status_events = events
            .lock()
            .unwrap()
            .iter()
            .filter(|ev| {
                matches!(
                    ev,
                    PipelineEvent::TaskStatusChanged {
                        task_id,
                        status: TaskStatus::Completed,
                    } if task_id == "t-exp-race"
                )
            })
            .count();
        assert_eq!(completed_status_events, 1);

        let final_task = db.get_task("t-exp-race").unwrap().unwrap();
        assert_eq!(final_task.status, TaskStatus::Completed);
        assert_eq!(final_task.title, "User Renamed During Export");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn submit_batch_rejects_duplicate_and_active_ids_atomically_without_spawning() {
        use crate::pipeline::PipelineEvent;
        use std::sync::Condvar;
        use std::time::Duration;

        let tmp = tempfile::tempdir().unwrap();
        let db = Arc::new(AppDatabase::open_in_memory().unwrap());
        let cache = Arc::new(TaskCacheStore::new(tmp.path().join("cache")));
        let secrets = Arc::new(InMemorySecretStore::new());

        let preset = WorkflowPreset::builtin_presets()[0].clone();
        db.create_task(&TaskRecord::new_from_preset("t-dup", "a.mp4", &preset))
            .unwrap();
        db.create_task(&TaskRecord::new_from_preset("t-idle", "b.mp4", &preset))
            .unwrap();
        db.create_task(&TaskRecord::new_from_preset("t-active", "c.mp4", &preset))
            .unwrap();

        let events = Arc::new(Mutex::new(Vec::new()));
        let active_gate = Arc::new((Mutex::new((false, false)), Condvar::new()));

        let events_sink = Arc::clone(&events);
        let gate_sink = Arc::clone(&active_gate);
        let emit: EventSink = Arc::new(move |ev| {
            events_sink.lock().unwrap().push(ev.clone());
            if let PipelineEvent::TaskStatusChanged {
                task_id,
                status: TaskStatus::Running,
            } = ev
            {
                if task_id == "t-active" {
                    let (lock, cvar) = &*gate_sink;
                    let mut st = lock.lock().unwrap();
                    st.0 = true;
                    cvar.notify_all();
                    while !st.1 {
                        let (next, res) = cvar.wait_timeout(st, Duration::from_secs(3)).unwrap();
                        st = next;
                        if res.timed_out() {
                            break;
                        }
                    }
                }
            }
        });

        let scheduler = JobScheduler::from_deps(
            Arc::clone(&db),
            Arc::clone(&cache),
            secrets,
            DEFAULT_CLOUD_CONCURRENCY,
            emit,
        );

        // Duplicate IDs within a single batch must fail without spawning anything.
        let dup_err = scheduler.submit_batch(["t-dup", "t-dup"]).unwrap_err();
        assert!(matches!(dup_err, CoreError::InvalidWorkflow(_)));
        assert!(!scheduler.has_active_jobs());
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(
            db.get_task("t-dup").unwrap().unwrap().status,
            TaskStatus::Pending
        );
        assert!(events.lock().unwrap().is_empty());

        // Start an active job for "t-active" and pause inside its Running event.
        let active_handle = scheduler.submit_task("t-active", None, false).unwrap();
        {
            let (lock, cvar) = &*active_gate;
            let mut st = lock.lock().unwrap();
            while !st.0 {
                let (next, res) = cvar.wait_timeout(st, Duration::from_secs(3)).unwrap();
                st = next;
                if res.timed_out() {
                    panic!("t-active did not enter Running state in time");
                }
            }
        }

        // Batch containing an idle task AND the active task must fail atomically without spawning "t-idle".
        let conflict_err = scheduler.submit_batch(["t-idle", "t-active"]).unwrap_err();
        assert!(matches!(conflict_err, CoreError::InvalidWorkflow(_)));

        // Release "t-active" and wait for it to finish cleanly.
        {
            let (lock, cvar) = &*active_gate;
            let mut st = lock.lock().unwrap();
            st.1 = true;
            cvar.notify_all();
        }
        let _ = active_handle.await.unwrap();
        assert!(!scheduler.has_active_jobs());
        assert_eq!(
            db.get_task("t-idle").unwrap().unwrap().status,
            TaskStatus::Pending
        );
        assert!(!events.lock().unwrap().iter().any(|ev| matches!(
            ev,
            PipelineEvent::TaskStatusChanged { task_id, .. } if task_id == "t-idle"
        )));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn scheduler_enforces_pipeline_export_mutual_exclusion_and_validates_job_id() {
        use crate::pipeline::PipelineEvent;
        use std::sync::Condvar;
        use std::time::Duration;

        let tmp = tempfile::tempdir().unwrap();
        let db = Arc::new(AppDatabase::open_in_memory().unwrap());
        let cache = Arc::new(TaskCacheStore::new(tmp.path().join("cache")));
        let secrets = Arc::new(InMemorySecretStore::new());

        let preset = WorkflowPreset::builtin_presets()[0].clone();
        let mut exp_task = TaskRecord::new_from_preset("t-excl-exp", "a.mp4", &preset);
        exp_task.status = TaskStatus::AwaitingReview;
        db.create_task(&exp_task).unwrap();
        cache
            .write_proofread("t-excl-exp", &SubtitleDocument::sample_two_cues(), false)
            .unwrap();

        let mut run_task = TaskRecord::new_from_preset("t-excl-run", "b.mp4", &preset);
        run_task.status = TaskStatus::Pending;
        db.create_task(&run_task).unwrap();
        cache
            .write_proofread("t-excl-run", &SubtitleDocument::sample_two_cues(), false)
            .unwrap();

        let mut idle_task = TaskRecord::new_from_preset("t-excl-idle", "c.mp4", &preset);
        idle_task.status = TaskStatus::AwaitingReview;
        db.create_task(&idle_task).unwrap();
        cache
            .write_proofread("t-excl-idle", &SubtitleDocument::sample_two_cues(), false)
            .unwrap();

        let exp_gate = Arc::new((Mutex::new((false, false)), Condvar::new()));
        let run_gate = Arc::new((Mutex::new((false, false)), Condvar::new()));
        let exp_gate_sink = Arc::clone(&exp_gate);
        let run_gate_sink = Arc::clone(&run_gate);

        let emit: EventSink = Arc::new(move |ev| match ev {
            PipelineEvent::ExportProgress { ref task_id, .. } if task_id == "t-excl-exp" => {
                let (lock, cvar) = &*exp_gate_sink;
                let mut st = lock.lock().unwrap();
                st.0 = true;
                cvar.notify_all();
                while !st.1 {
                    let (next, res) = cvar.wait_timeout(st, Duration::from_secs(3)).unwrap();
                    st = next;
                    if res.timed_out() {
                        break;
                    }
                }
            }
            PipelineEvent::TaskStatusChanged {
                ref task_id,
                status: TaskStatus::Running,
            } if task_id == "t-excl-run" => {
                let (lock, cvar) = &*run_gate_sink;
                let mut st = lock.lock().unwrap();
                st.0 = true;
                cvar.notify_all();
                while !st.1 {
                    let (next, res) = cvar.wait_timeout(st, Duration::from_secs(3)).unwrap();
                    st = next;
                    if res.timed_out() {
                        break;
                    }
                }
            }
            _ => {}
        });

        let scheduler = JobScheduler::from_deps(
            Arc::clone(&db),
            Arc::clone(&cache),
            secrets,
            DEFAULT_CLOUD_CONCURRENCY,
            emit,
        );

        // 1. Path-traversal and invalid job_ids are rejected upfront with CoreError::Storage(_).
        for bad_job_id in ["../evil", "", "  ", "a/b", "CON"] {
            let err = scheduler
                .submit_export_jobs(vec![ExportJob {
                    job_id: bad_job_id.into(),
                    task_id: "t-excl-exp".into(),
                    output_path: tmp.path().join("bad.srt"),
                    kind: ExportJobKind::SubtitleFile {
                        format: ExportFormat::Srt,
                        style: SubtitleStyleTemplate::builtin_templates()[0].clone(),
                    },
                }])
                .unwrap_err();
            assert!(
                matches!(err, CoreError::Storage(_)),
                "expected CoreError::Storage for job_id='{bad_job_id}', got {err:?}"
            );
            assert!(!scheduler.has_active_jobs());
        }

        // Duplicate (task_id, job_id) in one submission is rejected atomically.
        let dup_err = scheduler
            .submit_export_jobs(vec![
                ExportJob {
                    job_id: "dup-j".into(),
                    task_id: "t-excl-exp".into(),
                    output_path: tmp.path().join("dup1.srt"),
                    kind: ExportJobKind::SubtitleFile {
                        format: ExportFormat::Srt,
                        style: SubtitleStyleTemplate::builtin_templates()[0].clone(),
                    },
                },
                ExportJob {
                    job_id: "dup-j".into(),
                    task_id: "t-excl-exp".into(),
                    output_path: tmp.path().join("dup2.srt"),
                    kind: ExportJobKind::SubtitleFile {
                        format: ExportFormat::Srt,
                        style: SubtitleStyleTemplate::builtin_templates()[0].clone(),
                    },
                },
            ])
            .unwrap_err();
        assert!(matches!(dup_err, CoreError::InvalidWorkflow(_)));
        assert!(!scheduler.has_active_jobs());

        // Defensive check inside execute_export_job_inner also rejects invalid job_id.
        let inner_err = execute_export_job_inner(
            scheduler.runner(),
            &scheduler.hardsub_sem,
            &ExportJob {
                job_id: "../evil".into(),
                task_id: "t-excl-exp".into(),
                output_path: tmp.path().join("inner_bad.srt"),
                kind: ExportJobKind::SubtitleFile {
                    format: ExportFormat::Srt,
                    style: SubtitleStyleTemplate::builtin_templates()[0].clone(),
                },
            },
            &CancellationToken::new(),
            &noop_event_sink(),
        )
        .await
        .unwrap_err();
        assert!(matches!(inner_err, CoreError::Storage(_)));

        // 2. Active export blocks submit_task, submit_batch, and colliding export job_id.
        let mut exp_handles = scheduler
            .submit_export_jobs(vec![ExportJob {
                job_id: "active-exp-1".into(),
                task_id: "t-excl-exp".into(),
                output_path: tmp.path().join("active.srt"),
                kind: ExportJobKind::SubtitleFile {
                    format: ExportFormat::Srt,
                    style: SubtitleStyleTemplate::builtin_templates()[0].clone(),
                },
            }])
            .unwrap();
        {
            let (lock, cvar) = &*exp_gate;
            let mut st = lock.lock().unwrap();
            while !st.0 {
                let (next, res) = cvar.wait_timeout(st, Duration::from_secs(3)).unwrap();
                st = next;
                if res.timed_out() {
                    panic!("export job did not enter ExportProgress gate in time");
                }
            }
        }

        let task_err = scheduler.submit_task("t-excl-exp", None, true).unwrap_err();
        assert!(matches!(task_err, CoreError::InvalidWorkflow(_)));

        let batch_err = scheduler
            .submit_batch(["t-excl-idle", "t-excl-exp"])
            .unwrap_err();
        assert!(matches!(batch_err, CoreError::InvalidWorkflow(_)));
        assert_eq!(
            db.get_task("t-excl-idle").unwrap().unwrap().status,
            TaskStatus::AwaitingReview
        );

        let collide_err = scheduler
            .submit_export_jobs(vec![ExportJob {
                job_id: "active-exp-1".into(),
                task_id: "t-excl-exp".into(),
                output_path: tmp.path().join("collide.srt"),
                kind: ExportJobKind::SubtitleFile {
                    format: ExportFormat::Srt,
                    style: SubtitleStyleTemplate::builtin_templates()[0].clone(),
                },
            }])
            .unwrap_err();
        assert!(matches!(collide_err, CoreError::InvalidWorkflow(_)));

        {
            let (lock, cvar) = &*exp_gate;
            let mut st = lock.lock().unwrap();
            st.1 = true;
            cvar.notify_all();
        }
        exp_handles.pop().unwrap().await.unwrap().unwrap();
        assert!(!scheduler.has_active_jobs());

        // 3. Active pipeline run blocks submit_export_jobs atomically for that task_id.
        let run_handle = scheduler.submit_task("t-excl-run", None, true).unwrap();
        {
            let (lock, cvar) = &*run_gate;
            let mut st = lock.lock().unwrap();
            while !st.0 {
                let (next, res) = cvar.wait_timeout(st, Duration::from_secs(3)).unwrap();
                st = next;
                if res.timed_out() {
                    panic!("pipeline task did not enter Running state in time");
                }
            }
        }

        let blocked_idle_out = tmp.path().join("blocked_idle.srt");
        let export_blocked_err = scheduler
            .submit_export_jobs(vec![
                ExportJob {
                    job_id: "j-idle-never".into(),
                    task_id: "t-excl-idle".into(),
                    output_path: blocked_idle_out.clone(),
                    kind: ExportJobKind::SubtitleFile {
                        format: ExportFormat::Srt,
                        style: SubtitleStyleTemplate::builtin_templates()[0].clone(),
                    },
                },
                ExportJob {
                    job_id: "j-run-blocked".into(),
                    task_id: "t-excl-run".into(),
                    output_path: tmp.path().join("blocked_run.srt"),
                    kind: ExportJobKind::SubtitleFile {
                        format: ExportFormat::Srt,
                        style: SubtitleStyleTemplate::builtin_templates()[0].clone(),
                    },
                },
            ])
            .unwrap_err();
        assert!(matches!(export_blocked_err, CoreError::InvalidWorkflow(_)));
        assert!(!blocked_idle_out.exists());

        {
            let (lock, cvar) = &*run_gate;
            let mut st = lock.lock().unwrap();
            st.1 = true;
            cvar.notify_all();
        }
        let _ = run_handle.await.unwrap();
        assert!(!scheduler.has_active_jobs());
    }
}
