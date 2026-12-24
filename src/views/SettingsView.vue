<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue';
import { open as openFileDialog } from '@tauri-apps/plugin-dialog';
import { Check, FolderOpen, HardDrive, Loader2, Minus, Plus, RefreshCw, Save, Trash2 } from 'lucide-vue-next';
import { isMockRuntime } from '@/api/client';
import type {
  AppSettings,
  ConnectivityTargetResult,
  Currency,
  ExportFormat,
  ThemeMode,
} from '@/bindings';
import AccordionPanel from '@/components/AccordionPanel.vue';
import TargetLanguageSelector from '@/components/TargetLanguageSelector.vue';
import NumericTick from '@/components/NumericTick.vue';
import SegmentedControl from '@/components/SegmentedControl.vue';
import ToastBanner from '@/components/ToastBanner.vue';
import WorkspaceHeader from '@/components/WorkspaceHeader.vue';
import { SUPPORTED_UI_LOCALES, useI18n } from '@/composables/useI18n';
import {
  ACCENT_PRESETS,
  computeAccessibleAccentText,
  computeAccessibleForeground,
  contrastRatio,
  normalizeHexColor,
  useTheme,
} from '@/composables/useTheme';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import {
  ALL_CURRENCIES,
  MANUAL_RATE_CURRENCIES,
  currencyIso,
  defaultDisplayCurrencyForLocale,
  resolveEffectiveRates,
} from '@/utils/currency';
import { formatBytes } from '@/utils/format';
import { cloneData } from '@/utils/workflow';

const HEX_COLOR_RE = /^#?(?:[0-9a-fA-F]{3}|[0-9a-fA-F]{6})$/;

const { t, setUiLanguage, currentLocale } = useI18n();
const { applyTheme, resolvedTheme } = useTheme();
const appStore = useAppStore();
const configStore = useConfigStore();

function buildManualRatesMap(s: AppSettings): Record<string, string> {
  const result: Record<string, string> = {};
  const saved = s.manual_exchange_rates ?? {};
  for (const meta of MANUAL_RATE_CURRENCIES) {
    const raw = saved[meta.iso];
    if (typeof raw === 'number' && Number.isFinite(raw) && raw > 0) {
      result[meta.iso] = String(raw);
    } else if (
      meta.iso === 'CNY' &&
      s.usd_to_cny_rate !== null &&
      Number.isFinite(s.usd_to_cny_rate) &&
      s.usd_to_cny_rate > 0
    ) {
      result[meta.iso] = String(s.usd_to_cny_rate);
    } else {
      result[meta.iso] = '';
    }
  }
  return result;
}

function buildManualRatesPayload(rawMap: Record<string, string>): Record<string, number> {
  const payload: Record<string, number> = {};
  for (const meta of MANUAL_RATE_CURRENCIES) {
    const raw = (rawMap[meta.iso] ?? '').trim();
    if (!raw) {
      continue;
    }
    const parsed = Number.parseFloat(raw);
    if (Number.isFinite(parsed) && parsed > 0) {
      payload[meta.iso] = parsed;
    }
  }
  return payload;
}

const draft = reactive({
  ui_language: configStore.settings.ui_language,
  default_target_language: configStore.settings.default_target_language,
  theme_mode: configStore.settings.theme_mode as ThemeMode,
  accent_color: normalizeHexColor(configStore.settings.accent_color),
  default_export_dir: configStore.settings.default_export_dir ?? '',
  default_export_format: configStore.settings.default_export_format as ExportFormat,
  cloud_concurrency: configStore.settings.cloud_concurrency,
  proxy_url: configStore.settings.proxy_url ?? '',
  hf_mirror_base: configStore.settings.hf_mirror_base ?? '',
  github_mirror_prefix: configStore.settings.github_mirror_prefix ?? '',
  display_currency: (configStore.settings.display_currency ?? '') as '' | Currency,
  use_manual_exchange_rates: Boolean(configStore.settings.use_manual_exchange_rates),
  manual_exchange_rates: buildManualRatesMap(configStore.settings),
  minimize_to_tray_on_close: configStore.settings.minimize_to_tray_on_close,
});

const customHexInput = ref(normalizeHexColor(configStore.settings.accent_color));
const saving = ref(false);
const clearingCache = ref(false);
const savedToast = ref(false);
const rateRefreshNotice = ref<string | null>(null);
const testingNetwork = ref(false);
const networkTestResults = ref<ConnectivityTargetResult[]>([]);
const networkTestError = ref<string | null>(null);
let activeSavePromise: Promise<void> | null = null;
let pendingFlush = false;
let pendingToast = false;
let suppressWatchSync = false;

const uiLanguageSummary = computed(() =>
  [
    t('settings.uiLanguageOptions.system'),
    ...SUPPORTED_UI_LOCALES.map((loc) => t(`settings.uiLanguageOptions.${loc}`)),
  ].join(' / '),
);

const themeModesSummary = computed(() =>
  (['system', 'light', 'dark'] as ThemeMode[])
    .map((mode) => t(`settings.themeModes.${mode}`))
    .join(' / '),
);

/** Appearance switch: three-way segmented control, same instant apply path. */
const themeModeOptions = computed(() =>
  (['system', 'light', 'dark'] as ThemeMode[]).map((mode) => ({
    id: mode,
    label: t(`settings.themeModes.${mode}`),
    testId: `theme-mode-${mode}`,
  })),
);

/** Concurrency stepper renders through a single text node too. */
const concurrencyValueText = computed(() =>
  String(Math.max(1, Number(draft.cloud_concurrency) || 1)),
);

const wcagBadges = computed(() => {
  const accent = normalizeHexColor(draft.accent_color);
  const fg = computeAccessibleForeground(accent);
  const btnRatio = contrastRatio(accent, fg);
  const textHex = computeAccessibleAccentText(accent, resolvedTheme.value);
  const surfaceHex = resolvedTheme.value === 'dark' ? '#2C2C2E' : '#FFFFFF';
  const textRatio = contrastRatio(textHex, surfaceHex);
  return {
    btnRatio,
    textRatio,
    btnOk: btnRatio >= 4.5,
    textOk: textRatio >= 4.5,
  };
});

function ratesPayloadEqual(a: Record<string, number>, b: Record<string, number>): boolean {
  const keysA = Object.keys(a).sort();
  const keysB = Object.keys(b).sort();
  if (keysA.length !== keysB.length) {
    return false;
  }
  return keysA.every((key, i) => key === keysB[i] && Math.abs(a[key] - b[key]) < 1e-9);
}

const autoCurrencyIso = computed(() =>
  currencyIso(defaultDisplayCurrencyForLocale(currentLocale.value)),
);

const effectivePreviewRates = computed(() =>
  resolveEffectiveRates(
    {
      exchange_rates: configStore.exchangeRates ?? configStore.settings.exchange_rates ?? null,
      manual_exchange_rates: buildManualRatesPayload(draft.manual_exchange_rates),
      use_manual_exchange_rates: draft.use_manual_exchange_rates,
      usd_to_cny_rate: configStore.settings.usd_to_cny_rate,
    },
    configStore.exchangeRates,
  ),
);

const rateSourceBadge = computed(() => {
  if (draft.use_manual_exchange_rates) {
    return {
      label: t('settings.rateSourceManual'),
      tone: 'bg-accent-soft text-accent-text',
    };
  }
  if (effectivePreviewRates.value.is_fallback) {
    return {
      label: t('settings.rateSourceFallback'),
      tone: 'bg-amber-500/15 text-amber-700 dark:text-amber-300',
    };
  }
  return {
    label: t('settings.rateSourceLive'),
    tone: 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300',
  };
});

const rateSummaryPreview = computed(() => {
  const r = effectivePreviewRates.value.rates ?? {};
  const fmt = (iso: string, digits: number) => {
    const val = r[iso];
    return typeof val === 'number' && Number.isFinite(val) ? val.toFixed(digits) : '—';
  };
  return `1 USD = ${fmt('CNY', 2)} CNY · ${fmt('EUR', 2)} EUR · ${fmt('JPY', 1)} JPY`;
});

const ratesUpdatedAtText = computed(() => {
  const raw = effectivePreviewRates.value.updated_at;
  if (!raw) {
    return '';
  }
  const parsed = new Date(raw);
  const formatted = Number.isNaN(parsed.getTime()) ? raw : parsed.toLocaleString();
  return t('settings.ratesUpdatedAt', { time: formatted });
});

const hasUnsavedChanges = computed(() => {
  const saved = configStore.settings;
  const draftExportDir = draft.default_export_dir.trim() || null;
  const savedExportDir = (saved.default_export_dir ?? '').trim() || null;
  const draftProxy = draft.proxy_url.trim() || null;
  const savedProxy = (saved.proxy_url ?? '').trim() || null;
  const draftHfMirror = draft.hf_mirror_base.trim() || null;
  const savedHfMirror = (saved.hf_mirror_base ?? '').trim() || null;
  const draftGhMirror = draft.github_mirror_prefix.trim() || null;
  const savedGhMirror = (saved.github_mirror_prefix ?? '').trim() || null;
  const draftConcurrency = Math.max(1, Number(draft.cloud_concurrency) || 1);
  const draftDisplayCurrency = draft.display_currency || null;
  const savedDisplayCurrency = saved.display_currency ?? null;
  const draftUseManual = Boolean(draft.use_manual_exchange_rates);
  const savedUseManual = Boolean(saved.use_manual_exchange_rates);
  const draftManualPayload = buildManualRatesPayload(draft.manual_exchange_rates);
  const savedManualPayload = buildManualRatesPayload(buildManualRatesMap(saved));
  return (
    draft.default_target_language.trim() !== saved.default_target_language ||
    draftExportDir !== savedExportDir ||
    draftProxy !== savedProxy ||
    draftHfMirror !== savedHfMirror ||
    draftGhMirror !== savedGhMirror ||
    draft.default_export_format !== saved.default_export_format ||
    draftConcurrency !== saved.cloud_concurrency ||
    draftDisplayCurrency !== savedDisplayCurrency ||
    draftUseManual !== savedUseManual ||
    !ratesPayloadEqual(draftManualPayload, savedManualPayload) ||
    draft.minimize_to_tray_on_close !== saved.minimize_to_tray_on_close
  );
});

function hydrateDraftFromSettings(s: AppSettings): void {
  const normalizedAccent = normalizeHexColor(s.accent_color);
  draft.ui_language = s.ui_language;
  draft.default_target_language = s.default_target_language;
  draft.theme_mode = s.theme_mode;
  draft.accent_color = normalizedAccent;
  customHexInput.value = normalizedAccent;
  draft.default_export_dir = s.default_export_dir ?? '';
  draft.default_export_format = s.default_export_format;
  draft.cloud_concurrency = s.cloud_concurrency;
  draft.proxy_url = s.proxy_url ?? '';
  draft.hf_mirror_base = s.hf_mirror_base ?? '';
  draft.github_mirror_prefix = s.github_mirror_prefix ?? '';
  draft.display_currency = (s.display_currency ?? '') as '' | Currency;
  draft.use_manual_exchange_rates = Boolean(s.use_manual_exchange_rates);
  draft.manual_exchange_rates = buildManualRatesMap(s);
  draft.minimize_to_tray_on_close = s.minimize_to_tray_on_close;
}

watch(
  () => configStore.settings,
  (s) => {
    if (suppressWatchSync || saving.value || pendingFlush) {
      return;
    }
    hydrateDraftFromSettings(s);
  },
  { deep: true, immediate: true },
);

async function persistSettings(showToast = false): Promise<void> {
  if (showToast) {
    pendingToast = true;
  }
  if (activeSavePromise) {
    pendingFlush = true;
    return activeSavePromise;
  }

  const run = async (): Promise<void> => {
    saving.value = true;
    suppressWatchSync = true;
    appStore.clearError();
    try {
      do {
        pendingFlush = false;
        const wantToast = pendingToast;
        pendingToast = false;
        const manualPayload = buildManualRatesPayload(draft.manual_exchange_rates);
        await configStore.saveSettings({
          ...cloneData(configStore.settings),
          ui_language: draft.ui_language,
          default_target_language: draft.default_target_language.trim() || 'zh-CN',
          theme_mode: draft.theme_mode,
          accent_color: normalizeHexColor(draft.accent_color),
          default_export_dir: draft.default_export_dir.trim() || null,
          default_export_format: draft.default_export_format,
          cloud_concurrency: Math.max(1, draft.cloud_concurrency || 1),
          proxy_url: draft.proxy_url.trim() || null,
          hf_mirror_base: draft.hf_mirror_base.trim() || null,
          github_mirror_prefix: draft.github_mirror_prefix.trim() || null,
          display_currency: draft.display_currency || null,
          use_manual_exchange_rates: draft.use_manual_exchange_rates,
          manual_exchange_rates: manualPayload,
          exchange_rates:
            configStore.exchangeRates && !configStore.exchangeRates.is_fallback
              ? configStore.exchangeRates
              : (configStore.settings.exchange_rates ?? configStore.exchangeRates ?? null),
          usd_to_cny_rate:
            draft.use_manual_exchange_rates && manualPayload.CNY
              ? manualPayload.CNY
              : configStore.settings.usd_to_cny_rate,
          minimize_to_tray_on_close: draft.minimize_to_tray_on_close,
        });
        if (wantToast && !pendingFlush) {
          savedToast.value = true;
        }
      } while (pendingFlush);
    } catch (err) {
      appStore.setError(err);
    } finally {
      saving.value = false;
      suppressWatchSync = false;
      activeSavePromise = null;
    }
  };

  activeSavePromise = run();
  return activeSavePromise;
}

function onUiLanguageChange(event: Event): void {
  const next = (event.target as HTMLSelectElement).value;
  draft.ui_language = next;
  setUiLanguage(next);
  void persistSettings(false);
}

function selectThemeMode(mode: ThemeMode): void {
  draft.theme_mode = mode;
  applyTheme(mode, draft.accent_color);
  void persistSettings(false);
}

function selectAccentHex(hex: string): void {
  const normalized = normalizeHexColor(hex);
  draft.accent_color = normalized;
  customHexInput.value = normalized;
  applyTheme(draft.theme_mode, normalized);
  void persistSettings(false);
}

function onCustomHexInput(event: Event): void {
  const raw = (event.target as HTMLInputElement).value;
  customHexInput.value = raw;
  if (HEX_COLOR_RE.test(raw.trim())) {
    const normalized = normalizeHexColor(raw);
    draft.accent_color = normalized;
    applyTheme(draft.theme_mode, normalized);
    void persistSettings(false);
  }
}

function selectExportFormat(format: ExportFormat): void {
  draft.default_export_format = format;
}

function resetNetworkDraft(): void {
  draft.proxy_url = '';
  draft.hf_mirror_base = '';
  draft.github_mirror_prefix = '';
  networkTestResults.value = [];
  networkTestError.value = null;
}

async function runSettingsNetworkTest(): Promise<void> {
  if (testingNetwork.value) {
    return;
  }
  testingNetwork.value = true;
  networkTestError.value = null;
  networkTestResults.value = [];
  try {
    const res = await configStore.testNetworkConnectivity({
      proxy_url: draft.proxy_url.trim() || null,
      hf_mirror_base: draft.hf_mirror_base.trim() || null,
      github_mirror_prefix: draft.github_mirror_prefix.trim() || null,
      include_github: true,
    });
    networkTestResults.value = res.results;
  } catch (err) {
    networkTestError.value = String(err);
  } finally {
    testingNetwork.value = false;
  }
}

function stepConcurrency(delta: -1 | 1): void {
  const current = Math.max(1, Number(draft.cloud_concurrency) || 1);
  draft.cloud_concurrency = Math.min(16, Math.max(1, current + delta));
}

async function chooseExportDir(): Promise<void> {
  if (isMockRuntime()) {
    return;
  }
  try {
    const picked = await openFileDialog({ directory: true, multiple: false });
    if (typeof picked === 'string' && picked) {
      draft.default_export_dir = picked;
    }
  } catch (err) {
    appStore.setError(err);
  }
}

async function handleRefreshExchangeRates(): Promise<void> {
  rateRefreshNotice.value = null;
  appStore.clearError();
  try {
    const snap = await configStore.refreshExchangeRates();
    rateRefreshNotice.value = snap.is_fallback
      ? t('settings.ratesRefreshFallback')
      : t('settings.ratesRefreshed');
  } catch (err) {
    appStore.setError(err);
  }
}

function resetManualRates(): void {
  draft.use_manual_exchange_rates = false;
  for (const meta of MANUAL_RATE_CURRENCIES) {
    draft.manual_exchange_rates[meta.iso] = '';
  }
}

async function clearAllCache(): Promise<void> {
  if (clearingCache.value) {
    return;
  }
  clearingCache.value = true;
  appStore.clearError();
  try {
    await configStore.clearCache(null);
  } catch (err) {
    appStore.setError(err);
  } finally {
    clearingCache.value = false;
  }
}
</script>

<template>
  <div class="flex-1 min-h-0 flex flex-col overflow-hidden">
    <WorkspaceHeader :centered="true" :title="t('settings.title')">
      <template #actions>
        <span
          v-if="hasUnsavedChanges"
          data-testid="settings-unsaved-hint"
          class="inline-flex items-center px-2.5 py-0.5 rounded-full text-xs font-medium bg-amber-500/15 text-amber-700 dark:text-amber-300 shrink-0"
        >
          {{ t('settings.unsavedChanges') }}
        </span>
        <button
          type="button"
          data-testid="save-settings-btn"
          :disabled="saving"
          class="btn-accent inline-flex items-center gap-1.5 px-3.5 py-1.5 text-xs font-semibold shadow-clarity shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="persistSettings(true)"
        >
          <Save class="w-4 h-4" />
          <span>{{ t('settings.saveSettings') }}</span>
        </button>
      </template>
    </WorkspaceHeader>

    <div class="fluid-scroll flex-1 min-h-0 bg-app">
      <div class="stage-inner py-5 space-y-5">
        <ToastBanner
          data-testid="settings-saved-toast"
          :message="savedToast ? t('settings.savedToast') : null"
          tone="success"
          @close="savedToast = false"
        />

        <!-- Unit card 1: language & appearance -->
        <section class="clarity-card overflow-hidden">
          <div class="px-5 py-3.5 border-b border-border-soft flex items-center justify-between gap-3">
            <h2 class="text-sm font-semibold text-ink min-w-0 truncate">
              {{ t('settings.uiLanguage') }} · {{ t('settings.appearance') }}
            </h2>
            <span class="text-xs px-2 py-0.5 rounded-full bg-surface-muted text-ink-secondary shrink-0">
              {{ t('settings.instantBadge') }}
            </span>
          </div>

          <div class="divide-y divide-border-soft">
            <div class="px-5 py-3.5 flex flex-col sm:flex-row sm:items-center sm:justify-between gap-4 sm:gap-6">
              <div class="min-w-0 max-w-[65ch]">
                <div class="text-sm font-medium text-ink">{{ t('settings.uiLanguage') }}</div>
                <div class="text-xs text-ink-muted mt-0.5 truncate">{{ uiLanguageSummary }}</div>
              </div>
              <div class="sm:w-[300px] shrink-0">
                <select
                  :value="draft.ui_language"
                  data-testid="settings-ui-language"
                  :aria-label="t('settings.uiLanguage')"
                  class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @change="onUiLanguageChange"
                >
                  <option value="system">{{ t('settings.uiLanguageOptions.system') }}</option>
                  <option v-for="loc in SUPPORTED_UI_LOCALES" :key="loc" :value="loc">
                    {{ t(`settings.uiLanguageOptions.${loc}`) }}
                  </option>
                </select>
              </div>
            </div>

            <div class="px-5 py-3.5 flex flex-col sm:flex-row sm:items-center sm:justify-between gap-4 sm:gap-6">
              <div class="min-w-0 max-w-[65ch]">
                <div class="text-sm font-medium text-ink">{{ t('settings.defaultTargetLanguage') }}</div>
                <div class="text-xs text-ink-muted mt-0.5 truncate">
                  {{ t('languages.customPlaceholder') }}
                </div>
              </div>
              <div class="sm:w-[300px] shrink-0">
                <TargetLanguageSelector
                  v-model="draft.default_target_language"
                  select-test-id="settings-target-language"
                  custom-input-test-id="settings-custom-target-language"
                />
              </div>
            </div>

            <div class="px-5 py-3.5 flex flex-col sm:flex-row sm:items-center sm:justify-between gap-4 sm:gap-6">
              <div class="min-w-0 max-w-[65ch]">
                <div class="text-sm font-medium text-ink">{{ t('settings.appearance') }}</div>
                <div class="text-xs text-ink-muted mt-0.5 truncate">{{ themeModesSummary }}</div>
              </div>
              <div class="sm:w-[300px] shrink-0 flex sm:justify-end">
                <SegmentedControl
                  :model-value="draft.theme_mode"
                  :options="themeModeOptions"
                  :aria-label="t('settings.appearance')"
                  class="border border-hairline"
                  @update:model-value="(id) => selectThemeMode(id as ThemeMode)"
                />
              </div>
            </div>

            <div class="px-5 py-3.5 flex flex-col sm:flex-row sm:items-center sm:justify-between gap-4 sm:gap-6">
              <div class="min-w-0 max-w-[65ch]">
                <div class="text-sm font-medium text-ink">{{ t('settings.accentColor') }}</div>
                <div class="flex flex-wrap items-center gap-2 mt-2">
                  <span
                    class="text-xs px-2 py-0.5 rounded-full tabular-nums"
                    :class="
                      wcagBadges.btnOk
                        ? 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300'
                        : 'bg-amber-500/15 text-amber-700 dark:text-amber-300'
                    "
                  >
                    {{ t('settings.wcagBtnBadge') }} {{ wcagBadges.btnRatio.toFixed(2) }}:1
                  </span>
                  <span
                    class="text-xs px-2 py-0.5 rounded-full tabular-nums"
                    :class="
                      wcagBadges.textOk
                        ? 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300'
                        : 'bg-amber-500/15 text-amber-700 dark:text-amber-300'
                    "
                  >
                    {{ t('settings.wcagTextBadge') }} {{ wcagBadges.textRatio.toFixed(2) }}:1 (AA)
                  </span>
                </div>
              </div>
              <div class="sm:w-[300px] shrink-0 flex flex-wrap items-center sm:justify-end gap-2">
                <button
                  v-for="preset in ACCENT_PRESETS"
                  :key="preset.id"
                  type="button"
                  :data-testid="`accent-preset-${preset.id}`"
                  :aria-label="t(preset.nameKey)"
                  :title="t(preset.nameKey)"
                  class="w-7 h-7 rounded-full flex items-center justify-center border-2 hover:scale-105 shrink-0 interactive-press-sm"
                  :style="{
                    backgroundColor: preset.hex,
                    borderColor:
                      draft.accent_color === preset.hex ? 'var(--text-primary)' : 'transparent',
                  }"
                  @click="selectAccentHex(preset.hex)"
                >
                  <Transition name="badge-pop">
                    <Check
                      v-if="draft.accent_color === preset.hex"
                      class="w-4 h-4"
                      style="color: var(--accent-fg)"
                    />
                  </Transition>
                </button>

                <label
                  class="relative w-7 h-7 rounded-full border border-hairline cursor-pointer shrink-0 overflow-hidden shadow-tab focus-within:ring-2 focus-within:ring-[var(--accent)] ml-1"
                  :style="{ backgroundColor: draft.accent_color }"
                  :title="t('settings.customAccentHex')"
                >
                  <input
                    data-testid="accent-color-picker"
                    type="color"
                    :value="draft.accent_color"
                    :aria-label="t('settings.customAccentHex')"
                    class="absolute inset-0 w-full h-full opacity-0 cursor-pointer"
                    @input="selectAccentHex(($event.target as HTMLInputElement).value)"
                  />
                </label>
                <!-- ui-gate-allow: hex-uppercase -->
                <input :value="customHexInput" data-testid="accent-custom-hex" type="text" maxlength="7" :aria-label="t('settings.customAccentHex')" placeholder="#007AFF" class="w-24 rounded-[10px] border border-hairline bg-input-bg px-2.5 py-1.5 text-xs font-mono text-ink uppercase focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]" @input="onCustomHexInput" />
              </div>
            </div>
          </div>
        </section>

        <!-- Unit card 2: export & concurrency -->
        <section class="clarity-card overflow-hidden">
          <div class="px-5 py-3.5 border-b border-border-soft flex items-center justify-between gap-3">
            <h2 class="text-sm font-semibold text-ink min-w-0 truncate">{{ t('settings.exportSection') }}</h2>
            <span class="text-xs px-2 py-0.5 rounded-full bg-surface-muted text-ink-secondary shrink-0">
              {{ t('settings.manualSaveBadge') }}
            </span>
          </div>

          <div class="divide-y divide-border-soft">
            <div class="px-5 py-3.5 flex flex-col sm:flex-row sm:items-center sm:justify-between gap-4 sm:gap-6">
              <div class="min-w-0 max-w-[65ch]">
                <div class="text-sm font-medium text-ink">{{ t('settings.defaultExportDir') }}</div>
                <div class="text-xs text-ink-muted mt-0.5 truncate">{{ t('settings.chooseDir') }}</div>
              </div>
              <div class="sm:w-[300px] shrink-0 flex items-center gap-2">
                <input
                  v-model="draft.default_export_dir"
                  type="text"
                  :aria-label="t('settings.defaultExportDir')"
                  class="flex-1 min-w-0 rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                />
                <button
                  v-if="!isMockRuntime()"
                  type="button"
                  class="inline-flex items-center gap-1 px-3 py-2 rounded-[10px] border border-hairline bg-surface-muted text-xs text-ink hover:bg-hover-bg shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="chooseExportDir"
                >
                  <FolderOpen class="w-3.5 h-3.5" />
                  <span>{{ t('settings.chooseDir') }}</span>
                </button>
              </div>
            </div>

            <div class="px-5 py-3.5 flex flex-col sm:flex-row sm:items-center sm:justify-between gap-4 sm:gap-6">
              <div class="min-w-0 max-w-[65ch]">
                <div class="text-sm font-medium text-ink">{{ t('settings.defaultExportFormat') }}</div>
                <div class="text-xs text-ink-muted mt-0.5 truncate">{{ t('styleExport.selectFormatTitle') }}</div>
              </div>
              <div class="sm:w-[300px] shrink-0 flex sm:justify-end">
                <div
                  role="radiogroup"
                  :aria-label="t('settings.defaultExportFormat')"
                  class="inline-flex gap-1 p-1 rounded-[12px] bg-surface-muted border border-hairline"
                >
                  <button
                    v-for="fmt in (['ass', 'srt'] as ExportFormat[])"
                    :key="fmt"
                    type="button"
                    role="radio"
                    :aria-checked="draft.default_export_format === fmt"
                    :data-testid="`settings-default-export-format-${fmt}`"
                    class="px-4 py-1 rounded-[9px] text-xs font-medium tabular-nums transition-[background-color,color,box-shadow] duration-fast ease-out-expo focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                    :class="
                      draft.default_export_format === fmt
                        ? 'bg-surface text-ink shadow-tab'
                        : 'text-ink-secondary hover:text-ink'
                    "
                    @click="selectExportFormat(fmt)"
                  >
                    .{{ fmt.toUpperCase() }}
                  </button>
                </div>
              </div>
            </div>

            <div class="px-5 py-3.5 flex flex-col sm:flex-row sm:items-center sm:justify-between gap-4 sm:gap-6">
              <div class="min-w-0 max-w-[65ch]">
                <div class="text-sm font-medium text-ink">{{ t('settings.cloudConcurrency') }}</div>
                <div class="text-xs text-ink-muted mt-0.5 truncate">
                  {{ t('settings.decreaseConcurrency') }} / {{ t('settings.increaseConcurrency') }}
                </div>
              </div>
              <div class="sm:w-[300px] shrink-0 flex sm:justify-end">
                <div class="inline-flex items-center h-9 rounded-[10px] border border-hairline bg-input-bg overflow-hidden">
                  <button
                    type="button"
                    data-testid="settings-decrease-concurrency"
                    :aria-label="t('settings.decreaseConcurrency')"
                    :disabled="draft.cloud_concurrency <= 1"
                    class="w-9 h-full flex items-center justify-center text-ink-secondary hover:bg-hover-bg disabled:opacity-35 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] interactive-press-sm"
                    @click="stepConcurrency(-1)"
                  >
                    <Minus class="w-3.5 h-3.5" />
                  </button>
                  <NumericTick
                    data-testid="settings-concurrency-value"
                    :value="concurrencyValueText"
                    class="w-10 text-center text-sm font-semibold tabular-nums text-ink border-x border-border-soft leading-[34px]"
                  />
                  <button
                    type="button"
                    data-testid="settings-increase-concurrency"
                    :aria-label="t('settings.increaseConcurrency')"
                    :disabled="draft.cloud_concurrency >= 16"
                    class="w-9 h-full flex items-center justify-center text-ink-secondary hover:bg-hover-bg disabled:opacity-35 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] interactive-press-sm"
                    @click="stepConcurrency(1)"
                  >
                    <Plus class="w-3.5 h-3.5" />
                  </button>
                </div>
              </div>
            </div>

            <div class="px-5 py-3.5 flex flex-col sm:flex-row sm:items-center sm:justify-between gap-4 sm:gap-6">
              <div class="min-w-0 max-w-[65ch]">
                <div class="text-sm font-medium text-ink">{{ t('settings.traySection') }}</div>
                <div class="text-xs text-ink-muted mt-0.5">{{ t('settings.minimizeToTray') }}</div>
              </div>
              <div class="sm:w-[300px] shrink-0 flex sm:justify-end">
                <label class="inline-flex items-center gap-2.5 cursor-pointer text-xs text-ink">
                  <span class="clarity-switch">
                    <input
                      v-model="draft.minimize_to_tray_on_close"
                      type="checkbox"
                      :aria-label="t('settings.minimizeToTray')"
                    />
                    <span class="clarity-switch-track" aria-hidden="true" />
                  </span>
                  <span>{{ t('settings.minimizeToTray') }}</span>
                </label>
              </div>
            </div>
          </div>
        </section>

        <!-- Unit card 3: currency & exchange rates -->
        <section data-testid="settings-currency-section" class="clarity-card overflow-hidden">
          <div class="px-5 py-3.5 border-b border-border-soft flex items-center justify-between gap-3">
            <h2 class="text-sm font-semibold text-ink min-w-0 truncate">{{ t('settings.currencySection') }}</h2>
            <span class="text-xs px-2 py-0.5 rounded-full bg-surface-muted text-ink-secondary shrink-0">
              {{ t('settings.manualSaveBadge') }}
            </span>
          </div>

          <div class="divide-y divide-border-soft">
            <div class="px-5 py-3.5 flex flex-col sm:flex-row sm:items-center sm:justify-between gap-4 sm:gap-6">
              <div class="min-w-0 max-w-[65ch]">
                <div class="text-sm font-medium text-ink">{{ t('settings.displayCurrency') }}</div>
                <div class="text-xs text-ink-muted mt-0.5">{{ t('settings.displayCurrencyHint') }}</div>
              </div>
              <div class="sm:w-[300px] shrink-0">
                <select
                  v-model="draft.display_currency"
                  data-testid="settings-display-currency"
                  :aria-label="t('settings.displayCurrency')"
                  class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                >
                  <option value="">
                    {{ t('settings.displayCurrencyAuto', { currency: autoCurrencyIso }) }}
                  </option>
                  <option v-for="curr in ALL_CURRENCIES" :key="curr.code" :value="curr.code">
                    {{ curr.iso }} ({{ curr.symbol }}) · {{ t(`currency.names.${curr.code}`) }}
                  </option>
                </select>
              </div>
            </div>

            <div class="px-5 py-3.5 flex flex-col sm:flex-row sm:items-center sm:justify-between gap-4 sm:gap-6">
              <div class="min-w-0 max-w-[65ch] space-y-1">
                <div class="flex flex-wrap items-center gap-2">
                  <span class="text-sm font-medium text-ink">{{ t('settings.exchangeRatesLabel') }}</span>
                  <span
                    data-testid="settings-rate-source-badge"
                    class="text-xs px-2 py-0.5 rounded-full font-medium shrink-0"
                    :class="rateSourceBadge.tone"
                  >
                    {{ rateSourceBadge.label }}
                  </span>
                </div>
                <div class="text-xs text-ink-secondary tabular-nums">{{ rateSummaryPreview }}</div>
                <div class="text-xs text-ink-muted">
                  <span>{{ t('settings.exchangeRatesHint') }}</span>
                  <span v-if="ratesUpdatedAtText"> · {{ ratesUpdatedAtText }}</span>
                </div>
                <p
                  v-if="rateRefreshNotice"
                  data-testid="settings-rate-refresh-notice"
                  class="text-xs text-accent-text"
                >
                  {{ rateRefreshNotice }}
                </p>
              </div>
              <div class="sm:w-[300px] shrink-0 flex sm:justify-end">
                <button
                  type="button"
                  data-testid="settings-refresh-rates-btn"
                  :disabled="configStore.loadingExchangeRates"
                  class="inline-flex items-center gap-1.5 px-3 py-2 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:bg-hover-bg disabled:opacity-50 shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] interactive-press-sm"
                  @click="handleRefreshExchangeRates"
                >
                  <Loader2 v-if="configStore.loadingExchangeRates" class="w-3.5 h-3.5 animate-spin" />
                  <RefreshCw v-else class="w-3.5 h-3.5" />
                  <span>
                    {{
                      configStore.loadingExchangeRates
                        ? t('settings.refreshingRates')
                        : t('settings.refreshRates')
                    }}
                  </span>
                </button>
              </div>
            </div>

            <div class="px-5 py-3.5 space-y-3">
              <div class="flex flex-col sm:flex-row sm:items-center sm:justify-between gap-4 sm:gap-6">
                <div class="min-w-0 max-w-[65ch]">
                  <div class="text-sm font-medium text-ink">{{ t('settings.manualRatesToggle') }}</div>
                  <div class="text-xs text-ink-muted mt-0.5">{{ t('settings.manualRatesHint') }}</div>
                </div>
                <div class="sm:w-[300px] shrink-0 flex sm:justify-end">
                  <label class="inline-flex items-center gap-2.5 cursor-pointer text-xs text-ink">
                    <span class="clarity-switch">
                      <input
                        v-model="draft.use_manual_exchange_rates"
                        data-testid="settings-manual-rates-toggle"
                        type="checkbox"
                        :aria-label="t('settings.manualRatesToggle')"
                      />
                      <span class="clarity-switch-track" aria-hidden="true" />
                    </span>
                    <span>{{ t('settings.manualRatesToggle') }}</span>
                  </label>
                </div>
              </div>

              <AccordionPanel :open="draft.use_manual_exchange_rates">
                <div
                  data-testid="settings-manual-rates-panel"
                  class="pt-3 border-t border-border-soft space-y-3"
                >
                  <div class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-3">
                    <label
                      v-for="curr in MANUAL_RATE_CURRENCIES"
                      :key="curr.iso"
                      class="flex items-center justify-between gap-2 rounded-[10px] border border-hairline bg-surface-muted/40 px-3 py-2"
                    >
                      <div class="min-w-0">
                        <div class="text-xs font-medium text-ink">
                          {{ curr.iso }} ({{ curr.symbol }})
                        </div>
                        <div class="text-xs text-ink-muted truncate">
                          {{ t('settings.manualRateFormula', { currency: curr.iso }) }}
                        </div>
                      </div>
                      <input
                        v-model="draft.manual_exchange_rates[curr.iso]"
                        :data-testid="`settings-manual-rate-${curr.iso}`"
                        type="text"
                        inputmode="decimal"
                        :placeholder="
                          effectivePreviewRates.rates?.[curr.iso]
                            ? String(effectivePreviewRates.rates[curr.iso])
                            : ''
                        "
                        :aria-label="`${curr.iso} ${t('settings.exchangeRatesLabel')}`"
                        class="w-24 rounded-[8px] border border-hairline bg-input-bg px-2.5 py-1.5 text-xs tabular-nums text-right text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                      />
                    </label>
                  </div>

                  <div class="flex justify-end">
                    <button
                      type="button"
                      data-testid="settings-reset-manual-rates-btn"
                      class="px-3 py-1.5 rounded-[8px] border border-hairline text-xs font-medium text-ink-secondary hover:bg-hover-bg hover:text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                      @click="resetManualRates"
                    >
                      {{ t('settings.resetManualRates') }}
                    </button>
                  </div>
                </div>
              </AccordionPanel>
            </div>
          </div>
        </section>

        <!-- Unit card 3b: network & download channels -->
        <section data-testid="settings-network-section" class="clarity-card overflow-hidden">
          <div class="px-5 py-3.5 border-b border-border-soft flex items-center justify-between gap-3">
            <h2 class="text-sm font-semibold text-ink min-w-0 truncate">{{ t('settings.networkSection') }}</h2>
            <span class="text-xs px-2 py-0.5 rounded-full bg-surface-muted text-ink-secondary shrink-0">
              {{ t('settings.manualSaveBadge') }}
            </span>
          </div>

          <div class="divide-y divide-border-soft">
            <div class="px-5 py-3.5 flex flex-col sm:flex-row sm:items-center sm:justify-between gap-4 sm:gap-6">
              <div class="min-w-0 max-w-[65ch]">
                <div class="text-sm font-medium text-ink">{{ t('models.proxyUrl') }}</div>
                <div class="text-xs text-ink-muted mt-0.5">{{ t('settings.networkHint') }}</div>
              </div>
              <div class="sm:w-[300px] shrink-0">
                <input
                  v-model="draft.proxy_url"
                  data-testid="settings-proxy-url-input"
                  type="text"
                  placeholder="http://127.0.0.1:7890"
                  :aria-label="t('models.proxyUrl')"
                  class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-xs text-ink font-mono focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                />
              </div>
            </div>

            <div class="px-5 py-3.5 flex flex-col sm:flex-row sm:items-center sm:justify-between gap-4 sm:gap-6">
              <div class="min-w-0 max-w-[65ch] flex items-center gap-2 flex-wrap">
                <span class="text-sm font-medium text-ink">{{ t('models.hfMirror') }}</span>
                <button
                  type="button"
                  data-testid="settings-fill-hf-mirror"
                  class="text-xs font-medium text-accent-text hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] rounded"
                  @click="draft.hf_mirror_base = 'https://hf-mirror.com'"
                >
                  {{ t('models.downloadChannel.fillHfMirror') }}
                </button>
              </div>
              <div class="sm:w-[300px] shrink-0">
                <input
                  v-model="draft.hf_mirror_base"
                  data-testid="settings-hf-mirror-input"
                  type="text"
                  placeholder="https://hf-mirror.com"
                  :aria-label="t('models.hfMirror')"
                  class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-xs text-ink font-mono focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                />
              </div>
            </div>

            <div class="px-5 py-3.5 flex flex-col sm:flex-row sm:items-center sm:justify-between gap-4 sm:gap-6">
              <div class="min-w-0 max-w-[65ch] flex items-center gap-2 flex-wrap">
                <span class="text-sm font-medium text-ink">{{ t('models.githubMirror') }}</span>
                <button
                  type="button"
                  data-testid="settings-fill-gh-mirror"
                  class="text-xs font-medium text-accent-text hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] rounded"
                  @click="draft.github_mirror_prefix = 'https://ghfast.top/'"
                >
                  {{ t('models.downloadChannel.fillGhMirror') }}
                </button>
              </div>
              <div class="sm:w-[300px] shrink-0">
                <input
                  v-model="draft.github_mirror_prefix"
                  data-testid="settings-gh-mirror-input"
                  type="text"
                  placeholder="https://ghfast.top/"
                  :aria-label="t('models.githubMirror')"
                  class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-xs text-ink font-mono focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                />
              </div>
            </div>

            <div class="px-5 py-3.5 space-y-2.5">
              <div class="flex flex-wrap items-center justify-between gap-2">
                <span class="text-xs text-ink-muted">{{ t('models.downloadChannel.testHint') }}</span>
                <div class="flex items-center gap-2">
                  <button
                    type="button"
                    data-testid="settings-reset-network-btn"
                    class="px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink-secondary hover:text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                    @click="resetNetworkDraft"
                  >
                    {{ t('models.downloadChannel.resetDirect') }}
                  </button>
                  <button
                    type="button"
                    data-testid="settings-test-network-btn"
                    :disabled="testingNetwork"
                    class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-[8px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                    @click="runSettingsNetworkTest"
                  >
                    <Loader2 v-if="testingNetwork" class="w-3.5 h-3.5 animate-spin" />
                    <span>{{ testingNetwork ? t('models.downloadChannel.testingBtn') : t('models.downloadChannel.testBtn') }}</span>
                  </button>
                </div>
              </div>

              <div
                v-if="networkTestResults.length > 0 || networkTestError"
                data-testid="settings-network-test-results"
                class="rounded-[10px] border border-hairline bg-surface-muted px-3 py-2.5 space-y-1.5 text-xs"
              >
                <p v-if="networkTestError" class="text-rose-700 dark:text-rose-300">{{ networkTestError }}</p>
                <div
                  v-for="item in networkTestResults"
                  :key="item.target"
                  class="flex flex-wrap items-center justify-between gap-2"
                  :class="item.reachable ? 'text-emerald-700 dark:text-emerald-300' : 'text-rose-700 dark:text-rose-300'"
                >
                  <span class="inline-flex items-center gap-1.5">
                    <span
                      class="w-2 h-2 rounded-full shrink-0"
                      :class="item.reachable ? 'bg-emerald-500' : 'bg-rose-500'"
                      aria-hidden="true"
                    />
                    <span>{{ item.target === 'huggingface' ? 'Hugging Face' : 'GitHub' }} ({{ item.host }})</span>
                  </span>
                  <span class="tabular-nums">
                    {{
                      item.reachable
                        ? t('models.downloadChannel.reachableMs', { ms: item.latency_ms ?? 0 })
                        : item.error || t('models.downloadChannel.unreachable')
                    }}
                  </span>
                </div>
              </div>
            </div>
          </div>
        </section>

        <!-- Unit card 4: task cache -->
        <section class="clarity-card overflow-hidden">
          <div class="px-5 py-3.5 border-b border-border-soft flex items-center justify-between gap-3">
            <h2 class="text-sm font-semibold text-ink min-w-0 truncate">{{ t('settings.cacheSection') }}</h2>
            <span class="text-xs px-2 py-0.5 rounded-full bg-surface-muted text-ink-secondary shrink-0">
              {{ t('settings.instantBadge') }}
            </span>
          </div>

          <div class="px-5 py-4 flex flex-wrap items-center justify-between gap-6 bg-rose-50 dark:bg-rose-500/10">
            <div class="flex items-start gap-3 min-w-0">
              <HardDrive class="w-5 h-5 mt-0.5 shrink-0 text-rose-600 dark:text-rose-300" />
              <div class="min-w-0 space-y-1">
                <p v-if="configStore.cacheStats" class="text-sm font-medium tabular-nums text-rose-700 dark:text-rose-300">
                  {{ t('settings.cacheSize') }}:
                  <strong class="font-semibold">{{ formatBytes(configStore.cacheStats.total_bytes) }}</strong>
                  · {{ t('settings.cacheTaskCount', { count: configStore.cacheStats.task_count }) }}
                </p>
                <p v-else class="text-sm font-medium text-rose-700 dark:text-rose-300">
                  {{ t('settings.cacheSection') }}
                </p>
                <p v-if="configStore.cacheStats" class="text-xs font-mono text-rose-700/80 dark:text-rose-300/80 truncate">
                  {{ configStore.cacheStats.cache_dir }}
                </p>
              </div>
            </div>

            <button
              type="button"
              data-testid="clear-cache-btn"
              :disabled="clearingCache"
              class="inline-flex items-center gap-1.5 px-3.5 py-2 rounded-[10px] border border-rose-300 dark:border-rose-500/40 text-xs font-medium text-rose-700 dark:text-rose-300 hover:bg-rose-500/10 disabled:opacity-50 shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="clearAllCache"
            >
              <Trash2 class="w-3.5 h-3.5" />
              <span>{{ t('settings.clearAllCache') }}</span>
            </button>
          </div>
        </section>
      </div>
    </div>
  </div>
</template>
