use crate::error::{CoreError, CoreResult};
use crate::models::{BilingualOrder, SubtitleCue, SubtitleDocument};
use std::fmt::Write;

/// Serializes a `SubtitleDocument` into standard SubRip (`.srt`) text according to `order`.
pub fn serialize_srt(doc: &SubtitleDocument, order: BilingualOrder) -> String {
    let mut out = String::new();
    let mut seq = 1usize;

    for cue in &doc.cues {
        let body = format_srt_cue_body(cue, order);
        if body.is_empty() {
            continue;
        }
        if seq > 1 {
            out.push('\n');
        }
        let start = format_srt_timestamp(cue.start_ms);
        let end = format_srt_timestamp(cue.end_ms);
        let _ = writeln!(&mut out, "{seq}\n{start} --> {end}\n{body}");
        seq += 1;
    }

    out
}

/// Parses a SubRip (`.srt`) document into a normalized `SubtitleDocument`.
///
/// Strips UTF-8 BOM if present, normalizes CRLF/CR line endings, and rejects malformed blocks.
pub fn parse_srt(input: &str) -> CoreResult<SubtitleDocument> {
    let normalized = input
        .trim_start_matches('\u{FEFF}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");

    let mut cues = Vec::new();
    let mut block: Vec<&str> = Vec::new();

    for line in normalized.lines() {
        if line.trim().is_empty() {
            if !block.is_empty() {
                cues.push(parse_srt_block(&block)?);
                block.clear();
            }
        } else {
            block.push(line);
        }
    }

    if !block.is_empty() {
        cues.push(parse_srt_block(&block)?);
    }

    Ok(SubtitleDocument {
        cues,
        language: None,
        has_word_timestamps: false,
    })
}

fn format_srt_cue_body(cue: &SubtitleCue, order: BilingualOrder) -> String {
    let source = normalize_srt_lines(&cue.source_text);
    let target = cue
        .target_text
        .as_deref()
        .map(normalize_srt_lines)
        .filter(|s| !s.is_empty());

    // Untranslated cues (names, numbers, or a broken translation node) must not be printed twice.
    let target = match (target, source.is_empty()) {
        (Some(t), false) if same_cue_text(&t, &source) => None,
        (t, _) => t,
    };

    match order {
        BilingualOrder::TargetTop => match (target, source.is_empty()) {
            (Some(t), false) => format!("{t}\n{source}"),
            (Some(t), true) => t,
            (None, false) => source,
            (None, true) => String::new(),
        },
        BilingualOrder::SourceTop => match (target, source.is_empty()) {
            (Some(t), false) => format!("{source}\n{t}"),
            (Some(t), true) => t,
            (None, false) => source,
            (None, true) => String::new(),
        },
        BilingualOrder::TargetOnly => target.unwrap_or_default(),
        BilingualOrder::SourceOnly => source,
    }
}

fn same_cue_text(a: &str, b: &str) -> bool {
    let norm = |raw: &str| {
        raw.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    norm(a) == norm(b)
}

fn normalize_srt_lines(raw: &str) -> String {
    raw.replace("\r\n", "\n")
        .replace('\r', "\n")
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn format_srt_timestamp(ms: u64) -> String {
    let hours = ms / 3_600_000;
    let minutes = (ms / 60_000) % 60;
    let seconds = (ms / 1_000) % 60;
    let millis = ms % 1_000;
    format!("{hours:02}:{minutes:02}:{seconds:02},{millis:03}")
}

fn parse_srt_block(lines: &[&str]) -> CoreResult<SubtitleCue> {
    if lines.len() < 3 {
        return Err(CoreError::Other(
            "invalid SRT block: expected index, timestamp range, and subtitle text".to_string(),
        ));
    }

    let id_str = lines[0].trim();
    let id: u32 = id_str
        .parse()
        .map_err(|_| CoreError::Other(format!("invalid SRT cue index: '{id_str}'")))?;

    let (start_ms, end_ms) = parse_srt_timestamp_range(lines[1])?;
    let source_text = lines[2..].join("\n");
    if source_text.trim().is_empty() {
        return Err(CoreError::Other(format!(
            "invalid SRT cue {id}: empty subtitle text"
        )));
    }

    Ok(SubtitleCue {
        id,
        start_ms,
        end_ms,
        source_text,
        target_text: None,
        words: None,
    })
}

fn parse_srt_timestamp_range(line: &str) -> CoreResult<(u64, u64)> {
    let mut parts = line.split("-->");
    let start_raw = parts
        .next()
        .map(str::trim)
        .ok_or_else(|| CoreError::Other("invalid SRT timestamp line: missing start".to_string()))?;
    let end_raw = parts
        .next()
        .map(str::trim)
        .ok_or_else(|| CoreError::Other("invalid SRT timestamp line: missing '-->'".to_string()))?;

    if parts.next().is_some() {
        return Err(CoreError::Other(
            "invalid SRT timestamp line: unexpected extra '-->'".to_string(),
        ));
    }

    let start_ms = parse_srt_timestamp(start_raw)?;
    let end_ms = parse_srt_timestamp(end_raw)?;
    Ok((start_ms, end_ms))
}

fn parse_srt_timestamp(raw: &str) -> CoreResult<u64> {
    let mut hms = raw.split(':');
    let hh_str = hms
        .next()
        .ok_or_else(|| CoreError::Other(format!("invalid SRT timestamp: '{raw}'")))?;
    let mm_str = hms
        .next()
        .ok_or_else(|| CoreError::Other(format!("invalid SRT timestamp: '{raw}'")))?;
    let ss_ms_str = hms
        .next()
        .ok_or_else(|| CoreError::Other(format!("invalid SRT timestamp: '{raw}'")))?;

    if hms.next().is_some() {
        return Err(CoreError::Other(format!("invalid SRT timestamp: '{raw}'")));
    }

    if hh_str.len() < 2
        || !hh_str.bytes().all(|b| b.is_ascii_digit())
        || mm_str.len() != 2
        || !mm_str.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(CoreError::Other(format!("invalid SRT timestamp: '{raw}'")));
    }

    let (ss_str, mmm_str) = ss_ms_str
        .split_once(',')
        .or_else(|| ss_ms_str.split_once('.'))
        .ok_or_else(|| CoreError::Other(format!("invalid SRT timestamp: '{raw}'")))?;

    if ss_str.len() != 2
        || !ss_str.bytes().all(|b| b.is_ascii_digit())
        || mmm_str.len() != 3
        || !mmm_str.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(CoreError::Other(format!("invalid SRT timestamp: '{raw}'")));
    }

    let hours: u64 = hh_str
        .parse()
        .map_err(|_| CoreError::Other(format!("invalid SRT timestamp: '{raw}'")))?;
    let minutes: u64 = mm_str
        .parse()
        .map_err(|_| CoreError::Other(format!("invalid SRT timestamp: '{raw}'")))?;
    let seconds: u64 = ss_str
        .parse()
        .map_err(|_| CoreError::Other(format!("invalid SRT timestamp: '{raw}'")))?;
    let millis: u64 = mmm_str
        .parse()
        .map_err(|_| CoreError::Other(format!("invalid SRT timestamp: '{raw}'")))?;

    if minutes >= 60 || seconds >= 60 || millis >= 1000 {
        return Err(CoreError::Other(format!(
            "SRT timestamp component out of range: '{raw}'"
        )));
    }

    Ok((hours * 3_600 + minutes * 60 + seconds) * 1_000 + millis)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{BilingualOrder, SubtitleCue, SubtitleDocument};

    #[test]
    fn srt_roundtrip_preserves_timestamps_and_bilingual_order() {
        let doc = SubtitleDocument::sample_two_cues();
        let srt_target_top = serialize_srt(&doc, BilingualOrder::TargetTop);
        assert!(srt_target_top.contains("00:00:01,000 --> 00:00:03,500\n你好世界\nHello world"));

        let srt_only = serialize_srt(&doc, BilingualOrder::TargetOnly);
        assert!(!srt_only.contains("Hello world"));
        assert!(srt_only.contains("你好世界"));

        let parsed = parse_srt(&srt_target_top).unwrap();
        assert_eq!(parsed.cues.len(), 2);
        assert_eq!(parsed.cues[0].id, 1);
        assert_eq!(parsed.cues[0].start_ms, 1000);
        assert_eq!(parsed.cues[0].end_ms, 3500);
        assert_eq!(parsed.cues[0].source_text, "你好世界\nHello world");
        assert_eq!(parsed.cues[1].start_ms, 4000);
        assert_eq!(parsed.cues[1].end_ms, 6500);
    }

    #[test]
    fn srt_supports_source_top_and_source_only_orders() {
        let mut doc = SubtitleDocument::sample_two_cues();
        doc.cues.push(SubtitleCue {
            id: 3,
            start_ms: 7000,
            end_ms: 9000,
            source_text: "Source without translation".to_string(),
            target_text: None,
            words: None,
        });

        let source_top = serialize_srt(&doc, BilingualOrder::SourceTop);
        assert!(source_top.contains("00:00:01,000 --> 00:00:03,500\nHello world\n你好世界"));
        assert!(source_top.contains("00:00:07,000 --> 00:00:09,000\nSource without translation"));

        let source_only = serialize_srt(&doc, BilingualOrder::SourceOnly);
        assert!(source_only.contains("Hello world"));
        assert!(!source_only.contains("你好世界"));

        let target_only = serialize_srt(&doc, BilingualOrder::TargetOnly);
        assert!(!target_only.contains("Source without translation"));
    }

    #[test]
    fn parse_srt_handles_crlf_and_utf8_bom() {
        let raw = "\u{FEFF}1\r\n00:00:01,000 --> 00:00:02,500\r\nLine 1\r\nLine 2\r\n\r\n2\r\n01:02:03,045 --> 01:02:05,500\r\nSecond cue\r\n";
        let doc = parse_srt(raw).unwrap();
        assert_eq!(doc.cues.len(), 2);
        assert_eq!(doc.cues[0].start_ms, 1000);
        assert_eq!(doc.cues[0].end_ms, 2500);
        assert_eq!(doc.cues[0].source_text, "Line 1\nLine 2");
        assert_eq!(doc.cues[1].id, 2);
        assert_eq!(doc.cues[1].start_ms, 3_723_045);
        assert_eq!(doc.cues[1].end_ms, 3_725_500);
        assert_eq!(doc.cues[1].source_text, "Second cue");
    }

    #[test]
    fn parse_srt_rejects_malformed_blocks_with_core_error() {
        let cases = [
            "abc\n00:00:01,000 --> 00:00:02,000\nHello",
            "1\ninvalid_timestamp\nHello",
            "1\n00:65:01,000 --> 00:66:02,000\nHello",
            "1\n00:00:01 --> 00:00:02\nHello",
            "1\n00:00:01,000 --> 00:00:02,000",
            "00:00:01,000 --> 00:00:02,000\nMissing index",
        ];

        for malformed in cases {
            assert!(
                parse_srt(malformed).is_err(),
                "expected CoreError for malformed SRT: {malformed}"
            );
        }
    }
}
