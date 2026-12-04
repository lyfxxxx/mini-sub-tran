import { ref } from 'vue';
import type { CoreErrorPayload } from '@/bindings';
import enUS from '@/locales/en-US.json';
import jaJP from '@/locales/ja-JP.json';
import zhCN from '@/locales/zh-CN.json';
import { redactSecrets } from '@/utils/redact';
import zhTW from '@/locales/zh-TW.json';

export const SUPPORTED_UI_LOCALES = ['zh-CN', 'zh-TW', 'en-US', 'ja-JP'] as const;
export type UiLocale = (typeof SUPPORTED_UI_LOCALES)[number];

export const SUPPORTED_MAJOR_LANGUAGES = [
  'zh-CN',
  'zh-TW',
  'en',
  'ja',
  'ko',
  'fr',
  'de',
  'es',
] as const;

type LocaleTree = Record<string, unknown>;

const LOCALE_PACKS: Record<UiLocale, LocaleTree> = {
  'zh-CN': zhCN,
  'zh-TW': zhTW,
  'en-US': enUS,
  'ja-JP': jaJP,
};

/**
 * Resolves an OS / browser language tag into one of the 4 supported UI locales, defaulting to `en-US`.
 */
export function resolveSystemLocale(navLang?: string): UiLocale {
  const raw =
    navLang !== undefined
      ? navLang
      : typeof navigator !== 'undefined'
        ? navigator.language
        : '';
  const norm = raw.trim().toLowerCase().replace(/_/g, '-');
  if (!norm) {
    return 'en-US';
  }
  if (
    norm === 'zh-tw' ||
    norm === 'zh-hk' ||
    norm === 'zh-mo' ||
    norm.startsWith('zh-hant') ||
    norm.includes('-hant-') ||
    norm.endsWith('-hant')
  ) {
    return 'zh-TW';
  }
  if (norm === 'zh' || norm.startsWith('zh-')) {
    return 'zh-CN';
  }
  if (norm === 'ja' || norm.startsWith('ja-')) {
    return 'ja-JP';
  }
  return 'en-US';
}

export function resolveUiLanguagePreference(
  preference: string | null | undefined,
  navLang?: string,
): UiLocale {
  const trimmed = preference?.trim();
  if (!trimmed || trimmed === 'system') {
    return resolveSystemLocale(navLang);
  }
  if ((SUPPORTED_UI_LOCALES as readonly string[]).includes(trimmed)) {
    return trimmed as UiLocale;
  }
  return resolveSystemLocale(trimmed);
}

function lookupMessage(pack: LocaleTree, key: string): string | null {
  const segments = key.split('.');
  let cursor: unknown = pack;
  for (const seg of segments) {
    if (cursor === null || typeof cursor !== 'object' || !(seg in cursor)) {
      return null;
    }
    cursor = (cursor as Record<string, unknown>)[seg];
  }
  return typeof cursor === 'string' ? cursor : null;
}

function interpolate(
  template: string,
  params?: Record<string, string | number | null | undefined>,
): string {
  if (!params) {
    return template;
  }
  return template.replace(/\{([a-zA-Z0-9_]+)\}/g, (full, name: string) => {
    const val = params[name];
    return val === undefined || val === null ? full : String(val);
  });
}

const HTML_LANG_MAP: Record<UiLocale, string> = {
  'zh-CN': 'zh-CN',
  'zh-TW': 'zh-TW',
  'en-US': 'en',
  'ja-JP': 'ja',
};

function syncDocumentLang(locale: UiLocale): void {
  if (typeof document !== 'undefined') {
    document.documentElement.lang = HTML_LANG_MAP[locale];
  }
}

const uiPreference = ref<string>('system');
const currentLocale = ref<UiLocale>(resolveSystemLocale());
syncDocumentLang(currentLocale.value);

/**
 * Reactive 4-locale i18n composable with live switching, CoreError mapping, and built-in key lookup.
 */
export function useI18n() {
  function setUiLanguage(pref: string): UiLocale {
    uiPreference.value = pref || 'system';
    const resolved = resolveUiLanguagePreference(uiPreference.value);
    currentLocale.value = resolved;
    syncDocumentLang(resolved);
    return resolved;
  }

  function hasKey(key: string): boolean {
    return (
      lookupMessage(LOCALE_PACKS[currentLocale.value], key) !== null ||
      lookupMessage(LOCALE_PACKS['en-US'], key) !== null
    );
  }

  function t(
    key: string,
    params?: Record<string, string | number | null | undefined>,
  ): string {
    const template =
      lookupMessage(LOCALE_PACKS[currentLocale.value], key) ??
      lookupMessage(LOCALE_PACKS['en-US'], key);
    if (template === null) {
      return key;
    }
    return interpolate(template, params);
  }

  function translateCoreError(payload: CoreErrorPayload): string {
    const errorKey = `errors.${payload.error_code}`;
    const rawDetail = payload.params?.detail ?? '';
    const mergedParams: Record<string, string | number | null | undefined> = {
      ...payload.params,
      detail: rawDetail,
    };

    if (hasKey(errorKey)) {
      const formatted = t(errorKey, mergedParams);
      const message = rawDetail.trim()
        ? formatted
        : formatted.replace(/[：:]\s*$/, '').trim();
      // Defense in depth: payloads from non-core sources must never leak credentials.
      return redactSecrets(message);
    }

    return redactSecrets(
      t('errors.other', {
        detail: rawDetail || payload.error_code,
      }),
    );
  }

  function translateBuiltinName(
    i18nKey: string | null | undefined,
    fallbackName: string,
  ): string {
    if (!i18nKey) {
      return fallbackName;
    }
    return hasKey(i18nKey) ? t(i18nKey) : fallbackName;
  }

  return {
    uiPreference,
    currentLocale,
    setUiLanguage,
    hasKey,
    t,
    translateCoreError,
    translateBuiltinName,
  };
}
