use crate::error::CoreResult;
use crate::models::SubtitleDocument;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// Timestamp precision supported by an ASR engine or endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum TimestampGranularity {
    Word,
    Segment,
}

/// Normalized output returned by Cloud or Local ASR engines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct AsrOutput {
    pub document: SubtitleDocument,
    pub detected_language: Option<String>,
    pub granularity: TimestampGranularity,
    pub backend_used: String,
    pub duration_ms: u64,
    /// Set when the accelerated binary failed and the run silently degraded to the CPU build.
    #[serde(default)]
    pub gpu_fallback_to_cpu: bool,
}

/// Thread-safe progress callback reporting normalized `[0.0, 1.0]` ASR progress.
pub type ProgressCallback = Arc<dyn Fn(f32) + Send + Sync>;

/// Returns a no-op progress callback.
pub fn noop_progress() -> ProgressCallback {
    Arc::new(|_| {})
}

/// Unified asynchronous interface for Cloud and Local ASR transcription engines.
pub trait AsrEngine: Send + Sync {
    fn transcribe<'a>(
        &'a self,
        audio_wav: &'a Path,
        source_lang: Option<&'a str>,
        cancel: CancellationToken,
        on_progress: ProgressCallback,
    ) -> Pin<Box<dyn Future<Output = CoreResult<AsrOutput>> + Send + 'a>>;
}
