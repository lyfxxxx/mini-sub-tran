use super::align::extract_json_value;
use super::client::{
    accumulate_usage, LlmClient, NodeExecutionTelemetry, NodeProgressUpdate, WARMUP_MIN_BATCHES,
    WARMUP_MIN_SYSTEM_PREFIX_BYTES,
};
use super::prompt::{append_global_context_block, interpolate_prompt_template, ChatMessage};
use crate::error::{CoreError, CoreResult};
use crate::models::{LlmNodeConfig, SubtitleCue, SubtitleDocument, TokenUsage, WordTimestamp};
use futures_util::stream::{FuturesUnordered, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

type SplitExecResult = (Vec<SubtitleCue>, TokenUsage, u32, u32);
type SplitExecFuture<'a> = Pin<Box<dyn Future<Output = CoreResult<SplitExecResult>> + Send + 'a>>;

pub(crate) const DEFAULT_MAX_LINE_CHARS: u32 = 42;
pub(crate) const MIN_WORDS_PER_BATCH: usize = 60;
/// Largest word count handed to one split request. Long streams make models miscount `counts`,
/// which costs a retry and a re-billed request, so the safe window is deliberately small.
pub(crate) const SMART_SPLIT_SAFE_MAX_WORDS: usize = 180;
/// `LlmNodeConfig::batch_size` is expressed in subtitle cues; the split node works on words,
/// so each configured unit is mapped to this many words before clamping.
pub(crate) const WORDS_PER_BATCH_UNIT: usize = 6;
/// Silence at or above this gap is always a legal subtitle boundary.
const HARD_PAUSE_SPLIT_MS: u64 = 600;
/// Fragments shorter than this after a split are merged back when the pause is short.
const MICRO_MERGE_MAX_GAP_MS: u64 = 250;
const MICRO_MERGE_MAX_WORDS: usize = 2;
/// Version tag for the per-batch break cache; bumping it invalidates decisions from older logic.
const SPLIT_CACHE_VERSION: &[u8] = b"smart_split_v2";
const SPLIT_MAX_ATTEMPTS: u32 = 2;
const MIN_WORDS_FOR_RECURSIVE_SPLIT: usize = 12;
/// Multiple of `max_line_chars` above which a *single-line* answer counts as a refusal to segment.
/// Slightly over-long lines are fine: `split_oversized_cues` enforces the limit locally for free.
const LINE_LENGTH_REJECTION_FACTOR: usize = 4;
const TOKEN_STREAM_SEPARATOR: char = '|';
const TOKEN_STREAM_SAFE_SEPARATOR: char = '¦';

/// Outcome of the built-in semantic re-segmentation (`SmartSplit`) node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SmartSplitOutcome {
    Applied,
    SkippedNoWordTimestamps,
}

/// Re-segments a word-timestamped `SubtitleDocument` into natural subtitle lines
/// respecting `node.max_line_chars` and remapping exact `[first_word.start_ms, last_word.end_ms]`.
///
/// Segments that a deterministic local pass can already resolve (hard pauses, sentence-final
/// punctuation, or simply short enough to fit one line) are emitted for free. Only the remaining
/// long runs are packed into small word windows and sent to the model, which reports break
/// positions (`{"counts":[...]}`) and never the transcript, so output tokens stay proportional to
/// the number of lines instead of the number of words. `cache_dir` (optional) stores per-batch
/// break decisions so a cancelled or failed run never re-bills the batches that already succeeded.
#[allow(clippy::too_many_arguments)]
pub async fn run_smart_split(
    doc: &SubtitleDocument,
    node: &LlmNodeConfig,
    client: &LlmClient,
    global_context: Option<&str>,
    target_lang: &str,
    cache_dir: Option<&Path>,
    cancel: CancellationToken,
    on_progress: impl Fn(f32) + Send + Sync,
) -> CoreResult<(
    SubtitleDocument,
    SmartSplitOutcome,
    Option<NodeExecutionTelemetry>,
)> {
    run_smart_split_with_telemetry(
        doc,
        node,
        client,
        global_context,
        target_lang,
        cache_dir,
        cancel,
        |update| on_progress(update.progress),
    )
    .await
}

/// Same as [`run_smart_split`] but also reports per-batch token and batch-count telemetry.
#[allow(clippy::too_many_arguments)]
pub async fn run_smart_split_with_telemetry(
    doc: &SubtitleDocument,
    node: &LlmNodeConfig,
    client: &LlmClient,
    global_context: Option<&str>,
    target_lang: &str,
    cache_dir: Option<&Path>,
    cancel: CancellationToken,
    on_update: impl Fn(NodeProgressUpdate) + Send + Sync,
) -> CoreResult<(
    SubtitleDocument,
    SmartSplitOutcome,
    Option<NodeExecutionTelemetry>,
)> {
    if cancel.is_cancelled() {
        return Err(CoreError::Cancelled);
    }

    let all_cues_have_words = !doc.cues.is_empty()
        && doc
            .cues
            .iter()
            .all(|c| c.words.as_ref().is_some_and(|w| !w.is_empty()));
    if !doc.has_word_timestamps || !all_cues_have_words {
        on_update(NodeProgressUpdate {
            progress: 1.0,
            completed_batches: 0,
            total_batches: 0,
            accumulated_usage: Some(TokenUsage::default()),
        });
        return Ok((
            doc.clone(),
            SmartSplitOutcome::SkippedNoWordTimestamps,
            None,
        ));
    }

    let started = Instant::now();
    let max_line_chars = node.max_line_chars.unwrap_or(DEFAULT_MAX_LINE_CHARS).max(1);
    let flat_words: Vec<WordTimestamp> = doc
        .cues
        .iter()
        .flat_map(|c| c.words.as_ref().into_iter().flat_map(|w| w.iter().cloned()))
        .collect();

    if flat_words.is_empty() {
        on_update(NodeProgressUpdate {
            progress: 1.0,
            completed_batches: 0,
            total_batches: 0,
            accumulated_usage: Some(TokenUsage::default()),
        });
        return Ok((
            doc.clone(),
            SmartSplitOutcome::SkippedNoWordTimestamps,
            None,
        ));
    }

    let system_prompt =
        build_smart_split_system_prompt(node, global_context, target_lang, max_line_chars);
    let max_batch_words = (node.batch_size.max(1) as usize * WORDS_PER_BATCH_UNIT)
        .clamp(MIN_WORDS_PER_BATCH, SMART_SPLIT_SAFE_MAX_WORDS);
    let jobs = plan_split_jobs(&flat_words, max_line_chars, max_batch_words);
    let total_llm_batches = jobs
        .iter()
        .filter(|job| matches!(job, SplitJob::Llm(_)))
        .count();

    let mut outputs: Vec<Vec<SubtitleCue>> = vec![Vec::new(); jobs.len()];
    for (idx, job) in jobs.iter().enumerate() {
        if let SplitJob::Local(cue) = job {
            outputs[idx] = vec![cue.clone()];
        }
    }

    let mut total_usage = TokenUsage::default();
    let mut executed_batches = 0u32;
    let mut total_retries = 0u32;
    let completed = AtomicUsize::new(0);
    let shared_usage = Arc::new(Mutex::new(TokenUsage::default()));

    // Reports one settled batch (or cache hit) with the accumulated usage snapshot so far.
    let emit = |done: usize, usage_delta: Option<&TokenUsage>, progress: f32| {
        let update = {
            let mut guard = shared_usage
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(delta) = usage_delta {
                accumulate_usage(&mut guard, delta);
            }
            NodeProgressUpdate {
                progress,
                completed_batches: u32::try_from(done).unwrap_or(u32::MAX),
                total_batches: u32::try_from(total_llm_batches).unwrap_or(u32::MAX),
                accumulated_usage: Some(guard.clone()),
            }
        };
        on_update(update);
    };

    if total_llm_batches > 0 {
        let cache = SplitBatchCache::new(cache_dir);
        let concurrency = node.concurrency.max(1) as usize;
        let semaphore = Arc::new(Semaphore::new(concurrency));

        // Cache hits are settled up front so warm-up only ever governs real requests.
        let mut pending: Vec<usize> = Vec::with_capacity(total_llm_batches);
        for (idx, job) in jobs.iter().enumerate() {
            let SplitJob::Llm(words) = job else { continue };
            if cancel.is_cancelled() {
                return Err(CoreError::Cancelled);
            }
            let cache_key = cache.key(client.model_id(), &system_prompt, words);
            if let Some(counts) = cache.load(&cache_key) {
                if let Ok(cues) = map_counts_to_word_cues(words, &counts, 1, max_line_chars) {
                    outputs[idx] = cues;
                    let done = completed.fetch_add(1, Ordering::Relaxed) + 1;
                    emit(
                        done,
                        None,
                        ((done as f32) / (total_llm_batches as f32)).min(0.99),
                    );
                    continue;
                }
            }
            pending.push(idx);
        }

        if pending.len() >= WARMUP_MIN_BATCHES
            && concurrency > 1
            && system_prompt.len() >= WARMUP_MIN_SYSTEM_PREFIX_BYTES
        {
            // Same KV-cache rationale as the transform pass: let the first request land alone so
            // the static system prompt is cached before the rest fan out.
            let idx = pending.remove(0);
            let SplitJob::Llm(words) = &jobs[idx] else {
                unreachable!("pending only holds LLM jobs");
            };
            let cache_key = cache.key(client.model_id(), &system_prompt, words);
            let (cues, usage, batches, retries) = split_words_recursive(
                words,
                1,
                max_line_chars,
                &system_prompt,
                node,
                client,
                &cancel,
            )
            .await?;
            store_split_cache(&cache, &cache_key, &cues);
            outputs[idx] = cues;
            accumulate_usage(&mut total_usage, &usage);
            executed_batches += batches;
            total_retries += retries;
            let done = completed.fetch_add(1, Ordering::Relaxed) + 1;
            emit(
                done,
                Some(&usage),
                ((done as f32) / (total_llm_batches as f32)).min(0.99),
            );
        }

        let mut futures = FuturesUnordered::new();
        for idx in pending {
            let SplitJob::Llm(words) = &jobs[idx] else {
                unreachable!("pending only holds LLM jobs");
            };
            let sem = Arc::clone(&semaphore);
            let cache_for_task = cache.clone();
            let cache_key_for_task = cache.key(client.model_id(), &system_prompt, words);
            let prompt_ref = &system_prompt;
            let cancel_ref = &cancel;

            futures.push(async move {
                let _permit = sem
                    .acquire_owned()
                    .await
                    .map_err(|_| CoreError::Other("smart split semaphore closed".to_string()))?;
                let res = split_words_recursive(
                    words,
                    1,
                    max_line_chars,
                    prompt_ref,
                    node,
                    client,
                    cancel_ref,
                )
                .await;
                if let Ok((cues, _, _, _)) = &res {
                    store_split_cache(&cache_for_task, &cache_key_for_task, cues);
                }
                let (cues, usage, batches, retries) = res?;
                Ok::<_, CoreError>((idx, cues, usage, batches, retries))
            });
        }

        while let Some(item) = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(CoreError::Cancelled),
            item = futures.next() => item,
        } {
            let (idx, cues, usage, batches, retries) = item?;
            outputs[idx] = cues;
            accumulate_usage(&mut total_usage, &usage);
            executed_batches += batches;
            total_retries += retries;
            let done = completed.fetch_add(1, Ordering::Relaxed) + 1;
            emit(
                done,
                Some(&usage),
                ((done as f32) / (total_llm_batches as f32)).min(0.99),
            );
        }
    }

    let mut all_cues: Vec<SubtitleCue> = Vec::new();
    for mut cues in outputs {
        all_cues.append(&mut cues);
    }

    let mut all_cues = split_oversized_cues(all_cues, max_line_chars);
    enforce_strict_monotonic_word_cues(&mut all_cues);
    for (idx, cue) in all_cues.iter_mut().enumerate() {
        cue.id = (idx + 1) as u32;
    }

    on_update(NodeProgressUpdate {
        progress: 1.0,
        completed_batches: u32::try_from(completed.load(Ordering::Relaxed)).unwrap_or(u32::MAX),
        total_batches: u32::try_from(total_llm_batches).unwrap_or(u32::MAX),
        accumulated_usage: Some(total_usage.clone()),
    });

    let new_doc = SubtitleDocument {
        cues: all_cues,
        language: doc.language.clone(),
        has_word_timestamps: true,
    };
    let telemetry = NodeExecutionTelemetry {
        model_used: client.model_id().to_string(),
        usage: total_usage,
        batches: executed_batches,
        retries: total_retries,
        duration_ms: started.elapsed().as_millis() as u64,
    };

    Ok((new_doc, SmartSplitOutcome::Applied, Some(telemetry)))
}

pub(crate) fn build_smart_split_system_prompt(
    node: &LlmNodeConfig,
    global_context: Option<&str>,
    target_lang: &str,
    max_line_chars: u32,
) -> String {
    // This block is intentionally static per node: identical bytes across every batch keep the
    // server-side prompt cache warm, and the worked examples double as protocol documentation.
    let mut prompt = format!(
        "You are a subtitle line-segmentation engine.\n\
         Input: ONE token stream of a transcript. Tokens keep their original order and are separated by '{sep}'.\n\
         Task: decide where subtitle line breaks go, following punctuation, clause boundaries and audible pauses.\n\
         Rules:\n\
         - Maximum line length: {max_line_chars} characters per line. Count every character, including CJK characters and spaces.\n\
         - A line longer than {max_line_chars} characters is INVALID, even if it is one sentence. Split it again at its weakest internal boundary.\n\
         - Never break in the middle of a phrase, a name, a number, or a fixed collocation.\n\
         - Prefer breaking after clause-final punctuation and after a clear pause.\n\
         - Return ONLY valid JSON with the token count of each line, in order (no markdown fences, no commentary):\n\
           {{\"counts\":[<tokens in line 1>,<tokens in line 2>, ...]}}\n\
         - Every token belongs to exactly one line; the counts MUST sum to token_count.\n\
         - Do NOT echo the transcript text. You are only choosing break positions.\n\
         Worked examples:\n\
         - token_count=8, target 20 chars -> {{\"counts\":[5,3]}}\n\
         - token_count=14, target 14 chars -> {{\"counts\":[4,5,5]}}\n\
         - token_count=6, target 40 chars -> {{\"counts\":[6]}}\n\
         If the stream is already short enough for one line, return a single count equal to token_count.",
        sep = TOKEN_STREAM_SEPARATOR
    );

    let (interpolated, already_inlined) =
        interpolate_prompt_template(&node.prompt_template, global_context, target_lang);
    if !interpolated.is_empty() {
        prompt.push_str("\n\n[Task Instructions]\n");
        prompt.push_str(&interpolated);
    }
    append_global_context_block(&mut prompt, global_context, already_inlined);
    prompt
}

fn build_smart_split_messages(
    system_prompt: &str,
    words: &[WordTimestamp],
    max_line_chars: u32,
) -> Vec<ChatMessage> {
    let user_json = json!({
        "token_count": words.len(),
        "max_line_chars": max_line_chars,
        "stream": build_token_stream(words),
    })
    .to_string();

    vec![
        ChatMessage {
            role: "system".to_string(),
            content: system_prompt.to_string(),
        },
        ChatMessage {
            role: "user".to_string(),
            content: user_json,
        },
    ]
}

/// Renders the word stream as a single separator-delimited line, which costs roughly half the
/// input tokens of a JSON string array while staying easy for the model to count.
fn build_token_stream(words: &[WordTimestamp]) -> String {
    let mut out = String::with_capacity(words.len() * 4);
    for (idx, word) in words.iter().enumerate() {
        if idx > 0 {
            out.push(TOKEN_STREAM_SEPARATOR);
        }
        if word.word.is_empty() {
            out.push('-');
        } else {
            for ch in word.word.chars() {
                if ch == TOKEN_STREAM_SEPARATOR {
                    out.push(TOKEN_STREAM_SAFE_SEPARATOR);
                } else {
                    out.push(ch);
                }
            }
        }
    }
    out
}

fn append_retry_hint(messages: &mut [ChatMessage], hint: &str) {
    if let Some(user) = messages.iter_mut().find(|m| m.role == "user") {
        user.content.push_str("\n\n[Retry feedback] ");
        user.content.push_str(hint);
        user.content
            .push_str(" Recount and return the corrected counts with the exact same token count.");
    }
}

fn join_words_for_prompt(words: &[&str]) -> String {
    let mut out = String::new();
    for (idx, word) in words.iter().enumerate() {
        if idx > 0 {
            let prev_cjk = words[idx - 1].chars().last().is_some_and(is_cjk_char);
            let cur_cjk = word.chars().next().is_some_and(is_cjk_char);
            let cur_punct = word.chars().all(is_punct_char);
            if !(prev_cjk && cur_cjk) && !cur_punct {
                out.push(' ');
            }
        }
        out.push_str(word);
    }
    out
}

/// One unit of work produced by the deterministic planner.
#[derive(Debug, Clone)]
pub(crate) enum SplitJob {
    /// Already short enough after local segmentation: emitted without any LLM call.
    Local(SubtitleCue),
    /// Needs the model to choose break positions among these words.
    Llm(Vec<WordTimestamp>),
}

/// Segments a word stream at hard pauses and sentence-final punctuation without spending tokens.
///
/// Anything already shorter than `max_line_chars` afterwards can be emitted verbatim, which is what
/// removes most of the split node's cost on conversational audio.
pub(crate) fn pre_segment_words_locally(
    words: &[WordTimestamp],
    max_line_chars: u32,
) -> Vec<Vec<WordTimestamp>> {
    let limit = max_line_chars.max(1) as usize;
    let mut segments: Vec<Vec<WordTimestamp>> = Vec::new();
    let mut current: Vec<WordTimestamp> = Vec::new();

    for (idx, word) in words.iter().enumerate() {
        current.push(word.clone());
        let next = words.get(idx + 1);
        let gap = next
            .map(|n| n.start_ms.saturating_sub(word.end_ms))
            .unwrap_or(u64::MAX);
        let strong = is_sentence_final(&word.word) || gap >= HARD_PAUSE_SPLIT_MS;
        // A long unpunctuated run still needs a clause-level exit; only take it once the line is
        // already over the limit so short sentences are never chopped at their commas.
        let weak = !strong
            && is_clause_final(&word.word)
            && cue_text_from_words(&current).chars().count() > limit;
        if strong || weak {
            segments.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        segments.push(current);
    }

    merge_micro_fragments(segments, limit)
}

/// True when a word ends a sentence, ignoring the abbreviations and decimals that merely contain a
/// dot (`Mr.`, `Dr.`, `U.S.`, `e.g.`, `3.14`).
fn is_sentence_final(word: &str) -> bool {
    let trimmed = word.trim();
    let Some(last) = trimmed.chars().last() else {
        return false;
    };
    // A token that is nothing but dots is a decimal separator or an ellipsis fragment, never a
    // usable sentence boundary.
    if trimmed.chars().all(|c| c == '.' || c == '…') {
        return false;
    }
    match last {
        '!' | '?' | '。' | '！' | '？' => true,
        '.' => !is_protected_dot(trimmed),
        _ => false,
    }
}

/// A dot that must never be treated as a sentence boundary.
fn is_protected_dot(trimmed: &str) -> bool {
    const ABBREVIATIONS: [&str; 12] = [
        "mr.", "mrs.", "ms.", "dr.", "prof.", "sr.", "jr.", "st.", "vs.", "etc.", "u.s.", "e.g.",
    ];
    let lower = trimmed.to_ascii_lowercase();
    if ABBREVIATIONS.contains(&lower.as_str()) {
        return true;
    }
    // A trailing single letter or roman-ish initial (`J.`) and dotted acronyms/abbreviations
    // (`U.S.`, `U.K.`, `Ph.D.`, `a.m.`, `i.e.`) are not sentence ends either.
    let without_dot = &lower[..lower.len().saturating_sub(1)];
    if !without_dot.is_empty()
        && without_dot
            .chars()
            .all(|c| c.is_ascii_alphabetic() || c == '.')
        && (without_dot.len() == 1 || without_dot.contains('.'))
    {
        return true;
    }
    // Decimal numbers split as separate tokens (`3` and `.14`) or joined (`3.14`).
    without_dot.chars().all(|c| c.is_ascii_digit() || c == '.')
        && without_dot.chars().any(|c| c.is_ascii_digit())
}

/// Clause-level punctuation, used only to escape a run that is already longer than one line.
fn is_clause_final(word: &str) -> bool {
    word.trim()
        .chars()
        .last()
        .is_some_and(|c| matches!(c, ',' | ';' | ':' | '，' | '；' | '：' | '、'))
}

/// Merges 1-2 word fragments back into a neighbour when the boundary is weak and the result still
/// fits one subtitle line, so local segmentation never produces stubby cues.
fn merge_micro_fragments(
    segments: Vec<Vec<WordTimestamp>>,
    limit: usize,
) -> Vec<Vec<WordTimestamp>> {
    let mut merged: Vec<Vec<WordTimestamp>> = Vec::with_capacity(segments.len());
    for segment in segments {
        if segment.is_empty() {
            continue;
        }
        let Some(prev) = merged.last_mut() else {
            merged.push(segment);
            continue;
        };
        let too_small =
            segment.len() <= MICRO_MERGE_MAX_WORDS || prev.len() <= MICRO_MERGE_MAX_WORDS;
        let gap = segment
            .first()
            .map(|w| w.start_ms)
            .unwrap_or(0)
            .saturating_sub(prev.last().map(|w| w.end_ms).unwrap_or(0));
        // Count the real joined length: CJK words are concatenated without a separator, so a
        // hard-coded `+ 1` would reject merges that actually fit.
        let mut joined_words = prev.clone();
        joined_words.extend(segment.iter().cloned());
        let joined_chars = cue_text_from_words(&joined_words).chars().count();
        let boundary_strong = prev
            .last()
            .map(|w| is_sentence_final(&w.word))
            .unwrap_or(false)
            || gap >= HARD_PAUSE_SPLIT_MS;
        if too_small && !boundary_strong && gap < MICRO_MERGE_MAX_GAP_MS && joined_chars <= limit {
            prev.extend(segment);
        } else {
            merged.push(segment);
        }
    }
    merged
}

/// Builds the ordered job list: short segments stay local, long ones are coalesced into requests
/// bounded by `max_words` so the model only ever counts a small stream.
pub(crate) fn plan_split_jobs(
    words: &[WordTimestamp],
    max_line_chars: u32,
    max_words: usize,
) -> Vec<SplitJob> {
    let limit = max_line_chars.max(1) as usize;
    let segments = pre_segment_words_locally(words, max_line_chars);
    let mut jobs = Vec::new();
    let mut pending: Vec<WordTimestamp> = Vec::new();

    let flush = |pending: &mut Vec<WordTimestamp>, jobs: &mut Vec<SplitJob>| {
        if !pending.is_empty() {
            jobs.push(SplitJob::Llm(std::mem::take(pending)));
        }
    };

    for segment in segments {
        let chars = cue_text_from_words(&segment).chars().count();
        if chars <= limit {
            flush(&mut pending, &mut jobs);
            jobs.push(SplitJob::Local(cue_from_word_slice(&segment, 1)));
            continue;
        }
        if segment.len() > max_words {
            // One unpunctuated run can still exceed the safe window on its own.
            flush(&mut pending, &mut jobs);
            for chunk in partition_words_at_boundaries(&segment, max_words) {
                jobs.push(SplitJob::Llm(chunk));
            }
            continue;
        }
        if pending.len() + segment.len() > max_words {
            flush(&mut pending, &mut jobs);
        }
        pending.extend(segment);
        if pending.len() >= max_words {
            flush(&mut pending, &mut jobs);
        }
    }
    flush(&mut pending, &mut jobs);
    jobs
}

fn cue_from_word_slice(slice: &[WordTimestamp], id: u32) -> SubtitleCue {
    let start_ms = slice.first().map(|w| w.start_ms).unwrap_or(0);
    let end_ms = slice
        .last()
        .map(|w| w.end_ms)
        .unwrap_or(start_ms)
        .max(start_ms);
    SubtitleCue {
        id,
        start_ms,
        end_ms,
        source_text: cue_text_from_words(slice),
        target_text: None,
        words: Some(slice.to_vec()),
    }
}

fn store_split_cache(cache: &SplitBatchCache, key: &str, cues: &[SubtitleCue]) {
    let counts: Vec<usize> = cues
        .iter()
        .map(|c| c.words.as_ref().map(Vec::len).unwrap_or(0))
        .collect();
    cache.store(key, &counts);
}

pub(crate) fn partition_words_at_boundaries(
    words: &[WordTimestamp],
    max_words: usize,
) -> Vec<Vec<WordTimestamp>> {
    if words.len() <= max_words {
        return vec![words.to_vec()];
    }

    let mut chunks = Vec::new();
    let mut start = 0usize;
    while start < words.len() {
        let hard_end = (start + max_words).min(words.len());
        if hard_end == words.len() {
            chunks.push(words[start..hard_end].to_vec());
            break;
        }
        let search_floor = start + (max_words / 2);
        let split_at = find_preferred_word_split(words, search_floor, hard_end).unwrap_or(hard_end);
        chunks.push(words[start..split_at].to_vec());
        start = split_at;
    }
    chunks
}

fn find_preferred_word_split(
    words: &[WordTimestamp],
    search_floor: usize,
    hard_end: usize,
) -> Option<usize> {
    for idx in (search_floor..hard_end).rev() {
        if ends_with_sentence_punct(&words[idx].word) {
            return Some(idx + 1);
        }
    }
    for idx in (search_floor..hard_end).rev() {
        if idx + 1 < words.len() && words[idx + 1].start_ms.saturating_sub(words[idx].end_ms) >= 350
        {
            return Some(idx + 1);
        }
    }
    None
}

fn ends_with_sentence_punct(word: &str) -> bool {
    word.trim().chars().last().is_some_and(|c| {
        matches!(
            c,
            '.' | '!' | '?' | ',' | ';' | '。' | '！' | '？' | '，' | '；'
        )
    })
}

#[allow(clippy::too_many_arguments)]
fn split_words_recursive<'a>(
    words: &'a [WordTimestamp],
    first_cue_id: u32,
    max_line_chars: u32,
    system_prompt: &'a str,
    node: &'a LlmNodeConfig,
    client: &'a LlmClient,
    cancel: &'a CancellationToken,
) -> SplitExecFuture<'a> {
    Box::pin(async move {
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }

        let mut messages = build_smart_split_messages(system_prompt, words, max_line_chars);

        let mut acc_usage = TokenUsage::default();
        let mut acc_retries = 0u32;
        let mut last_err: Option<CoreError> = None;

        for attempt in 0..SPLIT_MAX_ATTEMPTS {
            if attempt > 0 {
                acc_retries += 1;
                if let Some(CoreError::LlmAlignmentFailed(hint)) = last_err.as_ref() {
                    append_retry_hint(&mut messages, hint);
                }
            }
            let (raw_content, call_usage, http_retries) = client
                .chat_json_tracked(
                    messages.clone(),
                    node.temperature,
                    node.thinking_enabled,
                    cancel.clone(),
                )
                .await?;
            accumulate_usage(&mut acc_usage, &call_usage);
            acc_retries += http_retries;

            match parse_smart_split_payload(&raw_content).and_then(|payload| {
                payload_to_word_cues(words, payload, first_cue_id, max_line_chars)
            }) {
                Ok(cues) => return Ok((cues, acc_usage, 1, acc_retries)),
                Err(err @ CoreError::LlmAlignmentFailed(_)) => {
                    last_err = Some(err);
                }
                Err(other) => return Err(other),
            }
        }

        if words.len() >= MIN_WORDS_FOR_RECURSIVE_SPLIT {
            acc_retries += 1;
            let mid = find_preferred_word_split(words, words.len() / 3, (words.len() * 2) / 3)
                .unwrap_or(words.len() / 2);
            let (left_words, right_words) = words.split_at(mid);
            let (mut left_cues, left_usage, left_batches, left_retries) = split_words_recursive(
                left_words,
                first_cue_id,
                max_line_chars,
                system_prompt,
                node,
                client,
                cancel,
            )
            .await?;
            let next_id = first_cue_id + left_cues.len() as u32;
            let (mut right_cues, right_usage, right_batches, right_retries) =
                split_words_recursive(
                    right_words,
                    next_id,
                    max_line_chars,
                    system_prompt,
                    node,
                    client,
                    cancel,
                )
                .await?;
            left_cues.append(&mut right_cues);
            accumulate_usage(&mut acc_usage, &left_usage);
            accumulate_usage(&mut acc_usage, &right_usage);
            return Ok((
                left_cues,
                acc_usage,
                left_batches + right_batches,
                acc_retries + left_retries + right_retries,
            ));
        }

        Err(last_err.unwrap_or_else(|| {
            CoreError::LlmAlignmentFailed("smart split alignment failed".to_string())
        }))
    })
}

/// Parsed smart-split answer. `Counts` is the preferred break-only protocol; `Lines` keeps
/// compatibility with models that still echo full lines.
pub(crate) enum SmartSplitPayload {
    Counts(Vec<usize>),
    Lines(Vec<String>),
}

pub(crate) fn parse_smart_split_payload(raw_response: &str) -> CoreResult<SmartSplitPayload> {
    let value = extract_json_value(raw_response).map_err(CoreError::LlmAlignmentFailed)?;
    let obj = value.as_object().ok_or_else(|| {
        CoreError::LlmAlignmentFailed("expected JSON object from smart split".to_string())
    })?;

    if let Some(arr) = obj.get("counts").and_then(Value::as_array) {
        let counts = arr
            .iter()
            .enumerate()
            .map(|(idx, v)| {
                v.as_u64()
                    .filter(|n| *n > 0)
                    .map(|n| n as usize)
                    .ok_or_else(|| {
                        CoreError::LlmAlignmentFailed(format!(
                            "smart split count at index {idx} is missing or not a positive integer"
                        ))
                    })
            })
            .collect::<CoreResult<Vec<usize>>>()?;
        return Ok(SmartSplitPayload::Counts(counts));
    }

    if let Some(arr) = obj.get("ends").and_then(Value::as_array) {
        let mut prev = 0usize;
        let mut counts = Vec::with_capacity(arr.len());
        for (idx, v) in arr.iter().enumerate() {
            let end = v.as_u64().map(|n| n as usize).ok_or_else(|| {
                CoreError::LlmAlignmentFailed(format!(
                    "smart split end at index {idx} is not an integer"
                ))
            })?;
            if end <= prev {
                return Err(CoreError::LlmAlignmentFailed(format!(
                    "smart split ends must strictly increase, got {end} after {prev}"
                )));
            }
            counts.push(end - prev);
            prev = end;
        }
        return Ok(SmartSplitPayload::Counts(counts));
    }

    parse_smart_split_lines_from_object(obj).map(SmartSplitPayload::Lines)
}

fn payload_to_word_cues(
    words: &[WordTimestamp],
    payload: SmartSplitPayload,
    first_cue_id: u32,
    max_line_chars: u32,
) -> CoreResult<Vec<SubtitleCue>> {
    match payload {
        SmartSplitPayload::Counts(counts) => {
            map_counts_to_word_cues(words, &counts, first_cue_id, max_line_chars)
        }
        SmartSplitPayload::Lines(lines) => map_lines_to_word_cues(words, &lines, first_cue_id),
    }
}

/// Builds cues from per-line token counts. Because the text is taken from the ASR words rather
/// than from the model, a valid count vector can never corrupt or reorder the transcript.
pub(crate) fn map_counts_to_word_cues(
    words: &[WordTimestamp],
    counts: &[usize],
    first_cue_id: u32,
    max_line_chars: u32,
) -> CoreResult<Vec<SubtitleCue>> {
    if words.is_empty() || counts.is_empty() || counts.contains(&0) {
        return Err(CoreError::LlmAlignmentFailed(
            "smart split returned empty counts or a zero-length line".to_string(),
        ));
    }

    let total: usize = counts.iter().sum();
    if total != words.len() {
        return Err(CoreError::LlmAlignmentFailed(format!(
            "smart split counts summed to {total}, expected {}",
            words.len()
        )));
    }

    // Oversized lines are handled locally by `split_oversized_cues`, so the only answer worth
    // rejecting is a flat refusal to segment at all (one fused line for a long batch), which would
    // otherwise throw away the model's semantic work for the whole batch.
    let fused_limit = (max_line_chars as usize).saturating_mul(LINE_LENGTH_REJECTION_FACTOR);
    if counts.len() == 1
        && words.len() > 20
        && cue_text_from_words(words).chars().count() > fused_limit
    {
        return Err(CoreError::LlmAlignmentFailed(
            "smart split returned a single fused line for a long batch".to_string(),
        ));
    }

    let mut cues = Vec::with_capacity(counts.len());
    let mut cursor = 0usize;
    for (idx, count) in counts.iter().enumerate() {
        let start = cursor;
        let end = cursor + count;
        let slice = &words[start..end];
        let line_text = cue_text_from_words(slice);
        let start_ms = slice.first().map(|w| w.start_ms).unwrap_or(0);
        let end_ms = slice
            .last()
            .map(|w| w.end_ms)
            .unwrap_or(start_ms)
            .max(start_ms);
        cues.push(SubtitleCue {
            id: first_cue_id + idx as u32,
            start_ms,
            end_ms,
            source_text: line_text,
            target_text: None,
            words: Some(slice.to_vec()),
        });
        cursor = end;
    }

    Ok(cues)
}

pub(crate) fn cue_text_from_words(words: &[WordTimestamp]) -> String {
    let word_refs: Vec<&str> = words.iter().map(|w| w.word.as_str()).collect();
    join_words_for_prompt(&word_refs).trim().to_string()
}

fn parse_smart_split_lines_from_object(
    obj: &serde_json::Map<String, Value>,
) -> CoreResult<Vec<String>> {
    let lines: Vec<String> = if let Some(arr) = obj.get("lines").and_then(Value::as_array) {
        arr.iter()
            .enumerate()
            .map(|(idx, v)| {
                v.as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .ok_or_else(|| {
                        CoreError::LlmAlignmentFailed(format!(
                            "smart split line at index {idx} is empty or not a string"
                        ))
                    })
            })
            .collect::<CoreResult<Vec<String>>>()?
    } else if let Some(items) = obj.get("items").and_then(Value::as_array) {
        items
            .iter()
            .enumerate()
            .map(|(idx, item)| {
                item.get("text")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .ok_or_else(|| {
                        CoreError::LlmAlignmentFailed(format!(
                            "smart split item at index {idx} missing non-empty text"
                        ))
                    })
            })
            .collect::<CoreResult<Vec<String>>>()?
    } else {
        return Err(CoreError::LlmAlignmentFailed(
            "smart split JSON missing \"counts\" array".to_string(),
        ));
    };

    if lines.is_empty() {
        return Err(CoreError::LlmAlignmentFailed(
            "smart split returned empty \"lines\" array".to_string(),
        ));
    }

    Ok(lines)
}

#[allow(dead_code)] // legacy text protocol, kept as a compatibility fallback and for tests
pub(crate) fn parse_smart_split_lines(raw_response: &str) -> CoreResult<Vec<String>> {
    let value = extract_json_value(raw_response).map_err(CoreError::LlmAlignmentFailed)?;
    let obj = value.as_object().ok_or_else(|| {
        CoreError::LlmAlignmentFailed("expected JSON object from smart split".to_string())
    })?;
    parse_smart_split_lines_from_object(obj)
}

/// Maps ordered segmented lines onto contiguous slices of `words` without dropping words or timestamps.
pub(crate) fn map_lines_to_word_cues(
    words: &[WordTimestamp],
    lines: &[String],
    first_cue_id: u32,
) -> CoreResult<Vec<SubtitleCue>> {
    if words.is_empty() || lines.is_empty() {
        return Err(CoreError::LlmAlignmentFailed(
            "cannot map empty words or empty lines".to_string(),
        ));
    }

    if let Some(spans) = try_align_word_spans(words, lines, false) {
        return Ok(build_cues_from_spans(words, lines, &spans, first_cue_id));
    }
    if let Some(spans) = try_align_word_spans(words, lines, true) {
        return Ok(build_cues_from_spans(words, lines, &spans, first_cue_id));
    }

    Err(CoreError::LlmAlignmentFailed(
        "smart split lines do not preserve the input word sequence".to_string(),
    ))
}

fn try_align_word_spans(
    words: &[WordTimestamp],
    lines: &[String],
    alnum_only: bool,
) -> Option<Vec<(usize, usize)>> {
    let word_norm: Vec<String> = words
        .iter()
        .map(|w| normalize_stream_chars(&w.word, alnum_only))
        .collect();
    let total_word_stream: String = word_norm.concat();
    if total_word_stream.is_empty() {
        return None;
    }

    let line_norm: Vec<String> = lines
        .iter()
        .map(|l| normalize_stream_chars(l, alnum_only))
        .collect();
    let total_line_stream: String = line_norm.concat();
    if total_word_stream != total_line_stream {
        return None;
    }

    let mut spans = Vec::with_capacity(lines.len());
    let mut w_idx = 0usize;

    for (line_idx, l_norm) in line_norm.iter().enumerate() {
        if l_norm.is_empty() {
            return None;
        }
        let start_w = w_idx;
        let mut acc = String::new();
        while w_idx < words.len() && acc.len() < l_norm.len() {
            acc.push_str(&word_norm[w_idx]);
            w_idx += 1;
        }
        if acc != *l_norm {
            return None;
        }
        // Attach any trailing zero-content (punctuation-only) tokens if we're in alnum_only mode
        // or at the final line.
        if alnum_only {
            while w_idx < words.len() && word_norm[w_idx].is_empty() {
                w_idx += 1;
            }
        }
        if start_w == w_idx {
            return None;
        }
        if line_idx + 1 == lines.len() && w_idx != words.len() {
            return None;
        }
        spans.push((start_w, w_idx));
    }

    if w_idx == words.len() {
        Some(spans)
    } else {
        None
    }
}

fn normalize_stream_chars(input: &str, alnum_only: bool) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if ch.is_whitespace() {
            continue;
        }
        if alnum_only && !ch.is_alphanumeric() {
            continue;
        }
        for lc in ch.to_lowercase() {
            out.push(lc);
        }
    }
    out
}

fn build_cues_from_spans(
    words: &[WordTimestamp],
    lines: &[String],
    spans: &[(usize, usize)],
    first_cue_id: u32,
) -> Vec<SubtitleCue> {
    spans
        .iter()
        .enumerate()
        .map(|(idx, &(start_w, end_w))| {
            let slice = &words[start_w..end_w];
            let start_ms = slice.first().map(|w| w.start_ms).unwrap_or(0);
            let end_ms = slice
                .last()
                .map(|w| w.end_ms)
                .unwrap_or(start_ms)
                .max(start_ms);
            SubtitleCue {
                id: first_cue_id + idx as u32,
                start_ms,
                end_ms,
                source_text: lines[idx].trim().to_string(),
                target_text: None,
                words: Some(slice.to_vec()),
            }
        })
        .collect()
}

/// Deterministic safety net: models occasionally merge two sentences into one line even when the
/// target length is stated. Splitting locally keeps `max_line_chars` a hard guarantee without
/// spending another request, and reuses punctuation/pause preferences before falling back to the
/// character-limit position.
fn split_oversized_cues(cues: Vec<SubtitleCue>, max_line_chars: u32) -> Vec<SubtitleCue> {
    let limit = max_line_chars.max(1) as usize;
    let mut out = Vec::with_capacity(cues.len());
    for cue in cues {
        split_cue_recursive(cue, limit, &mut out);
    }
    out
}

fn split_cue_recursive(cue: SubtitleCue, limit: usize, out: &mut Vec<SubtitleCue>) {
    let Some(words) = cue.words.clone() else {
        out.push(cue);
        return;
    };
    if words.len() < 2 || cue.source_text.chars().count() <= limit {
        out.push(cue);
        return;
    }

    // `choose_cut_index` can land on the end when the words alone fit but the joined text (which
    // adds separators) does not; force a middle cut so recursion always makes progress.
    let mut cut = choose_cut_index(&words, limit);
    if cut == 0 {
        cut = 1;
    }
    if cut >= words.len() {
        cut = (words.len() / 2).max(1);
    }
    let (left_words, right_words) = words.split_at(cut);
    for slice in [left_words, right_words] {
        if slice.is_empty() {
            continue;
        }
        let start_ms = slice.first().map(|w| w.start_ms).unwrap_or(cue.start_ms);
        let end_ms = slice
            .last()
            .map(|w| w.end_ms)
            .unwrap_or(start_ms)
            .max(start_ms);
        let piece = SubtitleCue {
            id: cue.id,
            start_ms,
            end_ms,
            source_text: cue_text_from_words(slice),
            target_text: None,
            words: Some(slice.to_vec()),
        };
        split_cue_recursive(piece, limit, out);
    }
}

fn choose_cut_index(words: &[WordTimestamp], limit: usize) -> usize {
    let mut chars = 0usize;
    let mut overflow = words.len();
    for (idx, word) in words.iter().enumerate() {
        // Count one separator per word boundary, matching `cue_text_from_words`.
        chars += word.word.chars().count() + usize::from(idx > 0);
        if chars > limit {
            overflow = idx.max(1);
            break;
        }
    }
    let floor = (overflow / 2).max(1);
    find_preferred_word_split(words, floor, overflow)
        .filter(|cut| *cut > 0 && *cut < words.len())
        .unwrap_or(overflow)
        .max(1)
}

fn enforce_strict_monotonic_word_cues(cues: &mut [SubtitleCue]) {
    for i in 1..cues.len() {
        let prev_end = cues[i - 1].end_ms;
        if cues[i].start_ms < prev_end {
            cues[i].start_ms = prev_end;
            cues[i].end_ms = cues[i].end_ms.max(cues[i].start_ms);
        }
        clamp_cue_words(&mut cues[i - 1]);
    }
    if let Some(last) = cues.last_mut() {
        clamp_cue_words(last);
    }
}

fn clamp_cue_words(cue: &mut SubtitleCue) {
    let Some(words) = cue.words.as_mut() else {
        return;
    };
    let mut cursor = cue.start_ms;
    for w in words.iter_mut() {
        w.start_ms = w.start_ms.clamp(cursor, cue.end_ms);
        w.end_ms = w.end_ms.clamp(w.start_ms, cue.end_ms);
        cursor = w.end_ms;
    }
}

/// Best-effort per-batch break cache. Keys hash the model, the static system prompt and the exact
/// word slice, so editing a prompt or switching models can never reuse a stale decision.
#[derive(Debug, Clone, Default)]
struct SplitBatchCache {
    dir: Option<PathBuf>,
}

impl SplitBatchCache {
    fn new(dir: Option<&Path>) -> Self {
        Self {
            dir: dir.map(Path::to_path_buf),
        }
    }

    fn key(&self, model_id: &str, system_prompt: &str, words: &[WordTimestamp]) -> String {
        let mut hasher = Sha256::new();
        hasher.update(SPLIT_CACHE_VERSION);
        hasher.update([0u8]);
        hasher.update(model_id.as_bytes());
        hasher.update([0u8]);
        hasher.update(system_prompt.as_bytes());
        for word in words {
            hasher.update([0u8]);
            hasher.update(word.word.as_bytes());
            hasher.update(word.start_ms.to_le_bytes());
        }
        format!("{:x}", hasher.finalize())
    }

    fn load(&self, key: &str) -> Option<Vec<usize>> {
        let path = self.dir.as_ref()?.join(format!("{key}.json"));
        let raw = std::fs::read_to_string(path).ok()?;
        let value: Value = serde_json::from_str(&raw).ok()?;
        let counts: Vec<usize> = value
            .get("counts")?
            .as_array()?
            .iter()
            .map(|v| v.as_u64().map(|n| n as usize))
            .collect::<Option<Vec<usize>>>()?;
        if counts.is_empty() {
            return None;
        }
        Some(counts)
    }

    fn store(&self, key: &str, counts: &[usize]) {
        let Some(dir) = self.dir.as_ref() else {
            return;
        };
        if counts.is_empty() {
            return;
        }
        let Ok(()) = std::fs::create_dir_all(dir) else {
            return;
        };
        let path = dir.join(format!("{key}.json"));
        let tmp = dir.join(format!("{key}.json.tmp"));
        let body = json!({ "counts": counts }).to_string();
        if std::fs::write(&tmp, body).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

fn is_cjk_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{3040}'..='\u{30FF}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{AC00}'..='\u{D7AF}'
    )
}

fn is_punct_char(ch: char) -> bool {
    ch.is_ascii_punctuation()
        || matches!(
            ch,
            '。' | '，'
                | '！'
                | '？'
                | '、'
                | '；'
                | '：'
                | '”'
                | '“'
                | '’'
                | '‘'
                | '（'
                | '）'
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::PipelineNode;

    fn word(text: &str, start_ms: u64, end_ms: u64) -> WordTimestamp {
        WordTimestamp {
            word: text.into(),
            start_ms,
            end_ms,
        }
    }

    #[test]
    fn local_pre_segmentation_splits_on_pauses_and_sentence_punctuation_only() {
        let words = vec![
            word("Hello.", 100, 400),
            word("World", 450, 800),
            word("again", 850, 1200),
            word("next", 2000, 2300),
        ];
        let segments = pre_segment_words_locally(&words, 42);
        assert_eq!(segments.len(), 3);
        assert_eq!(segments[0][0].word, "Hello.");
        assert_eq!(segments[1][0].word, "World");
        assert_eq!(segments[2][0].word, "next");

        // Abbreviations and decimals are not sentence boundaries.
        let protected = vec![
            word("Mr.", 0, 200),
            word("Smith", 250, 500),
            word("paid", 550, 800),
            word("3.14", 850, 1100),
            word("today.", 1150, 1400),
        ];
        let protected_segments = pre_segment_words_locally(&protected, 42);
        assert_eq!(protected_segments.len(), 1);
        assert_eq!(protected_segments[0].len(), 5);

        // A decimal tokenized as separate pieces must not be cut at its dot.
        let decimals = vec![
            word("Costs", 0, 200),
            word("3", 250, 400),
            word(".", 400, 420),
            word("14", 420, 600),
            word("today.", 650, 900),
        ];
        let decimal_segments = pre_segment_words_locally(&decimals, 42);
        assert_eq!(decimal_segments.len(), 1);
        assert_eq!(decimal_segments[0].len(), 5);

        // Dotted abbreviations must not be mistaken for sentence ends.
        let abbreviations = vec![
            word("We", 0, 150),
            word("met", 200, 350),
            word("at", 400, 500),
            word("9", 550, 600),
            word("a.m.", 650, 800),
            word("in", 850, 950),
            word("the", 1000, 1100),
            word("U.K.", 1150, 1300),
            word("with", 1350, 1450),
            word("Jane", 1500, 1650),
            word("Ph.D.", 1700, 1900),
            word("i.e.", 1950, 2050),
            word("sharp.", 2100, 2300),
        ];
        let abbreviation_segments = pre_segment_words_locally(&abbreviations, 42);
        assert_eq!(
            abbreviation_segments.len(),
            1,
            "dotted abbreviations were treated as sentence boundaries: {abbreviation_segments:?}"
        );
    }

    #[test]
    fn micro_fragment_merge_counts_cjk_joins_without_a_space() {
        // "你好" + "世界" reads as 4 characters; the old `+ 1` assumed a Latin space and refused it.
        let prev = vec![word("你好", 0, 200)];
        let next = vec![word("世界", 250, 400)];
        let merged = merge_micro_fragments(vec![prev, next], 4);
        assert_eq!(merged.len(), 1);
        assert_eq!(cue_text_from_words(&merged[0]), "你好世界");

        // Latin joins still account for the space and are not over-merged.
        let latin_prev = vec![word("Hello", 0, 200)];
        let latin_next = vec![word("world", 250, 400)];
        assert_eq!(
            merge_micro_fragments(vec![latin_prev.clone(), latin_next.clone()], 10).len(),
            2
        );
        assert_eq!(
            merge_micro_fragments(vec![latin_prev, latin_next], 11).len(),
            1
        );
    }

    #[test]
    fn plan_split_jobs_keeps_short_segments_local_and_caps_llm_windows() {
        // Two short sentences stay local, the long unpunctuated run must go to the model.
        let mut words = vec![
            word("Short", 0, 200),
            word("one.", 250, 500),
            word("Bye.", 550, 800),
        ];
        for idx in 0..40 {
            words.push(word(
                &format!("long{idx}"),
                900 + idx * 100,
                990 + idx * 100,
            ));
        }
        words.push(word("end.", 5400, 5700));

        let jobs = plan_split_jobs(&words, 20, 18);
        let local_count = jobs
            .iter()
            .filter(|job| matches!(job, SplitJob::Local(_)))
            .count();
        let llm_jobs: Vec<usize> = jobs
            .iter()
            .filter_map(|job| match job {
                SplitJob::Llm(words) => Some(words.len()),
                SplitJob::Local(_) => None,
            })
            .collect();

        assert!(
            local_count >= 2,
            "short sentences must not be sent to the LLM: {jobs:?}"
        );
        assert!(!llm_jobs.is_empty());
        assert!(
            llm_jobs.iter().all(|len| *len <= 18),
            "split windows must respect the safe word cap: {llm_jobs:?}"
        );
        let total: usize = llm_jobs.iter().sum();
        assert!(total >= 40, "long run must be fully covered");
    }

    #[test]
    fn counts_map_to_cues_without_rewriting_asr_text() {
        let words = vec![
            word("Hello", 100, 300),
            word("world,", 320, 600),
            word("welcome", 700, 1100),
            word("back", 1150, 1400),
        ];
        let cues = map_counts_to_word_cues(&words, &[2, 2], 1, 42).unwrap();
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].source_text, "Hello world,");
        assert_eq!(cues[0].start_ms, 100);
        assert_eq!(cues[0].end_ms, 600);
        assert_eq!(cues[1].source_text, "welcome back");
        assert_eq!(cues[1].start_ms, 700);
        assert_eq!(cues[1].end_ms, 1400);

        let cjk = vec![
            word("今", 100, 200),
            word("天", 200, 300),
            word("好", 300, 400),
        ];
        let cjk_cues = map_counts_to_word_cues(&cjk, &[2, 1], 5, 42).unwrap();
        assert_eq!(cjk_cues[0].source_text, "今天");
        assert_eq!(cjk_cues[1].source_text, "好");
        assert_eq!(cjk_cues[1].id, 6);
    }

    #[test]
    fn counts_that_do_not_sum_to_word_total_are_rejected() {
        let words = vec![word("a", 0, 100), word("b", 100, 200), word("c", 200, 300)];
        assert!(matches!(
            map_counts_to_word_cues(&words, &[1, 1], 1, 42),
            Err(CoreError::LlmAlignmentFailed(_))
        ));
        assert!(matches!(
            map_counts_to_word_cues(&words, &[3, 1], 1, 42),
            Err(CoreError::LlmAlignmentFailed(_))
        ));
        assert!(matches!(
            map_counts_to_word_cues(&words, &[0, 3], 1, 42),
            Err(CoreError::LlmAlignmentFailed(_))
        ));
    }

    #[test]
    fn fused_blob_line_is_rejected_so_it_can_be_retried() {
        let words: Vec<WordTimestamp> = (0..40)
            .map(|i| word("字", i as u64 * 100, i as u64 * 100 + 90))
            .collect();
        assert!(matches!(
            map_counts_to_word_cues(&words, &[40], 1, 5),
            Err(CoreError::LlmAlignmentFailed(_))
        ));
        // Partial under-segmentation is accepted here; the local splitter enforces line length.
        assert!(map_counts_to_word_cues(&words, &[30, 10], 1, 5).is_ok());
    }

    #[test]
    fn parse_accepts_counts_ends_and_legacy_lines() {
        match parse_smart_split_payload(r#"{"counts":[3,4]}"#).unwrap() {
            SmartSplitPayload::Counts(c) => assert_eq!(c, vec![3, 4]),
            _ => panic!("expected counts"),
        }
        match parse_smart_split_payload(r#"```json{"ends":[3,7]}```"#).unwrap() {
            SmartSplitPayload::Counts(c) => assert_eq!(c, vec![3, 4]),
            _ => panic!("expected counts from ends"),
        }
        match parse_smart_split_payload(r#"{"lines":["a b","c"]}"#).unwrap() {
            SmartSplitPayload::Lines(l) => assert_eq!(l, vec!["a b", "c"]),
            _ => panic!("expected legacy lines"),
        }
        assert!(parse_smart_split_payload(r#"{"counts":[3,3]}"#).is_ok());
        assert!(parse_smart_split_payload(r#"{"counts":[]}"#).is_ok());
        assert!(parse_smart_split_payload(r#"{"counts":[1,0]}"#).is_err());
    }

    #[test]
    fn token_stream_uses_single_separator_and_keeps_token_count() {
        let words = vec![word("Hello", 0, 1), word("wor|ld", 1, 2), word("", 2, 3)];
        let stream = build_token_stream(&words);
        assert_eq!(stream.split(TOKEN_STREAM_SEPARATOR).count(), 3);
        assert!(!stream.contains("wor|ld"));
    }

    #[test]
    fn smart_split_word_mapper_handles_spaced_cjk_and_punctuation_tokens() {
        let words = vec![
            WordTimestamp {
                word: "Hello".into(),
                start_ms: 100,
                end_ms: 300,
            },
            WordTimestamp {
                word: "world".into(),
                start_ms: 320,
                end_ms: 600,
            },
            WordTimestamp {
                word: ",".into(),
                start_ms: 600,
                end_ms: 650,
            },
            WordTimestamp {
                word: "welcome".into(),
                start_ms: 700,
                end_ms: 1100,
            },
            WordTimestamp {
                word: "back.".into(),
                start_ms: 1150,
                end_ms: 1500,
            },
        ];
        let lines = vec!["Hello world,".to_string(), "welcome back.".to_string()];
        let cues = map_lines_to_word_cues(&words, &lines, 1).unwrap();
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].start_ms, 100);
        assert_eq!(cues[0].end_ms, 650);
        assert_eq!(cues[0].words.as_ref().unwrap().len(), 3);
        assert_eq!(cues[1].start_ms, 700);
        assert_eq!(cues[1].end_ms, 1500);
        assert_eq!(cues[1].words.as_ref().unwrap().len(), 2);

        // CJK tokens without spaces
        let cjk_words = vec![
            WordTimestamp {
                word: "今".into(),
                start_ms: 100,
                end_ms: 200,
            },
            WordTimestamp {
                word: "天".into(),
                start_ms: 200,
                end_ms: 300,
            },
            WordTimestamp {
                word: "天".into(),
                start_ms: 400,
                end_ms: 500,
            },
            WordTimestamp {
                word: "气".into(),
                start_ms: 500,
                end_ms: 650,
            },
        ];
        let cjk_lines = vec!["今天".to_string(), "天气".to_string()];
        let cjk_cues = map_lines_to_word_cues(&cjk_words, &cjk_lines, 1).unwrap();
        assert_eq!(cjk_cues.len(), 2);
        assert_eq!(cjk_cues[0].start_ms, 100);
        assert_eq!(cjk_cues[0].end_ms, 300);
        assert_eq!(cjk_cues[1].start_ms, 400);
        assert_eq!(cjk_cues[1].end_ms, 650);
    }

    #[test]
    fn smart_split_word_mapper_rejects_dropped_or_extra_words() {
        let words = vec![
            WordTimestamp {
                word: "Hello".into(),
                start_ms: 100,
                end_ms: 300,
            },
            WordTimestamp {
                word: "world".into(),
                start_ms: 320,
                end_ms: 600,
            },
        ];
        // Dropped "world"
        assert!(matches!(
            map_lines_to_word_cues(&words, &["Hello".to_string()], 1),
            Err(CoreError::LlmAlignmentFailed(_))
        ));
        // Added extra word "extra"
        assert!(matches!(
            map_lines_to_word_cues(&words, &["Hello world extra".to_string()], 1),
            Err(CoreError::LlmAlignmentFailed(_))
        ));
    }

    #[tokio::test]
    async fn smart_split_skips_cleanly_when_word_timestamps_absent() {
        let doc = SubtitleDocument {
            language: Some("en".to_string()),
            has_word_timestamps: false,
            cues: vec![SubtitleCue {
                id: 1,
                start_ms: 1000,
                end_ms: 3000,
                source_text: "Hello world".to_string(),
                target_text: None,
                words: None,
            }],
        };
        let node = PipelineNode::smart_split_default().llm_config.unwrap();
        let client = LlmClient::new(
            "http://127.0.0.1:1".into(),
            "sk-unused".into(),
            "gpt-4o-mini".into(),
            false,
            None,
        )
        .unwrap();
        let (out_doc, outcome, tel) = run_smart_split(
            &doc,
            &node,
            &client,
            None,
            "zh-CN",
            None,
            CancellationToken::new(),
            |_| {},
        )
        .await
        .unwrap();
        assert_eq!(outcome, SmartSplitOutcome::SkippedNoWordTimestamps);
        assert!(tel.is_none());
        assert_eq!(out_doc, doc);
    }

    #[test]
    fn parse_smart_split_lines_handles_inline_triple_backticks_unfenced_and_fenced() {
        let unfenced = r#"{"lines":["Run ```cargo test```","then commit"]}"#;
        let lines1 = parse_smart_split_lines(unfenced).unwrap();
        assert_eq!(lines1, vec!["Run ```cargo test```", "then commit"]);

        let fenced_inline = r#"```json{"lines":["Run ```cargo test```","then commit"]}```"#;
        let lines2 = parse_smart_split_lines(fenced_inline).unwrap();
        assert_eq!(lines2, vec!["Run ```cargo test```", "then commit"]);
    }

    #[test]
    fn oversized_split_terminates_when_only_separators_exceed_the_limit() {
        // Word characters fit exactly, but the joined text is longer because of separators.
        let words = vec![word("aaaa", 0, 100), word("bbbb", 100, 200)];
        let cue = SubtitleCue {
            id: 1,
            start_ms: 0,
            end_ms: 200,
            source_text: "aaaa bbbb".to_string(),
            target_text: None,
            words: Some(words),
        };
        let out = split_oversized_cues(vec![cue], 8);
        assert!(
            out.len() >= 2,
            "must still make progress instead of recursing"
        );
        assert_eq!(
            out.iter()
                .map(|c| c.source_text.as_str())
                .collect::<Vec<_>>()
                .join(" "),
            "aaaa bbbb"
        );
    }

    #[test]
    fn oversized_lines_are_split_locally_at_punctuation_or_pauses() {
        let words = vec![
            word("Hello", 0, 200),
            word("world,", 200, 400),
            word("welcome", 400, 700),
            word("back", 700, 900),
            word("again", 900, 1100),
        ];
        let cue = SubtitleCue {
            id: 1,
            start_ms: 0,
            end_ms: 1100,
            source_text: "Hello world, welcome back again".to_string(),
            target_text: None,
            words: Some(words),
        };
        let out = split_oversized_cues(vec![cue], 14);
        assert!(out.len() >= 2);
        for c in &out {
            assert!(
                c.source_text.chars().count() <= 14,
                "line still too long: {}",
                c.source_text
            );
            assert!(!c.words.as_ref().unwrap().is_empty());
        }
        // Words and timing are preserved in order across the split pieces.
        let joined: String = out
            .iter()
            .map(|c| c.source_text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(joined, "Hello world, welcome back again");
        assert_eq!(out.first().unwrap().start_ms, 0);
        assert_eq!(out.last().unwrap().end_ms, 1100);
        assert_eq!(out[0].source_text, "Hello world,");

        // Short lines pass through untouched.
        let short = SubtitleCue {
            id: 2,
            start_ms: 0,
            end_ms: 100,
            source_text: "ok".to_string(),
            target_text: None,
            words: Some(vec![word("ok", 0, 100)]),
        };
        let kept = split_oversized_cues(vec![short.clone()], 42);
        assert_eq!(kept, vec![short]);
    }

    #[test]
    fn batch_cache_roundtrips_and_keys_on_words_prompt_and_model() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = SplitBatchCache::new(Some(tmp.path()));
        let words = vec![word("a", 0, 10), word("b", 10, 20)];
        let key = cache.key("model-a", "prompt", &words);
        assert!(cache.load(&key).is_none());
        cache.store(&key, &[1, 1]);
        assert_eq!(cache.load(&key), Some(vec![1, 1]));

        assert_ne!(key, cache.key("model-b", "prompt", &words));
        assert_ne!(key, cache.key("model-a", "prompt2", &words));
        assert!(cache
            .load(&cache.key("model-a", "prompt2", &words))
            .is_none());
    }
}
