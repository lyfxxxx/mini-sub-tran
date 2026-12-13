use super::align::{parse_compact_alignment, parse_patch_alignment};
use super::prompt::{
    build_dual_layer_messages, build_reflection_refine_messages, build_static_system_prefix,
    ChatMessage, PromptPhase,
};
use crate::cost::estimator::estimate_text_tokens;
use crate::error::{sanitize_secret_text, CoreError, CoreResult};
use crate::models::{
    ExecutionStrategy, LlmNodeConfig, SubtitleCue, SubtitleDocument, TokenUsage, TransformIoMode,
};
use futures_util::stream::{FuturesUnordered, StreamExt};
use reqwest::header::RETRY_AFTER;
use reqwest::{Client, Proxy, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::error::Error as StdError;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

type BatchExecResult = (HashMap<u32, String>, TokenUsage, u32, u32);
type BatchExecFuture<'a> = Pin<Box<dyn Future<Output = CoreResult<BatchExecResult>> + Send + 'a>>;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const READ_TIMEOUT: Duration = Duration::from_secs(180);
const DEFAULT_RETRY_BASE_DELAY: Duration = Duration::from_millis(250);
const MAX_TRANSIENT_RETRIES: u32 = 3;
const MAX_RETRY_AFTER_SECS: u64 = 10;
const SINGLE_CUE_MAX_RETRIES: u32 = 2;
pub(crate) const PREV_CONTEXT_TAIL_CUES: usize = 3;
/// Upper bound on the estimated text tokens of one request. `batch_size` alone cannot stop a
/// monologue-heavy stretch from producing a request whose answer gets truncated, so every window is
/// also closed once its cue text would exceed this budget.
pub(crate) const MAX_BATCH_TEXT_TOKENS: usize = 1400;
/// Minimum number of request windows before the first batch is sent alone to warm the KV prefix cache.
pub(crate) const WARMUP_MIN_BATCHES: usize = 6;
/// Minimum static prefix size worth warming. Aligned with the provider's 64-token KV-cache block
/// (roughly 256 bytes of English prompt), which the default `translate` prefix already clears
/// (~733 bytes), so a plain short node still serialises its first batch.
pub(crate) const WARMUP_MIN_SYSTEM_PREFIX_BYTES: usize = 256;

/// Execution telemetry produced by an LLM pipeline node run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct NodeExecutionTelemetry {
    pub model_used: String,
    pub usage: TokenUsage,
    pub batches: u32,
    pub retries: u32,
    pub duration_ms: u64,
}

/// Incremental batch progress emitted while an LLM or SmartSplit step is running.
#[derive(Debug, Clone)]
pub struct NodeProgressUpdate {
    pub progress: f32,
    pub completed_batches: u32,
    pub total_batches: u32,
    pub accumulated_usage: Option<TokenUsage>,
}

/// Shared, lock-protected progress state so concurrent batch completions advance monotonically.
#[derive(Default)]
struct TransformProgress {
    usage: TokenUsage,
    completed_batches: u32,
    total_batches: u32,
}

/// Folds one finished batch into the shared state and forwards a coherent snapshot to `on_update`.
fn publish_batch_progress(
    shared: &Arc<Mutex<TransformProgress>>,
    on_update: &(impl Fn(NodeProgressUpdate) + Send + Sync),
    completed_before_pass: u32,
    completed_in_pass: usize,
    batch_usage: &TokenUsage,
    progress: f32,
) {
    let update = {
        let mut guard = shared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        accumulate_usage(&mut guard.usage, batch_usage);
        guard.completed_batches = completed_before_pass.saturating_add(completed_in_pass as u32);
        NodeProgressUpdate {
            progress,
            completed_batches: guard.completed_batches,
            total_batches: guard.total_batches,
            accumulated_usage: Some(guard.usage.clone()),
        }
    };
    on_update(update);
}

/// OpenAI Chat Completions compatible LLM client with prompt-cache usage parsing,
/// thinking-mode control, transient retry backoff, and alignment split recovery.
#[derive(Debug, Clone)]
pub struct LlmClient {
    base_url: String,
    api_key: String,
    model_id: String,
    supports_thinking_param: bool,
    proxy_url: Option<String>,
    retry_base_delay: Duration,
    http: Client,
}

impl LlmClient {
    /// Creates a configured OpenAI Chat Completions compatible LLM client.
    pub fn new(
        base_url: String,
        api_key: String,
        model_id: String,
        supports_thinking_param: bool,
        proxy_url: Option<String>,
    ) -> CoreResult<Self> {
        let clean_base = base_url.trim().to_string();
        if clean_base.is_empty() {
            return Err(CoreError::InvalidWorkflow(
                "LLM base_url cannot be empty".to_string(),
            ));
        }
        let clean_model = model_id.trim().to_string();
        if clean_model.is_empty() {
            return Err(CoreError::InvalidWorkflow(
                "LLM model_id cannot be empty".to_string(),
            ));
        }
        let clean_proxy = proxy_url
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let http = build_llm_http_client(&clean_base, clean_proxy.as_deref(), &api_key)?;

        Ok(Self {
            base_url: clean_base,
            api_key,
            model_id: clean_model,
            supports_thinking_param,
            proxy_url: clean_proxy,
            retry_base_delay: DEFAULT_RETRY_BASE_DELAY,
            http,
        })
    }

    /// Overrides the base exponential backoff delay used for HTTP 429/5xx retries.
    pub fn with_retry_base_delay(mut self, delay: Duration) -> Self {
        self.retry_base_delay = delay;
        self
    }

    /// Returns the configured model identifier.
    pub fn model_id(&self) -> &str {
        &self.model_id
    }

    fn endpoint_url(&self) -> String {
        let trimmed = self.base_url.trim().trim_end_matches('/');
        if trimmed.to_ascii_lowercase().ends_with("/chat/completions") {
            trimmed.to_string()
        } else {
            format!("{trimmed}/chat/completions")
        }
    }

    fn sanitize_error(&self, raw: &str) -> String {
        redact_llm_secrets(raw, self.proxy_url.as_deref(), &self.api_key)
    }

    /// Sends a minimal non-thinking JSON ping to verify API reachability and credentials.
    pub async fn test_connectivity(&self, cancel: CancellationToken) -> CoreResult<()> {
        let messages = vec![
            ChatMessage {
                role: "system".to_string(),
                content: "Reply ONLY with valid JSON: {\"ok\":true}".to_string(),
            },
            ChatMessage {
                role: "user".to_string(),
                content: "ping".to_string(),
            },
        ];
        let (_content, _usage) = self.chat_json(messages, 0.0, false, cancel).await?;
        Ok(())
    }

    /// Sends one OpenAI Chat Completions request expecting JSON text output and returns
    /// `(assistant_content, parsed_token_usage)` with transient 429/5xx backoff and cancellation.
    pub async fn chat_json(
        &self,
        messages: Vec<ChatMessage>,
        temperature: f32,
        thinking_enabled: bool,
        cancel: CancellationToken,
    ) -> CoreResult<(String, TokenUsage)> {
        let (content, usage, _retries) = self
            .chat_json_tracked(messages, temperature, thinking_enabled, cancel)
            .await?;
        Ok((content, usage))
    }

    pub(crate) async fn chat_json_tracked(
        &self,
        messages: Vec<ChatMessage>,
        temperature: f32,
        thinking_enabled: bool,
        cancel: CancellationToken,
    ) -> CoreResult<(String, TokenUsage, u32)> {
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }

        let url = self.endpoint_url();
        let mut include_response_format = true;
        // DeepSeek-compatible gateways think by default, which turns a 20-token answer into
        // hundreds of billed reasoning tokens. Send the explicit switch unless the provider was
        // configured for it, and downgrade once if the endpoint rejects the field.
        let user_configured_thinking = self.supports_thinking_param;
        let mut include_thinking_param =
            user_configured_thinking || model_thinks_by_default(&self.model_id);
        let mut transient_attempts = 0u32;
        let mut total_retries = 0u32;

        loop {
            if cancel.is_cancelled() {
                return Err(CoreError::Cancelled);
            }

            let body_json = build_chat_request_body(
                &self.model_id,
                &messages,
                temperature,
                include_thinking_param,
                thinking_enabled,
                include_response_format,
            );

            let mut request = self.http.post(&url).json(&body_json);
            if !self.api_key.trim().is_empty() {
                request = request.bearer_auth(self.api_key.trim());
            }

            let response = match tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(CoreError::Cancelled),
                res = request.send() => res,
            } {
                Ok(resp) => resp,
                Err(err) => {
                    if err.is_timeout() && transient_attempts < MAX_TRANSIENT_RETRIES {
                        transient_attempts += 1;
                        total_retries += 1;
                        let delay = self.compute_backoff_delay(transient_attempts - 1, None);
                        sleep_cancellable(delay, &cancel).await?;
                        continue;
                    }
                    return Err(CoreError::Other(self.sanitize_error(&format!(
                        "LLM request failed: {}",
                        format_error_chain(&err)
                    ))));
                }
            };

            let status = response.status();
            let retry_after_secs = response
                .headers()
                .get(RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.trim().parse::<u64>().ok());

            let resp_body = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(CoreError::Cancelled),
                res = response.text() => res.map_err(|err| {
                    CoreError::Other(self.sanitize_error(&format!(
                        "failed to read LLM response body: {}",
                        format_error_chain(&err)
                    )))
                })?,
            };

            if status.is_success() {
                let (content, usage) =
                    parse_chat_completion_response(&resp_body).map_err(|msg| {
                        CoreError::Other(
                            self.sanitize_error(&format!("invalid LLM response payload: {msg}")),
                        )
                    })?;
                return Ok((content, usage, total_retries));
            }

            let unsupported_field_status =
                status == StatusCode::BAD_REQUEST || status == StatusCode::UNPROCESSABLE_ENTITY;

            if include_thinking_param
                && !user_configured_thinking
                && unsupported_field_status
                && resp_body.to_ascii_lowercase().contains("thinking")
            {
                include_thinking_param = false;
                total_retries += 1;
                continue;
            }

            if include_response_format
                && unsupported_field_status
                && resp_body.to_ascii_lowercase().contains("response_format")
            {
                include_response_format = false;
                total_retries += 1;
                continue;
            }

            if is_transient_http_status(status) && transient_attempts < MAX_TRANSIENT_RETRIES {
                transient_attempts += 1;
                total_retries += 1;
                let delay = self.compute_backoff_delay(transient_attempts - 1, retry_after_secs);
                sleep_cancellable(delay, &cancel).await?;
                continue;
            }

            let snippet = resp_body.trim();
            let detail = if snippet.is_empty() {
                format!("LLM request failed with HTTP status {status}")
            } else {
                format!("LLM request failed with HTTP status {status}: {snippet}")
            };
            return Err(CoreError::Other(self.sanitize_error(&detail)));
        }
    }

    fn compute_backoff_delay(&self, attempt_idx: u32, retry_after_secs: Option<u64>) -> Duration {
        if let Some(secs) = retry_after_secs {
            return Duration::from_secs(secs.min(MAX_RETRY_AFTER_SECS));
        }
        let mult = 2f64.powi(attempt_idx.min(6) as i32);
        self.retry_base_delay.mul_f64(mult)
    }

    /// Executes an `LlmTransform` node (`SinglePass` or `TwoPassReflection`) over `doc`,
    /// honoring `batch_size`, `concurrency`, `io_mode`, and strict 1-to-1 cue/timestamp preservation.
    pub async fn execute_transform_node(
        &self,
        doc: &SubtitleDocument,
        node: &LlmNodeConfig,
        global_context: Option<&str>,
        target_lang: &str,
        cancel: CancellationToken,
        on_progress: impl Fn(f32) + Send + Sync,
    ) -> CoreResult<(SubtitleDocument, NodeExecutionTelemetry)> {
        self.execute_transform_node_with_telemetry(
            doc,
            node,
            global_context,
            target_lang,
            cancel,
            |update| on_progress(update.progress),
        )
        .await
    }

    /// Same as [`Self::execute_transform_node`] but also reports per-batch token telemetry.
    ///
    /// `completed_batches` advances monotonically across both reflection passes and
    /// `total_batches` covers every logical batch of both passes, so the UI never sees progress
    /// jump back when pass 2 starts.
    pub async fn execute_transform_node_with_telemetry(
        &self,
        doc: &SubtitleDocument,
        node: &LlmNodeConfig,
        global_context: Option<&str>,
        target_lang: &str,
        cancel: CancellationToken,
        on_update: impl Fn(NodeProgressUpdate) + Send + Sync,
    ) -> CoreResult<(SubtitleDocument, NodeExecutionTelemetry)> {
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }

        let started = Instant::now();
        if doc.cues.is_empty() {
            on_update(NodeProgressUpdate {
                progress: 1.0,
                completed_batches: 0,
                total_batches: 0,
                accumulated_usage: Some(TokenUsage::default()),
            });
            return Ok((
                doc.clone(),
                NodeExecutionTelemetry {
                    model_used: self.model_id.clone(),
                    usage: TokenUsage::default(),
                    batches: 0,
                    retries: 0,
                    duration_ms: started.elapsed().as_millis() as u64,
                },
            ));
        }

        let batch_size = node.batch_size.max(1) as usize;
        let concurrency = node.concurrency.max(1) as usize;
        let semaphore = Arc::new(Semaphore::new(concurrency));
        let shared = Arc::new(Mutex::new(TransformProgress::default()));

        let pass_weight = match node.strategy {
            ExecutionStrategy::SinglePass => 1.0_f32,
            ExecutionStrategy::TwoPassReflection => 0.5_f32,
        };

        let mut total_usage = TokenUsage::default();
        let mut total_batches = 0u32;
        let mut total_retries = 0u32;

        // Pass 1 (SinglePass output or Reflection Draft)
        let (draft_map, pass1_usage, pass1_batches, pass1_retries) = self
            .run_transform_pass(
                &doc.cues,
                node,
                global_context,
                target_lang,
                batch_size,
                concurrency,
                &semaphore,
                None,
                &cancel,
                &shared,
                0,
                |p| (p * pass_weight).min(0.99),
                &on_update,
            )
            .await?;

        accumulate_usage(&mut total_usage, &pass1_usage);
        total_batches += pass1_batches;
        total_retries += pass1_retries;

        let final_map = match node.strategy {
            ExecutionStrategy::SinglePass => draft_map,
            ExecutionStrategy::TwoPassReflection => {
                let pass1_completed = {
                    let guard = shared
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    guard.completed_batches
                };
                // Build intermediate cues carrying Pass 1 drafts in target/context hints for Pass 2 continuity.
                let (refined_map, pass2_usage, pass2_batches, pass2_retries) = self
                    .run_transform_pass(
                        &doc.cues,
                        node,
                        global_context,
                        target_lang,
                        batch_size,
                        concurrency,
                        &semaphore,
                        Some(&draft_map),
                        &cancel,
                        &shared,
                        pass1_completed,
                        |p| (0.5 + p * 0.5).min(0.99),
                        &on_update,
                    )
                    .await?;

                accumulate_usage(&mut total_usage, &pass2_usage);
                total_batches += pass2_batches;
                total_retries += pass2_retries;
                refined_map
            }
        };

        let mut updated_doc = doc.clone();
        for cue in &mut updated_doc.cues {
            let new_text = final_map.get(&cue.id).cloned().ok_or_else(|| {
                CoreError::LlmAlignmentFailed(format!(
                    "missing aligned text for cue id {} after transform",
                    cue.id
                ))
            })?;
            match node.io_mode {
                TransformIoMode::SourceToSource => {
                    cue.source_text = new_text;
                }
                TransformIoMode::SourceToTarget | TransformIoMode::BilingualToTarget => {
                    cue.target_text = Some(new_text);
                }
            }
        }

        {
            let guard = shared
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            on_update(NodeProgressUpdate {
                progress: 1.0,
                completed_batches: guard.completed_batches,
                total_batches: guard.total_batches,
                accumulated_usage: Some(guard.usage.clone()),
            });
        }

        Ok((
            updated_doc,
            NodeExecutionTelemetry {
                model_used: self.model_id.clone(),
                usage: total_usage,
                batches: total_batches,
                retries: total_retries,
                duration_ms: started.elapsed().as_millis() as u64,
            },
        ))
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_transform_pass(
        &self,
        cues: &[SubtitleCue],
        node: &LlmNodeConfig,
        global_context: Option<&str>,
        target_lang: &str,
        batch_size: usize,
        concurrency: usize,
        semaphore: &Arc<Semaphore>,
        draft_texts: Option<&HashMap<u32, String>>,
        cancel: &CancellationToken,
        shared: &Arc<Mutex<TransformProgress>>,
        completed_before_pass: u32,
        progress_map: impl Fn(f32) -> f32 + Send + Sync,
        on_update: &(impl Fn(NodeProgressUpdate) + Send + Sync),
    ) -> CoreResult<(HashMap<u32, String>, TokenUsage, u32, u32)> {
        let second_column = match (draft_texts, node.io_mode) {
            (Some(drafts), _) => WindowSecondColumn::Drafts(drafts),
            (None, TransformIoMode::BilingualToTarget) => WindowSecondColumn::ExistingTarget,
            _ => WindowSecondColumn::None,
        };
        let windows = build_batch_windows(cues, second_column, batch_size, MAX_BATCH_TEXT_TOKENS);
        let logical_count = windows.len().max(1);
        // Register this pass' logical batches up front so `total_batches` already covers both
        // reflection passes and the UI can show a stable denominator from the first update.
        {
            let mut guard = shared
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.total_batches = guard
                .total_batches
                .saturating_add(u32::try_from(logical_count).unwrap_or(u32::MAX));
        }
        let completed = AtomicUsize::new(0);

        let mut combined_map = HashMap::with_capacity(cues.len());
        let mut total_usage = TokenUsage::default();
        let mut total_batches = 0u32;
        let mut total_retries = 0u32;

        let mut remaining = windows.as_slice();
        if should_warm_up_prefix(
            windows.len(),
            concurrency,
            node,
            global_context,
            target_lang,
            draft_texts.is_some(),
        ) {
            // Fire the first window alone so the server has written the static system prefix into
            // its KV cache before the remaining windows arrive concurrently. Costs one RTT on long
            // tasks and is skipped entirely for short ones.
            let (start, end) = windows[0];
            let prev_start = start.saturating_sub(PREV_CONTEXT_TAIL_CUES);
            let (batch_map, usage, batches, retries) = self
                .execute_batch_recursive(
                    &cues[start..end],
                    &cues[prev_start..start],
                    node,
                    global_context,
                    target_lang,
                    draft_texts,
                    semaphore,
                    cancel,
                )
                .await?;
            combined_map.extend(batch_map);
            accumulate_usage(&mut total_usage, &usage);
            total_batches += batches;
            total_retries += retries;
            let done = completed.fetch_add(1, Ordering::Relaxed) + 1;
            publish_batch_progress(
                shared,
                on_update,
                completed_before_pass,
                done,
                &usage,
                progress_map((done as f32) / (logical_count as f32)),
            );
            remaining = &windows[1..];
        }

        let mut futures = FuturesUnordered::new();
        for (start, end) in remaining {
            let batch_cues = &cues[*start..*end];
            let prev_start = start.saturating_sub(PREV_CONTEXT_TAIL_CUES);
            let prev_context = cues[prev_start..*start].to_vec();
            let sem = Arc::clone(semaphore);
            let cancel_ref = cancel;

            futures.push(async move {
                self.execute_batch_recursive(
                    batch_cues,
                    &prev_context,
                    node,
                    global_context,
                    target_lang,
                    draft_texts,
                    &sem,
                    cancel_ref,
                )
                .await
            });
        }

        while let Some(res) = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(CoreError::Cancelled),
            item = futures.next() => item,
        } {
            let (batch_map, usage, batches, retries) = res?;
            combined_map.extend(batch_map);
            accumulate_usage(&mut total_usage, &usage);
            total_batches += batches;
            total_retries += retries;
            let done = completed.fetch_add(1, Ordering::Relaxed) + 1;
            publish_batch_progress(
                shared,
                on_update,
                completed_before_pass,
                done,
                &usage,
                progress_map((done as f32) / (logical_count as f32)),
            );
        }

        Ok((combined_map, total_usage, total_batches, total_retries))
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_batch_recursive<'a>(
        &'a self,
        batch_cues: &'a [SubtitleCue],
        prev_context: &'a [SubtitleCue],
        node: &'a LlmNodeConfig,
        global_context: Option<&'a str>,
        target_lang: &'a str,
        draft_texts: Option<&'a HashMap<u32, String>>,
        semaphore: &'a Arc<Semaphore>,
        cancel: &'a CancellationToken,
    ) -> BatchExecFuture<'a> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(CoreError::Cancelled);
            }

            let expected_ids: Vec<u32> = batch_cues.iter().map(|c| c.id).collect();
            let mut messages = match draft_texts {
                Some(drafts) => build_reflection_refine_messages(
                    node,
                    global_context,
                    target_lang,
                    batch_cues,
                    prev_context,
                    drafts,
                ),
                None => build_dual_layer_messages(
                    node,
                    global_context,
                    target_lang,
                    batch_cues,
                    prev_context,
                ),
            };

            // A source-to-source node gets one corrective retry so a model that starts translating
            // can be pulled back before the corrupt batch cascades into the export.
            let needs_language_guard = matches!(node.io_mode, TransformIoMode::SourceToSource);
            let max_attempts = if batch_cues.len() == 1 {
                1 + SINGLE_CUE_MAX_RETRIES
            } else if needs_language_guard {
                2
            } else {
                1
            };

            // `SourceToSource` proofreading and Pass 2 refinement only need the cues the model
            // actually changed; translation needs every cue back.
            let patch_protocol = draft_texts.is_some() || needs_language_guard;

            let mut acc_usage = TokenUsage::default();
            let mut acc_retries = 0u32;
            let mut last_align_err: Option<CoreError> = None;

            for attempt in 0..max_attempts {
                if attempt > 0 {
                    acc_retries += 1;
                }

                let (raw_content, call_usage, http_retries) = {
                    let _permit = tokio::select! {
                        biased;
                        _ = cancel.cancelled() => return Err(CoreError::Cancelled),
                        permit = semaphore.acquire() => permit.map_err(|_| CoreError::Other("LLM semaphore closed".to_string()))?,
                    };
                    self.chat_json_tracked(
                        messages.clone(),
                        node.temperature,
                        node.thinking_enabled,
                        cancel.clone(),
                    )
                    .await?
                };
                accumulate_usage(&mut acc_usage, &call_usage);
                acc_retries += http_retries;

                let parsed = if patch_protocol {
                    parse_patch_alignment(&raw_content, &expected_ids)
                } else {
                    parse_compact_alignment(&raw_content, &expected_ids)
                };

                match parsed {
                    Ok(edits) => {
                        // A patch covers a subset; the rest keep the text they already had
                        // (Pass 1 draft for reflection, ASR source text for proofreading).
                        let merged = merge_batch_edits(batch_cues, &edits, draft_texts);
                        if needs_language_guard {
                            if let Some(reason) = detect_source_language_drift(batch_cues, &merged)
                            {
                                if attempt + 1 >= max_attempts {
                                    // Retrying or splitting cannot fix a wholesale language swap.
                                    return Err(CoreError::LlmAlignmentFailed(reason));
                                }
                                acc_retries += 1;
                                append_language_guard_hint(&mut messages, &reason, patch_protocol);
                                continue;
                            }
                        }
                        return Ok((merged, acc_usage, 1, acc_retries));
                    }
                    Err(err @ CoreError::LlmAlignmentFailed(_)) => {
                        last_align_err = Some(err);
                    }
                    Err(other) => return Err(other),
                }
            }

            if batch_cues.len() > 1 {
                acc_retries += 1;
                let mid = batch_cues.len() / 2;
                let (left_cues, right_cues) = batch_cues.split_at(mid);

                let (left_map, left_usage, left_batches, left_retries) = self
                    .execute_batch_recursive(
                        left_cues,
                        prev_context,
                        node,
                        global_context,
                        target_lang,
                        draft_texts,
                        semaphore,
                        cancel,
                    )
                    .await?;

                let mut right_prev: Vec<SubtitleCue> = prev_context.to_vec();
                right_prev.extend(left_cues.iter().cloned());
                if right_prev.len() > PREV_CONTEXT_TAIL_CUES {
                    let drain_len = right_prev.len() - PREV_CONTEXT_TAIL_CUES;
                    right_prev.drain(..drain_len);
                }

                let (right_map, right_usage, right_batches, right_retries) = self
                    .execute_batch_recursive(
                        right_cues,
                        &right_prev,
                        node,
                        global_context,
                        target_lang,
                        draft_texts,
                        semaphore,
                        cancel,
                    )
                    .await?;

                let mut merged = left_map;
                merged.extend(right_map);
                accumulate_usage(&mut acc_usage, &left_usage);
                accumulate_usage(&mut acc_usage, &right_usage);
                return Ok((
                    merged,
                    acc_usage,
                    left_batches + right_batches,
                    acc_retries + left_retries + right_retries,
                ));
            }

            Err(last_align_err.unwrap_or_else(|| {
                CoreError::LlmAlignmentFailed("single-cue alignment failed".to_string())
            }))
        })
    }
}

#[derive(Debug, Default, Clone, Copy)]
struct ScriptProfile {
    latin: usize,
    cjk: usize,
    kana: usize,
    hangul: usize,
}

fn script_profile(text: &str) -> ScriptProfile {
    let mut p = ScriptProfile::default();
    for ch in text.chars() {
        match ch {
            '\u{3040}'..='\u{30FF}' => {
                p.kana += 1;
                p.cjk += 1;
            }
            '\u{4E00}'..='\u{9FFF}' | '\u{3400}'..='\u{4DBF}' | '\u{F900}'..='\u{FAFF}' => {
                p.cjk += 1
            }
            '\u{AC00}'..='\u{D7AF}' => p.hangul += 1,
            c if c.is_alphabetic() => p.latin += 1,
            _ => {}
        }
    }
    p
}

/// Flags a source-to-source batch whose transcript came back in a different script, which is how a
/// model "helpfully" translating the source shows up. Thresholds are deliberately coarse so normal
/// code-switching or a few untranslated terms never trips the guard.
fn detect_source_language_drift(
    inputs: &[SubtitleCue],
    outputs: &HashMap<u32, String>,
) -> Option<String> {
    let mut src = ScriptProfile::default();
    let mut out = ScriptProfile::default();
    for cue in inputs {
        let s = script_profile(&cue.source_text);
        src.latin += s.latin;
        src.cjk += s.cjk;
        src.kana += s.kana;
        src.hangul += s.hangul;
        if let Some(text) = outputs.get(&cue.id) {
            let o = script_profile(text);
            out.latin += o.latin;
            out.cjk += o.cjk;
            out.kana += o.kana;
            out.hangul += o.hangul;
        }
    }

    if src.kana > 0 && out.kana == 0 && out.cjk >= 20 {
        return Some(
            "source_to_source output dropped Japanese kana and looks translated; keep the source language"
                .to_string(),
        );
    }
    if src.hangul > 0 && out.hangul == 0 && out.cjk >= 20 {
        return Some(
            "source_to_source output dropped Hangul and looks translated; keep the source language"
                .to_string(),
        );
    }
    if src.latin >= 40
        && src.cjk + src.kana + src.hangul == 0
        && out.cjk + out.hangul >= 20
        && (out.cjk + out.hangul) * 5 >= out.latin * 2
    {
        return Some(
            "source_to_source output switched from a Latin-script source to CJK; keep the source language and never translate"
                .to_string(),
        );
    }
    None
}

fn append_language_guard_hint(messages: &mut [ChatMessage], reason: &str, patch_protocol: bool) {
    if let Some(user) = messages.iter_mut().find(|m| m.role == "user") {
        user.content.push_str("\n\n[Retry feedback] ");
        user.content.push_str(reason);
        if patch_protocol {
            user.content.push_str(
                ". Keep the source language and return only the corrected cues in the \"e\" object, keyed by their 1-based cue number in \"c\".",
            );
        } else {
            user.content.push_str(
                ". Keep the source language and return every cue in the \"t\" object, keyed by its 1-based cue number in \"c\".",
            );
        }
    }
}

/// Which second column a request carries next to the source text.
#[derive(Debug, Clone, Copy)]
pub(crate) enum WindowSecondColumn<'a> {
    /// Source-only payload (proofreading, single-pass translation).
    None,
    /// Reflection Pass 2: `[source, pass-1 draft]`.
    Drafts(&'a HashMap<u32, String>),
    /// Bilingual input: `[source, existing target]`.
    ExistingTarget,
}

/// Estimated text tokens one cue contributes to a request, second column included.
fn cue_window_tokens(cue: &SubtitleCue, second: WindowSecondColumn<'_>) -> u64 {
    let extra = match second {
        WindowSecondColumn::None => None,
        WindowSecondColumn::Drafts(drafts) => drafts.get(&cue.id).map(String::as_str),
        WindowSecondColumn::ExistingTarget => cue.target_text.as_deref(),
    };
    estimate_text_tokens(&cue.source_text) + extra.map_or(0, estimate_text_tokens)
}

/// Slices `cues` into request windows bounded by both the configured cue count and an estimated
/// text-token budget, so a burst of long monologue cues cannot produce a request whose answer gets
/// truncated. Two-column payloads (`[source, draft]` / `[source, target]`) count both columns, since
/// those batches otherwise carry roughly twice the text per cue. Every window holds at least one cue.
pub(crate) fn build_batch_windows(
    cues: &[SubtitleCue],
    second: WindowSecondColumn<'_>,
    max_cues: usize,
    max_text_tokens: usize,
) -> Vec<(usize, usize)> {
    let max_cues = max_cues.max(1);
    let mut windows = Vec::new();
    let mut start = 0usize;
    while start < cues.len() {
        let hard_end = (start + max_cues).min(cues.len());
        let mut end = start + 1;
        let mut tokens = cue_window_tokens(&cues[start], second);
        while end < hard_end {
            let next = cue_window_tokens(&cues[end], second);
            if tokens + next > max_text_tokens as u64 {
                break;
            }
            tokens += next;
            end += 1;
        }
        windows.push((start, end));
        start = end;
    }
    windows
}

/// True when serialising the first request is worth one extra RTT: there must be enough batches for
/// the prefix cache to matter, real concurrency, and a static prefix long enough to be cached.
fn should_warm_up_prefix(
    batch_count: usize,
    concurrency: usize,
    node: &LlmNodeConfig,
    global_context: Option<&str>,
    target_lang: &str,
    refine_pass: bool,
) -> bool {
    if batch_count < WARMUP_MIN_BATCHES || concurrency <= 1 {
        return false;
    }
    let phase = if refine_pass {
        PromptPhase::ReflectionRefine
    } else {
        PromptPhase::Primary
    };
    build_static_system_prefix(node, global_context, target_lang, phase).len()
        >= WARMUP_MIN_SYSTEM_PREFIX_BYTES
}

/// Applies a partial patch onto the text each cue already has, producing a complete id -> text map.
fn merge_batch_edits(
    batch_cues: &[SubtitleCue],
    edits: &HashMap<u32, String>,
    draft_texts: Option<&HashMap<u32, String>>,
) -> HashMap<u32, String> {
    batch_cues
        .iter()
        .map(|cue| {
            let text = edits
                .get(&cue.id)
                .cloned()
                .or_else(|| draft_texts.and_then(|drafts| drafts.get(&cue.id).cloned()))
                .unwrap_or_else(|| cue.source_text.clone());
            (cue.id, text)
        })
        .collect()
}

/// Models that reason unless explicitly told not to. DeepSeek-V3.2 and its rebranded API aliases
/// default to thinking mode, so `thinking: {type: "disabled"}` has to be sent even when the
/// provider config never opted into thinking parameters.
fn model_thinks_by_default(model_id: &str) -> bool {
    model_id.trim().to_ascii_lowercase().contains("deepseek")
}

pub(crate) fn build_chat_request_body(
    model_id: &str,
    messages: &[ChatMessage],
    temperature: f32,
    supports_thinking_param: bool,
    thinking_enabled: bool,
    include_response_format: bool,
) -> Value {
    let clamped_temp = if temperature.is_finite() {
        temperature.clamp(0.0, 2.0)
    } else {
        0.3
    };
    let mut body = serde_json::Map::new();
    body.insert("model".to_string(), json!(model_id));
    body.insert("messages".to_string(), json!(messages));
    body.insert("temperature".to_string(), json!(clamped_temp));
    if include_response_format {
        body.insert(
            "response_format".to_string(),
            json!({ "type": "json_object" }),
        );
    }
    if supports_thinking_param {
        let mode = if thinking_enabled {
            "enabled"
        } else {
            "disabled"
        };
        body.insert("thinking".to_string(), json!({ "type": mode }));
    }
    Value::Object(body)
}

pub(crate) fn parse_chat_completion_response(body: &str) -> Result<(String, TokenUsage), String> {
    let root: Value =
        serde_json::from_str(body).map_err(|e| format!("response JSON parse failed: {e}"))?;

    let message = root
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(|c| c.get("message"))
        .ok_or_else(|| "missing choices[0].message".to_string())?;

    let content = extract_message_content(message)
        .ok_or_else(|| "missing or empty choices[0].message.content".to_string())?;

    let usage = parse_token_usage(root.get("usage"));
    Ok((content, usage))
}

fn extract_message_content(message: &Value) -> Option<String> {
    if let Some(s) = message.get("content").and_then(Value::as_str) {
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    if let Some(parts) = message.get("content").and_then(Value::as_array) {
        let joined: String = parts
            .iter()
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("");
        let trimmed = joined.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    None
}

fn parse_token_usage(usage_val: Option<&Value>) -> TokenUsage {
    let Some(u) = usage_val.and_then(Value::as_object) else {
        return TokenUsage::default();
    };
    let prompt_tokens = u.get("prompt_tokens").and_then(Value::as_u64).unwrap_or(0);
    let completion_tokens = u
        .get("completion_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);

    let cached_tokens = u
        .get("prompt_tokens_details")
        .and_then(|d| d.get("cached_tokens"))
        .and_then(Value::as_u64)
        .or_else(|| u.get("prompt_cache_hit_tokens").and_then(Value::as_u64))
        .or_else(|| u.get("cached_tokens").and_then(Value::as_u64));

    let reasoning_tokens = u
        .get("completion_tokens_details")
        .and_then(|d| d.get("reasoning_tokens"))
        .and_then(Value::as_u64)
        .or_else(|| u.get("reasoning_tokens").and_then(Value::as_u64));

    TokenUsage {
        prompt_tokens,
        completion_tokens,
        cached_tokens,
        reasoning_tokens,
    }
}

pub(crate) fn accumulate_usage(acc: &mut TokenUsage, next: &TokenUsage) {
    acc.prompt_tokens = acc.prompt_tokens.saturating_add(next.prompt_tokens);
    acc.completion_tokens = acc.completion_tokens.saturating_add(next.completion_tokens);
    acc.cached_tokens = match (acc.cached_tokens, next.cached_tokens) {
        (None, None) => None,
        (Some(a), Some(b)) => Some(a.saturating_add(b)),
        (Some(a), None) | (None, Some(a)) => Some(a),
    };
    acc.reasoning_tokens = match (acc.reasoning_tokens, next.reasoning_tokens) {
        (None, None) => None,
        (Some(a), Some(b)) => Some(a.saturating_add(b)),
        (Some(a), None) | (None, Some(a)) => Some(a),
    };
}

async fn sleep_cancellable(delay: Duration, cancel: &CancellationToken) -> CoreResult<()> {
    if delay.is_zero() {
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        return Ok(());
    }
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(CoreError::Cancelled),
        _ = tokio::time::sleep(delay) => Ok(()),
    }
}

fn is_transient_http_status(status: StatusCode) -> bool {
    status == StatusCode::TOO_MANY_REQUESTS
        || status == StatusCode::REQUEST_TIMEOUT
        || status.is_server_error()
}

fn build_llm_http_client(
    base_url: &str,
    clean_proxy: Option<&str>,
    api_key: &str,
) -> CoreResult<Client> {
    let mut builder = Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT);

    if let Some(proxy_url) = clean_proxy {
        let parsed = Proxy::all(proxy_url).map_err(|err| {
            CoreError::Other(redact_llm_secrets(
                &format!("invalid proxy URL: {}", format_error_chain(&err)),
                clean_proxy,
                api_key,
            ))
        })?;
        builder = builder.proxy(parsed);
    } else if is_loopback_http_url(base_url) {
        builder = builder.no_proxy();
    }

    builder.build().map_err(|err| {
        CoreError::Other(redact_llm_secrets(
            &format!(
                "failed to build LLM HTTP client: {}",
                format_error_chain(&err)
            ),
            clean_proxy,
            api_key,
        ))
    })
}

fn is_loopback_http_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    let Some(rest) = lower
        .strip_prefix("http://")
        .or_else(|| lower.strip_prefix("https://"))
    else {
        return false;
    };
    let host_port = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = if let Some(after_bracket) = host_port.strip_prefix('[') {
        after_bracket.split(']').next().unwrap_or("")
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

fn format_error_chain(err: &dyn StdError) -> String {
    let mut out = err.to_string();
    let mut current = err.source();
    while let Some(source) = current {
        let msg = source.to_string();
        if !out.contains(&msg) {
            out.push_str(": ");
            out.push_str(&msg);
        }
        current = source.source();
    }
    out
}

pub(crate) fn redact_llm_secrets(raw: &str, proxy: Option<&str>, api_key: &str) -> String {
    let mut sanitized = sanitize_secret_text(raw);
    let trimmed_key = api_key.trim();
    if !trimmed_key.is_empty() {
        sanitized = sanitized.replace(trimmed_key, "[REDACTED]");
    }
    if let Some(proxy_url) = proxy {
        if let Some((user, pass)) = extract_proxy_userinfo(proxy_url) {
            if !pass.is_empty() {
                sanitized = sanitized.replace(pass, "[REDACTED]");
            }
            if !user.is_empty() && !matches!(user, "http" | "https" | "socks" | "socks5") {
                sanitized = sanitized.replace(user, "[REDACTED]");
            }
        }
    }
    sanitized
}

fn extract_proxy_userinfo(proxy_url: &str) -> Option<(&str, &str)> {
    let after_scheme = proxy_url.split_once("://")?.1;
    let authority = after_scheme.split(['/', '?', '#']).next()?;
    let userinfo = authority.rsplit_once('@')?.0;
    match userinfo.split_once(':') {
        Some((user, pass)) => Some((user, pass)),
        None => Some((userinfo, "")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cue(id: u32, text: &str) -> SubtitleCue {
        SubtitleCue {
            id,
            start_ms: u64::from(id) * 1000,
            end_ms: u64::from(id) * 1000 + 900,
            source_text: text.to_string(),
            target_text: None,
            words: None,
        }
    }

    #[test]
    fn batch_windows_cap_cue_count_and_text_token_budget() {
        let cues: Vec<SubtitleCue> = (1..=10).map(|i| cue(i, "short line")).collect();
        let windows =
            build_batch_windows(&cues, WindowSecondColumn::None, 4, MAX_BATCH_TEXT_TOKENS);
        assert_eq!(windows, vec![(0, 4), (4, 8), (8, 10)]);

        // A long monologue closes the window early even when the cue cap is not reached.
        let long_text = "word ".repeat(1500);
        let mixed = vec![
            cue(1, &long_text),
            cue(2, "tiny"),
            cue(3, "tiny"),
            cue(4, "tiny"),
        ];
        let windows =
            build_batch_windows(&mixed, WindowSecondColumn::None, 40, MAX_BATCH_TEXT_TOKENS);
        assert_eq!(windows.first(), Some(&(0, 1)));
        assert_eq!(windows.last().map(|w| w.1), Some(4));
        assert!(windows.iter().all(|(start, end)| end > start));

        // A single oversized cue still gets a window of its own so progress is always possible.
        let huge = vec![cue(1, &"word ".repeat(2000))];
        assert_eq!(
            build_batch_windows(&huge, WindowSecondColumn::None, 40, MAX_BATCH_TEXT_TOKENS),
            vec![(0, 1)]
        );
        assert!(
            build_batch_windows(&[], WindowSecondColumn::None, 40, MAX_BATCH_TEXT_TOKENS)
                .is_empty()
        );
    }

    #[test]
    fn batch_windows_count_the_second_column_of_two_column_payloads() {
        // Each cue carries ~150 source tokens; a 260-token draft doubles the per-cue payload, so a
        // draft-carrying pass must close its windows sooner than the source-only pass.
        let source = "word ".repeat(150);
        let cues: Vec<SubtitleCue> = (1..=8).map(|i| cue(i, &source)).collect();

        let single_column =
            build_batch_windows(&cues, WindowSecondColumn::None, 8, MAX_BATCH_TEXT_TOKENS);
        let mut drafts = HashMap::new();
        for id in 1..=8u32 {
            drafts.insert(id, "草稿".to_string() + &"字".repeat(260));
        }
        let two_column = build_batch_windows(
            &cues,
            WindowSecondColumn::Drafts(&drafts),
            8,
            MAX_BATCH_TEXT_TOKENS,
        );
        assert!(
            two_column.len() > single_column.len(),
            "draft pass windows ({two_column:?}) must be narrower than source-only ({single_column:?})"
        );

        // Bilingual nodes read the existing target column the same way.
        let mut bilingual = cues.clone();
        for item in &mut bilingual {
            item.target_text = Some("译".repeat(600));
        }
        let bilingual_windows = build_batch_windows(
            &bilingual,
            WindowSecondColumn::ExistingTarget,
            8,
            MAX_BATCH_TEXT_TOKENS,
        );
        assert!(
            bilingual_windows.len() > single_column.len(),
            "bilingual windows ({bilingual_windows:?}) must be narrower than source-only ({single_column:?})"
        );
        assert!(
            bilingual_windows
                .iter()
                .all(|(start, end)| end - start <= 2),
            "long two-column cues must not be packed 8 per request: {bilingual_windows:?}"
        );
    }

    #[test]
    fn merge_batch_edits_keeps_draft_or_source_for_untouched_cues() {
        let cues = vec![cue(7, "Helo world"), cue(8, "Rust rocks")];
        let mut drafts = HashMap::new();
        drafts.insert(7u32, "草稿七".to_string());
        drafts.insert(8u32, "草稿八".to_string());

        // Zero edits means "nothing to fix": every text stays as-is instead of becoming empty.
        let untouched = merge_batch_edits(&cues, &HashMap::new(), Some(&drafts));
        assert_eq!(untouched.get(&7).map(String::as_str), Some("草稿七"));

        let proofread = merge_batch_edits(&cues, &HashMap::new(), None);
        assert_eq!(proofread.get(&7).map(String::as_str), Some("Helo world"));

        let mut edits = HashMap::new();
        edits.insert(8u32, "Rust 很棒".to_string());
        let patched = merge_batch_edits(&cues, &edits, Some(&drafts));
        assert_eq!(patched.get(&7).map(String::as_str), Some("草稿七"));
        assert_eq!(patched.get(&8).map(String::as_str), Some("Rust 很棒"));
    }

    #[test]
    fn warmup_only_engages_for_long_concurrent_tasks_with_a_cacheable_prefix() {
        let node = crate::models::PipelineNode::default_translate()
            .llm_config
            .unwrap();
        let global_ctx = "Glossary: ".to_string() + &"Rust=Rust. ".repeat(40);
        assert!(should_warm_up_prefix(
            6,
            3,
            &node,
            Some(&global_ctx),
            "zh-CN",
            false
        ));
        assert!(!should_warm_up_prefix(
            5,
            3,
            &node,
            Some(&global_ctx),
            "zh-CN",
            false
        ));
        assert!(!should_warm_up_prefix(
            6,
            1,
            &node,
            Some(&global_ctx),
            "zh-CN",
            false
        ));
        // The default translate prefix is ~733 bytes, far past the 256-byte (64-token block)
        // floor, so a 6-batch concurrent run warms up even without any glossary.
        assert!(should_warm_up_prefix(6, 3, &node, None, "zh-CN", false));
    }

    #[test]
    fn parse_chat_completion_extracts_openai_deepseek_and_omitted_cache_usage() {
        let openai_body = r#"{
            "choices": [{"message": {"role": "assistant", "content": "{\"items\":[]}"}}],
            "usage": {
                "prompt_tokens": 500,
                "completion_tokens": 100,
                "prompt_tokens_details": { "cached_tokens": 320 },
                "completion_tokens_details": { "reasoning_tokens": 45 }
            }
        }"#;
        let (content, usage) = parse_chat_completion_response(openai_body).unwrap();
        assert_eq!(content, r#"{"items":[]}"#);
        assert_eq!(
            usage,
            TokenUsage {
                prompt_tokens: 500,
                completion_tokens: 100,
                cached_tokens: Some(320),
                reasoning_tokens: Some(45),
            }
        );

        let deepseek_body = r#"{
            "choices": [{"message": {"content": "ok"}}],
            "usage": {
                "prompt_tokens": 400,
                "completion_tokens": 80,
                "prompt_cache_hit_tokens": 250,
                "prompt_cache_miss_tokens": 150,
                "completion_tokens_details": { "reasoning_tokens": 60 }
            }
        }"#;
        let (_, ds_usage) = parse_chat_completion_response(deepseek_body).unwrap();
        assert_eq!(ds_usage.cached_tokens, Some(250));
        assert_eq!(ds_usage.reasoning_tokens, Some(60));

        let no_cache_body = r#"{
            "choices": [{"message": {"content": "ok"}}],
            "usage": {
                "prompt_tokens": 120,
                "completion_tokens": 30
            }
        }"#;
        let (_, no_cache_usage) = parse_chat_completion_response(no_cache_body).unwrap();
        assert_eq!(no_cache_usage.cached_tokens, None);
        assert_eq!(no_cache_usage.reasoning_tokens, None);
    }

    #[test]
    fn language_drift_guard_flags_translated_source_but_not_code_switching() {
        let cue = |id: u32, text: &str| SubtitleCue {
            id,
            start_ms: 0,
            end_ms: 1000,
            source_text: text.to_string(),
            target_text: None,
            words: None,
        };

        // English source answered in Chinese: flagged.
        let inputs = vec![
            cue(1, "Welcome to today's cluster talk about Kubernetes."),
            cue(2, "We collect metrics with Prometheus every second."),
        ];
        let mut out = HashMap::new();
        out.insert(1, "欢迎参加今天的 Kubernetes 集群主题演讲。".to_string());
        out.insert(2, "我们每秒用 Prometheus 采集指标。".to_string());
        assert!(detect_source_language_drift(&inputs, &out).is_some());

        // Same-language rewrite with a couple of technical terms: not flagged.
        let mut ok = HashMap::new();
        ok.insert(1, "Welcome to today's Kubernetes cluster talk.".to_string());
        ok.insert(
            2,
            "We collect metrics with Prometheus every second.".to_string(),
        );
        assert!(detect_source_language_drift(&inputs, &ok).is_none());

        // Japanese source that lost all kana (translated to Chinese): flagged.
        let ja = vec![
            cue(1, "昨日の朝、新幹線で東京に着いたよ。"),
            cue(2, "午後から秋葉原でパーツを見に行こう。"),
        ];
        let mut ja_out = HashMap::new();
        ja_out.insert(1, "昨天早上，我坐新干线到了东京。".to_string());
        ja_out.insert(2, "下午去秋叶原看看配件吧。".to_string());
        assert!(detect_source_language_drift(&ja, &ja_out).is_some());

        // Chinese source staying Chinese: not flagged.
        let zh = vec![cue(1, "本教程演示如何用 Rust 打造轻量字幕工具。")];
        let mut zh_out = HashMap::new();
        zh_out.insert(1, "本教程演示如何用 Rust 打造轻量字幕工具。".to_string());
        assert!(detect_source_language_drift(&zh, &zh_out).is_none());
    }

    #[test]
    fn deepseek_models_disable_thinking_even_without_provider_opt_in() {
        assert!(model_thinks_by_default("deepseek-flash"));
        assert!(model_thinks_by_default(" DeepSeek-V3.2 "));
        assert!(!model_thinks_by_default("gpt-4o-mini"));

        let msgs = vec![ChatMessage {
            role: "system".to_string(),
            content: "hi".to_string(),
        }];
        let body = build_chat_request_body(
            "deepseek-flash",
            &msgs,
            0.1,
            model_thinks_by_default("deepseek-flash"),
            false,
            true,
        );
        assert_eq!(body["thinking"]["type"], "disabled");
    }

    #[test]
    fn build_request_body_respects_supports_thinking_param_flag() {
        let msgs = vec![ChatMessage {
            role: "system".to_string(),
            content: "hi".to_string(),
        }];
        let disabled = build_chat_request_body("deepseek-r1", &msgs, 0.2, true, false, true);
        assert_eq!(disabled["thinking"]["type"], "disabled");

        let enabled = build_chat_request_body("deepseek-r1", &msgs, 0.2, true, true, true);
        assert_eq!(enabled["thinking"]["type"], "enabled");

        let omitted = build_chat_request_body("gpt-4o-mini", &msgs, 0.2, false, false, true);
        assert!(omitted.get("thinking").is_none());
        assert!(omitted.get("reasoning_effort").is_none());
    }

    #[test]
    fn accumulate_usage_preserves_none_when_no_cache_reported() {
        let mut total = TokenUsage::default();
        assert_eq!(total.cached_tokens, None);
        accumulate_usage(
            &mut total,
            &TokenUsage {
                prompt_tokens: 100,
                completion_tokens: 20,
                cached_tokens: None,
                reasoning_tokens: None,
            },
        );
        assert_eq!(total.prompt_tokens, 100);
        assert_eq!(total.completion_tokens, 20);
        assert_eq!(total.cached_tokens, None);
        assert_eq!(total.reasoning_tokens, None);

        accumulate_usage(
            &mut total,
            &TokenUsage {
                prompt_tokens: 50,
                completion_tokens: 10,
                cached_tokens: Some(40),
                reasoning_tokens: Some(5),
            },
        );
        assert_eq!(total.cached_tokens, Some(40));
        assert_eq!(total.reasoning_tokens, Some(5));
    }

    #[test]
    fn llm_client_rejects_empty_base_url_or_model_and_redacts_secrets() {
        assert!(matches!(
            LlmClient::new("   ".into(), "key".into(), "gpt-4o".into(), false, None),
            Err(CoreError::InvalidWorkflow(_))
        ));
        assert!(matches!(
            LlmClient::new(
                "https://api.openai.com/v1".into(),
                "key".into(),
                " ".into(),
                false,
                None
            ),
            Err(CoreError::InvalidWorkflow(_))
        ));

        let redacted = redact_llm_secrets(
            "failed via http://alice:pw123@127.0.0.1:1080 with Authorization: Bearer custom-secret-key",
            Some("http://alice:pw123@127.0.0.1:1080"),
            "custom-secret-key",
        );
        assert!(!redacted.contains("custom-secret-key"));
        assert!(!redacted.contains("pw123"));
        assert!(!redacted.contains("alice"));
        assert!(redacted.contains("[REDACTED]"));
    }
}
