use crate::error::{CoreError, CoreResult};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// Strips leading `<think>...</think>` blocks and Markdown code fences (` ```json ... ``` `)
/// around a JSON payload, returning the trimmed inner slice.
pub fn strip_markdown_fences(raw: &str) -> &str {
    let mut trimmed = raw.trim();

    if trimmed.starts_with("<think>") {
        if let Some(close_idx) = trimmed.find("</think>") {
            trimmed = trimmed[close_idx + "</think>".len()..].trim();
        }
    }

    if let Some(fence_start) = trimmed.find("```") {
        let after_open = &trimmed[fence_start + 3..];
        let content_start = match after_open.find('\n') {
            Some(nl) => nl + 1,
            None => 0,
        };
        let body = &after_open[content_start..];
        if let Some(fence_end) = body.rfind("```") {
            return body[..fence_end].trim();
        }
        return body.trim();
    }

    trimmed
}

/// Parses a JSON value from an LLM response after stripping Markdown fences and optional chatter.
pub(crate) fn extract_json_value(raw: &str) -> Result<Value, String> {
    let stripped = strip_markdown_fences(raw);
    if let Ok(val) = serde_json::from_str::<Value>(stripped) {
        return Ok(val);
    }

    if let (Some(start), Some(end)) = (stripped.find('{'), stripped.rfind('}')) {
        if end > start {
            if let Ok(val) = serde_json::from_str::<Value>(&stripped[start..=end]) {
                return Ok(val);
            }
        }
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
}
