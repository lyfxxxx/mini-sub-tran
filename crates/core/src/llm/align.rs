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
