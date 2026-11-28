use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
use std::fmt;

/// Unified result alias for all `mini-sub-core` operations.
pub type CoreResult<T> = Result<T, CoreError>;

/// Structured wire representation of `CoreError` for frontend i18n rendering.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct CoreErrorPayload {
    pub error_code: String,
    pub params: BTreeMap<String, String>,
}

/// Core domain error enum with stable i18n error codes and credential redaction.
#[derive(Clone, PartialEq, Eq, thiserror::Error)]
pub enum CoreError {
    #[error("unsupported encrypted media: {}", sanitize_secret_text(.0))]
    UnsupportedEncryptedMedia(String),
    #[error("no audio track found")]
    NoAudioTrack,
    #[error("corrupted media: {}", sanitize_secret_text(.0))]
    CorruptedMedia(String),
    #[error("ffmpeg binary missing")]
    FfmpegMissing,
    #[error("ffmpeg failed: {}", sanitize_secret_text(.0))]
    FfmpegFailed(String),
    #[error("operation cancelled")]
    Cancelled,
    #[error("storage error: {}", sanitize_secret_text(.0))]
    Storage(String),
    #[error("invalid workflow: {}", sanitize_secret_text(.0))]
    InvalidWorkflow(String),
    #[error("unsupported ASR endpoint without timestamps")]
    UnsupportedAsrNoTimestamps,
    #[error("LLM alignment failed: {}", sanitize_secret_text(.0))]
    LlmAlignmentFailed(String),
    #[error("download integrity check failed")]
    DownloadIntegrityFailed,
    #[error("proofread overwrite requires confirmation")]
    ProofreadOverwriteRequiresConfirmation,
    #[error("error: {}", sanitize_secret_text(.0))]
    Other(String),
}

impl CoreError {
    /// Returns a stable machine-readable error code for i18n lookup.
    pub fn error_code(&self) -> &'static str {
        match self {
            Self::UnsupportedEncryptedMedia(_) => "unsupported_encrypted_media",
            Self::NoAudioTrack => "no_audio_track",
            Self::CorruptedMedia(_) => "corrupted_media",
            Self::FfmpegMissing => "ffmpeg_missing",
            Self::FfmpegFailed(_) => "ffmpeg_failed",
            Self::Cancelled => "cancelled",
            Self::Storage(_) => "storage",
            Self::InvalidWorkflow(_) => "invalid_workflow",
            Self::UnsupportedAsrNoTimestamps => "unsupported_asr_no_timestamps",
            Self::LlmAlignmentFailed(_) => "llm_alignment_failed",
            Self::DownloadIntegrityFailed => "download_integrity_failed",
            Self::ProofreadOverwriteRequiresConfirmation => {
                "proofread_overwrite_requires_confirmation"
            }
            Self::Other(_) => "other",
        }
    }

    /// Converts the error into a sanitized structured payload for IPC/UI i18n.
    pub fn to_payload(&self) -> CoreErrorPayload {
        let mut params = BTreeMap::new();
        let detail = match self {
            Self::UnsupportedEncryptedMedia(msg)
            | Self::CorruptedMedia(msg)
            | Self::FfmpegFailed(msg)
            | Self::Storage(msg)
            | Self::InvalidWorkflow(msg)
            | Self::LlmAlignmentFailed(msg)
            | Self::Other(msg) => Some(msg.as_str()),
            Self::NoAudioTrack
            | Self::FfmpegMissing
            | Self::Cancelled
            | Self::UnsupportedAsrNoTimestamps
            | Self::DownloadIntegrityFailed
            | Self::ProofreadOverwriteRequiresConfirmation => None,
        };
        if let Some(raw) = detail {
            params.insert("detail".to_string(), sanitize_secret_text(raw));
        }
        CoreErrorPayload {
            error_code: self.error_code().to_string(),
            params,
        }
    }

    /// Reconstructs a `CoreError` from a structured `CoreErrorPayload`.
    pub fn from_payload(payload: CoreErrorPayload) -> Result<Self, String> {
        let detail = payload
            .params
            .get("detail")
            .map(|s| sanitize_secret_text(s))
            .unwrap_or_default();
        match payload.error_code.as_str() {
            "unsupported_encrypted_media" => Ok(Self::UnsupportedEncryptedMedia(detail)),
            "no_audio_track" => Ok(Self::NoAudioTrack),
            "corrupted_media" => Ok(Self::CorruptedMedia(detail)),
            "ffmpeg_missing" => Ok(Self::FfmpegMissing),
            "ffmpeg_failed" => Ok(Self::FfmpegFailed(detail)),
            "cancelled" => Ok(Self::Cancelled),
            "storage" => Ok(Self::Storage(detail)),
            "invalid_workflow" => Ok(Self::InvalidWorkflow(detail)),
            "unsupported_asr_no_timestamps" => Ok(Self::UnsupportedAsrNoTimestamps),
            "llm_alignment_failed" => Ok(Self::LlmAlignmentFailed(detail)),
            "download_integrity_failed" => Ok(Self::DownloadIntegrityFailed),
            "proofread_overwrite_requires_confirmation" => {
                Ok(Self::ProofreadOverwriteRequiresConfirmation)
            }
            "other" => Ok(Self::Other(detail)),
            unknown => Err(format!("unknown error_code: {unknown}")),
        }
    }

    /// Serializes the sanitized error payload to a JSON value for structured logging or IPC.
    pub fn to_json_value(&self) -> serde_json::Value {
        serde_json::to_value(self.to_payload())
            .expect("CoreErrorPayload serialization should be infallible")
    }
}

impl fmt::Debug for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedEncryptedMedia(msg) => f
                .debug_tuple("UnsupportedEncryptedMedia")
                .field(&sanitize_secret_text(msg))
                .finish(),
            Self::NoAudioTrack => f.write_str("NoAudioTrack"),
            Self::CorruptedMedia(msg) => f
                .debug_tuple("CorruptedMedia")
                .field(&sanitize_secret_text(msg))
                .finish(),
            Self::FfmpegMissing => f.write_str("FfmpegMissing"),
            Self::FfmpegFailed(msg) => f
                .debug_tuple("FfmpegFailed")
                .field(&sanitize_secret_text(msg))
                .finish(),
            Self::Cancelled => f.write_str("Cancelled"),
            Self::Storage(msg) => f
                .debug_tuple("Storage")
                .field(&sanitize_secret_text(msg))
                .finish(),
            Self::InvalidWorkflow(msg) => f
                .debug_tuple("InvalidWorkflow")
                .field(&sanitize_secret_text(msg))
                .finish(),
            Self::UnsupportedAsrNoTimestamps => f.write_str("UnsupportedAsrNoTimestamps"),
            Self::LlmAlignmentFailed(msg) => f
                .debug_tuple("LlmAlignmentFailed")
                .field(&sanitize_secret_text(msg))
                .finish(),
            Self::DownloadIntegrityFailed => f.write_str("DownloadIntegrityFailed"),
            Self::ProofreadOverwriteRequiresConfirmation => {
                f.write_str("ProofreadOverwriteRequiresConfirmation")
            }
            Self::Other(msg) => f
                .debug_tuple("Other")
                .field(&sanitize_secret_text(msg))
                .finish(),
        }
    }
}

impl Serialize for CoreError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.to_payload().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for CoreError {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let payload = CoreErrorPayload::deserialize(deserializer)?;
        Self::from_payload(payload).map_err(serde::de::Error::custom)
    }
}

impl From<std::io::Error> for CoreError {
    fn from(err: std::io::Error) -> Self {
        Self::Storage(sanitize_secret_text(&err.to_string()))
    }
}

impl From<rusqlite::Error> for CoreError {
    fn from(err: rusqlite::Error) -> Self {
        Self::Storage(sanitize_secret_text(&err.to_string()))
    }
}

/// Redacts API keys, bearer tokens, proxy URL credentials, and sensitive credential fields from diagnostic text.
pub fn sanitize_secret_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let lower = input.to_ascii_lowercase();
    let bytes = input.as_bytes();
    let lower_bytes = lower.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if let Some(advance) = try_redact_url_userinfo(bytes, lower_bytes, i, &input[i..], &mut out)
        {
            i += advance;
            continue;
        }
        if let Some(advance) = try_redact_json_kv(bytes, lower_bytes, i, &input[i..], &mut out) {
            i += advance;
            continue;
        }
        if let Some(advance) = try_redact_kv(bytes, lower_bytes, i, &input[i..], &mut out) {
            i += advance;
            continue;
        }
        if let Some(advance) = try_redact_bearer(bytes, lower_bytes, i, &mut out) {
            i += advance;
            continue;
        }
        if let Some(advance) = try_redact_prefixed_key(bytes, i, &mut out) {
            i += advance;
            continue;
        }

        let ch = input[i..]
            .chars()
            .next()
            .expect("valid UTF-8 boundary when scanning input");
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

fn try_redact_url_userinfo(
    bytes: &[u8],
    lower_bytes: &[u8],
    pos: usize,
    orig_tail: &str,
    out: &mut String,
) -> Option<usize> {
    const SCHEMES: &[&[u8]] = &[
        b"https://",
        b"http://",
        b"socks5h://",
        b"socks5://",
        b"socks4a://",
        b"socks4://",
    ];
    if pos > 0 && bytes[pos - 1].is_ascii_alphanumeric() {
        return None;
    }

    let lower_tail = &lower_bytes[pos..];
    let scheme_len = SCHEMES
        .iter()
        .find(|scheme| lower_tail.starts_with(scheme))?
        .len();
    let after_scheme = &orig_tail[scheme_len..];
    let mut auth_end = after_scheme.len();
    for (idx, ch) in after_scheme.char_indices() {
        if ch.is_whitespace()
            || matches!(
                ch,
                '/' | '?' | '#' | '"' | '\'' | '<' | '>' | ')' | ']' | '}' | ',' | ';'
            )
        {
            auth_end = idx;
            break;
        }
    }

    let authority = &after_scheme[..auth_end];
    let at_rel = authority.rfind('@')?;
    if at_rel == 0 || at_rel + 1 >= authority.len() {
        return None;
    }

    out.push_str(&orig_tail[..scheme_len]);
    out.push_str("[REDACTED]@");
    Some(scheme_len + at_rel + 1)
}

fn try_redact_json_kv(
    bytes: &[u8],
    lower_bytes: &[u8],
    pos: usize,
    orig_tail: &str,
    out: &mut String,
) -> Option<usize> {
    const JSON_KEYS: &[&str] = &[
        "api_key",
        "apikey",
        "api-key",
        "x-api-key",
        "authorization",
        "access_token",
        "accesstoken",
        "refresh_token",
        "client_secret",
        "token",
        "secret",
        "password",
        "passwd",
    ];

    let lower_tail = &lower_bytes[pos..];
    let (quote, is_escaped) = if lower_tail.starts_with(b"\\\"") {
        ("\\\"", true)
    } else if lower_tail.starts_with(b"\"") {
        if pos > 0 && bytes[pos - 1] == b'\\' {
            return None;
        }
        ("\"", false)
    } else {
        return None;
    };

    let quote_len = quote.len();
    let key_start = quote_len;
    let matched_key_len = JSON_KEYS
        .iter()
        .find(|key| {
            let after_open = &lower_tail[key_start..];
            after_open.starts_with(key.as_bytes())
                && after_open[key.len()..].starts_with(quote.as_bytes())
        })?
        .len();

    let mut cursor = key_start + matched_key_len + quote_len;
    while matches!(lower_tail.get(cursor), Some(b' ' | b'\t' | b'\r' | b'\n')) {
        cursor += 1;
    }
    if lower_tail.get(cursor) != Some(&b':') {
        return None;
    }
    cursor += 1;
    while matches!(lower_tail.get(cursor), Some(b' ' | b'\t' | b'\r' | b'\n')) {
        cursor += 1;
    }

    if orig_tail[cursor..].starts_with(quote) {
        let mut val_start = cursor + quote_len;
        let auth_schemes: &[&[u8]] =
            if &lower_tail[key_start..key_start + matched_key_len] == b"authorization" {
                &[b"bearer ", b"basic ", b"token "]
            } else {
                &[b"bearer "]
            };
        if let Some(scheme) = auth_schemes
            .iter()
            .find(|s| lower_tail[val_start..].starts_with(s))
        {
            val_start += scheme.len();
        }

        let val_end = find_json_string_end(orig_tail, val_start, is_escaped);
        out.push_str(&orig_tail[..val_start]);
        if val_end > val_start {
            out.push_str("[REDACTED]");
        }
        return Some(val_end);
    }

    let rest_lower = &lower_tail[cursor..];
    for literal in [b"null".as_slice(), b"true".as_slice(), b"false".as_slice()] {
        if rest_lower.starts_with(literal)
            && !rest_lower
                .get(literal.len())
                .is_some_and(u8::is_ascii_alphanumeric)
        {
            return None;
        }
    }

    let val_end = find_secret_value_end(orig_tail, cursor, false);
    if val_end > cursor {
        out.push_str(&orig_tail[..cursor]);
        out.push_str("[REDACTED]");
        return Some(val_end);
    }

    None
}

fn find_json_string_end(text: &str, start: usize, is_escaped_quote: bool) -> usize {
    if is_escaped_quote {
        let mut end = start;
        for (idx, ch) in text[start..].char_indices() {
            if text[start + idx..].starts_with("\\\"") || ch == '\r' || ch == '\n' {
                return start + idx;
            }
            end = start + idx + ch.len_utf8();
        }
        return end;
    }

    let mut escaped = false;
    let mut end = start;
    for (idx, ch) in text[start..].char_indices() {
        if escaped {
            escaped = false;
            end = start + idx + ch.len_utf8();
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '"' | '\r' | '\n' => return start + idx,
            _ => {}
        }
        end = start + idx + ch.len_utf8();
    }
    end
}

fn try_redact_kv(
    bytes: &[u8],
    lower_bytes: &[u8],
    pos: usize,
    orig_tail: &str,
    out: &mut String,
) -> Option<usize> {
    const KV_PREFIXES: &[&str] = &[
        "authorization:",
        "x-api-key:",
        "api-key:",
        "api_key:",
        "x-api-key=",
        "x_api_key=",
        "api_key=",
        "api-key=",
        "apikey=",
        "access_token=",
        "refresh_token=",
        "client_secret=",
        "token=",
        "secret=",
        "password=",
        "key=",
    ];

    let lower_tail = &lower_bytes[pos..];
    for prefix in KV_PREFIXES {
        if !lower_tail.starts_with(prefix.as_bytes()) {
            continue;
        }
        if *prefix == "key=" {
            if pos == 0 || !matches!(bytes[pos - 1], b'?' | b'&') {
                continue;
            }
        } else if pos > 0 && bytes[pos - 1].is_ascii_alphanumeric() {
            continue;
        }

        let is_query_param = pos > 0 && matches!(bytes[pos - 1], b'?' | b'&');
        let prefix_len = prefix.len();
        out.push_str(&orig_tail[..prefix_len]);
        let rest = &orig_tail[prefix_len..];
        let mut offset = 0;
        while let Some(ch) = rest[offset..].chars().next() {
            if ch == ' ' || ch == '\t' || ch == '"' || ch == '\'' {
                out.push(ch);
                offset += ch.len_utf8();
            } else {
                break;
            }
        }

        let auth_schemes: &[&str] = if *prefix == "authorization:" {
            &["bearer ", "basic ", "token ", "apikey ", "api-key "]
        } else {
            &["bearer "]
        };
        let rest_lower = rest[offset..].to_ascii_lowercase();
        if let Some(scheme) = auth_schemes.iter().find(|s| rest_lower.starts_with(*s)) {
            out.push_str(&rest[offset..offset + scheme.len()]);
            offset += scheme.len();
            while let Some(ch) = rest[offset..].chars().next() {
                if ch == ' ' || ch == '\t' || ch == '"' || ch == '\'' {
                    out.push(ch);
                    offset += ch.len_utf8();
                } else {
                    break;
                }
            }
        }

        let val_end = find_secret_value_end(rest, offset, is_query_param);
        if val_end > offset {
            out.push_str("[REDACTED]");
        }
        return Some(prefix_len + val_end);
    }
    None
}

fn try_redact_bearer(
    bytes: &[u8],
    lower_bytes: &[u8],
    pos: usize,
    out: &mut String,
) -> Option<usize> {
    if !lower_bytes[pos..].starts_with(b"bearer ") {
        return None;
    }
    if pos > 0 && bytes[pos - 1].is_ascii_alphanumeric() {
        return None;
    }
    out.push_str(std::str::from_utf8(&bytes[pos..pos + 7]).unwrap_or("Bearer "));
    let tail = std::str::from_utf8(&bytes[pos + 7..]).unwrap_or_default();
    let val_end = find_secret_value_end(tail, 0, false);
    if val_end > 0 {
        out.push_str("[REDACTED]");
    }
    Some(7 + val_end)
}

fn try_redact_prefixed_key(bytes: &[u8], pos: usize, out: &mut String) -> Option<usize> {
    const KEY_PREFIXES: &[&[u8]] = &[b"sk-", b"gsk_", b"aiza"];
    if pos > 0 && (bytes[pos - 1].is_ascii_alphanumeric() || bytes[pos - 1] == b'_') {
        return None;
    }
    for prefix in KEY_PREFIXES {
        let matches = if *prefix == b"aiza" {
            bytes[pos..].starts_with(b"AIza")
        } else {
            bytes[pos..].starts_with(prefix)
        };
        if matches {
            let mut end = pos + prefix.len();
            while end < bytes.len()
                && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'-' || bytes[end] == b'_')
            {
                end += 1;
            }
            if end - (pos + prefix.len()) >= 8 {
                out.push_str("[REDACTED]");
                return Some(end - pos);
            }
        }
    }
    None
}

fn find_secret_value_end(text: &str, start: usize, stop_at_hash: bool) -> usize {
    let mut end = start;
    for (idx, ch) in text[start..].char_indices() {
        if ch.is_whitespace()
            || matches!(ch, '&' | ',' | ';' | '"' | '\'' | ')' | ']' | '}' | '>')
            || (stop_at_hash && ch == '#')
        {
            break;
        }
        end = start + idx + ch.len_utf8();
    }
    end
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_error_serializes_stable_code_and_redacts_secrets() {
        let err = CoreError::Other(
            "failed request with Authorization: Bearer sk-secret-token-123456".into(),
        );
        assert_eq!(err.error_code(), "other");

        let rendered = err.to_string();
        assert!(!rendered.contains("sk-secret-token-123456"));
        assert!(rendered.contains("[REDACTED]"));

        let json = serde_json::to_string(&err).unwrap();
        assert!(json.contains("\"error_code\":\"other\""));
        assert!(!json.contains("sk-secret-token-123456"));
        assert!(json.contains("[REDACTED]"));

        let roundtrip: CoreError = serde_json::from_str(&json).unwrap();
        assert_eq!(roundtrip.error_code(), "other");

        let val = err.to_json_value();
        assert_eq!(val["error_code"], "other");
        assert!(!val["params"]["detail"]
            .as_str()
            .unwrap()
            .contains("sk-secret-token-123456"));
    }

    #[test]
    fn core_error_debug_format_redacts_secrets() {
        let err =
            CoreError::FfmpegFailed("header Authorization: Bearer sk-debug-secret-987654".into());
        let debug_str = format!("{err:?}");
        assert!(!debug_str.contains("sk-debug-secret-987654"));
        assert!(debug_str.contains("[REDACTED]"));
    }

    #[test]
    fn all_error_codes_roundtrip_and_redact_query_params() {
        let variants = vec![
            CoreError::UnsupportedEncryptedMedia("file.qsv".into()),
            CoreError::NoAudioTrack,
            CoreError::CorruptedMedia("bad header".into()),
            CoreError::FfmpegMissing,
            CoreError::FfmpegFailed("exit 1".into()),
            CoreError::Cancelled,
            CoreError::Storage("api_key=sk-rawkey99999999".into()),
            CoreError::InvalidWorkflow("smart_split order".into()),
            CoreError::UnsupportedAsrNoTimestamps,
            CoreError::LlmAlignmentFailed("missing id 3".into()),
            CoreError::DownloadIntegrityFailed,
            CoreError::ProofreadOverwriteRequiresConfirmation,
            CoreError::Other("task-1234567890 ok".into()),
        ];

        for err in variants {
            let json = serde_json::to_string(&err).unwrap();
            assert!(!json.contains("sk-rawkey99999999"));
            let decoded: CoreError = serde_json::from_str(&json).unwrap();
            assert_eq!(decoded.error_code(), err.error_code());
        }

        // Non-secret hyphenated identifiers must not be falsely redacted.
        let benign = sanitize_secret_text("task-1234567890 finished");
        assert_eq!(benign, "task-1234567890 finished");
    }

    #[test]
    fn sanitize_redacts_proxy_userinfo_json_fields_query_params_and_preserves_trailing_prose() {
        // 1. Proxy URL userinfo across supported schemes, without false-positiving on @ in path.
        for scheme in ["http://", "https://", "socks5://", "socks5h://"] {
            let msg = format!("connect failed via {scheme}alice:p%40ssword@127.0.0.1:1080/tunnel");
            let redacted = sanitize_secret_text(&msg);
            assert!(!redacted.contains("alice"), "for {scheme}: {redacted}");
            assert!(!redacted.contains("p%40ssword"), "for {scheme}: {redacted}");
            assert_eq!(
                redacted,
                format!("connect failed via {scheme}[REDACTED]@127.0.0.1:1080/tunnel")
            );
        }
        let benign_url = "https://example.com/@creator/video?page=2";
        assert_eq!(sanitize_secret_text(benign_url), benign_url);

        // 2. JSON-quoted credential fields (and escaped JSON logs) + null untouched.
        let json_err = r#"{"api_key": "raw-openai-secret", "apiKey": "raw-camel-key", "authorization": "Bearer jwt.part.sig", "token": "tok\"quoted\"val", "password": "hunter2", "other": "safe", "opt": null}"#;
        let sanitized_json = sanitize_secret_text(json_err);
        for leaked in [
            "raw-openai-secret",
            "raw-camel-key",
            "jwt.part.sig",
            "tok\\\"quoted\\\"val",
            "hunter2",
        ] {
            assert!(
                !sanitized_json.contains(leaked),
                "leaked {leaked}: {sanitized_json}"
            );
        }
        assert!(sanitized_json.contains(r#""api_key": "[REDACTED]""#));
        assert!(sanitized_json.contains(r#""apiKey": "[REDACTED]""#));
        assert!(sanitized_json.contains(r#""authorization": "Bearer [REDACTED]""#));
        assert!(sanitized_json.contains(r#""token": "[REDACTED]""#));
        assert!(sanitized_json.contains(r#""password": "[REDACTED]""#));
        assert!(sanitized_json.contains(r#""other": "safe""#));
        assert!(sanitized_json.contains(r#""opt": null"#));

        let escaped_json = r#"response body: "{\"api_key\":\"esc-secret-999\",\"ok\":false}""#;
        let sanitized_escaped = sanitize_secret_text(escaped_json);
        assert!(!sanitized_escaped.contains("esc-secret-999"));
        assert!(sanitized_escaped.contains(r#"\"api_key\":\"[REDACTED]\""#));

        // 3. Query-string secrets (?key=, &key=, &api_key=) while sparing non-query sort_key=.
        let query_err = "GET https://generativelanguage.googleapis.com/v1/models?key=google-raw-key-123&alt=sse failed; retry https://api.example.com/asr?foo=1&key=second-key#frag and &api_key=third-key&sort_key=asc";
        let sanitized_query = sanitize_secret_text(query_err);
        for leaked in ["google-raw-key-123", "second-key", "third-key"] {
            assert!(
                !sanitized_query.contains(leaked),
                "leaked {leaked}: {sanitized_query}"
            );
        }
        assert!(sanitized_query.contains("?key=[REDACTED]&alt=sse"));
        assert!(sanitized_query.contains("&key=[REDACTED]#frag"));
        assert!(sanitized_query.contains("&api_key=[REDACTED]&sort_key=asc"));

        // 4. Colon-separated auth headers stop at token boundary and preserve trailing prose.
        let header_err = "request failed: Authorization: Bearer sk-secret-99999999 upstream returned 429; fallback Authorization: Basic dXNlcjpwYXNz timed out; x-api-key: raw-header-key-123 bad gateway";
        let sanitized_header = sanitize_secret_text(header_err);
        assert!(!sanitized_header.contains("sk-secret-99999999"));
        assert!(!sanitized_header.contains("dXNlcjpwYXNz"));
        assert!(!sanitized_header.contains("raw-header-key-123"));
        assert_eq!(
            sanitized_header,
            "request failed: Authorization: Bearer [REDACTED] upstream returned 429; fallback Authorization: Basic [REDACTED] timed out; x-api-key: [REDACTED] bad gateway"
        );
    }
}
