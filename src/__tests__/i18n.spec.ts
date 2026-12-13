import { describe, expect, it } from 'vitest';
import zhCN from '@/locales/zh-CN.json';
import zhTW from '@/locales/zh-TW.json';
import enUS from '@/locales/en-US.json';
import jaJP from '@/locales/ja-JP.json';
import {
  SUPPORTED_MAJOR_LANGUAGES,
  SUPPORTED_UI_LOCALES,
  resolveSystemLocale,
  useI18n,
} from '@/composables/useI18n';

function flattenDictionary(
  obj: Record<string, unknown>,
  prefix = '',
): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [key, value] of Object.entries(obj)) {
    const fullKey = prefix ? `${prefix}.${key}` : key;
    if (value !== null && typeof value === 'object' && !Array.isArray(value)) {
      Object.assign(out, flattenDictionary(value as Record<string, unknown>, fullKey));
    } else {
      out[fullKey] = String(value ?? '');
    }
  }
  return out;
}

function extractPlaceholders(text: string): string[] {
  const matches = text.match(/\{([a-zA-Z0-9_]+)\}/g) ?? [];
  return [...new Set(matches)].sort();
}

describe('i18n locale parity, CoreError mapping & system locale detection', () => {
  const packs = {
    'zh-CN': flattenDictionary(zhCN),
    'zh-TW': flattenDictionary(zhTW),
    'en-US': flattenDictionary(enUS),
    'ja-JP': flattenDictionary(jaJP),
  };

  it('exposes the 4 supported UI locales and 8 major target languages', () => {
    expect(SUPPORTED_UI_LOCALES).toEqual(['zh-CN', 'zh-TW', 'en-US', 'ja-JP']);
    expect(SUPPORTED_MAJOR_LANGUAGES).toEqual([
      'zh-CN',
      'zh-TW',
      'en',
      'ja',
      'ko',
      'fr',
      'de',
      'es',
    ]);
  });

  it('all UI locale packs share identical keys, non-empty values, and matching placeholders', () => {
    const referenceKeys = Object.keys(packs['en-US']).sort();
    expect(referenceKeys.length).toBeGreaterThan(80);

    for (const locale of SUPPORTED_UI_LOCALES) {
      const flat = packs[locale];
      expect(Object.keys(flat).sort()).toEqual(referenceKeys);

      for (const key of referenceKeys) {
        const val = flat[key];
        expect(typeof val).toBe('string');
        expect(val.trim().length, `${locale}:${key} must be non-empty`).toBeGreaterThan(0);
        expect(
          extractPlaceholders(val),
          `${locale}:${key} placeholder mismatch`,
        ).toEqual(extractPlaceholders(packs['en-US'][key]));
      }
    }
  });

  it('maps all 13 CoreError codes and all built-in preset/node/style i18n_keys in every locale', () => {
    const coreErrorCodes = [
      'unsupported_encrypted_media',
      'no_audio_track',
      'corrupted_media',
      'ffmpeg_missing',
      'ffmpeg_failed',
      'cancelled',
      'storage',
      'invalid_workflow',
      'unsupported_asr_no_timestamps',
      'llm_alignment_failed',
      'download_integrity_failed',
      'proofread_overwrite_requires_confirmation',
      'other',
    ];

    const builtinKeys = [
      'workflow.preset.fast',
      'workflow.preset.default',
      'workflow.preset.reflection',
      'workflow.node.extract_audio',
      'workflow.node.asr',
      'workflow.node.smart_split',
      'workflow.node.proofread',
      'workflow.node.translate',
      'workflow.node.reflection_translate',
      'style.template.classic',
      'style.template.cinema',
      'style.template.boxed',
      'style.template.minimal',
      'style.template.broadcast',
      'style.template.bilingual_study',
      'style.template.vertical_short',
    ];

    const i18n = useI18n();
    for (const locale of SUPPORTED_UI_LOCALES) {
      i18n.setUiLanguage(locale);
      for (const code of coreErrorCodes) {
        const translated = i18n.translateCoreError({
          error_code: code,
          params: { detail: 'sample diagnostic' },
        });
        expect(translated.trim().length).toBeGreaterThan(0);
        expect(translated).not.toContain(`errors.${code}`);
        expect(translated).not.toMatch(/\{[a-zA-Z0-9_]+\}/);
      }

      for (const key of builtinKeys) {
        const label = i18n.translateBuiltinName(key, 'FALLBACK');
        expect(label).not.toBe('FALLBACK');
        expect(label).not.toBe(key);
        expect(label.trim().length).toBeGreaterThan(0);
      }
    }
  });

  it('keeps every CoreError message in the three-part [what] + [why] + [fix] shape', () => {
    const codes = [
      'unsupported_encrypted_media',
      'no_audio_track',
      'corrupted_media',
      'ffmpeg_missing',
      'ffmpeg_failed',
      'cancelled',
      'storage',
      'invalid_workflow',
      'unsupported_asr_no_timestamps',
      'llm_alignment_failed',
      'download_integrity_failed',
      'proofread_overwrite_requires_confirmation',
      'other',
      'partial_probe_failed',
    ];
    const i18n = useI18n();
    for (const locale of SUPPORTED_UI_LOCALES) {
      i18n.setUiLanguage(locale);
      for (const code of codes) {
        const message = i18n.translateCoreError({
          error_code: code,
          params: { detail: 'sample diagnostic' },
        });
        expect(message.length, `${locale}:${code} too short`).toBeGreaterThanOrEqual(30);
        expect(message, `${locale}:${code} needs a "what/reason" separator`).toMatch(/[:：]/);
        expect(message, `${locale}:${code} needs a full sentence`).toMatch(/[.。]/);
      }
    }
  });

  it('keeps short status badges separate from the three-part error copy', () => {
    expect(packs['zh-CN']['status.cancelled']).toBe('已取消');
    expect(packs['zh-TW']['status.cancelled']).toBe('已取消');
    expect(packs['en-US']['status.cancelled']).toBe('Cancelled');
    expect(packs['ja-JP']['status.cancelled']).toBe('キャンセル');

    // The long, actionable copy must live under `errors.*`, never in the status chip.
    for (const locale of SUPPORTED_UI_LOCALES) {
      expect(packs[locale]['errors.cancelled'].length).toBeGreaterThan(30);
      expect(packs[locale]['status.cancelled'].length).toBeLessThanOrEqual(10);
    }
  });

  it('detects system locale and falls back gracefully to en-US', () => {
    expect(resolveSystemLocale('zh-TW')).toBe('zh-TW');
    expect(resolveSystemLocale('zh-HK')).toBe('zh-TW');
    expect(resolveSystemLocale('zh-Hant-TW')).toBe('zh-TW');
    expect(resolveSystemLocale('zh-CN')).toBe('zh-CN');
    expect(resolveSystemLocale('zh-Hans')).toBe('zh-CN');
    expect(resolveSystemLocale('zh')).toBe('zh-CN');
    expect(resolveSystemLocale('ja')).toBe('ja-JP');
    expect(resolveSystemLocale('ja-JP')).toBe('ja-JP');
    expect(resolveSystemLocale('en-GB')).toBe('en-US');
    expect(resolveSystemLocale('fr-FR')).toBe('en-US');
    expect(resolveSystemLocale('')).toBe('en-US');
  });

  it('switches UI language without reload and falls back to fallbackName for custom items', () => {
    const i18n = useI18n();
    i18n.setUiLanguage('zh-CN');
    const zhLabel = i18n.t('nav.newTask');
    i18n.setUiLanguage('en-US');
    const enLabel = i18n.t('nav.newTask');
    i18n.setUiLanguage('ja-JP');
    const jaLabel = i18n.t('nav.newTask');

    expect(new Set([zhLabel, enLabel, jaLabel]).size).toBe(3);
    expect(i18n.translateBuiltinName(null, 'Custom Preset')).toBe('Custom Preset');
    expect(i18n.translateBuiltinName('nonexistent.key', 'Custom Node')).toBe('Custom Node');
  });

  it('includes Task 3 UI redesign keys across all 4 locales and contains no mock-mode phrasing', () => {
    const requiredNewKeys = [
      'models.emptyAsrProviders',
      'models.advancedSha256',
      'models.encoders.nvenc',
      'models.encoders.qsv',
      'models.encoders.amf',
      'models.encoders.videotoolbox',
      'models.encoders.vaapi',
      'models.encoders.software_libx264',
      'settings.unsavedChanges',
      'proofread.nextToStyle',
      'presets.builtinReadonlyTitle',
    ];

    for (const locale of SUPPORTED_UI_LOCALES) {
      const flat = packs[locale];
      for (const key of requiredNewKeys) {
        expect(flat[key], `${locale} missing ${key}`).toBeTruthy();
      }
      for (const [key, val] of Object.entries(flat)) {
        expect(val, `${locale}:${key} contains forbidden mock phrasing`).not.toMatch(
          /模拟模式|模擬模式|mock mode|モック/i,
        );
      }
    }
    expect(packs['zh-CN']['cost.estimatedRange']).toBe('{min}–{max}');
  });
});
