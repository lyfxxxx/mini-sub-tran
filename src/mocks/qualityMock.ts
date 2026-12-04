import type {
  CpsViolation,
  DurationViolation,
  LineLengthViolation,
  LlmArtifactLeak,
  SubtitleCue,
  SubtitleDocument,
  SubtitleQualityReport,
  TimelineOverlap,
} from '@/bindings';

/**
 * Browser-side mirror of `crates/core/src/subtitle/quality.rs`.
 *
 * The real desktop runtime always evaluates quality through the read-only
 * `evaluate_proofread_quality` IPC so that warning counts stay single-sourced. This module only
 * powers the offline/mock `ApiClient` used by Vitest and Playwright, and must stay rule-for-rule
 * aligned with the Rust implementation.
 */

type TargetScript = 'han' | 'japanese' | 'korean' | 'latin' | 'any';

interface LanguageQualityProfile {
  maxCharsPerLine: number;
  maxCps: number;
  minDurationMs: number;
  maxDurationMs: number;
  script: TargetScript;
}

const LATIN_LANGS = new Set(['en', 'es', 'fr', 'de']);

function latinProfile(): LanguageQualityProfile {
  return {
    maxCharsPerLine: 46,
    maxCps: 25,
    minDurationMs: 500,
    maxDurationMs: 8_000,
    script: 'latin',
  };
}

function hanProfile(charsPerLine: number, script: TargetScript): LanguageQualityProfile {
  return {
    maxCharsPerLine: charsPerLine,
    maxCps: 12,
    minDurationMs: 500,
    maxDurationMs: 8_000,
    script,
  };
}

export function qualityProfileForLang(langCode: string): LanguageQualityProfile {
  const normalized = langCode.trim().replace(/_/g, '-').toLowerCase();
  switch (normalized) {
    case 'zh-tw':
    case 'zh-hk':
    case 'zh-hant':
      return hanProfile(22, 'han');
    case 'zh':
    case 'zh-cn':
    case 'zh-hans':
    case 'cmn':
    case 'chinese':
      return hanProfile(22, 'han');
    case 'ja':
    case 'jp':
    case 'ja-jp':
    case 'japanese':
      return hanProfile(20, 'japanese');
    case 'ko':
    case 'kr':
    case 'ko-kr':
    case 'korean':
      return hanProfile(20, 'korean');
    case 'en':
    case 'en-us':
    case 'en-gb':
    case 'english':
      return latinProfile();
    case 'es':
    case 'es-es':
    case 'es-419':
    case 'spanish':
      return latinProfile();
    case 'fr':
    case 'fr-fr':
    case 'fr-ca':
    case 'french':
      return latinProfile();
    case 'de':
    case 'de-de':
    case 'german':
      return latinProfile();
    default:
      break;
  }

  const base = normalized.split('-')[0];
  if (base === 'zh') {
    return hanProfile(22, 'han');
  }
  if (base === 'ja') {
    return hanProfile(20, 'japanese');
  }
  if (base === 'ko') {
    return hanProfile(20, 'korean');
  }
  if (LATIN_LANGS.has(base)) {
    return latinProfile();
  }
  return {
    maxCharsPerLine: 46,
    maxCps: 25,
    minDurationMs: 500,
    maxDurationMs: 8_000,
    script: 'any',
  };
}

function effectiveEvaluatedText(cue: SubtitleCue): string {
  return cue.target_text ?? cue.source_text;
}

function detectTimelineOverlaps(cues: SubtitleCue[]): TimelineOverlap[] {
  if (cues.length < 2) {
    return [];
  }
  const ordered = cues
    .map((cue, idx) => ({
      start: Math.min(cue.start_ms, cue.end_ms),
      end: Math.max(cue.start_ms, cue.end_ms),
      idx,
      id: cue.id,
    }))
    .sort((a, b) => a.start - b.start || a.end - b.end || a.idx - b.idx);

  const overlaps: TimelineOverlap[] = [];
  let activeEnd = ordered[0].end;
  let activeId = ordered[0].id;

  for (const item of ordered.slice(1)) {
    if (item.start < activeEnd) {
      overlaps.push({
        first_cue_id: activeId,
        second_cue_id: item.id,
        overlap_ms: activeEnd - item.start,
      });
    }
    if (item.end > activeEnd) {
      activeEnd = item.end;
      activeId = item.id;
    }
  }
  return overlaps;
}

const XML_WRAPPER_TAGS = [
  '<think>',
  '</think>',
  '<translation>',
  '</translation>',
  '<output>',
  '</output>',
  '<subtitle>',
  '</subtitle>',
];

const CHATTER_PATTERNS = [
  '以下是翻译',
  '以下是译文',
  '以下为翻译',
  '以下为译文',
  '翻译如下',
  '译文如下',
  '字幕翻译如下',
  '这是您的翻译',
  '校对后的字幕',
  '修改后的字幕',
  '(注：',
  '（注：',
  '[译注',
  '【译注',
  '以下は翻訳',
  '翻訳は以下の通り',
  '翻訳結果：',
  '翻訳結果:',
  '以下に翻訳',
  '다음은 번역',
  '번역 결과:',
  '번역 결과：',
  'here is the translation',
  "here's the translation",
  'here are the translations',
  'here is the translated',
  'below is the translation',
  'as an ai language model',
  'i cannot translate',
  'translation note:',
  "translator's note:",
  'aquí está la traducción',
  'aquí tienes la traducción',
  'voici la traduction',
  'hier ist die übersetzung',
];

const PREAMBLE_PREFIXES = [
  '好的，以下是',
  '好的,以下是',
  '好的, 以下是',
  '好的，这是',
  '好的,这是',
  '好的, 这是',
  '当然，以下是',
  '当然,以下是',
  '当然, 以下是',
  'sure, here is',
  "sure, here's",
  'certainly, here is',
  "certainly, here's",
];

const PREAMBLE_INDICATORS = [
  '翻译',
  '译文',
  '字幕',
  '校对',
  '润色',
  '修改后',
  'translation',
  'translated',
  'subtitle',
  'subtitles',
  'proofread',
];

function hasAnchoredLlmPreamble(lower: string): boolean {
  for (const line of lower.split(/\r?\n/)) {
    const trimmed = line.replace(/^\s+/, '');
    for (const prefix of PREAMBLE_PREFIXES) {
      if (!trimmed.startsWith(prefix)) {
        continue;
      }
      const after = trimmed.slice(prefix.length).replace(/^\s+/, '');
      const tail = after.replace(/\s+$/, '');
      const endsWithColon = tail.endsWith(':') || tail.endsWith('：');
      if (
        after.startsWith(':') ||
        after.startsWith('：') ||
        endsWithColon ||
        PREAMBLE_INDICATORS.some((indicator) => after.includes(indicator))
      ) {
        return true;
      }
    }
  }
  return false;
}

function detectLlmArtifactLeak(text: string): string | null {
  if (text.includes('```')) {
    return 'markdown_code_fence';
  }
  const openIdx = text.indexOf('{{');
  if (openIdx >= 0 && text.slice(openIdx + 2).includes('}}')) {
    return 'unfilled_template_placeholder';
  }

  const lower = text.toLowerCase();
  for (const tag of XML_WRAPPER_TAGS) {
    if (lower.includes(tag)) {
      return 'xml_wrapper_tag';
    }
  }

  const trimmed = text.trim();
  if (trimmed.startsWith('{') && trimmed.endsWith('}') && trimmed.includes('":')) {
    return 'raw_json_object';
  }

  for (const pattern of CHATTER_PATTERNS) {
    if (lower.includes(pattern)) {
      return 'llm_conversational_chatter';
    }
  }

  if (hasAnchoredLlmPreamble(lower)) {
    return 'llm_conversational_chatter';
  }

  for (const rawLine of lower.split(/\r?\n/)) {
    const line = rawLine.replace(/^\s+/, '');
    if (
      line.startsWith('translation:') ||
      line.startsWith('translated:') ||
      line.startsWith('translated text:')
    ) {
      return 'llm_label_prefix';
    }
  }
  return null;
}

function isHan(ch: string): boolean {
  const code = ch.codePointAt(0) ?? 0;
  return (
    code === 0x3005 ||
    code === 0x3006 ||
    code === 0x303b ||
    (code >= 0x3400 && code <= 0x4dbf) ||
    (code >= 0x4e00 && code <= 0x9fff) ||
    (code >= 0xf900 && code <= 0xfaff) ||
    (code >= 0x20000 && code <= 0x2ebff)
  );
}

function isKana(ch: string): boolean {
  const code = ch.codePointAt(0) ?? 0;
  return (
    (code >= 0x3040 && code <= 0x309f) ||
    (code >= 0x30a0 && code <= 0x30ff) ||
    (code >= 0x31f0 && code <= 0x31ff) ||
    (code >= 0xff65 && code <= 0xff9f)
  );
}

function isHangul(ch: string): boolean {
  const code = ch.codePointAt(0) ?? 0;
  return (
    (code >= 0x1100 && code <= 0x11ff) ||
    (code >= 0x3130 && code <= 0x318f) ||
    (code >= 0xa960 && code <= 0xa97f) ||
    (code >= 0xac00 && code <= 0xd7af) ||
    (code >= 0xd7b0 && code <= 0xd7ff)
  );
}

function isLatinLetter(ch: string): boolean {
  const code = ch.codePointAt(0) ?? 0;
  if (ch.length === 1 && /[A-Za-z]/.test(ch)) {
    return true;
  }
  if (code >= 0x00c0 && code <= 0x024f && ch !== '×' && ch !== '÷') {
    return true;
  }
  if (code >= 0x1e00 && code <= 0x1eff) {
    return true;
  }
  return (code >= 0xff21 && code <= 0xff3a) || (code >= 0xff41 && code <= 0xff5a);
}

function matchesExpectedScript(cue: SubtitleCue, text: string, script: TargetScript): boolean {
  if (cue.target_text !== null && cue.target_text.trim() === '' && cue.source_text.trim() !== '') {
    return false;
  }

  let han = 0;
  let kana = 0;
  let hangul = 0;
  let latin = 0;
  let otherAlpha = 0;

  for (const ch of Array.from(text)) {
    if (isHan(ch)) {
      han += 1;
    } else if (isKana(ch)) {
      kana += 1;
    } else if (isHangul(ch)) {
      hangul += 1;
    } else if (isLatinLetter(ch)) {
      latin += 1;
    } else if (/\p{L}/u.test(ch)) {
      otherAlpha += 1;
    }
  }

  const totalLetters = han + kana + hangul + latin + otherAlpha;
  if (totalLetters === 0) {
    return text.trim() !== '';
  }

  switch (script) {
    case 'han':
      return han > 0 && kana === 0 && hangul === 0 && otherAlpha === 0;
    case 'japanese':
      return hangul === 0 && otherAlpha === 0 && (kana > 0 || (han > 0 && han <= 6 && latin === 0));
    case 'korean':
      return hangul > 0 && kana === 0 && otherAlpha === 0;
    case 'latin':
      return latin > 0 && han === 0 && kana === 0 && hangul === 0 && otherAlpha === 0;
    default:
      return true;
  }
}

/**
 * Mirrors `evaluate_subtitle_quality` for the mock runtime.
 * `expectedGlossary` / `maxLineOverride` are omitted, matching the IPC command defaults.
 */
export function evaluateSubtitleQualityMock(
  doc: SubtitleDocument,
  targetLanguage: string,
): SubtitleQualityReport {
  const profile = qualityProfileForLang(targetLanguage);
  const maxLine = profile.maxCharsPerLine;

  const timelineOverlaps = detectTimelineOverlaps(doc.cues);
  const invertedCues: number[] = [];
  const durationViolations: DurationViolation[] = [];
  const lineLengthViolations: LineLengthViolation[] = [];
  const cpsViolations: CpsViolation[] = [];
  const llmArtifactLeaks: LlmArtifactLeak[] = [];
  const scriptMismatchCues: number[] = [];

  for (const cue of doc.cues) {
    const text = effectiveEvaluatedText(cue);

    if (cue.end_ms < cue.start_ms) {
      invertedCues.push(cue.id);
    } else {
      const durationMs = cue.end_ms - cue.start_ms;
      if (durationMs < profile.minDurationMs || durationMs > profile.maxDurationMs) {
        durationViolations.push({
          cue_id: cue.id,
          duration_ms: durationMs,
          min_ms: profile.minDurationMs,
          max_ms: profile.maxDurationMs,
        });
      }
      if (durationMs > 0) {
        const charCount = Array.from(text).filter((c) => c !== '\r' && c !== '\n').length;
        const cps = charCount / (durationMs / 1000);
        if (cps > profile.maxCps) {
          cpsViolations.push({ cue_id: cue.id, cps, max_cps: profile.maxCps });
        }
      }
    }

    text.split('\n').forEach((line, idx) => {
      const lineChars = Array.from(line.trim()).length;
      if (lineChars > maxLine) {
        lineLengthViolations.push({
          cue_id: cue.id,
          line_number: idx + 1,
          char_count: lineChars,
          max_chars: maxLine,
        });
      }
    });

    const leak = detectLlmArtifactLeak(text);
    if (leak) {
      llmArtifactLeaks.push({
        cue_id: cue.id,
        reason: leak,
        snippet: Array.from(text).slice(0, 80).join(''),
      });
    }

    if (!matchesExpectedScript(cue, text, profile.script)) {
      scriptMismatchCues.push(cue.id);
    }
  }

  const passedHardGates =
    timelineOverlaps.length === 0 &&
    invertedCues.length === 0 &&
    llmArtifactLeaks.length === 0 &&
    scriptMismatchCues.length === 0;

  return {
    timeline_overlaps: timelineOverlaps,
    inverted_cues: invertedCues,
    too_short_or_long_cues: durationViolations,
    line_length_violations: lineLengthViolations,
    cps_violations: cpsViolations,
    llm_artifact_leaks: llmArtifactLeaks,
    script_mismatch_cues: scriptMismatchCues,
    glossary_hit_rate: null,
    passed_hard_gates: passedHardGates,
  };
}
