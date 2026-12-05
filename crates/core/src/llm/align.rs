use crate::error::{CoreError, CoreResult};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// Strips leading `<think>...</think>` blocks and outer Markdown code fences
/// (` ```json ... ``` `) around a JSON payload, returning the trimmed inner slice.
pub fn strip_markdown_fences(raw: &str) -> &str {
    let trimmed = strip_leading_think(raw);

    if let Some(fence_start) = trimmed.find("```") {
        // Only treat triple backticks as outer Markdown fences when they appear
        // before any JSON object starts; otherwise they belong to JSON string content.
        let is_outer_fence = trimmed
            .find('{')
            .is_none_or(|brace_idx| fence_start < brace_idx);
        if is_outer_fence {
            let after_open = &trimmed[fence_start + 3..];
            let content_start = resolve_fence_content_start(after_open);
            let body = &after_open[content_start..];
            if let Some(fence_end) = body.rfind("```") {
                return body[..fence_end].trim();
            }
            return body.trim();
        }
    }

    trimmed
}

fn strip_leading_think(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.starts_with("<think>") {
        if let Some(close_idx) = trimmed.find("</think>") {
            return trimmed[close_idx + "</think>".len()..].trim();
        }
    }
    trimmed
}

fn resolve_fence_content_start(after_open: &str) -> usize {
    let first_nl = after_open.find('\n');
    let first_brace = after_open.find('{');
    if let Some(brace_idx) = first_brace {
        if first_nl.is_none_or(|nl| brace_idx < nl) {
            let tag = after_open[..brace_idx].trim();
            if tag.is_empty()
                || tag
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
            {
                return brace_idx;
            }
        }
    }
    first_nl.map_or(0, |nl| nl + 1)
}

fn try_parse_braced_slice(text: &str) -> Option<Value> {
    let (start, end) = (text.find('{')?, text.rfind('}')?);
    if end > start {
        serde_json::from_str::<Value>(&text[start..=end]).ok()
    } else {
        None
    }
}

/// Parses a JSON value from an LLM response after stripping Markdown fences and optional chatter.
pub(crate) fn extract_json_value(raw: &str) -> Result<Value, String> {
    let think_stripped = strip_leading_think(raw);
    if let Ok(val) = serde_json::from_str::<Value>(think_stripped) {
        return Ok(val);
    }

    let stripped = strip_markdown_fences(think_stripped);
    if let Ok(val) = serde_json::from_str::<Value>(stripped) {
        return Ok(val);
    }

    if let Some(val) =
        try_parse_braced_slice(stripped).or_else(|| try_parse_braced_slice(think_stripped))
    {
        return Ok(val);
    }

    Err(format!(
        "response is not valid JSON: {}",
        stripped.chars().take(120).collect::<String>()
    ))
}

/// Maps a 1-based batch-local cue number onto its global cue id.
///
/// The compact protocols number cues `1..N` inside the request payload, which keeps every key to
/// one or two tokens and makes it impossible for the model to echo a stale global id.
fn local_position_to_id(local: u64, expected_ids: &[u32]) -> CoreResult<u32> {
    let position = usize::try_from(local).map_err(|_| {
        CoreError::LlmAlignmentFailed(format!("cue number {local} is not a valid position"))
    })?;
    if position == 0 || position > expected_ids.len() {
        return Err(CoreError::LlmAlignmentFailed(format!(
            "cue number {local} is outside the batch range 1..={}",
            expected_ids.len()
        )));
    }
    Ok(expected_ids[position - 1])
}

/// Reads one `"1".."N"` keyed object of cue numbers to text.
fn parse_numbered_text_object(
    obj: &serde_json::Map<String, Value>,
    expected_ids: &[u32],
    protocol: &str,
) -> CoreResult<HashMap<u32, String>> {
    let mut mapped = HashMap::with_capacity(obj.len());
    for (raw_key, value) in obj {
        let local: u64 = raw_key.parse().map_err(|_| {
            CoreError::LlmAlignmentFailed(format!(
                "{protocol} key \"{raw_key}\" is not a cue number"
            ))
        })?;
        let id = local_position_to_id(local, expected_ids)?;
        let text = value
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                CoreError::LlmAlignmentFailed(format!(
                    "{protocol} value for cue number {local} is empty or not a string"
                ))
            })?;
        if mapped.insert(id, text.to_string()).is_some() {
            return Err(CoreError::LlmAlignmentFailed(format!(
                "{protocol} returned cue number {local} twice"
            )));
        }
    }
    Ok(mapped)
}

/// Parses a legacy full-coverage `{"items":[{"id":..,"text":..}]}` answer.
///
/// The request payload numbers cues `1..N` inside the batch, so a model that falls back to the old
/// envelope answers with batch positions (`1, 2, 3`), not the global ids of later batches
/// (`41, 42, 43`). Those ids are remapped positionally first; ids that clearly belong to the global
/// range fall back to the strict matcher so old callers keep working.
fn parse_legacy_items_alignment(
    raw_response: &str,
    expected_ids: &[u32],
) -> CoreResult<HashMap<u32, String>> {
    let value = extract_json_value(raw_response).map_err(CoreError::LlmAlignmentFailed)?;
    let Some(items) = value.get("items").and_then(Value::as_array) else {
        return parse_and_validate_alignment(raw_response, expected_ids);
    };
    let batch_len = expected_ids.len() as u64;

    let all_batch_local = !items.is_empty()
        && items.iter().all(|item| {
            item.get("id")
                .and_then(Value::as_u64)
                .is_some_and(|id| (1..=batch_len).contains(&id))
        });
    if !all_batch_local {
        return parse_and_validate_alignment(raw_response, expected_ids);
    }

    let mut normalized = Vec::with_capacity(items.len());
    for (idx, item) in items.iter().enumerate() {
        let raw_id = item.get("id").and_then(Value::as_u64).ok_or_else(|| {
            CoreError::LlmAlignmentFailed(format!("item at index {idx} missing integer \"id\""))
        })?;
        let global_id = local_position_to_id(raw_id, expected_ids)?;
        normalized.push(serde_json::json!({
            "id": global_id,
            "text": item.get("text").cloned().unwrap_or(Value::Null),
        }));
    }
    let normalized_raw = Value::Array(normalized).to_string();
    let wrapped = format!("{{\"items\":{normalized_raw}}}");
    parse_and_validate_alignment(&wrapped, expected_ids)
}

/// Parses the compact full-coverage answer (`{"t":{"1":"..."}}`) and enforces 1-to-1 alignment.
///
/// Falls back to the legacy `{"items":[{"id":..,"text":..}]}` envelope so gateways or weaker models
/// that still answer in the old protocol never cost an extra retry.
pub fn parse_compact_alignment(
    raw_response: &str,
    expected_ids: &[u32],
) -> CoreResult<HashMap<u32, String>> {
    let value = extract_json_value(raw_response).map_err(CoreError::LlmAlignmentFailed)?;
    let obj = value.as_object().ok_or_else(|| {
        CoreError::LlmAlignmentFailed("expected top-level JSON object".to_string())
    })?;

    let Some(field) = obj
        .get("t")
        .or_else(|| obj.get("c"))
        .filter(|v| v.is_object())
    else {
        return parse_legacy_items_alignment(raw_response, expected_ids);
    };
    let mapped = parse_numbered_text_object(
        field.as_object().expect("filtered to object"),
        expected_ids,
        "compact \"t\"",
    )?;

    let missing: Vec<usize> = (1..=expected_ids.len())
        .filter(|idx| !mapped.contains_key(&expected_ids[idx - 1]))
        .collect();
    if !missing.is_empty() {
        return Err(CoreError::LlmAlignmentFailed(format!(
            "missing cue number(s): {missing:?}"
        )));
    }
    Ok(mapped)
}

/// Parses the incremental patch answer (`{"e":{"2":"corrected"}}`) into global-id keyed edits.
///
/// Only the changed cues appear in the answer, so an untouched batch costs a handful of output
/// tokens. Any out-of-range cue number, duplicate, non-string or empty value is a hard alignment
/// failure: retrying or bisecting the batch is always cheaper than silently dropping a fix.
pub fn parse_patch_alignment(
    raw_response: &str,
    expected_ids: &[u32],
) -> CoreResult<HashMap<u32, String>> {
    let value = extract_json_value(raw_response).map_err(CoreError::LlmAlignmentFailed)?;
    let obj = value.as_object().ok_or_else(|| {
        CoreError::LlmAlignmentFailed("expected top-level JSON object".to_string())
    })?;

    if let Some(field) = obj.get("e").filter(|v| v.is_object()) {
        return parse_numbered_text_object(
            field.as_object().expect("filtered to object"),
            expected_ids,
            "patch \"e\"",
        );
    }

    if let Some(edits) = obj.get("edits").and_then(Value::as_array) {
        let mut mapped = HashMap::with_capacity(edits.len());
        for (idx, edit) in edits.iter().enumerate() {
            let edit_obj = edit.as_object().ok_or_else(|| {
                CoreError::LlmAlignmentFailed(format!("edit at index {idx} is not a JSON object"))
            })?;
            let raw_id = edit_obj.get("id").and_then(Value::as_u64).ok_or_else(|| {
                CoreError::LlmAlignmentFailed(format!("edit at index {idx} missing integer \"id\""))
            })?;
            // Upstream prompt asks for the 1-based batch position; a model answering with the
            // global id is still accepted when it matches an expected id.
            let id = match local_position_to_id(raw_id, expected_ids) {
                Ok(id) => id,
                Err(err) => {
                    let global = u32::try_from(raw_id)
                        .ok()
                        .filter(|id| expected_ids.contains(id));
                    global.ok_or(err)?
                }
            };
            let text = edit_obj
                .get("text")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    CoreError::LlmAlignmentFailed(format!(
                        "edit for cue number {raw_id} has an empty or missing \"text\""
                    ))
                })?;
            if mapped.insert(id, text.to_string()).is_some() {
                return Err(CoreError::LlmAlignmentFailed(format!(
                    "edit returned cue number {raw_id} twice"
                )));
            }
        }
        return Ok(mapped);
    }

    // Compatibility fallbacks: a model that ignored the patch protocol and returned every cue.
    if obj.get("items").and_then(Value::as_array).is_some() {
        return parse_legacy_items_alignment(raw_response, expected_ids);
    }
    if obj.get("t").filter(|v| v.is_object()).is_some() {
        return parse_compact_alignment(raw_response, expected_ids);
    }

    Err(CoreError::LlmAlignmentFailed(
        "missing \"e\" patch object in LLM JSON response".to_string(),
    ))
}

/// Parses LLM JSON response (`{"items":[{"id":1,"text":"..."}]}`) and enforces strict 1-to-1 ID alignment.
pub fn parse_and_validate_alignment(
    raw_response: &str,
    expected_ids: &[u32],
) -> CoreResult<HashMap<u32, String>> {
    let value = extract_json_value(raw_response).map_err(CoreError::LlmAlignmentFailed)?;
    let obj = value.as_object().ok_or_else(|| {
        CoreError::LlmAlignmentFailed("expected top-level JSON object with \"items\"".to_string())
    })?;
    let items = obj.get("items").and_then(Value::as_array).ok_or_else(|| {
        CoreError::LlmAlignmentFailed("missing \"items\" array in LLM JSON response".to_string())
    })?;

    let expected_set: HashSet<u32> = expected_ids.iter().copied().collect();
    let mut mapped = HashMap::with_capacity(expected_set.len());

    for (idx, item) in items.iter().enumerate() {
        let item_obj = item.as_object().ok_or_else(|| {
            CoreError::LlmAlignmentFailed(format!("item at index {idx} is not a JSON object"))
        })?;

        let raw_id = item_obj.get("id").and_then(Value::as_u64).ok_or_else(|| {
            CoreError::LlmAlignmentFailed(format!("item at index {idx} missing integer \"id\""))
        })?;
        let id = u32::try_from(raw_id).map_err(|_| {
            CoreError::LlmAlignmentFailed(format!("cue id {raw_id} out of u32 range"))
        })?;

        if !expected_set.contains(&id) {
            return Err(CoreError::LlmAlignmentFailed(format!(
                "unexpected extra cue id {id} returned by LLM"
            )));
        }
        if mapped.contains_key(&id) {
            return Err(CoreError::LlmAlignmentFailed(format!(
                "duplicate cue id {id} returned by LLM"
            )));
        }

        let text = item_obj
            .get("text")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                CoreError::LlmAlignmentFailed(format!("empty or missing \"text\" for cue id {id}"))
            })?;

        mapped.insert(id, text.to_string());
    }

    let missing: Vec<u32> = expected_ids
        .iter()
        .copied()
        .filter(|id| !mapped.contains_key(id))
        .collect();
    if !missing.is_empty() {
        return Err(CoreError::LlmAlignmentFailed(format!(
            "missing expected cue id(s): {missing:?}"
        )));
    }

    Ok(mapped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_items_fallback_remaps_batch_positions_for_later_batches() {
        // Second batch of a 40-cue run: the model never saw 41..43, only 1..3.
        let later_batch = [41u32, 42, 43];
        let legacy_local =
            r#"{"items":[{"id":1,"text":"甲"},{"id":2,"text":"乙"},{"id":3,"text":"丙"}]}"#;
        let mapped = parse_compact_alignment(legacy_local, &later_batch).unwrap();
        assert_eq!(mapped.get(&41).map(String::as_str), Some("甲"));
        assert_eq!(mapped.get(&42).map(String::as_str), Some("乙"));
        assert_eq!(mapped.get(&43).map(String::as_str), Some("丙"));

        // A patch answer that ignored the protocol gets the same positional treatment.
        let patched = parse_patch_alignment(legacy_local, &later_batch).unwrap();
        assert_eq!(patched.len(), 3);
        assert_eq!(patched.get(&43).map(String::as_str), Some("丙"));

        // Global ids remain supported for callers that never switched protocols.
        let legacy_global =
            r#"{"items":[{"id":41,"text":"甲"},{"id":42,"text":"乙"},{"id":43,"text":"丙"}]}"#;
        let global_mapped = parse_compact_alignment(legacy_global, &later_batch).unwrap();
        assert_eq!(global_mapped.get(&42).map(String::as_str), Some("乙"));

        // A partial legacy answer is still a hard failure (missing 43).
        let partial = r#"{"items":[{"id":1,"text":"甲"},{"id":2,"text":"乙"}]}"#;
        assert!(matches!(
            parse_compact_alignment(partial, &later_batch),
            Err(CoreError::LlmAlignmentFailed(_))
        ));
    }

    #[test]
    fn parse_compact_alignment_maps_batch_positions_and_falls_back_to_legacy_items() {
        let expected = [101u32, 102, 103];
        let map =
            parse_compact_alignment(r#"{"t":{"1":"甲","2":"乙","3":"丙"}}"#, &expected).unwrap();
        assert_eq!(map.get(&101).map(String::as_str), Some("甲"));
        assert_eq!(map.get(&103).map(String::as_str), Some("丙"));

        let fenced = "```json\n{\"t\":{\"1\":\"一\",\"2\":\"二\",\"3\":\"三\"}}\n```";
        assert_eq!(
            parse_compact_alignment(fenced, &expected)
                .unwrap()
                .get(&102)
                .map(String::as_str),
            Some("二")
        );

        // Legacy envelope still parses so a model that ignores the compact protocol costs no retry.
        let legacy = r#"{"critique":"ok","items":[{"id":101,"text":"A"},{"id":102,"text":"B"},{"id":103,"text":"C"}]}"#;
        let legacy_map = parse_compact_alignment(legacy, &expected).unwrap();
        assert_eq!(legacy_map.len(), 3);
        assert_eq!(legacy_map.get(&103).map(String::as_str), Some("C"));
    }

    #[test]
    fn parse_compact_alignment_rejects_gaps_bad_keys_and_out_of_range_numbers() {
        let expected = [7u32, 8];
        // Global ids instead of batch positions: 7 is outside 1..=2.
        assert!(matches!(
            parse_compact_alignment(r#"{"t":{"7":"A","8":"B"}}"#, &expected),
            Err(CoreError::LlmAlignmentFailed(_))
        ));
        // Missing cue number 2.
        assert!(matches!(
            parse_compact_alignment(r#"{"t":{"1":"A"}}"#, &expected),
            Err(CoreError::LlmAlignmentFailed(_))
        ));
        // Non-numeric key and empty value.
        assert!(matches!(
            parse_compact_alignment(r#"{"t":{"x":"A","2":"B"}}"#, &expected),
            Err(CoreError::LlmAlignmentFailed(_))
        ));
        assert!(matches!(
            parse_compact_alignment(r#"{"t":{"1":"   ","2":"B"}}"#, &expected),
            Err(CoreError::LlmAlignmentFailed(_))
        ));
    }

    #[test]
    fn parse_patch_alignment_returns_only_changed_cues_and_accepts_edits_array() {
        let expected = [11u32, 12, 13];
        let patch = parse_patch_alignment(r#"{"e":{"2":"修好的第二句"}}"#, &expected).unwrap();
        assert_eq!(patch.len(), 1);
        assert_eq!(patch.get(&12).map(String::as_str), Some("修好的第二句"));

        // An empty patch is the common "nothing to fix" answer and must not be an error.
        assert!(parse_patch_alignment(r#"{"e":{}}"#, &expected)
            .unwrap()
            .is_empty());

        let edits = parse_patch_alignment(
            r#"{"edits":[{"id":1,"text":"第一句"},{"id":13,"text":"第三句"}]}"#,
            &expected,
        )
        .unwrap();
        assert_eq!(edits.get(&11).map(String::as_str), Some("第一句"));
        assert_eq!(edits.get(&13).map(String::as_str), Some("第三句"));

        // A model that ignored the patch protocol and re-sent everything is accepted verbatim.
        let full = parse_patch_alignment(
            r#"{"items":[{"id":11,"text":"A"},{"id":12,"text":"B"},{"id":13,"text":"C"}]}"#,
            &expected,
        )
        .unwrap();
        assert_eq!(full.len(), 3);
    }

    #[test]
    fn parse_patch_alignment_rejects_out_of_range_duplicate_and_empty_values() {
        let expected = [1u32, 2];
        assert!(matches!(
            parse_patch_alignment(r#"{"e":{"3":"A"}}"#, &expected),
            Err(CoreError::LlmAlignmentFailed(_))
        ));
        assert!(matches!(
            parse_patch_alignment(r#"{"e":{"1":""}}"#, &expected),
            Err(CoreError::LlmAlignmentFailed(_))
        ));
        assert!(matches!(
            parse_patch_alignment(r#"{"e":{"1":{"text":"A"}}}"#, &expected),
            Err(CoreError::LlmAlignmentFailed(_))
        ));
        assert!(matches!(
            parse_patch_alignment(
                r#"{"edits":[{"id":1,"text":"A"},{"id":1,"text":"B"}]}"#,
                &expected
            ),
            Err(CoreError::LlmAlignmentFailed(_))
        ));
        assert!(matches!(
            parse_patch_alignment(r#"{"oops":true}"#, &expected),
            Err(CoreError::LlmAlignmentFailed(_))
        ));
    }

    #[test]
    fn parse_and_validate_alignment_strips_markdown_fences_and_accepts_critique() {
        let fenced = r#"Sure, here is the JSON:
```json
{
  "critique": "Natural phrasing",
  "items": [
    { "id": 1, "text": "你好世界" },
    { "id": 2, "text": "欢迎使用" }
  ]
}
```"#;
        let map = parse_and_validate_alignment(fenced, &[1, 2]).unwrap();
        assert_eq!(map.len(), 2);
        assert_eq!(map.get(&1).map(String::as_str), Some("你好世界"));
        assert_eq!(map.get(&2).map(String::as_str), Some("欢迎使用"));

        let with_think = "<think>internal thought</think>\n```json\n{\"items\":[{\"id\":1,\"text\":\"OK\"}]}\n```";
        let map2 = parse_and_validate_alignment(with_think, &[1]).unwrap();
        assert_eq!(map2.get(&1).map(String::as_str), Some("OK"));
    }

    #[test]
    fn parse_and_validate_alignment_rejects_missing_extra_duplicate_and_empty_ids() {
        // Missing ID 2
        let missing = r#"{"items":[{"id":1,"text":"One"}]}"#;
        assert!(matches!(
            parse_and_validate_alignment(missing, &[1, 2]),
            Err(CoreError::LlmAlignmentFailed(_))
        ));

        // Extra ID 3
        let extra =
            r#"{"items":[{"id":1,"text":"One"},{"id":2,"text":"Two"},{"id":3,"text":"Three"}]}"#;
        assert!(matches!(
            parse_and_validate_alignment(extra, &[1, 2]),
            Err(CoreError::LlmAlignmentFailed(_))
        ));

        // Duplicate ID 1
        let dup = r#"{"items":[{"id":1,"text":"One"},{"id":1,"text":"One again"}]}"#;
        assert!(matches!(
            parse_and_validate_alignment(dup, &[1, 2]),
            Err(CoreError::LlmAlignmentFailed(_))
        ));

        // Empty text
        let empty = r#"{"items":[{"id":1,"text":"   "},{"id":2,"text":"Two"}]}"#;
        assert!(matches!(
            parse_and_validate_alignment(empty, &[1, 2]),
            Err(CoreError::LlmAlignmentFailed(_))
        ));
    }

    #[test]
    fn parse_and_validate_alignment_preserves_inline_triple_backticks_in_json() {
        // 1. Valid un-fenced JSON whose subtitle text contains inline triple backticks.
        let unfenced = r#"{"items":[{"id":1,"text":"Run ```cargo test``` now"}]}"#;
        assert_eq!(strip_markdown_fences(unfenced), unfenced);
        let parsed = parse_and_validate_alignment(unfenced, &[1]).unwrap();
        assert_eq!(
            parsed.get(&1).map(String::as_str),
            Some("Run ```cargo test``` now")
        );

        // 2. Fenced JSON whose subtitle text also contains inline triple backticks.
        let fenced_with_inner = concat!(
            "```json\n",
            r#"{"items":[{"id":1,"text":"Run ```cargo test``` now"},{"id":2,"text":"Done"}]}"#,
            "\n```"
        );
        let parsed_fenced = parse_and_validate_alignment(fenced_with_inner, &[1, 2]).unwrap();
        assert_eq!(
            parsed_fenced.get(&1).map(String::as_str),
            Some("Run ```cargo test``` now")
        );
        assert_eq!(parsed_fenced.get(&2).map(String::as_str), Some("Done"));

        // 3. Inline language tag without newline before JSON (```json{...}```), with inline backticks.
        let inline_tag = r#"```json{"items":[{"id":1,"text":"Use ```rustc --version```"}]}```"#;
        let parsed_inline_tag = parse_and_validate_alignment(inline_tag, &[1]).unwrap();
        assert_eq!(
            parsed_inline_tag.get(&1).map(String::as_str),
            Some("Use ```rustc --version```")
        );
    }
}
