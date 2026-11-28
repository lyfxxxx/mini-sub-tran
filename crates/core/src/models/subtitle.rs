use serde::{Deserialize, Serialize};

/// Word-level timing metadata returned by ASR engines that support word timestamps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct WordTimestamp {
    pub word: String,
    pub start_ms: u64,
    pub end_ms: u64,
}

/// A single bilingual subtitle cue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct SubtitleCue {
    pub id: u32,
    pub start_ms: u64,
    pub end_ms: u64,
    pub source_text: String,
    pub target_text: Option<String>,
    pub words: Option<Vec<WordTimestamp>>,
}

/// Normalized subtitle document shared across ASR, LLM pipeline, proofread, and export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct SubtitleDocument {
    pub cues: Vec<SubtitleCue>,
    pub language: Option<String>,
    pub has_word_timestamps: bool,
}

#[cfg(any(test, feature = "test-helpers"))]
impl SubtitleDocument {
    /// Deterministic two-cue bilingual fixture used across unit and integration tests.
    pub fn sample_two_cues() -> Self {
        Self {
            language: Some("en".to_string()),
            has_word_timestamps: true,
            cues: vec![
                SubtitleCue {
                    id: 1,
                    start_ms: 1000,
                    end_ms: 3500,
                    source_text: "Hello world".to_string(),
                    target_text: Some("你好世界".to_string()),
                    words: Some(vec![
                        WordTimestamp {
                            word: "Hello".to_string(),
                            start_ms: 1000,
                            end_ms: 2100,
                        },
                        WordTimestamp {
                            word: "world".to_string(),
                            start_ms: 2100,
                            end_ms: 3500,
                        },
                    ]),
                },
                SubtitleCue {
                    id: 2,
                    start_ms: 4000,
                    end_ms: 6500,
                    source_text: "Welcome to mini-sub-tran".to_string(),
                    target_text: Some("欢迎使用 mini-sub-tran".to_string()),
                    words: Some(vec![
                        WordTimestamp {
                            word: "Welcome".to_string(),
                            start_ms: 4000,
                            end_ms: 4800,
                        },
                        WordTimestamp {
                            word: "to".to_string(),
                            start_ms: 4800,
                            end_ms: 5200,
                        },
                        WordTimestamp {
                            word: "mini-sub-tran".to_string(),
                            start_ms: 5200,
                            end_ms: 6500,
                        },
                    ]),
                },
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtitle_document_roundtrips_json_and_builds_sample_fixture() {
        let doc = SubtitleDocument::sample_two_cues();
        assert_eq!(doc.cues.len(), 2);
        assert!(doc.has_word_timestamps);
        assert_eq!(doc.cues[0].start_ms, 1000);
        assert_eq!(doc.cues[0].end_ms, 3500);
        assert_eq!(doc.cues[0].source_text, "Hello world");
        assert_eq!(doc.cues[0].target_text.as_deref(), Some("你好世界"));

        let json = serde_json::to_string(&doc).unwrap();
        let decoded: SubtitleDocument = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, doc);
    }
}
