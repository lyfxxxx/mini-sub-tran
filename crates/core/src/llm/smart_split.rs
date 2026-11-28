use super::align::extract_json_value;
use super::client::{accumulate_usage, LlmClient, NodeExecutionTelemetry};
use super::prompt::{append_global_context_block, interpolate_prompt_template, ChatMessage};
use crate::error::{CoreError, CoreResult};
use crate::models::{LlmNodeConfig, SubtitleCue, SubtitleDocument, TokenUsage, WordTimestamp};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::future::Future;
use std::pin::Pin;
use std::time::Instant;
use tokio_util::sync::CancellationToken;

type SplitExecResult = (Vec<SubtitleCue>, TokenUsage, u32, u32);
type SplitExecFuture<'a> = Pin<Box<dyn Future<Output = CoreResult<SplitExecResult>> + Send + 'a>>;

const DEFAULT_MAX_LINE_CHARS: u32 = 42;
const MIN_WORDS_PER_BATCH: usize = 40;
const MAX_WORDS_PER_BATCH: usize = 240;
const SINGLE_BATCH_ALIGNMENT_RETRIES: u32 = 2;

/// Outcome of the built-in semantic re-segmentation (`SmartSplit`) node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SmartSplitOutcome {
    Applied,
    SkippedNoWordTimestamps,
}

/// Re-segments a word-timestamped `SubtitleDocument` into natural subtitle lines
/// respecting `node.max_line_chars` and remapping exact `[first_word.start_ms, last_word.end_ms]`.
pub async fn run_smart_split(
    doc: &SubtitleDocument,
    node: &LlmNodeConfig,
    client: &LlmClient,
    global_context: Option<&str>,
    target_lang: &str,
    cancel: CancellationToken,
    on_progress: impl Fn(f32) + Send + Sync,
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
        on_progress(1.0);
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
        on_progress(1.0);
        return Ok((
            doc.clone(),
            SmartSplitOutcome::SkippedNoWordTimestamps,
            None,
        ));
    }

    let system_prompt =
        build_smart_split_system_prompt(node, global_context, target_lang, max_line_chars);
    let max_batch_words =
        (node.batch_size.max(1) as usize * 10).clamp(MIN_WORDS_PER_BATCH, MAX_WORDS_PER_BATCH);
    let word_batches = partition_words_at_boundaries(&flat_words, max_batch_words);
    let total_batches = word_batches.len().max(1);

    let mut all_cues: Vec<SubtitleCue> = Vec::new();
    let mut total_usage = TokenUsage::default();
    let mut executed_batches = 0u32;
    let mut total_retries = 0u32;

    for (idx, word_slice) in word_batches.iter().enumerate() {
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        let next_id = (all_cues.len() + 1) as u32;
        let (mut cues, usage, batches, retries) = split_words_recursive(
            word_slice,
            next_id,
            max_line_chars,
            &system_prompt,
            node,
            client,
            &cancel,
        )
        .await?;
        all_cues.append(&mut cues);
        accumulate_usage(&mut total_usage, &usage);
        executed_batches += batches;
        total_retries += retries;

        let ratio = ((idx + 1) as f32) / (total_batches as f32);
        on_progress(ratio.min(0.99));
    }

    enforce_strict_monotonic_word_cues(&mut all_cues);
    for (idx, cue) in all_cues.iter_mut().enumerate() {
        cue.id = (idx + 1) as u32;
    }

    on_progress(1.0);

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

fn build_smart_split_system_prompt(
    node: &LlmNodeConfig,
    global_context: Option<&str>,
    target_lang: &str,
    max_line_chars: u32,
) -> String {
    let mut prompt = format!(
        "You are a subtitle line-segmentation engine.\n\
         Segment the input word stream into natural, readable subtitle lines along punctuation and semantic boundaries.\n\
         Rules:\n\
         - Target maximum line length: {max_line_chars} characters per line.\n\
         - Preserve EVERY input word verbatim and in exact original order; never omit, add, translate, or rewrite words.\n\
         - Return ONLY valid JSON matching this exact schema (no markdown fences, no commentary):\n\
           {{\"lines\":[\"<subtitle line 1>\",\"<subtitle line 2>\"]}}"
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
    let word_list: Vec<&str> = words.iter().map(|w| w.word.as_str()).collect();
    let transcript = join_words_for_prompt(&word_list);
    let user_json = json!({
        "max_line_chars": max_line_chars,
        "transcript": transcript,
        "words": word_list,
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

fn partition_words_at_boundaries(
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

        let messages = build_smart_split_messages(system_prompt, words, max_line_chars);
        let max_attempts = if words.len() < 12 {
            1 + SINGLE_BATCH_ALIGNMENT_RETRIES
        } else {
            1
        };

        let mut acc_usage = TokenUsage::default();
        let mut acc_retries = 0u32;
        let mut last_err: Option<CoreError> = None;

        for attempt in 0..max_attempts {
            if attempt > 0 {
                acc_retries += 1;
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

            match parse_smart_split_lines(&raw_content)
                .and_then(|lines| map_lines_to_word_cues(words, &lines, first_cue_id))
            {
                Ok(cues) => return Ok((cues, acc_usage, 1, acc_retries)),
                Err(err @ CoreError::LlmAlignmentFailed(_)) => {
                    last_err = Some(err);
                }
                Err(other) => return Err(other),
            }
        }

        if words.len() >= 12 {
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

pub(crate) fn parse_smart_split_lines(raw_response: &str) -> CoreResult<Vec<String>> {
    let value = extract_json_value(raw_response).map_err(CoreError::LlmAlignmentFailed)?;
    let obj = value.as_object().ok_or_else(|| {
        CoreError::LlmAlignmentFailed("expected JSON object from smart split".to_string())
    })?;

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
            "smart split JSON missing \"lines\" array".to_string(),
        ));
    };

    if lines.is_empty() {
        return Err(CoreError::LlmAlignmentFailed(
            "smart split returned empty \"lines\" array".to_string(),
        ));
    }

    Ok(lines)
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
}
