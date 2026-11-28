use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
use std::fmt;

/// Unified result alias for all `mini-sub-core` operations.
pub type CoreResult<T> = Result<T, CoreError>;

/// Structured wire representation of `CoreError` for frontend i18n rendering.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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

/// Redacts API keys, bearer tokens, and sensitive credential fields from diagnostic text.
pub fn sanitize_secret_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let lower = input.to_ascii_lowercase();
    let bytes = input.as_bytes();
    let lower_bytes = lower.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if let Some(advance) = try_redact_kv(&lower_bytes[i..], &input[i..], &mut out) {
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

fn try_redact_kv(lower_tail: &[u8], orig_tail: &str, out: &mut String) -> Option<usize> {
    const KV_PREFIXES: &[&str] = &[
        "authorization:",
        "x-api-key:",
        "api-key:",
        "api_key:",
        "api_key=",
        "api-key=",
        "apikey=",
        "access_token=",
        "token=",
        "secret=",
        "password=",
    ];

    for prefix in KV_PREFIXES {
        if lower_tail.starts_with(prefix.as_bytes()) {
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
            if rest[offset..].to_ascii_lowercase().starts_with("bearer ") {
                out.push_str(&rest[offset..offset + 7]);
                offset += 7;
            }
            let val_end = find_secret_value_end(rest, offset, prefix.ends_with(':'));
            out.push_str("[REDACTED]");
            return Some(prefix_len + val_end);
        }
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
    out.push_str("[REDACTED]");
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

fn find_secret_value_end(text: &str, start: usize, stop_at_newline_or_delim_only: bool) -> usize {
    let mut end = start;
    for (idx, ch) in text[start..].char_indices() {
        let is_stop = if stop_at_newline_or_delim_only {
            matches!(ch, '\r' | '\n' | ',' | ';' | '"' | '\'')
        } else {
            ch.is_whitespace() || matches!(ch, '&' | ',' | ';' | '"' | '\'' | ')' | ']')
        };
        if is_stop {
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
}
