use crate::models::{SubtitleCue, SubtitleDocument};
use serde::{Deserialize, Serialize};

/// Expected primary writing script for deterministic target-language checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum TargetScript {
    Han,
    Japanese,
    Korean,
    Latin,
    Any,
}

/// Language-adaptive readability and script thresholds for subtitle quality checks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct LanguageQualityProfile {
    pub lang_code: String,
    pub max_chars_per_line: usize,
    pub max_cps: f64,
    pub min_duration_ms: u64,
    pub max_duration_ms: u64,
    pub script: TargetScript,
}

impl LanguageQualityProfile {
    /// Returns the deterministic quality threshold profile for a target language tag.
    pub fn for_lang(lang_code: &str) -> Self {
        let normalized = lang_code.trim().replace('_', "-").to_ascii_lowercase();
        match normalized.as_str() {
            "zh-tw" | "zh-hk" | "zh-hant" => Self {
                lang_code: "zh-TW".to_string(),
                max_chars_per_line: 22,
                max_cps: 12.0,
                min_duration_ms: 500,
                max_duration_ms: 8_000,
                script: TargetScript::Han,
            },
            "zh" | "zh-cn" | "zh-hans" | "cmn" | "chinese" => Self {
                lang_code: "zh-CN".to_string(),
                max_chars_per_line: 22,
                max_cps: 12.0,
                min_duration_ms: 500,
                max_duration_ms: 8_000,
                script: TargetScript::Han,
            },
            "ja" | "jp" | "ja-jp" | "japanese" => Self {
                lang_code: "ja".to_string(),
                max_chars_per_line: 20,
                max_cps: 12.0,
                min_duration_ms: 500,
                max_duration_ms: 8_000,
                script: TargetScript::Japanese,
            },
            "ko" | "kr" | "ko-kr" | "korean" => Self {
                lang_code: "ko".to_string(),
                max_chars_per_line: 20,
                max_cps: 12.0,
                min_duration_ms: 500,
                max_duration_ms: 8_000,
                script: TargetScript::Korean,
            },
            "en" | "en-us" | "en-gb" | "english" => Self::latin_profile("en"),
            "es" | "es-es" | "es-419" | "spanish" => Self::latin_profile("es"),
            "fr" | "fr-fr" | "fr-ca" | "french" => Self::latin_profile("fr"),
            "de" | "de-de" | "german" => Self::latin_profile("de"),
            other => {
                if let Some((base, _)) = other.split_once('-') {
                    match base {
                        "zh" => return Self::for_lang("zh-CN"),
                        "ja" => return Self::for_lang("ja"),
                        "ko" => return Self::for_lang("ko"),
                        "en" | "es" | "fr" | "de" => return Self::latin_profile(base),
                        _ => {}
                    }
                }
                Self {
                    lang_code: lang_code.trim().to_string(),
                    max_chars_per_line: 46,
                    max_cps: 25.0,
                    min_duration_ms: 500,
                    max_duration_ms: 8_000,
                    script: TargetScript::Any,
                }
            }
        }
    }

    fn latin_profile(canonical: &str) -> Self {
        Self {
            lang_code: canonical.to_string(),
            max_chars_per_line: 46,
            max_cps: 25.0,
            min_duration_ms: 500,
            max_duration_ms: 8_000,
            script: TargetScript::Latin,
        }
    }
}

/// Overlapping interval detected between two subtitle cues.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct TimelineOverlap {
    pub first_cue_id: u32,
    pub second_cue_id: u32,
    pub overlap_ms: u64,
}

/// Duration outside the configured readable bounds (`< min_ms` or `> max_ms`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct DurationViolation {
    pub cue_id: u32,
    pub duration_ms: u64,
    pub min_ms: u64,
    pub max_ms: u64,
}

/// Single line exceeding `max_chars` characters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct LineLengthViolation {
    pub cue_id: u32,
    pub line_number: usize,
    pub char_count: usize,
    pub max_chars: usize,
}

/// Cue exceeding `max_cps` characters per second.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct CpsViolation {
    pub cue_id: u32,
    pub cps: f64,
    pub max_cps: f64,
}

/// Suspected LLM conversational preamble, markdown fence, JSON wrapper, or template token leak.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct LlmArtifactLeak {
    pub cue_id: u32,
    pub reason: String,
    pub snippet: String,
}

/// Deterministic multi-language quality evaluation summary for a `SubtitleDocument`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct SubtitleQualityReport {
    pub timeline_overlaps: Vec<TimelineOverlap>,
    pub inverted_cues: Vec<u32>,
    pub too_short_or_long_cues: Vec<DurationViolation>,
    pub line_length_violations: Vec<LineLengthViolation>,
    pub cps_violations: Vec<CpsViolation>,
    pub llm_artifact_leaks: Vec<LlmArtifactLeak>,
    pub script_mismatch_cues: Vec<u32>,
    pub glossary_hit_rate: Option<f64>,
    pub passed_hard_gates: bool,
}

/// Evaluates subtitle timeline integrity, readability, LLM leakage, script match, and glossary hit rate.
pub fn evaluate_subtitle_quality(
    doc: &SubtitleDocument,
    target_lang: &str,
    expected_glossary: &[String],
    max_line_override: Option<usize>,
) -> SubtitleQualityReport {
    let profile = LanguageQualityProfile::for_lang(target_lang);
    let max_line = max_line_override.unwrap_or(profile.max_chars_per_line);

    let timeline_overlaps = detect_timeline_overlaps(&doc.cues);
    let mut inverted_cues = Vec::new();
    let mut too_short_or_long_cues = Vec::new();
    let mut line_length_violations = Vec::new();
    let mut cps_violations = Vec::new();
    let mut llm_artifact_leaks = Vec::new();
    let mut script_mismatch_cues = Vec::new();
    let mut evaluated_texts = Vec::with_capacity(doc.cues.len());

    for cue in &doc.cues {
        let text = effective_evaluated_text(cue);
        evaluated_texts.push(text);

        if cue.end_ms < cue.start_ms {
            inverted_cues.push(cue.id);
        } else {
            let duration_ms = cue.end_ms - cue.start_ms;
            if duration_ms < profile.min_duration_ms || duration_ms > profile.max_duration_ms {
                too_short_or_long_cues.push(DurationViolation {
                    cue_id: cue.id,
                    duration_ms,
                    min_ms: profile.min_duration_ms,
                    max_ms: profile.max_duration_ms,
                });
            }

            if duration_ms > 0 {
                let char_count = text.chars().filter(|c| *c != '\r' && *c != '\n').count();
                let cps = char_count as f64 / (duration_ms as f64 / 1000.0);
                if cps > profile.max_cps {
                    cps_violations.push(CpsViolation {
                        cue_id: cue.id,
                        cps,
                        max_cps: profile.max_cps,
                    });
                }
            }
        }

        for (idx, line) in text.lines().enumerate() {
            let line_chars = line.trim().chars().count();
            if line_chars > max_line {
                line_length_violations.push(LineLengthViolation {
                    cue_id: cue.id,
                    line_number: idx + 1,
                    char_count: line_chars,
                    max_chars: max_line,
                });
            }
        }

        if let Some(reason) = detect_llm_artifact_leak(text) {
            llm_artifact_leaks.push(LlmArtifactLeak {
                cue_id: cue.id,
                reason: reason.to_string(),
                snippet: text.chars().take(80).collect(),
            });
        }

        if !matches_expected_script(cue, text, profile.script) {
            script_mismatch_cues.push(cue.id);
        }
    }

    let glossary_hit_rate = compute_glossary_hit_rate(&evaluated_texts, expected_glossary);
    let glossary_ok = match glossary_hit_rate {
        Some(rate) => rate >= 0.9,
        None => true,
    };

    let passed_hard_gates = timeline_overlaps.is_empty()
        && inverted_cues.is_empty()
        && llm_artifact_leaks.is_empty()
        && script_mismatch_cues.is_empty()
        && glossary_ok;

    SubtitleQualityReport {
        timeline_overlaps,
        inverted_cues,
        too_short_or_long_cues,
        line_length_violations,
        cps_violations,
        llm_artifact_leaks,
        script_mismatch_cues,
        glossary_hit_rate,
        passed_hard_gates,
    }
}

fn effective_evaluated_text(cue: &SubtitleCue) -> &str {
    cue.target_text
        .as_deref()
        .unwrap_or(cue.source_text.as_str())
}

fn detect_timeline_overlaps(cues: &[SubtitleCue]) -> Vec<TimelineOverlap> {
    if cues.len() < 2 {
        return Vec::new();
    }

    let mut ordered: Vec<(u64, u64, usize, u32)> = cues
        .iter()
        .enumerate()
        .map(|(idx, c)| {
            let start = c.start_ms.min(c.end_ms);
            let end = c.start_ms.max(c.end_ms);
            (start, end, idx, c.id)
        })
        .collect();
    ordered.sort_by_key(|&(start, end, idx, _)| (start, end, idx));

    let mut overlaps = Vec::new();
    let mut active_end = ordered[0].1;
    let mut active_id = ordered[0].3;

    for &(start, end, _, id) in ordered.iter().skip(1) {
        if start < active_end {
            overlaps.push(TimelineOverlap {
                first_cue_id: active_id,
                second_cue_id: id,
                overlap_ms: active_end - start,
            });
        }
        if end > active_end {
            active_end = end;
            active_id = id;
        }
    }

    overlaps
}

fn detect_llm_artifact_leak(text: &str) -> Option<&'static str> {
    if text.contains("```") {
        return Some("markdown_code_fence");
    }

    if let Some(open_idx) = text.find("{{") {
        if text[open_idx + 2..].contains("}}") {
            return Some("unfilled_template_placeholder");
        }
    }

    let lower = text.to_lowercase();
    for tag in [
        "<think>",
        "</think>",
        "<translation>",
        "</translation>",
        "<output>",
        "</output>",
        "<subtitle>",
        "</subtitle>",
    ] {
        if lower.contains(tag) {
            return Some("xml_wrapper_tag");
        }
    }

    let trimmed = text.trim();
    if trimmed.starts_with('{')
        && trimmed.ends_with('}')
        && (trimmed.contains("\":") || trimmed.contains("\": "))
    {
        return Some("raw_json_object");
    }

    const EXACT_OR_SUBSTRING_CHATTER: &[&str] = &[
        "以下是翻译",
        "以下是译文",
        "以下为翻译",
        "以下为译文",
        "翻译如下",
        "译文如下",
        "字幕翻译如下",
        "这是您的翻译",
        "校对后的字幕",
        "修改后的字幕",
        "(注：",
        "（注：",
        "[译注",
        "【译注",
        "以下は翻訳",
        "翻訳は以下の通り",
        "翻訳結果：",
        "翻訳結果:",
        "以下に翻訳",
        "다음은 번역",
        "번역 결과:",
        "번역 결과：",
        "here is the translation",
        "here's the translation",
        "here are the translations",
        "here is the translated",
        "below is the translation",
        "as an ai language model",
        "i cannot translate",
        "translation note:",
        "translator's note:",
        "aquí está la traducción",
        "aquí tienes la traducción",
        "voici la traduction",
        "hier ist die übersetzung",
    ];

    for pattern in EXACT_OR_SUBSTRING_CHATTER {
        if lower.contains(pattern) {
            return Some("llm_conversational_chatter");
        }
    }

    if has_anchored_llm_preamble(&lower) {
        return Some("llm_conversational_chatter");
    }

    for line in lower.lines() {
        let trimmed_line = line.trim_start();
        if trimmed_line.starts_with("translation:")
            || trimmed_line.starts_with("translated:")
            || trimmed_line.starts_with("translated text:")
        {
            return Some("llm_label_prefix");
        }
    }

    None
}

fn has_anchored_llm_preamble(lower: &str) -> bool {
    const PREAMBLE_PREFIXES: &[&str] = &[
        "好的，以下是",
        "好的,以下是",
        "好的, 以下是",
        "好的，这是",
        "好的,这是",
        "好的, 这是",
        "当然，以下是",
        "当然,以下是",
        "当然, 以下是",
        "sure, here is",
        "sure, here's",
        "certainly, here is",
        "certainly, here's",
    ];
    const PREAMBLE_INDICATORS: &[&str] = &[
        "翻译",
        "译文",
        "字幕",
        "校对",
        "润色",
        "修改后",
        "translation",
        "translated",
        "subtitle",
        "subtitles",
        "proofread",
    ];

    for line in lower.lines() {
        let trimmed = line.trim_start();
        for prefix in PREAMBLE_PREFIXES {
            if let Some(after) = trimmed.strip_prefix(prefix) {
                let after = after.trim_start();
                let ends_with_colon =
                    after.trim_end().ends_with(':') || after.trim_end().ends_with('：');
                if after.starts_with(':')
                    || after.starts_with('：')
                    || ends_with_colon
                    || PREAMBLE_INDICATORS.iter().any(|ind| after.contains(ind))
                {
                    return true;
                }
            }
        }
    }
    false
}

fn matches_expected_script(cue: &SubtitleCue, text: &str, script: TargetScript) -> bool {
    if cue
        .target_text
        .as_deref()
        .is_some_and(|t| t.trim().is_empty())
        && !cue.source_text.trim().is_empty()
    {
        return false;
    }

    let mut han = 0usize;
    let mut kana = 0usize;
    let mut hangul = 0usize;
    let mut latin = 0usize;
    let mut other_alpha = 0usize;

    for ch in text.chars() {
        if is_han(ch) {
            han += 1;
        } else if is_kana(ch) {
            kana += 1;
        } else if is_hangul(ch) {
            hangul += 1;
        } else if is_latin_letter(ch) {
            latin += 1;
        } else if ch.is_alphabetic() {
            other_alpha += 1;
        }
    }

    let total_letters = han + kana + hangul + latin + other_alpha;
    if total_letters == 0 {
        return !text.trim().is_empty();
    }

    match script {
        TargetScript::Han => han > 0 && kana == 0 && hangul == 0 && other_alpha == 0,
        TargetScript::Japanese => {
            hangul == 0 && other_alpha == 0 && (kana > 0 || (han > 0 && han <= 6 && latin == 0))
        }
        TargetScript::Korean => hangul > 0 && kana == 0 && other_alpha == 0,
        TargetScript::Latin => {
            latin > 0 && han == 0 && kana == 0 && hangul == 0 && other_alpha == 0
        }
        TargetScript::Any => true,
    }
}

fn is_han(ch: char) -> bool {
    matches!(
        ch,
        '\u{3005}'
            | '\u{3006}'
            | '\u{303B}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{20000}'..='\u{2EBFF}'
    )
}

fn is_kana(ch: char) -> bool {
    matches!(
        ch,
        '\u{3040}'..='\u{309F}'
            | '\u{30A0}'..='\u{30FF}'
            | '\u{31F0}'..='\u{31FF}'
            | '\u{FF65}'..='\u{FF9F}'
    )
}

fn is_hangul(ch: char) -> bool {
    matches!(
        ch,
        '\u{1100}'..='\u{11FF}'
            | '\u{3130}'..='\u{318F}'
            | '\u{A960}'..='\u{A97F}'
            | '\u{AC00}'..='\u{D7AF}'
            | '\u{D7B0}'..='\u{D7FF}'
    )
}

fn is_latin_letter(ch: char) -> bool {
    ch.is_ascii_alphabetic()
        || (('\u{00C0}'..='\u{024F}').contains(&ch) && ch != '×' && ch != '÷')
        || ('\u{1E00}'..='\u{1EFF}').contains(&ch)
        || ('\u{FF21}'..='\u{FF3A}').contains(&ch)
        || ('\u{FF41}'..='\u{FF5A}').contains(&ch)
}

fn compute_glossary_hit_rate(texts: &[&str], expected_glossary: &[String]) -> Option<f64> {
    let terms: Vec<String> = expected_glossary
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if terms.is_empty() {
        return None;
    }

    let corpus_lower = texts.join("\n").to_lowercase();
    let hits = terms
        .iter()
        .filter(|term| corpus_contains_term(&corpus_lower, &term.to_lowercase()))
        .count();
    Some(hits as f64 / terms.len() as f64)
}

fn corpus_contains_term(corpus_lower: &str, term_lower: &str) -> bool {
    if term_lower.is_empty() {
        return false;
    }
    let check_start_boundary = term_lower
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric());
    let check_end_boundary = term_lower
        .chars()
        .last()
        .is_some_and(|c| c.is_ascii_alphanumeric());

    let mut search_from = 0usize;
    while let Some(rel_idx) = corpus_lower[search_from..].find(term_lower) {
        let start = search_from + rel_idx;
        let end = start + term_lower.len();

        let left_ok = !check_start_boundary
            || corpus_lower[..start]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_ascii_alphanumeric());
        let right_ok = !check_end_boundary
            || corpus_lower[end..]
                .chars()
                .next()
                .is_none_or(|c| !c.is_ascii_alphanumeric());

        if left_ok && right_ok {
            return true;
        }

        if let Some(first_char) = corpus_lower[start..].chars().next() {
            search_from = start + first_char.len_utf8();
        } else {
            break;
        }
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{SubtitleCue, SubtitleDocument};

    fn make_cue(id: u32, start_ms: u64, end_ms: u64, source: &str, target: &str) -> SubtitleCue {
        SubtitleCue {
            id,
            start_ms,
            end_ms,
            source_text: source.to_string(),
            target_text: Some(target.to_string()),
            words: None,
        }
    }

    #[test]
    fn quality_evaluator_catches_overlaps_llm_chatter_glossary_misses_and_script_mismatch_across_languages(
    ) {
        // 1. Overlapping cues, inverted cue, LLM chatter & missing glossary term fail hard gates
        let bad_doc = SubtitleDocument {
            language: Some("en".to_string()),
            has_word_timestamps: false,
            cues: vec![
                make_cue(1, 1000, 3500, "Intro", "以下是翻译：你好世界"),
                make_cue(2, 3000, 5000, "Overlap", "```json\n{{foo}}\n```"),
                make_cue(3, 7000, 6000, "Inverted", "时间轴倒挂测试"),
            ],
        };
        let glossary = vec!["mini-sub-tran".to_string(), "FFmpeg".to_string()];
        let report = evaluate_subtitle_quality(&bad_doc, "zh-CN", &glossary, None);
        assert!(!report.timeline_overlaps.is_empty());
        assert!(!report.inverted_cues.is_empty());
        assert!(!report.llm_artifact_leaks.is_empty());
        assert_eq!(report.glossary_hit_rate, Some(0.0));
        assert!(!report.passed_hard_gates);

        // 2. Target lang "ja", "zh-CN", "ko" with pure English text trigger script_mismatch_cues;
        //    and "en" with pure Chinese text triggers script_mismatch_cues.
        let english_only_doc = SubtitleDocument {
            language: Some("en".to_string()),
            has_word_timestamps: false,
            cues: vec![make_cue(1, 1000, 3500, "Hello world", "Hello world")],
        };
        for lang in ["ja", "zh-CN", "ko"] {
            let r = evaluate_subtitle_quality(&english_only_doc, lang, &[], None);
            assert!(
                !r.script_mismatch_cues.is_empty(),
                "expected script mismatch for target_lang={lang}"
            );
            assert!(!r.passed_hard_gates);
        }

        let chinese_in_en_doc = SubtitleDocument {
            language: Some("zh-CN".to_string()),
            has_word_timestamps: false,
            cues: vec![make_cue(1, 1000, 3500, "你好世界", "你好世界")],
        };
        let r_en = evaluate_subtitle_quality(&chinese_in_en_doc, "en", &[], None);
        assert!(!r_en.script_mismatch_cues.is_empty());
        assert!(!r_en.passed_hard_gates);

        // 3. Clean cues in zh-CN, zh-TW, en, ja, ko, es, fr, de pass hard gates
        let clean_cases = [
            ("zh-CN", "欢迎使用 FFmpeg 字幕工具"),
            ("zh-TW", "歡迎使用 FFmpeg 字幕工具"),
            ("en", "Welcome to the FFmpeg subtitle studio."),
            ("ja", "FFmpeg 字幕ツールへようこそ。"),
            ("ko", "FFmpeg 자막 도구 환영합니다."),
            ("es", "Bienvenido al editor de subtítulos FFmpeg."),
            ("fr", "Bienvenue dans l'outil FFmpeg."),
            ("de", "Willkommen im FFmpeg-Untertitel-Editor."),
        ];
        for (lang, text) in clean_cases {
            let clean_doc = SubtitleDocument {
                language: Some("en".to_string()),
                has_word_timestamps: false,
                cues: vec![make_cue(1, 1000, 5000, "Welcome", text)],
            };
            let clean_report =
                evaluate_subtitle_quality(&clean_doc, lang, &["FFmpeg".to_string()], None);
            assert!(
                clean_report.passed_hard_gates,
                "expected clean report to pass for {lang}: {clean_report:?}"
            );
            assert!(clean_report.timeline_overlaps.is_empty());
            assert!(clean_report.inverted_cues.is_empty());
            assert!(clean_report.too_short_or_long_cues.is_empty());
            assert!(clean_report.line_length_violations.is_empty());
            assert!(clean_report.cps_violations.is_empty());
            assert!(clean_report.llm_artifact_leaks.is_empty());
            assert!(clean_report.script_mismatch_cues.is_empty());
            assert_eq!(clean_report.glossary_hit_rate, Some(1.0));
        }
    }

    #[test]
    fn language_quality_profile_adapts_thresholds_for_all_major_languages() {
        let zh_cn = LanguageQualityProfile::for_lang("zh-CN");
        assert_eq!(zh_cn.max_chars_per_line, 22);
        assert!((zh_cn.max_cps - 12.0).abs() < f64::EPSILON);
        assert_eq!(zh_cn.script, TargetScript::Han);

        let zh_tw = LanguageQualityProfile::for_lang("zh_tw");
        assert_eq!(zh_tw.max_chars_per_line, 22);
        assert!((zh_tw.max_cps - 12.0).abs() < f64::EPSILON);
        assert_eq!(zh_tw.script, TargetScript::Han);

        let ja = LanguageQualityProfile::for_lang("ja");
        assert_eq!(ja.max_chars_per_line, 20);
        assert!(ja.max_cps >= 11.0 && ja.max_cps <= 12.0);
        assert_eq!(ja.script, TargetScript::Japanese);

        let ko = LanguageQualityProfile::for_lang("ko");
        assert_eq!(ko.max_chars_per_line, 20);
        assert!(ko.max_cps >= 11.0 && ko.max_cps <= 12.0);
        assert_eq!(ko.script, TargetScript::Korean);

        for lang in ["en", "ES", "fr-FR", "de"] {
            let p = LanguageQualityProfile::for_lang(lang);
            assert_eq!(p.max_chars_per_line, 46);
            assert!((p.max_cps - 25.0).abs() < f64::EPSILON);
            assert_eq!(p.script, TargetScript::Latin);
        }
    }

    #[test]
    fn quality_evaluator_flags_duration_line_length_override_and_cps_violations() {
        let doc = SubtitleDocument {
            language: Some("en".to_string()),
            has_word_timestamps: false,
            cues: vec![
                // Too short (200ms) + high CPS (10 chars / 0.2s = 50 CPS > 12)
                make_cue(1, 1000, 1200, "Fast", "这是一个很长的中文短句子"),
                // Normal duration (4000ms), violates line length when override is 8
                make_cue(2, 2000, 6000, "Medium", "今天天气真好啊朋友"),
                // Too long (12000ms)
                make_cue(3, 7000, 19000, "Long", "这句字幕停留时间太长了"),
            ],
        };

        let report = evaluate_subtitle_quality(&doc, "zh-CN", &[], Some(8));
        assert_eq!(report.too_short_or_long_cues.len(), 2);
        assert!(!report.line_length_violations.is_empty());
        assert!(!report.cps_violations.is_empty());
        assert_eq!(report.glossary_hit_rate, None);
        assert!(report.passed_hard_gates);

        // Serde roundtrip check
        let json = serde_json::to_string(&report).unwrap();
        let decoded: SubtitleQualityReport = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, report);
    }

    #[test]
    fn quality_evaluator_enforces_glossary_threshold_at_0_9() {
        let doc = SubtitleDocument {
            language: Some("zh-CN".to_string()),
            has_word_timestamps: false,
            cues: vec![make_cue(
                1,
                1000,
                4000,
                "Using Alpha Beta Gamma Delta Epsilon Zeta Eta Theta Iota",
                "使用 Alpha Beta Gamma Delta Epsilon Zeta Eta Theta Iota",
            )],
        };
        let ten_terms: Vec<String> = [
            "Alpha", "Beta", "Gamma", "Delta", "Epsilon", "Zeta", "Eta", "Theta", "Iota", "Kappa",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();

        // 9/10 = 0.9 -> passes hard gates
        let pass_report = evaluate_subtitle_quality(&doc, "zh-CN", &ten_terms, None);
        assert!((pass_report.glossary_hit_rate.unwrap() - 0.9).abs() < 1e-9);
        assert!(pass_report.passed_hard_gates);

        // 8/10 = 0.8 < 0.9 -> fails hard gates
        let eleven_terms = {
            let mut v = ten_terms.clone();
            v.push("Lambda".to_string());
            v
        };
        let fail_report = evaluate_subtitle_quality(&doc, "zh-CN", &eleven_terms, None);
        assert!(fail_report.glossary_hit_rate.unwrap() < 0.9);
        assert!(!fail_report.passed_hard_gates);
    }

    #[test]
    fn quality_evaluator_catches_non_ascii_uppercase_llm_chatter() {
        let de_doc = SubtitleDocument {
            language: Some("en".to_string()),
            has_word_timestamps: false,
            cues: vec![make_cue(
                1,
                1000,
                4000,
                "Hello",
                "Hier ist die Übersetzung: Hallo Welt",
            )],
        };
        let de_report = evaluate_subtitle_quality(&de_doc, "de", &[], None);
        assert!(
            !de_report.llm_artifact_leaks.is_empty(),
            "expected German preamble with uppercase Ü to be flagged: {de_report:?}"
        );
        assert!(!de_report.passed_hard_gates);

        let es_doc = SubtitleDocument {
            language: Some("en".to_string()),
            has_word_timestamps: false,
            cues: vec![make_cue(
                1,
                1000,
                4000,
                "Hello",
                "AQUÍ ESTÁ LA TRADUCCIÓN: Hola mundo",
            )],
        };
        let es_report = evaluate_subtitle_quality(&es_doc, "es", &[], None);
        assert!(
            !es_report.llm_artifact_leaks.is_empty(),
            "expected uppercase Spanish preamble with Í/Á/Ó to be flagged: {es_report:?}"
        );
        assert!(!es_report.passed_hard_gates);
    }

    #[test]
    fn quality_evaluator_accepts_cjk_iteration_marks_and_fullwidth_latin() {
        let ja_doc = SubtitleDocument {
            language: Some("en".to_string()),
            has_word_timestamps: false,
            cues: vec![
                make_cue(1, 1000, 4000, "Various people", "様々な人々"),
                make_cue(2, 4500, 7500, "Deadline", "〆切〻です"),
            ],
        };
        let ja_report = evaluate_subtitle_quality(&ja_doc, "ja", &[], None);
        assert!(
            ja_report.script_mismatch_cues.is_empty(),
            "unexpected script mismatch for Japanese iteration marks: {ja_report:?}"
        );
        assert!(ja_report.passed_hard_gates);

        let zh_doc = SubtitleDocument {
            language: Some("en".to_string()),
            has_word_timestamps: false,
            cues: vec![make_cue(1, 1000, 4000, "AI tech", "ＡＩ技術与ａｂｃ")],
        };
        let zh_report = evaluate_subtitle_quality(&zh_doc, "zh-CN", &[], None);
        assert!(
            zh_report.script_mismatch_cues.is_empty(),
            "unexpected script mismatch for CJK with fullwidth ASCII: {zh_report:?}"
        );
        assert!(zh_report.passed_hard_gates);
    }

    #[test]
    fn quality_evaluator_allows_natural_dialogue_but_catches_anchored_preambles() {
        let natural_zh = SubtitleDocument {
            language: Some("en".to_string()),
            has_word_timestamps: false,
            cues: vec![
                make_cue(1, 1000, 3500, "Here is your coffee.", "好的，这是你的咖啡"),
                make_cue(
                    2,
                    4000,
                    6500,
                    "Here is your receipt.",
                    "好的，以下是你的小票",
                ),
            ],
        };
        let zh_report = evaluate_subtitle_quality(&natural_zh, "zh-CN", &[], None);
        assert!(zh_report.llm_artifact_leaks.is_empty(), "{zh_report:?}");
        assert!(zh_report.passed_hard_gates);

        let natural_en = SubtitleDocument {
            language: Some("zh-CN".to_string()),
            has_word_timestamps: false,
            cues: vec![
                make_cue(
                    1,
                    1000,
                    3500,
                    "好的，这是你的咖啡",
                    "Sure, here is your coffee.",
                ),
                make_cue(
                    2,
                    4000,
                    6500,
                    "当然，这是您的账单",
                    "Certainly, here is your bill.",
                ),
            ],
        };
        let en_report = evaluate_subtitle_quality(&natural_en, "en", &[], None);
        assert!(en_report.llm_artifact_leaks.is_empty(), "{en_report:?}");
        assert!(en_report.passed_hard_gates);

        for (lang, bad_text) in [
            ("zh-CN", "好的，这是翻译：你好世界"),
            ("zh-CN", "好的，以下是字幕\n你好世界"),
            ("zh-CN", "好的，这是：\n你好世界"),
            ("en", "Sure, here is the translation: Hello"),
            ("en", "Sure, here is your subtitle\nHello"),
            ("en", "Certainly, here is:\nHello"),
        ] {
            let bad_doc = SubtitleDocument {
                language: Some("en".to_string()),
                has_word_timestamps: false,
                cues: vec![make_cue(1, 1000, 3500, "Hello", bad_text)],
            };
            let report = evaluate_subtitle_quality(&bad_doc, lang, &[], None);
            assert!(
                !report.llm_artifact_leaks.is_empty(),
                "expected anchored preamble to be flagged for {lang}: {bad_text}"
            );
            assert!(!report.passed_hard_gates);
        }
    }

    #[test]
    fn quality_evaluator_accepts_short_kanji_japanese_rejects_long_chinese_and_cyrillic_in_latin() {
        let short_kanji_ja = SubtitleDocument {
            language: Some("en".to_string()),
            has_word_timestamps: false,
            cues: vec![
                make_cue(1, 1000, 3000, "Understood!", "了解！"),
                make_cue(2, 3500, 5500, "Problem", "問題"),
                make_cue(3, 6000, 8000, "Caution", "注意"),
                make_cue(4, 8500, 10500, "Start", "開始"),
            ],
        };
        let ja_ok = evaluate_subtitle_quality(&short_kanji_ja, "ja", &[], None);
        assert!(ja_ok.script_mismatch_cues.is_empty(), "{ja_ok:?}");
        assert!(ja_ok.passed_hard_gates);

        let leaked_chinese_ja = SubtitleDocument {
            language: Some("en".to_string()),
            has_word_timestamps: false,
            cues: vec![make_cue(
                1,
                1000,
                4000,
                "This is a long sentence.",
                "这是一段纯中文翻译漏到了日文字幕里",
            )],
        };
        let ja_bad = evaluate_subtitle_quality(&leaked_chinese_ja, "ja", &[], None);
        assert_eq!(ja_bad.script_mismatch_cues, vec![1]);
        assert!(!ja_bad.passed_hard_gates);

        let mixed_cyrillic_en = SubtitleDocument {
            language: Some("ru".to_string()),
            has_word_timestamps: false,
            cues: vec![make_cue(1, 1000, 4000, "Привет", "Hello Привет")],
        };
        let en_bad = evaluate_subtitle_quality(&mixed_cyrillic_en, "en", &[], None);
        assert_eq!(en_bad.script_mismatch_cues, vec![1]);
        assert!(!en_bad.passed_hard_gates);
    }
}
