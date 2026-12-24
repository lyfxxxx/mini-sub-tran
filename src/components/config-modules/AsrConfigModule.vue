<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import {
  Check,
  CheckCircle2,
  ChevronRight,
  Copy,
  Download,
  FolderOpen,
  Loader2,
  Plus,
  RefreshCw,
  Trash2,
} from 'lucide-vue-next';
import { CoreClientError } from '@/api/client';
import type { AsrProviderDto, ConfiguredLocalModel, Currency, DownloadableAssetDto } from '@/bindings';
import AccordionPanel from '@/components/AccordionPanel.vue';
import SegmentedControl from '@/components/SegmentedControl.vue';
import ToastBanner from '@/components/ToastBanner.vue';
import DownloadChannelBar from '@/components/config-modules/DownloadChannelBar.vue';
import CloudAsrEditorModal from '@/components/config-modules/asr-modals/CloudAsrEditorModal.vue';
import DeleteConfiguredModelModal from '@/components/config-modules/asr-modals/DeleteConfiguredModelModal.vue';
import DownloadWhisperModelsModal from '@/components/config-modules/asr-modals/DownloadWhisperModelsModal.vue';
import ImportLocalModelModal from '@/components/config-modules/asr-modals/ImportLocalModelModal.vue';
import StorageDirModal from '@/components/config-modules/asr-modals/StorageDirModal.vue';
import EngineImportModal from '@/components/config-modules/EngineImportModal.vue';
import { useI18n } from '@/composables/useI18n';
import { useConfigStore } from '@/stores/useConfigStore';
import { ALL_CURRENCIES } from '@/utils/currency';
import {
  formatBytes,
  formatLocalModelOptionLabel,
  formatQuantizationLabel,
  shouldShowOfficialTier,
} from '@/utils/format';
import {
  autoPreDetectEnabled,
  fallbackModelRef,
  isCloudAsrProviderVerified,
  getModelBindings,
  getProbeStatus,
  getRuleHealth,
  languageRoutes,
  localModels,
  parseModelRef,
  READINESS_STATUS_TONE,
} from '@/utils/readiness';

const props = withDefaults(
  defineProps<{
    host?: 'wizard' | 'workbench';
    openDownloadModalSignal?: number;
  }>(),
  {
    host: 'workbench',
    openDownloadModalSignal: 0,
  },
);

const MAINSTREAM_RULE_LANGS = [
  'zh',
  'en',
  'ja',
  'ko',
  'fr',
  'de',
  'es',
  'ru',
  'pt',
  'it',
  'yue',
] as const;

const { t, translateCoreError, currentLocale } = useI18n();
const configStore = useConfigStore();

const actionError = ref<string | null>(null);
const modelFilter = ref<'all' | 'local' | 'cloud'>('all');
const wizardBranch = ref<'local' | 'cloud'>(configStore.settings.active_asr_mode === 'cloud' ? 'cloud' : 'local');
const wizardVisibleModels = ref(6);
const deleteTarget = ref<string | null>(null);
const engineDetailsOpen = ref(false);
const copiedCliPath = ref(false);
const selectedNewRuleLang = ref<string>('ja');
const probeError = ref<string | null>(null);
const probeChannelOpen = ref(false);
const backgroundNotice = ref<string | null>(null);

let copiedTimer: number | undefined;

const downloadModalOpen = ref(false);
const storageModalOpen = ref(false);
const storageTarget = ref<'model' | 'cli' | 'probe'>('model');
const importModelOpen = ref(false);
const cloudEditorOpen = ref(false);
const cloudEditorId = ref<string | null>(null);
const cliImportOpen = ref(false);

/** Inline wizard cloud form (zero presets, shared global proxy). */
const wizardCloud = ref({
  id: `asr-${Date.now()}`,
  name: '',
  baseUrl: 'https://api.openai.com/v1',
  model: 'whisper-1',
  apiKey: '',
  price: '0.006',
  currency: 'usd' as Currency,
  proxy: '',
  testing: false,
  saving: false,
  error: null as string | null,
  ok: null as string | null,
});
/** Draft probe snapshot so "test then save without edits" verifies immediately. */
const wizardCloudDraftProbe = ref<{ snapshot: string; granularity: 'word' | 'segment' | null } | null>(null);

function wizardCloudSnapshot(): string {
  return [
    wizardCloud.value.baseUrl.trim(),
    wizardCloud.value.model.trim(),
    wizardCloud.value.apiKey.trim(),
    wizardCloud.value.proxy.trim(),
  ].join('|');
}

const engineStatus = computed(() => configStore.engineStatus);
const settings = computed(() => configStore.settings);
const readinessAsr = computed(() => configStore.readiness.asr);
const models = computed(() => localModels(settings.value));
const routes = computed(() => languageRoutes(settings.value));
const fallbackRef = computed(() => fallbackModelRef(settings.value));
const probe = computed(() => getProbeStatus(settings.value, engineStatus.value));
const ruleHealth = computed(() =>
  getRuleHealth(
    settings.value,
    { llm_providers: configStore.llmProviders, asr_providers: configStore.asrProviders },
    engineStatus.value,
  ),
);
const whisperBinReady = computed(() => Boolean(engineStatus.value?.whisper_bin_available));
const probeInteractive = computed(() => whisperBinReady.value && probe.value.available);

const probeCandidate = computed(() =>
  configStore.downloadCatalog
    .filter((item) => item.kind === 'whisper_model' && item.probe_candidate)
    .sort((a, b) => a.size_bytes - b.size_bytes)[0] ?? null,
);
const probeAssetKey = computed(() =>
  probeCandidate.value ? `probe:${probeCandidate.value.id}` : 'probe:default',
);
const probeDownloadState = computed(() => configStore.activeDownloads[probeAssetKey.value] ?? null);
const probeDownloading = computed(() => {
  const phase = probeDownloadState.value?.phase;
  return phase === 'downloading' || phase === 'verifying' || phase === 'extracting';
});
const probePaused = computed(() => probeDownloadState.value?.phase === 'paused');
const probeFailed = computed(() => probeDownloadState.value?.phase === 'failed');
const probePercent = computed(() => {
  const state = probeDownloadState.value;
  if (!state || state.totalBytes <= 0) {
    return 0;
  }
  return Math.min(100, Math.round((state.downloadedBytes / state.totalBytes) * 100));
});

const availableNewRuleLangs = computed(() =>
  MAINSTREAM_RULE_LANGS.filter((lang) => !routes.value[lang]),
);

watch(
  availableNewRuleLangs,
  (list) => {
    if (list.length > 0 && !list.includes(selectedNewRuleLang.value as (typeof MAINSTREAM_RULE_LANGS)[number])) {
      selectedNewRuleLang.value = list[0];
    }
  },
  { immediate: true },
);

const filterOptions = computed(() => [
  { id: 'all', label: t('asr.filter.all'), testId: 'model-pool-filter-all' },
  { id: 'local', label: t('asr.filter.local'), testId: 'model-pool-filter-local' },
  { id: 'cloud', label: t('asr.filter.cloud'), testId: 'model-pool-filter-cloud' },
]);

const wizardBranchOptions = computed(() => [
  { id: 'local', label: t('asr.wizard.branchLocal'), testId: 'wizard-asr-branch-local' },
  { id: 'cloud', label: t('asr.wizard.branchCloud'), testId: 'wizard-asr-branch-cloud' },
]);

const backendOptions = computed(() => [
  { id: 'auto', label: t('asr.engine.backendAuto') },
  { id: 'cpu_only', label: t('asr.engine.backendCpu') },
]);

/** Every reference the routers can use, for the fallback/route dropdowns. */
interface RefOption {
  value: string;
  label: string;
  group: 'local' | 'cloud';
  disabled: boolean;
}
const refOptions = computed<RefOption[]>(() => {
  const locals: RefOption[] = models.value.map((model) => ({
    value: `local:${model.id}`,
    label: formatLocalModelOptionLabel(model, t('asr.filter.local')),
    group: 'local',
    disabled: !whisperBinReady.value || engineStatus.value?.local_model_file_exists?.[model.id] === false,
  }));
  const clouds: RefOption[] = configStore.asrProviders
    .filter((provider) => provider.enabled)
    .map((provider) => ({
      value: `cloud:${provider.id}`,
      label: `${provider.name} (${provider.model})`,
      group: 'cloud',
      disabled: false,
    }));
  return [...locals, ...clouds];
});

function labelForRef(refValue: string | null): string {
  if (!refValue) {
    return t('asr.routing.fallbackUnset');
  }
  return refOptions.value.find((option) => option.value === refValue)?.label ?? refValue;
}

const fallbackBoundLocalMissing = computed(() => {
  const parsed = parseModelRef(fallbackRef.value);
  if (parsed?.kind !== 'local') {
    return false;
  }
  const model = models.value.find((item) => item.id === parsed.id);
  if (!model) {
    return true;
  }
  return (
    !whisperBinReady.value ||
    engineStatus.value?.local_model_file_exists?.[model.id] === false
  );
});

const fallbackTone = computed<'emerald' | 'amber' | 'rose'>(() => {
  if (fallbackBoundLocalMissing.value) {
    return 'rose';
  }
  if (!fallbackRef.value) {
    return 'amber';
  }
  return 'emerald';
});

const visibleRows = computed(() => {
  const localRows =
    modelFilter.value === 'cloud'
      ? []
      : models.value.map((model) => ({ kind: 'local' as const, model }));
  const cloudRows =
    modelFilter.value === 'local'
      ? []
      : configStore.asrProviders.map((provider) => ({ kind: 'cloud' as const, provider }));
  return [...localRows, ...cloudRows];
});

const hasMoreWizardRows = computed(() => models.value.length > wizardVisibleModels.value);

/** Catalog row for `whisper-cli`; the wizard installs it directly from here. */
const whisperCliAsset = computed(() =>
  configStore.downloadCatalog.find((asset) => asset.kind === 'whisper_cli'),
);

/** Installs `whisper-cli` from the catalog (falls back to the directory modal when unknown). */
async function downloadWhisperCli(): Promise<void> {
  const asset = whisperCliAsset.value;
  if (!asset) {
    openStorage('cli');
    return;
  }
  try {
    await configStore.startAssetDownload(asset.id);
    await configStore.refreshEngineStatus();
  } catch (err) {
    reportError(err);
  }
}

async function copyCliPath(): Promise<void> {
  const path = engineStatus.value?.whisper_bin_path;
  if (!path) {
    return;
  }
  try {
    await navigator.clipboard.writeText(path);
    copiedCliPath.value = true;
    if (copiedTimer) {
      window.clearTimeout(copiedTimer);
    }
    copiedTimer = window.setTimeout(() => {
      copiedCliPath.value = false;
    }, 1800);
  } catch {
    copiedCliPath.value = false;
  }
}

function reportError(err: unknown): void {
  actionError.value =
    err instanceof CoreClientError
      ? translateCoreError(err.payload)
      : translateCoreError({ error_code: 'other', params: { detail: String(err) } });
}

function isRowMissing(model: ConfiguredLocalModel): boolean {
  return engineStatus.value?.local_model_file_exists?.[model.id] === false;
}

function rowBindings(model: ConfiguredLocalModel) {
  return getModelBindings(settings.value, `local:${model.id}`);
}

function providerBindings(provider: AsrProviderDto) {
  return getModelBindings(settings.value, `cloud:${provider.id}`);
}

function healthOf(lang: string) {
  return ruleHealth.value.find((item) => item.lang === lang);
}

function displayRuleLang(lang: string): string {
  const key = `asr.routing.langs.${lang}`;
  const translated = t(key);
  if (translated !== key) {
    return `${translated} (${lang})`;
  }
  return lang;
}

async function setBackend(next: string): Promise<void> {
  try {
    await configStore.patchSettings({
      local_asr: {
        ...settings.value.local_asr,
        backend: next === 'cpu_only' ? 'cpu_only' : 'auto',
      },
    });
  } catch (err) {
    reportError(err);
  }
}

async function setFallback(value: string): Promise<void> {
  try {
    await configStore.setAsrFallbackModelRef(value || null);
  } catch (err) {
    reportError(err);
  }
}

async function changeRouteModel(lang: string, value: string): Promise<void> {
  try {
    await configStore.upsertAsrLanguageRoute(lang, { model_ref: value });
  } catch (err) {
    reportError(err);
  }
}

async function toggleRoute(lang: string, enabled: boolean): Promise<void> {
  try {
    await configStore.upsertAsrLanguageRoute(lang, { enabled });
  } catch (err) {
    reportError(err);
  }
}

async function addLanguageRule(): Promise<void> {
  const next = availableNewRuleLangs.value.includes(
    selectedNewRuleLang.value as (typeof MAINSTREAM_RULE_LANGS)[number],
  )
    ? selectedNewRuleLang.value
    : availableNewRuleLangs.value[0];
  if (!next) {
    return;
  }
  const preferred =
    refOptions.value.find((option) => !option.disabled)?.value ?? fallbackRef.value ?? '';
  try {
    await configStore.upsertAsrLanguageRoute(next, {
      model_ref: preferred,
      lock_detected_language: true,
      enabled: true,
    });
  } catch (err) {
    reportError(err);
  }
}

async function removeRule(lang: string): Promise<void> {
  try {
    await configStore.removeAsrLanguageRoute(lang);
  } catch (err) {
    reportError(err);
  }
}

async function toggleAutoPreDetect(enabled: boolean): Promise<void> {
  if (!probeInteractive.value) {
    return;
  }
  try {
    await configStore.setAsrAutoPreDetect(enabled);
  } catch (err) {
    reportError(err);
  }
}

async function downloadProbe(): Promise<void> {
  probeError.value = null;
  try {
    await configStore.downloadDedicatedProbe();
    probeChannelOpen.value = false;
  } catch (err) {
    const code = err instanceof CoreClientError ? err.errorCode : 'other';
    if (code === 'cancelled') {
      return;
    }
    probeError.value =
      err instanceof CoreClientError
        ? translateCoreError(err.payload)
        : translateCoreError({ error_code: 'other', params: { detail: String(err) } });
  }
}

async function pauseProbe(): Promise<void> {
  await configStore.pauseAssetDownload(probeAssetKey.value).catch((err) => {
    probeError.value = String(err);
  });
}

async function cancelProbe(): Promise<void> {
  probeError.value = null;
  await configStore.cancelAssetDownload(probeAssetKey.value).catch((err) => {
    probeError.value = String(err);
  });
}

async function deleteProbe(): Promise<void> {
  try {
    await configStore.deleteDedicatedProbe();
  } catch (err) {
    reportError(err);
  }
}

async function reveal(path: string | null | undefined): Promise<void> {
  if (!path) {
    return;
  }
  try {
    await configStore.revealInFileManager(path);
  } catch (err) {
    reportError(err);
  }
}

const backgroundDownloads = computed(() => configStore.activeWhisperModelDownloads);
const allBackgroundPaused = computed(
  () =>
    backgroundDownloads.value.length > 0 &&
    backgroundDownloads.value.every((item) => item.phase === 'paused'),
);

watch(
  () => props.openDownloadModalSignal,
  (val) => {
    if (val && val > 0) {
      downloadModalOpen.value = true;
    }
  },
);

watch(
  () => backgroundDownloads.value.length,
  (len) => {
    if (len === 0) {
      backgroundNotice.value = null;
    }
  },
);

function bgModelTitle(entry: DownloadableAssetDto | null, fallbackId: string): string {
  if (!entry) {
    return fallbackId;
  }
  const key = currentLocale.value;
  return (
    entry.display_titles[key] ??
    entry.display_titles[key.split('-')[0]] ??
    entry.display_titles['en-US'] ??
    entry.display_name ??
    fallbackId
  );
}

function handleDownloadModalClose(): void {
  downloadModalOpen.value = false;
  if (backgroundDownloads.value.length > 0) {
    backgroundNotice.value = t('asr.backgroundDownloads.closedModalNotice');
  }
}

async function pauseBackgroundDownload(assetId: string): Promise<void> {
  await configStore.pauseAssetDownload(assetId).catch((err) => reportError(err));
}

async function resumeBackgroundDownload(assetId: string): Promise<void> {
  try {
    await configStore.startAssetDownload(assetId);
    await Promise.all([
      configStore.refreshEngineStatus(),
      configStore.loadSettings(),
      configStore.loadDownloadCatalog(),
    ]);
  } catch (err) {
    reportError(err);
  }
}

async function cancelBackgroundDownload(assetId: string): Promise<void> {
  await configStore.cancelAssetDownload(assetId).catch((err) => reportError(err));
}

function openStorage(target: 'model' | 'cli' | 'probe'): void {
  storageTarget.value = target;
  storageModalOpen.value = true;
}

function openCloudEditor(providerId: string | null): void {
  cloudEditorId.value = providerId;
  cloudEditorOpen.value = true;
}

async function refreshCatalog(): Promise<void> {
  try {
    await configStore.refreshRemoteManifest(true);
    await configStore.refreshEngineStatus();
  } catch (err) {
    reportError(err);
  }
}

function routeLanguagesText(langs: string[]): string {
  return langs.join(', ');
}

/* ------------------------------- wizard cloud ------------------------------- */

watch(
  () => settings.value.proxy_url,
  (next) => {
    wizardCloud.value.proxy = next ?? '';
  },
  { immediate: true },
);

async function testWizardCloud(): Promise<void> {
  wizardCloud.value.testing = true;
  wizardCloud.value.error = null;
  wizardCloud.value.ok = null;
  try {
    const result = await configStore.testProviderConnection({
      kind: 'asr',
      provider_id: null,
      base_url: wizardCloud.value.baseUrl.trim(),
      model: wizardCloud.value.model.trim(),
      api_key: wizardCloud.value.apiKey.trim() ? wizardCloud.value.apiKey.trim() : null,
      supports_thinking: null,
      proxy_url: wizardCloud.value.proxy.trim(),
    });
    wizardCloud.value.ok = `${t('asr.modal.cloud.testOk')} (${result.timestamp_granularity ?? 'segment'})`;
    wizardCloud.value.error = null;
    wizardCloudDraftProbe.value = { snapshot: wizardCloudSnapshot(), granularity: result.timestamp_granularity ?? null };
  } catch (err) {
    wizardCloudDraftProbe.value = null;
    wizardCloud.value.error =
      err instanceof CoreClientError
        ? translateCoreError(err.payload)
        : translateCoreError({ error_code: 'other', params: { detail: String(err) } });
  } finally {
    wizardCloud.value.testing = false;
  }
}

const wizardCloudCanSave = computed(
  () =>
    !wizardCloud.value.saving &&
    wizardCloud.value.name.trim().length > 0 &&
    wizardCloud.value.baseUrl.trim().length > 0 &&
    wizardCloud.value.model.trim().length > 0 &&
    wizardCloud.value.apiKey.trim().length > 0,
);

async function saveWizardCloud(): Promise<void> {
  if (!wizardCloudCanSave.value) {
    return;
  }
  wizardCloud.value.saving = true;
  wizardCloud.value.error = null;
  try {
    const price = wizardCloud.value.price.trim()
      ? Number.parseFloat(wizardCloud.value.price)
      : null;
    await configStore.saveProvider({
      provider: {
        kind: 'asr',
        id: wizardCloud.value.id,
        name: wizardCloud.value.name.trim(),
        base_url: wizardCloud.value.baseUrl.trim(),
        model: wizardCloud.value.model.trim(),
        max_file_size_bytes: 25 * 1024 * 1024,
        price_per_minute: price !== null && Number.isFinite(price) ? price : null,
        currency: wizardCloud.value.currency,
        enabled: true,
      },
      api_key: wizardCloud.value.apiKey.trim(),
    });
    await configStore.patchSettings({
      proxy_url: wizardCloud.value.proxy.trim() ? wizardCloud.value.proxy.trim() : null,
      asr_fallback_model_ref: `cloud:${wizardCloud.value.id}`,
    });
    const probeSnapshot = wizardCloudDraftProbe.value;
    if (probeSnapshot && probeSnapshot.snapshot === wizardCloudSnapshot()) {
      await configStore.confirmProviderVerified('asr', wizardCloud.value.id, probeSnapshot.granularity);
    }
    wizardCloudDraftProbe.value = null;
    wizardCloud.value.apiKey = '';
    wizardCloud.value.ok = t('asr.wizard.cloudSaved');
  } catch (err) {
    wizardCloud.value.error =
      err instanceof CoreClientError
        ? translateCoreError(err.payload)
        : translateCoreError({ error_code: 'other', params: { detail: String(err) } });
  } finally {
    wizardCloud.value.saving = false;
  }
}

const fallbackTagText = computed(() => t('asr.models.fallbackTag'));
</script>

<template>
  <div class="space-y-3">
    <!-- Status pill: reflects readiness.asr, which the fallback model alone decides -->
    <div
      data-testid="asr-readiness-pill"
      class="inline-flex items-center gap-2 px-2.5 py-1.5 rounded-[8px] border text-xs font-medium"
      :class="READINESS_STATUS_TONE[readinessAsr.status]"
    >
      <CheckCircle2 v-if="readinessAsr.status === 'ready'" class="w-3.5 h-3.5" />
      <Loader2 v-else-if="readinessAsr.status === 'checking'" class="w-3.5 h-3.5 animate-status-pulse" />
      <span class="tabular-nums">{{ t(`readiness.reasons.${readinessAsr.reason}`, readinessAsr.params ?? {}) }}</span>
    </div>

    <div
      v-if="actionError"
      role="alert"
      data-testid="asr-action-error"
      class="px-3 py-2 rounded-[10px] bg-rose-500/10 border border-rose-500/30 text-xs text-rose-700 dark:text-rose-300"
    >
      {{ actionError }}
    </div>

    <!-- ============================ WORKBENCH ============================ -->
    <template v-if="host === 'workbench'">
      <ToastBanner
        data-testid="asr-background-download-toast"
        :message="backgroundNotice"
        tone="info"
        @close="backgroundNotice = null"
      />
      <!-- Card 1: local inference engine (Scheme A: ready badge in header, download hidden when ready) -->
      <section data-testid="asr-card-engine" class="clarity-card overflow-hidden">
        <div class="p-4 space-y-3">
          <header class="flex flex-wrap items-center justify-between gap-3">
            <div class="flex flex-wrap items-center gap-2 min-w-0">
              <h3 class="text-sm font-semibold text-ink">{{ t('asr.engine.title') }}</h3>
              <span
                v-if="whisperBinReady"
                data-testid="whisper-cli-ready-badge"
                class="inline-flex items-center gap-1.5 px-2 py-0.5 rounded-full border border-emerald-500/30 bg-emerald-500/12 text-xs font-medium text-emerald-700 dark:text-emerald-300"
              >
                <span class="w-2 h-2 rounded-full bg-emerald-500" aria-hidden="true" />
                <span>{{ t('asr.engine.readyBadge') }}</span>
              </span>
              <span
                v-else
                data-testid="whisper-cli-missing-badge"
                class="inline-flex items-center gap-1.5 px-2 py-0.5 rounded-full border border-hairline bg-surface-muted text-xs font-medium text-ink-muted"
              >
                <span class="w-2 h-2 rounded-full bg-ink-muted" aria-hidden="true" />
                <span>{{ t('asr.engine.notInstalled') }}</span>
              </span>
            </div>
            <SegmentedControl
              v-if="whisperBinReady"
              :model-value="settings.local_asr.backend"
              :options="backendOptions"
              size="sm"
              :aria-label="t('asr.engine.backendLabel')"
              data-testid="whisper-backend-select"
              @update:model-value="setBackend"
            />
          </header>

          <div class="rounded-[10px] border border-hairline bg-surface-muted px-3.5 py-2.5 space-y-1">
            <div class="flex flex-wrap items-center justify-between gap-2">
              <div class="flex items-center gap-2 min-w-0">
                <span
                  class="w-2 h-2 rounded-full shrink-0"
                  :class="whisperBinReady ? 'bg-emerald-500' : 'bg-ink-muted'"
                  aria-hidden="true"
                />
                <span class="text-sm font-semibold text-ink">whisper-cli</span>
              </div>
              <span
                v-if="whisperBinReady && engineStatus?.whisper_cli_version"
                data-testid="whisper-cli-version"
                class="text-xs text-ink-muted tabular-nums"
              >
                v{{ engineStatus.whisper_cli_version }}
              </span>
            </div>
            <p v-if="!whisperBinReady" class="text-xs text-ink-secondary leading-relaxed">
              {{ t('asr.engine.desc') }}
            </p>
          </div>

          <div v-if="!whisperBinReady" class="flex flex-wrap items-center gap-2">
            <button
              type="button"
              data-testid="download-whisper-cli-btn"
              class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-[8px] border border-hairline bg-surface-muted text-xs font-semibold text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="downloadWhisperCli"
            >
              <Download class="w-3.5 h-3.5" />
              <span>{{ t('asr.engine.download') }}</span>
            </button>
            <button
              type="button"
              data-testid="import-whisper-cli-btn"
              class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="cliImportOpen = true"
            >
              <FolderOpen class="w-3.5 h-3.5" />
              <span>{{ t('asr.engine.import') }}</span>
            </button>
          </div>
        </div>

        <div class="border-t border-hairline">
          <button
            type="button"
            data-testid="whisper-details-toggle"
            :data-open="engineDetailsOpen ? 'true' : 'false'"
            :aria-expanded="engineDetailsOpen"
            class="w-full flex items-center justify-between gap-2 px-4 py-2.5 text-left hover:bg-hover-bg transition-[background-color] duration-[150ms] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-[var(--accent)]"
            @click="engineDetailsOpen = !engineDetailsOpen"
          >
            <span class="inline-flex items-center gap-2 text-xs font-semibold text-ink">
              <ChevronRight class="w-3.5 h-3.5 text-ink-muted chevron-rotate shrink-0" />
              <span>{{ t('asr.engine.detailsToggle') }}</span>
            </span>
          </button>

          <AccordionPanel :open="engineDetailsOpen">
            <div class="px-4 pb-4 space-y-3">
              <div class="rounded-[10px] bg-surface-muted px-3 divide-y divide-soft border border-hairline">
                <div class="grid grid-cols-1 sm:grid-cols-[120px_minmax(0,1fr)_auto] items-center gap-2 py-2.5">
                  <span class="text-xs font-medium text-ink-secondary">{{ t('asr.engine.pathLabel') }}</span>
                  <span
                    data-testid="whisper-cli-path"
                    class="text-xs text-ink font-mono break-all tabular-nums"
                  >
                    {{ engineStatus?.whisper_bin_path ?? t('asr.engine.pathUnset') }}
                  </span>
                  <button
                    v-if="engineStatus?.whisper_bin_path"
                    type="button"
                    data-testid="copy-whisper-cli-path-btn"
                    class="inline-flex items-center gap-1 px-2 py-1 rounded-[7px] border border-hairline bg-surface text-xs font-medium text-ink-secondary hover:text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                    @click="copyCliPath"
                  >
                    <Check v-if="copiedCliPath" class="w-3 h-3 text-emerald-600 dark:text-emerald-400" />
                    <Copy v-else class="w-3 h-3" />
                    <span>{{ copiedCliPath ? t('asr.engine.copied') : t('asr.engine.copyPath') }}</span>
                  </button>
                </div>
                <div
                  v-if="engineStatus?.whisper_cli_version"
                  class="grid grid-cols-1 sm:grid-cols-[120px_minmax(0,1fr)] items-center gap-2 py-2.5"
                >
                  <span class="text-xs font-medium text-ink-secondary">{{ t('asr.engine.versionLabel') }}</span>
                  <span class="text-xs text-ink tabular-nums">v{{ engineStatus.whisper_cli_version }}</span>
                </div>
              </div>

              <div class="flex flex-wrap items-center gap-1.5">
                <button
                  type="button"
                  data-testid="reveal-cli-dir-btn"
                  class="px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="reveal(engineStatus?.whisper_bin_path ?? engineStatus?.effective_whisper_cli_dir)"
                >
                  {{ t('asr.engine.openDir') }}
                </button>
                <button
                  type="button"
                  data-testid="change-cli-dir-btn"
                  class="px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="openStorage('cli')"
                >
                  {{ t('asr.engine.changeDir') }}
                </button>
                <button
                  v-if="whisperBinReady"
                  type="button"
                  data-testid="import-whisper-cli-btn"
                  class="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="cliImportOpen = true"
                >
                  <FolderOpen class="w-3.5 h-3.5" />
                  <span>{{ t('asr.engine.import') }}</span>
                </button>
                <button
                  v-if="whisperBinReady"
                  type="button"
                  data-testid="redownload-whisper-cli-btn"
                  class="sm:ml-auto px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="downloadWhisperCli"
                >
                  {{ t('asr.engine.redownload') }}
                </button>
              </div>
            </div>
          </AccordionPanel>
        </div>
      </section>

      <!-- Card 2: explicit model pool -->
      <section data-testid="asr-card-models" class="clarity-card p-4 space-y-3">
        <header class="flex flex-wrap items-center justify-between gap-2">
          <h3 class="text-sm font-semibold text-ink">{{ t('asr.models.title') }}</h3>
          <div class="flex flex-wrap items-center gap-1.5">
            <button
              type="button"
              data-testid="open-download-models-btn"
              class="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              :disabled="!whisperBinReady"
              @click="downloadModalOpen = true"
            >
              <Download class="w-3.5 h-3.5" />
              <span>{{ t('asr.models.download') }}</span>
              <span
                v-if="backgroundDownloads.length > 0"
                data-testid="open-download-models-badge"
                class="inline-flex items-center justify-center min-w-[18px] h-[18px] px-1.5 rounded-full text-xs font-semibold tabular-nums"
                :class="
                  allBackgroundPaused
                    ? 'bg-amber-500/20 text-amber-700 dark:text-amber-300'
                    : 'bg-accent-soft text-accent-text'
                "
              >
                {{ backgroundDownloads.length }}
              </span>
            </button>
            <button
              type="button"
              data-testid="open-import-model-btn"
              class="px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              :disabled="!whisperBinReady"
              @click="importModelOpen = true"
            >
              {{ t('asr.models.import') }}
            </button>
            <button
              type="button"
              data-testid="open-add-cloud-asr-btn"
              class="px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="openCloudEditor(null)"
            >
              {{ t('asr.models.addCloud') }}
            </button>
            <button
              type="button"
              data-testid="refresh-models-btn"
              class="px-2 py-1.5 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              :aria-label="t('asr.models.refresh')"
              @click="refreshCatalog"
            >
              <RefreshCw class="w-3.5 h-3.5" />
            </button>
          </div>
        </header>

        <div
          v-if="backgroundDownloads.length > 0"
          data-testid="asr-background-downloads-banner"
          aria-live="polite"
          class="rounded-[10px] border p-3 space-y-2"
          :class="
            allBackgroundPaused
              ? 'border-amber-500/30 bg-amber-500/8'
              : 'border-[var(--accent)]/30 bg-accent-soft/50'
          "
        >
          <div class="flex flex-wrap items-center justify-between gap-2 text-xs">
            <span class="inline-flex items-center gap-2 font-semibold text-ink">
              <span
                class="w-2 h-2 rounded-full shrink-0"
                :class="allBackgroundPaused ? 'bg-amber-500' : 'bg-[var(--accent)] animate-status-pulse'"
                aria-hidden="true"
              />
              <span>
                {{
                  allBackgroundPaused
                    ? t('asr.backgroundDownloads.bannerPausedTitle', { count: backgroundDownloads.length })
                    : t('asr.backgroundDownloads.bannerActiveTitle', { count: backgroundDownloads.length })
                }}
              </span>
            </span>
            <button
              type="button"
              data-testid="open-download-models-from-banner"
              class="text-xs font-medium text-accent-text hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] rounded"
              @click="downloadModalOpen = true"
            >
              {{ t('asr.backgroundDownloads.openModalLink') }}
            </button>
          </div>

          <div class="space-y-1.5">
            <div
              v-for="item in backgroundDownloads"
              :key="item.assetId"
              :data-testid="`asr-bg-download-row-${item.assetId}`"
              class="rounded-[8px] border border-hairline bg-surface p-2.5 space-y-1.5"
            >
              <div class="flex flex-wrap items-center justify-between gap-2 text-xs">
                <div class="flex flex-wrap items-center gap-1.5 min-w-0">
                  <span class="font-semibold text-ink truncate">{{ bgModelTitle(item.catalogEntry, item.assetId) }}</span>
                  <span
                    class="px-1.5 py-0.5 rounded-[6px] border text-xs font-medium"
                    :class="
                      item.phase === 'paused'
                        ? 'border-amber-500/30 bg-amber-500/12 text-amber-700 dark:text-amber-300'
                        : 'border-sky-500/30 bg-sky-500/12 text-sky-700 dark:text-sky-300'
                    "
                  >
                    {{
                      item.phase === 'paused'
                        ? t('asr.backgroundDownloads.statusPaused')
                        : item.phase === 'verifying'
                          ? t('asr.backgroundDownloads.statusVerifying')
                          : t('asr.backgroundDownloads.statusDownloading')
                    }}
                  </span>
                  <span class="tabular-nums text-ink-secondary">{{ item.percent }}%</span>
                </div>
                <div class="flex items-center gap-1.5">
                  <button
                    v-if="item.phase === 'paused'"
                    type="button"
                    :data-testid="`asr-bg-resume-${item.assetId}`"
                    class="px-2 py-1 rounded-[7px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                    @click="resumeBackgroundDownload(item.assetId)"
                  >
                    {{ t('asr.probe.resumeBtn') }}
                  </button>
                  <button
                    v-else
                    type="button"
                    :data-testid="`asr-bg-pause-${item.assetId}`"
                    class="px-2 py-1 rounded-[7px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                    @click="pauseBackgroundDownload(item.assetId)"
                  >
                    {{ t('asr.probe.pauseBtn') }}
                  </button>
                  <button
                    type="button"
                    :data-testid="`asr-bg-cancel-${item.assetId}`"
                    class="px-2 py-1 rounded-[7px] border border-hairline bg-surface text-xs font-medium text-rose-600 dark:text-rose-400 hover:bg-rose-500/10 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                    @click="cancelBackgroundDownload(item.assetId)"
                  >
                    {{ item.phase === 'paused' ? t('asr.probe.cancelCleanBtn') : t('asr.probe.cancelBtn') }}
                  </button>
                </div>
              </div>
              <div class="h-1.5 rounded-full bg-hairline overflow-hidden">
                <div
                  class="progress-track-scale h-full"
                  :class="item.phase === 'paused' ? 'bg-amber-500' : 'bg-[var(--accent)] progress-shimmer'"
                  :style="{ transform: `scaleX(${item.percent / 100})` }"
                />
              </div>
            </div>
          </div>
        </div>

        <SegmentedControl
          v-model="modelFilter"
          data-testid="model-pool-filter"
          :options="filterOptions"
          size="sm"
          :aria-label="t('asr.models.filterLabel')"
        />

        <ul class="divide-y divide-soft border-t border-hairline">
          <li
            v-for="row in visibleRows"
            :key="row.kind === 'local' ? `local-${row.model.id}` : `cloud-${row.provider.id}`"
            :data-testid="row.kind === 'local'
              ? `configured-model-row-${row.model.id}`
              : `configured-cloud-row-${row.provider.id}`"
            class="py-2.5 flex flex-wrap items-start justify-between gap-2"
            :class="{ 'bg-amber-500/8': row.kind === 'local' && (isRowMissing(row.model) || (fallbackBoundLocalMissing && fallbackRef === `local:${row.model.id}`)) }"
          >
            <template v-if="row.kind === 'local'">
              <div class="min-w-0 space-y-0.5">
                <p class="text-sm text-ink flex flex-wrap items-center gap-1.5">
                  <span class="font-medium">{{ row.model.display_name }}</span>
                  <span class="px-1.5 py-0.5 rounded-[6px] border border-hairline bg-surface-muted text-xs text-ink-muted tabular-nums">
                    {{ row.model.arch === 'english_only' ? t('asr.models.archEn') : row.model.arch === 'multilingual' ? t('asr.models.archMulti') : t('asr.models.archUnknown') }}
                  </span>
                  <span class="px-1.5 py-0.5 rounded-[6px] border border-hairline bg-surface-muted text-xs text-ink-muted">
                    {{ formatQuantizationLabel(row.model.quantization) }}
                  </span>
                  <span
                    v-if="fallbackRef === `local:${row.model.id}`"
                    data-testid="model-fallback-tag"
                    class="px-1.5 py-0.5 rounded-[6px] border border-emerald-500/30 bg-emerald-500/12 text-xs text-emerald-700 dark:text-emerald-300"
                  >
                    {{ fallbackTagText }}
                  </span>
                  <span
                    v-if="rowBindings(row.model).routeLanguages.length > 0"
                    class="px-1.5 py-0.5 rounded-[6px] border border-sky-500/30 bg-sky-500/12 text-xs text-sky-700 dark:text-sky-300"
                  >
                    {{ t('asr.models.routeBadge', { langs: routeLanguagesText(rowBindings(row.model).routeLanguages) }) }}
                  </span>
                </p>
                <p class="text-xs text-ink-muted font-mono break-all">{{ row.model.path }}</p>
                <p class="text-xs text-ink-muted tabular-nums">
                  {{ formatBytes(row.model.size_bytes) }}
                  <span v-if="shouldShowOfficialTier(row.model)"> · {{ row.model.official_tier }}</span>
                  <span v-if="isRowMissing(row.model)" class="text-amber-700 dark:text-amber-300">
                    · {{ whisperBinReady ? t('asr.models.fileMissing') : t('asr.models.missingCli') }}
                  </span>
                </p>
              </div>
              <div class="flex flex-wrap items-center gap-1.5">
                <button
                  v-if="fallbackRef !== `local:${row.model.id}`"
                  type="button"
                  :data-testid="`set-fallback-${row.model.id}`"
                  class="px-2 py-1 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  :disabled="isRowMissing(row.model) || !whisperBinReady"
                  @click="setFallback(`local:${row.model.id}`)"
                >
                  {{ t('asr.models.setFallback') }}
                </button>
                <button
                  v-if="!whisperBinReady"
                  type="button"
                  class="px-2 py-1 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="downloadWhisperCli"
                >
                  {{ t('asr.models.installEngine') }}
                </button>
                <button
                  type="button"
                  :data-testid="`delete-model-${row.model.id}`"
                  class="inline-flex items-center gap-1 px-2 py-1 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="deleteTarget = row.model.id"
                >
                  <Trash2 class="w-3 h-3" />
                  <span>{{ t('asr.models.remove') }}</span>
                </button>
              </div>
            </template>

            <template v-else>
              <div class="min-w-0 space-y-0.5">
                <p class="text-sm text-ink flex flex-wrap items-center gap-1.5">
                  <span class="font-medium">{{ row.provider.name }}</span>
                  <span class="px-1.5 py-0.5 rounded-[6px] border border-hairline bg-surface-muted text-xs text-ink-muted">
                    {{ row.provider.model }}
                  </span>
                  <span
                    v-if="providerBindings(row.provider).fallbackModelRef"
                    data-testid="model-fallback-tag"
                    class="px-1.5 py-0.5 rounded-[6px] border border-emerald-500/30 bg-emerald-500/12 text-xs text-emerald-700 dark:text-emerald-300"
                  >
                    {{ fallbackTagText }}
                  </span>
                  <span
                    v-if="isCloudAsrProviderVerified(configStore.settings, row.provider)"
                    class="px-1.5 py-0.5 rounded-[6px] border border-hairline bg-surface-muted text-xs text-ink-muted tabular-nums"
                  >
                    {{ t('asr.models.verifiedTag') }}
                  </span>
                  <span
                    v-if="providerBindings(row.provider).routeLanguages.length > 0"
                    class="px-1.5 py-0.5 rounded-[6px] border border-sky-500/30 bg-sky-500/12 text-xs text-sky-700 dark:text-sky-300"
                  >
                    {{ t('asr.models.routeBadge', { langs: routeLanguagesText(providerBindings(row.provider).routeLanguages) }) }}
                  </span>
                  <span
                    v-if="!row.provider.enabled"
                    class="px-1.5 py-0.5 rounded-[6px] border border-hairline bg-surface-muted text-xs text-ink-muted"
                  >
                    {{ t('asr.models.disabled') }}
                  </span>
                </p>
                <p class="text-xs text-ink-muted font-mono break-all">{{ row.provider.base_url }}</p>
                <p class="text-xs text-ink-muted tabular-nums">
                  {{ row.provider.price_per_minute !== null ? `${row.provider.price_per_minute} ${row.provider.currency.toUpperCase()} / min` : t('asr.models.priceUnset') }}
                </p>
              </div>
              <div class="flex flex-wrap items-center gap-1.5">
                <button
                  v-if="fallbackRef !== `cloud:${row.provider.id}`"
                  type="button"
                  :data-testid="`set-cloud-fallback-${row.provider.id}`"
                  class="px-2 py-1 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  :disabled="!row.provider.enabled"
                  @click="setFallback(`cloud:${row.provider.id}`)"
                >
                  {{ t('asr.models.setFallback') }}
                </button>
                <button
                  type="button"
                  :data-testid="`edit-cloud-${row.provider.id}`"
                  class="px-2 py-1 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="openCloudEditor(row.provider.id)"
                >
                  {{ t('asr.models.edit') }}
                </button>
              </div>
            </template>
          </li>
          <li
            v-if="visibleRows.length === 0"
            class="py-4 text-xs text-ink-muted"
            data-testid="configured-models-empty"
          >
            {{ t('asr.models.empty') }}
          </li>
        </ul>
      </section>

      <!-- Card 3: per-language routing + semantic fallback + merged AUTO probe -->
      <section data-testid="asr-card-routing" class="clarity-card p-4 space-y-3">
        <header class="min-w-0">
          <h3 class="text-sm font-semibold text-ink">{{ t('asr.routing.title') }}</h3>
        </header>

        <!-- Semantic Fallback Container -->
        <div
          data-testid="asr-fallback-box"
          class="rounded-[10px] border p-3 space-y-2 transition-[background-color,border-color] duration-[150ms]"
          :class="
            fallbackTone === 'emerald'
              ? 'border-emerald-500/30 bg-emerald-500/10'
              : fallbackTone === 'rose'
                ? 'border-rose-500/30 bg-rose-500/10'
                : 'border-amber-500/30 bg-amber-500/10'
          "
        >
          <div class="flex flex-wrap items-center justify-between gap-2">
            <div class="flex items-center gap-2 flex-wrap">
              <label for="asr-fallback" class="text-xs font-semibold text-ink">
                {{ t('asr.routing.fallbackTitle') }}
              </label>
              <span
                class="px-1.5 py-0.5 rounded-[6px] border text-xs font-medium"
                :class="
                  fallbackTone === 'emerald'
                    ? 'border-emerald-500/30 bg-emerald-500/12 text-emerald-700 dark:text-emerald-300'
                    : fallbackTone === 'rose'
                      ? 'border-rose-500/30 bg-rose-500/12 text-rose-700 dark:text-rose-300'
                      : 'border-amber-500/30 bg-amber-500/12 text-amber-700 dark:text-amber-300'
                "
              >
                {{ t('asr.routing.requiredBadge') }}
              </span>
            </div>
            <span
              data-testid="asr-fallback-status-badge"
              class="inline-flex items-center gap-1 px-2 py-0.5 rounded-full border text-xs font-medium"
              :class="
                fallbackTone === 'emerald'
                  ? 'border-emerald-500/30 bg-emerald-500/12 text-emerald-700 dark:text-emerald-300'
                  : fallbackTone === 'rose'
                    ? 'border-rose-500/30 bg-rose-500/12 text-rose-700 dark:text-rose-300'
                    : 'border-amber-500/30 bg-amber-500/12 text-amber-700 dark:text-amber-300'
              "
            >
              <Check v-if="fallbackTone === 'emerald'" class="w-3 h-3" />
              <span>
                {{
                  fallbackTone === 'emerald'
                    ? t('asr.routing.configuredBadge')
                    : t('asr.routing.unsetBadge')
                }}
              </span>
            </span>
          </div>

          <select
            id="asr-fallback"
            data-testid="asr-fallback-select"
            :value="fallbackRef ?? ''"
            class="w-full rounded-[10px] border border-hairline bg-surface px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @change="setFallback(($event.target as HTMLSelectElement).value)"
          >
            <option value="">{{ t('asr.routing.fallbackUnset') }}</option>
            <optgroup :label="t('asr.routing.groupLocal')">
              <option
                v-for="option in refOptions.filter((item) => item.group === 'local')"
                :key="option.value"
                :value="option.value"
                :disabled="option.disabled"
              >
                {{ option.label }}
              </option>
            </optgroup>
            <optgroup :label="t('asr.routing.groupCloud')">
              <option
                v-for="option in refOptions.filter((item) => item.group === 'cloud')"
                :key="option.value"
                :value="option.value"
              >
                {{ option.label }}
              </option>
            </optgroup>
          </select>

          <p
            v-if="fallbackBoundLocalMissing"
            class="text-xs text-rose-700 dark:text-rose-300"
          >
            {{ t('asr.routing.fallbackMissing', { model: labelForRef(fallbackRef) }) }}
          </p>
          <p
            v-else-if="!fallbackRef"
            class="text-xs text-amber-700 dark:text-amber-300"
          >
            {{ t('asr.routing.fallbackRequired') }}
          </p>
        </div>

        <!-- Merged AUTO language probe + 3-point consistency toggle -->
        <div
          data-testid="probe-status-row"
          class="rounded-[10px] border border-hairline bg-surface-muted p-3 space-y-2.5"
        >
          <div class="flex flex-wrap items-center justify-between gap-2">
            <div class="min-w-0 space-y-1">
              <div class="flex flex-wrap items-center gap-2">
                <span
                  class="w-2 h-2 rounded-full shrink-0"
                  :class="
                    !whisperBinReady
                      ? 'bg-ink-muted'
                      : probe.available
                        ? 'bg-emerald-500'
                        : probeFailed || probeError
                          ? 'bg-rose-500'
                          : 'bg-amber-500'
                  "
                  aria-hidden="true"
                />
                <span class="text-xs font-semibold text-ink">{{ t('asr.probe.title') }}</span>
                <span
                  class="px-1.5 py-0.5 rounded-[6px] border text-xs font-medium"
                  :class="
                    !whisperBinReady
                      ? 'border-hairline bg-surface text-ink-muted'
                      : probe.available
                        ? 'border-emerald-500/30 bg-emerald-500/12 text-emerald-700 dark:text-emerald-300'
                        : probeFailed || probeError
                          ? 'border-rose-500/30 bg-rose-500/12 text-rose-700 dark:text-rose-300'
                          : 'border-amber-500/30 bg-amber-500/12 text-amber-700 dark:text-amber-300'
                  "
                >
                  {{
                    !whisperBinReady
                      ? t('asr.probe.disabledBadge')
                      : probe.available
                        ? t('asr.probe.readyBadge')
                        : probeDownloading
                          ? t('asr.probe.downloadingBadge')
                          : probePaused
                            ? t('asr.probe.pausedBadge')
                            : probeFailed || probeError
                              ? t('asr.probe.failedBadge')
                              : t('asr.probe.missingBadge')
                  }}
                </span>
              </div>
              <p
                v-if="probe.blockedByMissingCli"
                class="text-xs text-ink-muted"
              >
                {{ t('asr.probe.blocked') }}
              </p>
              <p
                v-else-if="probe.dedicatedPath"
                class="text-xs text-ink-secondary"
              >
                {{ t('asr.probe.readyModelLabel') }}
              </p>
              <p
                v-else
                class="text-xs text-ink-secondary"
              >
                {{ t('asr.probe.needProbeHint') }}
              </p>
              <p
                v-if="engineStatus?.effective_probe_download_dir"
                class="text-xs text-ink-muted font-mono truncate max-w-[46ch]"
                :title="engineStatus.effective_probe_download_dir"
                data-testid="probe-storage-dir-label"
              >
                {{ t('asr.probe.storageDirLabel') }} {{ engineStatus.effective_probe_download_dir }}
              </p>
            </div>
            <div class="flex flex-wrap items-center gap-1.5">
              <button
                v-if="!probe.available && !probeDownloading && !probePaused"
                type="button"
                data-testid="download-probe-btn"
                class="px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                :disabled="!whisperBinReady"
                @click="downloadProbe"
              >
                {{ probeFailed || probeError ? t('asr.probe.retryBtn') : t('asr.probe.downloadBtn') }}
              </button>
              <button
                type="button"
                data-testid="change-probe-dir-btn"
                class="px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                :disabled="probeDownloading"
                @click="openStorage('probe')"
              >
                {{ t('asr.probe.changeDir') }}
              </button>
              <button
                v-if="probe.dedicatedPath"
                type="button"
                data-testid="open-probe-dir-btn"
                class="px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click="reveal(probe.dedicatedPath)"
              >
                {{ t('asr.probe.openDir') }}
              </button>
              <button
                v-if="probe.dedicatedPath"
                type="button"
                data-testid="delete-probe-btn"
                class="px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click="deleteProbe"
              >
                {{ t('asr.probe.delete') }}
              </button>
            </div>
          </div>

          <!-- Inline probe progress -->
          <div
            v-if="probeDownloading || probePaused"
            data-testid="probe-download-progress"
            class="rounded-[8px] bg-surface border border-hairline p-2.5 space-y-2"
          >
            <div class="h-1.5 rounded-full bg-hairline overflow-hidden">
              <div
                class="progress-track-scale h-full bg-[var(--accent)]"
                :class="{ 'progress-shimmer': probeDownloading }"
                :style="{ transform: `scaleX(${probePercent / 100})` }"
              />
            </div>
            <div class="flex flex-wrap items-center justify-between gap-2 text-xs text-ink-secondary">
              <span class="tabular-nums">{{ probePercent }}%</span>
              <div class="flex items-center gap-1.5">
                <button
                  v-if="probeDownloading"
                  type="button"
                  data-testid="probe-pause-btn"
                  class="px-2 py-1 rounded-[7px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg"
                  @click="pauseProbe"
                >
                  {{ t('asr.probe.pauseBtn') }}
                </button>
                <button
                  v-else
                  type="button"
                  data-testid="probe-resume-btn"
                  class="px-2 py-1 rounded-[7px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg"
                  @click="downloadProbe"
                >
                  {{ t('asr.probe.resumeBtn') }}
                </button>
                <button
                  type="button"
                  data-testid="probe-cancel-btn"
                  class="px-2 py-1 rounded-[7px] border border-hairline bg-surface text-xs font-medium text-rose-600 dark:text-rose-400 hover:bg-rose-500/10"
                  @click="cancelProbe"
                >
                  {{ probePaused ? t('asr.probe.cancelCleanBtn') : t('asr.probe.cancelBtn') }}
                </button>
              </div>
            </div>
          </div>

          <!-- Inline probe error (stays right inside the probe box!) -->
          <div
            v-else-if="probeError"
            role="alert"
            data-testid="probe-download-error"
            class="flex flex-wrap items-center justify-between gap-2 px-3 py-2 rounded-[8px] border border-rose-500/30 bg-rose-500/10 text-xs text-rose-700 dark:text-rose-300"
          >
            <span>{{ probeError }}</span>
            <button
              type="button"
              data-testid="probe-check-channel-btn"
              class="px-2 py-1 rounded-[7px] border border-rose-500/30 bg-surface text-xs font-medium text-ink hover:bg-hover-bg shrink-0"
              @click="probeChannelOpen = !probeChannelOpen"
            >
              {{ t('asr.modal.download.checkChannel') }}
            </button>
          </div>

          <DownloadChannelBar
            v-if="probeChannelOpen"
            mode="hf"
            host="workbench"
            :show-global-settings-link="true"
          />

          <div
            class="flex items-center justify-between gap-3 pt-2.5 border-t border-soft"
            :class="{ 'opacity-60': !probeInteractive }"
          >
            <div class="min-w-0 space-y-0.5">
              <p class="text-xs font-medium text-ink">{{ t('asr.routing.autoPreDetect') }}</p>
              <p v-if="!whisperBinReady" class="text-xs text-ink-muted">
                {{ t('asr.probe.blocked') }}
              </p>
              <p v-else-if="!probe.available" class="text-xs text-ink-muted">
                {{ t('asr.routing.autoPreDetectNeedProbe') }}
              </p>
            </div>
            <label class="clarity-switch" :aria-label="t('asr.routing.autoPreDetect')">
              <input
                type="checkbox"
                data-testid="asr-auto-pre-detect-switch"
                :checked="autoPreDetectEnabled(settings) && probeInteractive"
                :disabled="!probeInteractive"
                @change="toggleAutoPreDetect(($event.target as HTMLInputElement).checked)"
              />
              <span class="clarity-switch-track" aria-hidden="true" />
            </label>
          </div>
        </div>

        <!-- Per-language rules (without redundant lock-language UI) -->
        <div class="flex flex-wrap items-center justify-between gap-2 pt-2 border-t border-soft">
          <p class="text-xs font-semibold text-ink">{{ t('asr.routing.rulesTitle') }}</p>
          <div class="flex items-center gap-1.5">
            <select
              v-if="availableNewRuleLangs.length > 0"
              v-model="selectedNewRuleLang"
              data-testid="add-rule-lang-select"
              :aria-label="t('asr.routing.selectLangAria')"
              class="rounded-[8px] border border-hairline bg-surface px-2 py-1 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            >
              <option v-for="lang in availableNewRuleLangs" :key="lang" :value="lang">
                {{ displayRuleLang(lang) }}
              </option>
            </select>
            <button
              type="button"
              data-testid="add-language-rule-btn"
              :disabled="availableNewRuleLangs.length === 0"
              class="inline-flex items-center gap-1 px-2 py-1 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="addLanguageRule"
            >
              <Plus class="w-3 h-3" />
              <span>{{ t('asr.routing.addRule') }}</span>
            </button>
          </div>
        </div>

        <ul v-if="Object.keys(routes).length > 0" class="divide-y divide-soft border-t border-hairline">
          <li
            v-for="(route, lang) in routes"
            :key="lang"
            :data-testid="`asr-rule-row-${lang}`"
            class="py-2.5 space-y-2 transition-opacity duration-[150ms]"
            :class="{ 'opacity-60': !route.enabled }"
          >
            <div class="flex flex-wrap items-center justify-between gap-2">
              <div class="flex items-center gap-2 min-w-0 flex-wrap">
                <span class="text-sm font-medium text-ink tabular-nums">{{ displayRuleLang(lang) }}</span>
                <span
                  class="px-1.5 py-0.5 rounded-[6px] border text-xs font-medium"
                  :class="
                    route.enabled
                      ? 'border-emerald-500/30 bg-emerald-500/12 text-emerald-700 dark:text-emerald-300'
                      : 'border-hairline bg-surface-muted text-ink-muted'
                  "
                >
                  {{ route.enabled ? t('asr.routing.ruleEnabledBadge') : t('asr.routing.ruleDisabledBadge') }}
                </span>
                <span
                  v-if="healthOf(lang)?.status === 'degraded'"
                  data-testid="rule-degraded-badge"
                  class="px-1.5 py-0.5 rounded-[6px] border border-amber-500/30 bg-amber-500/12 text-xs text-amber-700 dark:text-amber-300"
                >
                  {{ t('asr.routing.degraded', { reason: healthOf(lang)?.reason ?? '' }) }}
                </span>
              </div>
              <div class="flex items-center gap-2">
                <label class="clarity-switch" :aria-label="displayRuleLang(lang)">
                  <input
                    type="checkbox"
                    :data-testid="`rule-enabled-${lang}`"
                    :checked="route.enabled"
                    @change="toggleRoute(lang, ($event.target as HTMLInputElement).checked)"
                  />
                  <span class="clarity-switch-track" aria-hidden="true" />
                </label>
                <button
                  type="button"
                  :data-testid="`delete-rule-${lang}`"
                  class="inline-flex items-center gap-1 px-2 py-1 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-rose-600 dark:text-rose-400 hover:bg-rose-500/10 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="removeRule(lang)"
                >
                  <Trash2 class="w-3 h-3" />
                  <span>{{ t('asr.routing.removeRule') }}</span>
                </button>
              </div>
            </div>
            <select
              :value="route.model_ref"
              :data-testid="`rule-model-select-${lang}`"
              class="w-full rounded-[10px] border border-hairline bg-surface px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @change="changeRouteModel(lang, ($event.target as HTMLSelectElement).value)"
            >
              <option value="">{{ t('asr.routing.ruleModelUnset') }}</option>
              <optgroup :label="t('asr.routing.groupLocal')">
                <option
                  v-for="option in refOptions.filter((item) => item.group === 'local')"
                  :key="option.value"
                  :value="option.value"
                  :disabled="option.disabled"
                >
                  {{ option.label }}
                </option>
              </optgroup>
              <optgroup :label="t('asr.routing.groupCloud')">
                <option
                  v-for="option in refOptions.filter((item) => item.group === 'cloud')"
                  :key="option.value"
                  :value="option.value"
                >
                  {{ option.label }}
                </option>
              </optgroup>
            </select>
          </li>
        </ul>
        <p v-else class="text-xs text-ink-muted" data-testid="asr-rules-empty">
          {{ t('asr.routing.rulesEmpty') }}
        </p>
      </section>
    </template>

    <!-- ============================== WIZARD ============================== -->
    <template v-else>
      <section class="clarity-card p-4 space-y-3">
        <SegmentedControl
          v-model="wizardBranch"
          :options="wizardBranchOptions"
          size="sm"
          :aria-label="t('asr.wizard.branchLabel')"
        />

        <template v-if="wizardBranch === 'local'">
          <div class="space-y-2 py-2 border-t border-soft">
            <p class="text-xs font-semibold text-ink">{{ t('asr.wizard.step1Title') }}</p>
            <p class="text-xs text-ink-muted leading-relaxed">{{ t('asr.wizard.step1Desc') }}</p>
            <div class="flex flex-wrap items-center justify-between gap-2">
              <p
                data-testid="whisper-cli-path"
                class="text-xs text-ink-muted font-mono break-all tabular-nums"
              >
                {{ engineStatus?.whisper_bin_path ?? t('asr.engine.pathUnset') }}
              </p>
              <div class="flex flex-wrap items-center gap-1.5">
                <button
                  type="button"
                  data-testid="download-whisper-cli-btn"
                  class="px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="downloadWhisperCli"
                >
                  {{ t('asr.engine.download') }}
                </button>
                <button
                  type="button"
                  data-testid="import-whisper-cli-btn"
                  class="px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="cliImportOpen = true"
                >
                  {{ t('asr.engine.import') }}
                </button>
              </div>
            </div>
          </div>

          <div class="grid grid-cols-1 sm:grid-cols-2 gap-2 py-2 border-t border-soft">
            <button
              type="button"
              data-testid="wizard-download-models-tile"
              class="rounded-[10px] border border-hairline bg-surface hover:bg-hover-bg p-3 text-left space-y-1 interactive-press disabled:opacity-50"
              :disabled="!whisperBinReady"
              @click="downloadModalOpen = true"
            >
              <span class="flex items-center gap-1.5 text-sm font-medium text-ink">
                <Download class="w-3.5 h-3.5" />
                {{ t('asr.wizard.downloadTile') }}
              </span>
              <span class="block text-xs text-ink-muted leading-relaxed">
                {{ t('asr.wizard.downloadTileDesc') }}
              </span>
            </button>
            <button
              type="button"
              data-testid="wizard-import-model-tile"
              class="rounded-[10px] border border-hairline bg-surface hover:bg-hover-bg p-3 text-left space-y-1 interactive-press disabled:opacity-50"
              :disabled="!whisperBinReady"
              @click="importModelOpen = true"
            >
              <span class="flex items-center gap-1.5 text-sm font-medium text-ink">
                <FolderOpen class="w-3.5 h-3.5" />
                {{ t('asr.wizard.importTile') }}
              </span>
              <span class="block text-xs text-ink-muted leading-relaxed">
                {{ t('asr.wizard.importTileDesc') }}
              </span>
            </button>
          </div>

          <div class="py-2 border-t border-soft space-y-2">
            <p class="text-xs font-semibold text-ink">{{ t('asr.wizard.configuredTitle') }}</p>
            <ul class="divide-y divide-soft">
              <li
                v-for="model in models.slice(0, wizardVisibleModels)"
                :key="model.id"
                :data-testid="`configured-model-row-${model.id}`"
                class="py-2 flex flex-wrap items-center justify-between gap-2"
              >
                <div class="min-w-0">
                  <p class="text-sm text-ink flex items-center gap-1.5">
                    <span class="font-medium">{{ model.display_name }}</span>
                    <span
                      v-if="fallbackRef === `local:${model.id}`"
                      data-testid="model-fallback-tag"
                      class="px-1.5 py-0.5 rounded-[6px] border border-emerald-500/30 bg-emerald-500/12 text-xs text-emerald-700 dark:text-emerald-300"
                    >
                      {{ fallbackTagText }}
                    </span>
                  </p>
                  <p class="text-xs text-ink-muted tabular-nums">
                    {{ formatBytes(model.size_bytes) }} · {{ formatQuantizationLabel(model.quantization) }}
                    <span v-if="isRowMissing(model)" class="text-amber-700 dark:text-amber-300">
                      · {{ whisperBinReady ? t('asr.models.fileMissing') : t('asr.models.missingCli') }}
                    </span>
                  </p>
                </div>
                <button
                  type="button"
                  :data-testid="`wizard-delete-model-${model.id}`"
                  class="inline-flex items-center gap-1 px-2 py-1 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="deleteTarget = model.id"
                >
                  <Trash2 class="w-3 h-3" />
                  <span>{{ t('asr.models.remove') }}</span>
                </button>
              </li>
            </ul>
            <button
              v-if="hasMoreWizardRows"
              type="button"
              data-testid="wizard-show-more-models"
              class="text-xs font-medium text-accent-text hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="wizardVisibleModels += 6"
            >
              {{ t('asr.wizard.showMore') }}
            </button>
            <p v-if="models.length === 0" class="text-xs text-ink-muted">
              {{ t('asr.wizard.noModels') }}
            </p>
          </div>
        </template>

        <template v-else>
          <div class="grid grid-cols-1 sm:grid-cols-2 gap-x-3 gap-y-2 py-2 border-t border-soft">
            <label class="space-y-1">
              <span class="text-xs font-medium text-ink-secondary">{{ t('asr.modal.cloud.name') }}</span>
              <input
                v-model="wizardCloud.name"
                data-testid="wizard-cloud-name"
                type="text"
                class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              />
            </label>
            <label class="space-y-1">
              <span class="text-xs font-medium text-ink-secondary">{{ t('asr.modal.cloud.baseUrl') }}</span>
              <input
                v-model="wizardCloud.baseUrl"
                data-testid="wizard-cloud-base-url"
                type="url"
                class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink font-mono focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              />
            </label>
            <label class="space-y-1">
              <span class="text-xs font-medium text-ink-secondary">{{ t('asr.modal.cloud.model') }}</span>
              <input
                v-model="wizardCloud.model"
                data-testid="wizard-cloud-model"
                type="text"
                class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink font-mono focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              />
            </label>
            <label class="space-y-1">
              <span class="text-xs font-medium text-ink-secondary">{{ t('asr.modal.cloud.apiKey') }}</span>
              <input
                v-model="wizardCloud.apiKey"
                data-testid="wizard-cloud-api-key"
                type="password"
                autocomplete="off"
                class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink font-mono focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              />
            </label>
            <label class="space-y-1">
              <span class="text-xs font-medium text-ink-secondary">{{ t('asr.modal.cloud.price') }}</span>
              <input
                v-model="wizardCloud.price"
                data-testid="wizard-cloud-price"
                type="text"
                inputmode="decimal"
                class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink tabular-nums focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              />
            </label>
            <label class="space-y-1">
              <span class="text-xs font-medium text-ink-secondary">{{ t('asr.modal.cloud.currency') }}</span>
              <select
                v-model="wizardCloud.currency"
                data-testid="wizard-cloud-currency"
                class="w-full rounded-[10px] border border-hairline bg-surface px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              >
                <option v-for="curr in ALL_CURRENCIES" :key="curr.code" :value="curr.code">
                  {{ curr.iso }} ({{ curr.symbol }})
                </option>
              </select>
            </label>
            <label class="space-y-1">
              <span class="text-xs font-medium text-ink-secondary">{{ t('asr.modal.cloud.proxy') }}</span>
              <input
                v-model="wizardCloud.proxy"
                data-testid="wizard-cloud-proxy"
                type="text"
                :placeholder="t('asr.modal.cloud.proxyPlaceholder')"
                class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink font-mono focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              />
            </label>
          </div>

          <div class="flex flex-wrap items-center justify-between gap-2">
            <button
              type="button"
              data-testid="wizard-cloud-test-btn"
              class="px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              :disabled="wizardCloud.testing"
              @click="testWizardCloud"
            >
              {{ wizardCloud.testing ? t('asr.modal.cloud.testing') : t('asr.modal.cloud.test') }}
            </button>
            <button
              type="button"
              data-testid="wizard-cloud-save-btn"
              class="px-3 py-2 rounded-[10px] border border-hairline bg-surface-muted text-xs font-semibold text-ink hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              :disabled="!wizardCloudCanSave"
              @click="saveWizardCloud"
            >
              {{ wizardCloud.saving ? t('asr.modal.cloud.saving') : t('asr.modal.cloud.save') }}
            </button>
          </div>
          <p v-if="wizardCloud.error" class="text-xs text-rose-700 dark:text-rose-300" data-testid="wizard-cloud-error">
            {{ wizardCloud.error }}
          </p>
          <p v-if="wizardCloud.ok" class="text-xs text-emerald-700 dark:text-emerald-300" data-testid="wizard-cloud-ok">
            {{ wizardCloud.ok }}
          </p>
        </template>
      </section>
    </template>

    <!-- Modals -->
    <DownloadWhisperModelsModal
      :open="downloadModalOpen"
      @close="handleDownloadModalClose"
      @open-storage="openStorage('model')"
      @imported="downloadModalOpen = false"
    />
    <StorageDirModal
      :open="storageModalOpen"
      :initial-target="storageTarget"
      :lock-target="true"
      @close="storageModalOpen = false"
      @applied="storageModalOpen = false"
    />
    <ImportLocalModelModal
      :open="importModelOpen"
      @close="importModelOpen = false"
      @imported="importModelOpen = false"
    />
    <CloudAsrEditorModal
      :open="cloudEditorOpen"
      :provider-id="cloudEditorId"
      @close="cloudEditorOpen = false"
      @saved="cloudEditorOpen = false"
    />
    <DeleteConfiguredModelModal
      :open="deleteTarget !== null"
      :model-id="deleteTarget ?? ''"
      @close="deleteTarget = null"
      @deleted="deleteTarget = null"
    />
    <EngineImportModal
      :open="cliImportOpen"
      asset-kind="whisper_cli"
      :hint="t('asr.engine.importHint')"
      @close="cliImportOpen = false"
    />
  </div>
</template>
