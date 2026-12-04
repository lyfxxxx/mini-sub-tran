<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue';
import { open as openFileDialog } from '@tauri-apps/plugin-dialog';
import { Check, FolderOpen, HardDrive, Save, Trash2 } from 'lucide-vue-next';
import { isMockRuntime } from '@/api/client';
import type { AppSettings, ExportFormat, ThemeMode } from '@/bindings';
import TargetLanguageSelector from '@/components/TargetLanguageSelector.vue';
import ToastBanner from '@/components/ToastBanner.vue';
import WorkspaceHeader from '@/components/WorkspaceHeader.vue';
import { SUPPORTED_UI_LOCALES, useI18n } from '@/composables/useI18n';
import { ACCENT_PRESETS, normalizeHexColor, useTheme } from '@/composables/useTheme';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import { formatBytes } from '@/utils/format';
import { cloneData } from '@/utils/workflow';

const HEX_COLOR_RE = /^#?(?:[0-9a-fA-F]{3}|[0-9a-fA-F]{6})$/;

const { t, setUiLanguage } = useI18n();
const { applyTheme } = useTheme();
const appStore = useAppStore();
const configStore = useConfigStore();

const draft = reactive({
  ui_language: configStore.settings.ui_language,
  default_target_language: configStore.settings.default_target_language,
  theme_mode: configStore.settings.theme_mode as ThemeMode,
  accent_color: normalizeHexColor(configStore.settings.accent_color),
  default_export_dir: configStore.settings.default_export_dir ?? '',
  default_export_format: configStore.settings.default_export_format as ExportFormat,
  cloud_concurrency: configStore.settings.cloud_concurrency,
  usd_to_cny_rate:
    configStore.settings.usd_to_cny_rate !== null
      ? String(configStore.settings.usd_to_cny_rate)
      : '',
  minimize_to_tray_on_close: configStore.settings.minimize_to_tray_on_close,
});

const customHexInput = ref(normalizeHexColor(configStore.settings.accent_color));
const saving = ref(false);
const clearingCache = ref(false);
const savedToast = ref(false);
let activeSavePromise: Promise<void> | null = null;
let pendingFlush = false;
let pendingToast = false;
let suppressWatchSync = false;

function normalizeUsdRate(raw: string): number | null {
  const parsed = raw.trim() ? Number.parseFloat(raw) : null;
  return parsed !== null && Number.isFinite(parsed) && parsed > 0 ? parsed : null;
}

const hasUnsavedChanges = computed(() => {
  const saved = configStore.settings;
  const draftExportDir = draft.default_export_dir.trim() || null;
  const savedExportDir = (saved.default_export_dir ?? '').trim() || null;
  const draftConcurrency = Math.max(1, Number(draft.cloud_concurrency) || 1);
  const draftRate = normalizeUsdRate(draft.usd_to_cny_rate);
  return (
    draft.default_target_language.trim() !== saved.default_target_language ||
    draftExportDir !== savedExportDir ||
    draft.default_export_format !== saved.default_export_format ||
    draftConcurrency !== saved.cloud_concurrency ||
    draftRate !== saved.usd_to_cny_rate ||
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
  draft.usd_to_cny_rate = s.usd_to_cny_rate !== null ? String(s.usd_to_cny_rate) : '';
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
        await configStore.saveSettings({
          ...cloneData(configStore.settings),
          ui_language: draft.ui_language,
          default_target_language: draft.default_target_language.trim() || 'zh-CN',
          theme_mode: draft.theme_mode,
          accent_color: normalizeHexColor(draft.accent_color),
          default_export_dir: draft.default_export_dir.trim() || null,
          default_export_format: draft.default_export_format,
          cloud_concurrency: Math.max(1, draft.cloud_concurrency || 1),
          usd_to_cny_rate: normalizeUsdRate(draft.usd_to_cny_rate),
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
  <div>
    <WorkspaceHeader :title="t('settings.title')" :subtitle="t('settings.subtitle')">
      <template #meta>
        <span
          v-if="hasUnsavedChanges"
          data-testid="settings-unsaved-hint"
          class="inline-flex items-center px-2.5 py-0.5 rounded-full text-xs font-medium bg-amber-500/15 text-amber-700 dark:text-amber-300 shrink-0"
        >
          {{ t('settings.unsavedChanges') }}
        </span>
      </template>

      <template #actions>
        <button
          type="button"
          data-testid="save-settings-btn"
          :disabled="saving"
          class="btn-accent inline-flex items-center gap-1.5 px-3.5 py-1.5 text-xs font-semibold shadow-clarity"
          @click="persistSettings(true)"
        >
          <Save class="w-4 h-4" />
          <span>{{ t('settings.saveSettings') }}</span>
        </button>
      </template>
    </WorkspaceHeader>

    <div class="max-w-5xl mx-auto p-6 space-y-5">
      <ToastBanner
        data-testid="settings-saved-toast"
        :message="savedToast ? t('settings.savedToast') : null"
        tone="success"
        @close="savedToast = false"
      />

      <!-- Language & Default Target Language -->
      <section class="clarity-card p-5 space-y-4">
        <div class="grid grid-cols-1 sm:grid-cols-2 gap-4">
          <label class="block space-y-1.5">
            <span class="text-xs font-medium text-ink-secondary">{{ t('settings.uiLanguage') }}</span>
            <select
              :value="draft.ui_language"
              data-testid="settings-ui-language"
              class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @change="onUiLanguageChange"
            >
              <option value="system">{{ t('settings.uiLanguageOptions.system') }}</option>
              <option v-for="loc in SUPPORTED_UI_LOCALES" :key="loc" :value="loc">
                {{ t(`settings.uiLanguageOptions.${loc}`) }}
              </option>
            </select>
          </label>

          <div class="space-y-1.5">
            <span class="block text-xs font-medium text-ink-secondary">
              {{ t('settings.defaultTargetLanguage') }}
            </span>
            <TargetLanguageSelector
              v-model="draft.default_target_language"
              select-test-id="settings-target-language"
              custom-input-test-id="settings-custom-target-language"
            />
          </div>
        </div>
      </section>

      <!-- Appearance & Accent Color -->
      <section class="clarity-card p-5 space-y-4">
        <div class="space-y-2">
          <span class="block text-xs font-medium text-ink-secondary">{{ t('settings.appearance') }}</span>
          <div
            role="tablist"
            :aria-label="t('settings.appearance')"
            class="inline-flex gap-1 p-1 rounded-[12px] bg-surface-muted border border-hairline"
          >
            <button
              v-for="mode in (['system', 'light', 'dark'] as ThemeMode[])"
              :key="mode"
              type="button"
              role="tab"
              :aria-selected="draft.theme_mode === mode"
              :data-testid="`theme-mode-${mode}`"
              class="px-3.5 py-1.5 rounded-[9px] text-xs font-medium transition-colors"
              :class="
                draft.theme_mode === mode
                  ? 'bg-surface text-ink shadow-tab'
                  : 'text-ink-secondary hover:text-ink'
              "
              @click="selectThemeMode(mode)"
            >
              {{ t(`settings.themeModes.${mode}`) }}
            </button>
          </div>
        </div>

        <div class="space-y-2.5 pt-2 border-t border-hairline">
          <span class="block text-xs font-medium text-ink-secondary">{{ t('settings.accentColor') }}</span>
          <div class="flex flex-wrap items-center gap-3">
            <button
              v-for="preset in ACCENT_PRESETS"
              :key="preset.id"
              type="button"
              :data-testid="`accent-preset-${preset.id}`"
              :aria-label="t(preset.nameKey)"
              :title="t(preset.nameKey)"
              class="w-8 h-8 rounded-full flex items-center justify-center border-2 transition-transform hover:scale-105"
              :style="{
                backgroundColor: preset.hex,
                borderColor:
                  draft.accent_color === preset.hex ? 'var(--text-primary)' : 'transparent',
              }"
              @click="selectAccentHex(preset.hex)"
            >
              <Check
                v-if="draft.accent_color === preset.hex"
                class="w-4 h-4"
                style="color: var(--accent-fg)"
              />
            </button>

            <div class="flex items-center gap-2 ml-2">
              <label
                class="relative w-8 h-8 rounded-full border border-hairline cursor-pointer shrink-0 overflow-hidden shadow-tab focus-within:ring-2 focus-within:ring-[var(--accent)]"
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
              <label class="flex items-center gap-1.5 text-xs text-ink-secondary">
                <span>{{ t('settings.customAccentHex') }}</span>
                <!-- ui-gate-allow: hex-uppercase -->
                <input :value="customHexInput" data-testid="accent-custom-hex" type="text" maxlength="7" placeholder="#007AFF" class="w-24 rounded-[10px] border border-hairline bg-input-bg px-2.5 py-1.5 text-xs font-mono text-ink uppercase focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]" @input="onCustomHexInput" />
              </label>
            </div>
          </div>
        </div>
      </section>

      <!-- Export, Concurrency & Tray -->
      <section class="clarity-card p-5 space-y-4">
        <h2 class="text-sm font-semibold text-ink">{{ t('settings.exportSection') }}</h2>

        <div class="grid grid-cols-1 sm:grid-cols-2 gap-4">
          <div class="space-y-1.5">
            <span class="block text-xs font-medium text-ink-secondary">
              {{ t('settings.defaultExportDir') }}
            </span>
            <div class="flex items-center gap-2">
              <input
                v-model="draft.default_export_dir"
                type="text"
                class="flex-1 rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              />
              <button
                v-if="!isMockRuntime()"
                type="button"
                class="inline-flex items-center gap-1 px-3 py-2 rounded-[10px] border border-hairline bg-surface-muted text-xs text-ink hover:bg-hover-bg"
                @click="chooseExportDir"
              >
                <FolderOpen class="w-3.5 h-3.5" />
                <span>{{ t('settings.chooseDir') }}</span>
              </button>
            </div>
          </div>

          <label class="block space-y-1.5">
            <span class="text-xs font-medium text-ink-secondary">
              {{ t('settings.defaultExportFormat') }}
            </span>
            <select
              v-model="draft.default_export_format"
              data-testid="settings-default-export-format"
              class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            >
              <option value="ass">.ASS</option>
              <option value="srt">.SRT</option>
            </select>
          </label>

          <label class="block space-y-1.5">
            <span class="text-xs font-medium text-ink-secondary">
              {{ t('settings.cloudConcurrency') }}
            </span>
            <input
              v-model.number="draft.cloud_concurrency"
              type="number"
              min="1"
              max="16"
              class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm tabular-nums text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            />
          </label>

          <label class="block space-y-1.5">
            <span class="text-xs font-medium text-ink-secondary">
              {{ t('settings.usdToCnyRate') }}
            </span>
            <input
              v-model="draft.usd_to_cny_rate"
              type="text"
              placeholder="7.2"
              class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm tabular-nums text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            />
          </label>
        </div>

        <label class="flex items-center gap-2.5 pt-2 border-t border-hairline text-xs text-ink cursor-pointer">
          <input
            v-model="draft.minimize_to_tray_on_close"
            type="checkbox"
            class="rounded accent-[var(--accent)]"
          />
          <span>{{ t('settings.minimizeToTray') }}</span>
        </label>
      </section>

      <!-- Cache Management -->
      <section class="clarity-card p-5 flex flex-wrap items-center justify-between gap-4">
        <div class="flex items-start gap-3">
          <HardDrive class="w-5 h-5 text-ink-secondary mt-0.5" />
          <div class="space-y-0.5">
            <h2 class="text-sm font-semibold text-ink">{{ t('settings.cacheSection') }}</h2>
            <p v-if="configStore.cacheStats" class="text-xs text-ink-secondary tabular-nums">
              {{ t('settings.cacheSize') }}:
              <strong class="text-ink">{{ formatBytes(configStore.cacheStats.total_bytes) }}</strong>
              · {{ t('settings.cacheTaskCount', { count: configStore.cacheStats.task_count }) }}
            </p>
            <p v-if="configStore.cacheStats" class="text-xs text-ink-muted">
              {{ configStore.cacheStats.cache_dir }}
            </p>
          </div>
        </div>

        <button
          type="button"
          data-testid="clear-cache-btn"
          :disabled="clearingCache"
          class="inline-flex items-center gap-1.5 px-3.5 py-2 rounded-[10px] border border-hairline text-xs font-medium text-rose-600 dark:text-rose-400 hover:bg-rose-500/10 disabled:opacity-50"
          @click="clearAllCache"
        >
          <Trash2 class="w-3.5 h-3.5" />
          <span>{{ t('settings.clearAllCache') }}</span>
        </button>
      </section>
    </div>
  </div>
</template>
