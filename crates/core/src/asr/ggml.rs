use crate::error::{CoreError, CoreResult};
use crate::models::WhisperModelArch;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::Path;

/// GGML magic number: little-endian `'ggml'`.
pub const GGML_MAGIC: u32 = 0x6767_6d6c;
/// Size of the fixed GGML hyper-parameter header in bytes.
pub const GGML_HEADER_BYTES: usize = 48;
/// `n_vocab` shipped by every English-only Whisper GGML model.
const ENGLISH_ONLY_VOCAB: i32 = 51864;

/// Parsed 48-byte GGML header, used for import previews and download validation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct GgmlHeaderInfo {
    pub magic: u32,
    pub n_vocab: i32,
    pub ftype: i32,
    pub arch: WhisperModelArch,
    pub quantization: String,
    pub size_bytes: u64,
}

impl GgmlHeaderInfo {
    /// `true` when the model understands every language, i.e. is a valid AUTO probe candidate.
    pub fn is_multilingual(&self) -> bool {
        self.arch == WhisperModelArch::Multilingual
    }
}

/// Reads and validates the 48-byte GGML header at `path`.
///
/// A wrong magic number is reported as `InvalidWorkflow("invalid GGML model header")` so the
/// caller can surface a precise import/download error instead of a generic storage failure.
pub fn inspect_ggml_header(path: &Path) -> CoreResult<GgmlHeaderInfo> {
    let mut file = std::fs::File::open(path)
        .map_err(|err| CoreError::Storage(format!("cannot open model file: {err}")))?;
    let size_bytes = file
        .metadata()
        .map_err(|err| CoreError::Storage(format!("cannot stat model file: {err}")))?
        .len();

    let mut header = [0u8; GGML_HEADER_BYTES];
    file.read_exact(&mut header)
        .map_err(|_| invalid_header("file is shorter than the 48-byte GGML header"))?;

    let magic = u32::from_le_bytes(header[0..4].try_into().expect("4 bytes"));
    if magic != GGML_MAGIC {
        return Err(invalid_header("wrong magic number"));
    }

    let n_vocab = i32::from_le_bytes(header[4..8].try_into().expect("4 bytes"));
    let ftype = i32::from_le_bytes(header[44..48].try_into().expect("4 bytes"));

    Ok(GgmlHeaderInfo {
        magic,
        n_vocab,
        ftype,
        arch: arch_from_vocab(n_vocab),
        quantization: quantization_label(ftype),
        size_bytes,
    })
}

/// Validator adapter for `ResumableDownloader::download_with_validator`.
pub fn validate_ggml_file(path: &Path) -> CoreResult<()> {
    inspect_ggml_header(path).map(|_| ())
}

fn invalid_header(reason: &str) -> CoreError {
    CoreError::InvalidWorkflow(format!("invalid GGML model header: {reason}"))
}

fn arch_from_vocab(n_vocab: i32) -> WhisperModelArch {
    match n_vocab {
        ENGLISH_ONLY_VOCAB => WhisperModelArch::EnglishOnly,
        n if n > ENGLISH_ONLY_VOCAB => WhisperModelArch::Multilingual,
        _ => WhisperModelArch::Unknown,
    }
}

/// Maps the GGML `ftype` field to a human-readable quantization label.
///
/// Modern GGML/whisper.cpp files encode a format-version prefix in the thousands place
/// (e.g. `2008` = Q5_0, `2009` = Q5_1); normalize values `>= 1000` before matching.
pub fn quantization_label(ftype: i32) -> String {
    let normalized = if ftype >= 1000 { ftype % 1000 } else { ftype };
    match normalized {
        0 => "FP32".to_string(),
        1 => "FP16".to_string(),
        2 => "Q4_0".to_string(),
        3 => "Q4_1".to_string(),
        7 => "Q8_0".to_string(),
        8 => "Q5_0".to_string(),
        9 => "Q5_1".to_string(),
        10 => "Q2_K".to_string(),
        11 => "Q3_K".to_string(),
        12 => "Q4_K".to_string(),
        13 => "Q5_K".to_string(),
        14 => "Q6_K".to_string(),
        _ => format!("GGML (ftype {ftype})"),
    }
}

/// Returns the official Whisper tier for `file_name`, or `None` for community fine-tunes.
///
/// The whitelist is intentionally strict: only the five upstream families
/// (`base` / `small` / `medium` / `large-v3-turbo` / `large-v3`, optionally `.en` and one
/// quantization suffix) are recognized. A community model such as `ggml-kotoba-whisper-bilingual-v1`
/// must stay untiered so the AUTO probe never treats it as an official lightweight model.
pub fn infer_official_tier(file_name: &str) -> Option<String> {
    let lower = file_name.trim().to_ascii_lowercase();
    let stem = lower.strip_suffix(".bin")?;
    let rest = stem.strip_prefix("ggml-")?;

    for tier in ["large-v3-turbo", "large-v3", "medium", "small", "base"] {
        let Some(tail) = rest.strip_prefix(tier) else {
            continue;
        };
        let tail = tail.strip_prefix(".en").unwrap_or(tail);
        if tail.is_empty() {
            return Some(tier.to_string());
        }
        let quant = tail.strip_prefix("-q")?;
        if !quant.is_empty() && quant.chars().all(|c| c.is_ascii_digit() || c == '_') {
            return Some(tier.to_string());
        }
        return None;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write_ggml(path: &Path, n_vocab: i32, ftype: i32) {
        let mut header = [0u8; GGML_HEADER_BYTES];
        header[0..4].copy_from_slice(&GGML_MAGIC.to_le_bytes());
        header[4..8].copy_from_slice(&n_vocab.to_le_bytes());
        header[44..48].copy_from_slice(&ftype.to_le_bytes());
        let mut file = std::fs::File::create(path).unwrap();
        file.write_all(&header).unwrap();
        file.write_all(&[0u8; 64]).unwrap();
    }

    #[test]
    fn inspect_reads_multilingual_header_and_quantization() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("ggml-medium-q5_0.bin");
        write_ggml(&path, 51865, 8);

        let info = inspect_ggml_header(&path).unwrap();
        assert_eq!(info.magic, GGML_MAGIC);
        assert_eq!(info.n_vocab, 51865);
        assert_eq!(info.arch, WhisperModelArch::Multilingual);
        assert_eq!(info.quantization, "Q5_0");
        assert_eq!(info.size_bytes, (GGML_HEADER_BYTES + 64) as u64);
        assert!(info.is_multilingual());
    }

    #[test]
    fn inspect_marks_english_only_and_unknown_vocab() {
        let tmp = tempfile::tempdir().unwrap();
        let en = tmp.path().join("ggml-base.en-q5_1.bin");
        write_ggml(&en, ENGLISH_ONLY_VOCAB, 9);
        let info = inspect_ggml_header(&en).unwrap();
        assert_eq!(info.arch, WhisperModelArch::EnglishOnly);
        assert_eq!(info.quantization, "Q5_1");
        assert!(!info.is_multilingual());

        let odd = tmp.path().join("weird.bin");
        write_ggml(&odd, 100, 99);
        let info = inspect_ggml_header(&odd).unwrap();
        assert_eq!(info.arch, WhisperModelArch::Unknown);
        assert!(info.quantization.starts_with("GGML"));
    }

    #[test]
    fn inspect_rejects_bad_magic_and_truncated_files() {
        let tmp = tempfile::tempdir().unwrap();
        let bad = tmp.path().join("bad.bin");
        std::fs::write(&bad, b"not a ggml model at all, just text padding here").unwrap();
        let err = inspect_ggml_header(&bad).unwrap_err();
        assert!(
            matches!(err, CoreError::InvalidWorkflow(ref msg) if msg.contains("invalid GGML model header")),
            "unexpected error: {err:?}"
        );

        let truncated = tmp.path().join("short.bin");
        std::fs::write(&truncated, b"ggml").unwrap();
        assert!(inspect_ggml_header(&truncated).is_err());
        assert!(inspect_ggml_header(&tmp.path().join("missing.bin")).is_err());
    }

    #[test]
    fn infer_official_tier_matches_only_upstream_families() {
        assert_eq!(
            infer_official_tier("ggml-base-q5_1.bin").as_deref(),
            Some("base")
        );
        assert_eq!(
            infer_official_tier("ggml-small.bin").as_deref(),
            Some("small")
        );
        assert_eq!(
            infer_official_tier("ggml-medium-q5_0.bin").as_deref(),
            Some("medium")
        );
        assert_eq!(
            infer_official_tier("ggml-large-v3-turbo-q8_0.bin").as_deref(),
            Some("large-v3-turbo")
        );
        assert_eq!(
            infer_official_tier("ggml-large-v3.bin").as_deref(),
            Some("large-v3")
        );
        assert_eq!(
            infer_official_tier("ggml-large-v3-q5_0.bin").as_deref(),
            Some("large-v3")
        );
        assert_eq!(
            infer_official_tier("GGML-Small-Q5_1.BIN").as_deref(),
            Some("small")
        );

        // Community fine-tunes and look-alike names stay untiered.
        for name in [
            "ggml-kotoba-whisper-bilingual-v1.bin",
            "ggml-belle-whisper-large-v3-zh.bin",
            "ggml-base-encoder.bin",
            "ggml-base-q5_1-extra.bin",
            "model-small.bin",
            "ggml-small",
        ] {
            assert_eq!(
                infer_official_tier(name),
                None,
                "unexpected tier for {name}"
            );
        }
    }

    #[test]
    fn quantization_label_covers_known_ftypes() {
        assert_eq!(quantization_label(0), "FP32");
        assert_eq!(quantization_label(1), "FP16");
        assert_eq!(quantization_label(2), "Q4_0");
        assert_eq!(quantization_label(3), "Q4_1");
        assert_eq!(quantization_label(7), "Q8_0");
        assert_eq!(quantization_label(8), "Q5_0");
        assert_eq!(quantization_label(9), "Q5_1");
        assert_eq!(quantization_label(10), "Q2_K");
        assert_eq!(quantization_label(11), "Q3_K");
        assert_eq!(quantization_label(12), "Q4_K");
        assert_eq!(quantization_label(13), "Q5_K");
        assert_eq!(quantization_label(14), "Q6_K");
        assert_eq!(quantization_label(2007), "Q8_0");
        assert_eq!(quantization_label(2008), "Q5_0");
        assert_eq!(quantization_label(2009), "Q5_1");
        assert_eq!(quantization_label(2099), "GGML (ftype 2099)");
    }
}
