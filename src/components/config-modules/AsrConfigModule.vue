<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import {
  CheckCircle2,
  Download,
  FolderOpen,
  HardDrive,
  Loader2,
  Plus,
  RefreshCw,
  Trash2,
} from 'lucide-vue-next';
import { CoreClientError } from '@/api/client';
import type { AsrProviderDto, ConfiguredLocalModel, Currency } from '@/bindings';
import AccordionPanel from '@/components/AccordionPanel.vue';
import SegmentedControl from '@/components/SegmentedControl.vue';
import CloudAsrEditorModal from '@/components/config-modules/asr-modals/CloudAsrEditorModal.vue';
import DeleteConfiguredModelModal from '@/components/config-modules/asr-modals/DeleteConfiguredModelModal.vue';
import DownloadWhisperModelsModal from '@/components/config-modules/asr-modals/DownloadWhisperModelsModal.vue';
import ImportLocalModelModal from '@/components/config-modules/asr-modals/ImportLocalModelModal.vue';
import StorageDirModal from '@/components/config-modules/asr-modals/StorageDirModal.vue';
import EngineImportModal from '@/components/config-modules/EngineImportModal.vue';
import { useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import { ALL_CURRENCIES } from '@/utils/currency';
import { formatBytes } from '@/utils/format';
import {
  autoPreDetectEnabled,
  fallbackModelRef,
  isCloudAsrProviderVerified,
  getModelBindings,
  getProbeStatus,
  getRuleHealth,
  languageRoutes,
  localModels,
  normalizeRouteLangKey,
  parseModelRef,
  READINESS_STATUS_TONE,
} from '@/utils/readiness';

const props = withDefaults(defineProps<{ host?: 'wizard' | 'workbench' }>(), {
  host: 'workbench',
});

const { t, translateCoreError } = useI18n();
const appStore = useAppStore();
const configStore = useConfigStore();

const actionError = ref<string | null>(null);
const modelFilter = ref<'all' | 'local' | 'cloud'>('all');
const wizardBranch = ref<'local' | 'cloud'>(configStore.settings.active_asr_mode === 'cloud' ? 'cloud' : 'local');
const wizardVisibleModels = ref(6);
const ruleHelpOpen = ref(false);
const deleteTarget = ref<string | null>(null);

const downloadModalOpen = ref(false);
const storageModalOpen = ref(false);
const storageTarget = ref<'model' | 'cli'>('model');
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
    label: `${model.display_name}${model.official_tier ? ` · ${model.official_tier}` : ''}`,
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

function labelForRef(ref: string | null): string {
  if (!ref) {
    return t('asr.routing.fallbackUnset');
  }
  return refOptions.value.find((option) => option.value === ref)?.label ?? ref;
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

async function toggleLock(lang: string, locked: boolean): Promise<void> {
  try {
    await configStore.upsertAsrLanguageRoute(lang, { lock_detected_language: locked });
  } catch (err) {
    reportError(err);
  }
}

async function addLanguageRule(): Promise<void> {
  const candidates = ['zh', 'en', 'ja', 'ko', 'fr', 'de', 'es'];
  const next = candidates.find((lang) => !routes.value[lang]);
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
  try {
    await configStore.setAsrAutoPreDetect(enabled);
  } catch (err) {
    reportError(err);
  }
}

async function downloadProbe(): Promise<void> {
  try {
    await configStore.downloadDedicatedProbe();
  } catch (err) {
    reportError(err);
  }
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

function openStorage(target: 'model' | 'cli'): void {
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
    // Promote a draft probe that covered exactly this payload: Step 3 unlocks without a re-test.
    const probe = wizardCloudDraftProbe.value;
    if (probe && probe.snapshot === wizardCloudSnapshot()) {
      await configStore.confirmProviderVerified('asr', wizardCloud.value.id, probe.granularity);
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
      <!-- Card 1: local engine + AUTO probe -->
      <section data-testid="asr-card-engine" class="clarity-card p-4 space-y-3">
        <header class="flex items-start justify-between gap-3">
          <div class="min-w-0">
            <h3 class="text-sm font-semibold text-ink">{{ t('asr.engine.title') }}</h3>
            <p class="text-xs text-ink-secondary mt-1 leading-relaxed">
              {{ t('asr.engine.desc') }}
            </p>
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

        <div class="flex flex-wrap items-center justify-between gap-2 py-2 border-t border-soft">
          <div class="min-w-0 space-y-0.5">
            <p class="text-xs font-medium text-ink">
              whisper-cli
              <span
                v-if="!whisperBinReady"
                data-testid="whisper-cli-missing-badge"
                class="ml-1 px-1.5 py-0.5 rounded-[6px] border border-hairline bg-surface-muted text-ink-muted"
              >
                {{ t('asr.engine.notInstalled') }}
              </span>
            </p>
            <p
              data-testid="whisper-cli-path"
              class="text-xs text-ink-muted font-mono break-all tabular-nums"
            >
              {{ engineStatus?.whisper_bin_path ?? t('asr.engine.pathUnset') }}
            </p>
            <p v-if="engineStatus?.whisper_cli_version" class="text-xs text-ink-muted tabular-nums">
              {{ t('asr.engine.version', { version: engineStatus.whisper_cli_version }) }}
            </p>
          </div>
          <div class="flex flex-wrap items-center gap-1.5">
            <button
              type="button"
              data-testid="download-whisper-cli-btn"
              class="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="downloadWhisperCli"
            >
              <Download class="w-3.5 h-3.5" />
              <span>{{ t('asr.engine.download') }}</span>
            </button>
            <button
              type="button"
              data-testid="import-whisper-cli-btn"
              class="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="cliImportOpen = true"
            >
              <FolderOpen class="w-3.5 h-3.5" />
              <span>{{ t('asr.engine.import') }}</span>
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
              type="button"
              data-testid="reveal-cli-dir-btn"
              class="px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="reveal(engineStatus?.whisper_bin_path ?? engineStatus?.effective_whisper_cli_dir)"
            >
              {{ t('asr.engine.openDir') }}
            </button>
          </div>
        </div>

        <div
          data-testid="probe-status-row"
          class="flex flex-wrap items-center justify-between gap-2 py-2 border-t border-soft"
          :class="{ 'opacity-60': !whisperBinReady }"
        >
          <div class="min-w-0 space-y-0.5">
            <p class="text-xs font-medium text-ink">{{ t('asr.probe.title') }}</p>
            <p class="text-xs text-ink-muted leading-relaxed">
              <template v-if="probe.blockedByMissingCli">
                {{ t('asr.probe.blocked') }}
              </template>
              <template v-else-if="probe.reuseModelId">
                {{ t('asr.probe.reuse', { model: probe.reuseModelId }) }}
              </template>
              <template v-else-if="probe.dedicatedPath">
                {{ t('asr.probe.dedicatedReady') }}
              </template>
              <template v-else>
                {{ t('asr.probe.missing') }}
              </template>
            </p>
          </div>
          <div class="flex flex-wrap items-center gap-1.5">
            <button
              v-if="!probe.available && !probe.reuseModelId"
              type="button"
              data-testid="download-probe-btn"
              class="px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              :disabled="!whisperBinReady"
              @click="downloadProbe"
            >
              {{ t('asr.probe.download') }}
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
            <span class="text-xs text-ink-muted tabular-nums">
              {{ probe.available ? t('asr.probe.ready') : t('asr.probe.optional') }}
            </span>
          </div>
        </div>
      </section>

      <!-- Card 2: explicit model pool -->
      <section data-testid="asr-card-models" class="clarity-card p-4 space-y-3">
        <header class="flex flex-wrap items-start justify-between gap-2">
          <div class="min-w-0">
            <h3 class="text-sm font-semibold text-ink">{{ t('asr.models.title') }}</h3>
            <p class="text-xs text-ink-secondary mt-1 leading-relaxed">
              {{ t('asr.models.desc') }}
            </p>
          </div>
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
            :class="{ 'bg-amber-500/8': row.kind === 'local' && (isRowMissing(row.model) || fallbackBoundLocalMissing && fallbackRef === `local:${row.model.id}`) }"
          >
            <template v-if="row.kind === 'local'">
              <div class="min-w-0 space-y-0.5">
                <p class="text-sm text-ink flex flex-wrap items-center gap-1.5">
                  <span class="font-medium">{{ row.model.display_name }}</span>
                  <span class="px-1.5 py-0.5 rounded-[6px] border border-hairline bg-surface-muted text-xs text-ink-muted tabular-nums">
                    {{ row.model.arch === 'english_only' ? t('asr.models.archEn') : row.model.arch === 'multilingual' ? t('asr.models.archMulti') : t('asr.models.archUnknown') }}
                  </span>
                  <span class="px-1.5 py-0.5 rounded-[6px] border border-hairline bg-surface-muted text-xs text-ink-muted">
                    {{ row.model.quantization }}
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
                  <span v-if="row.model.official_tier"> · {{ row.model.official_tier }}</span>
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

      <!-- Card 3: per-language routing -->
      <section data-testid="asr-card-routing" class="clarity-card p-4 space-y-3">
        <header class="min-w-0">
          <h3 class="text-sm font-semibold text-ink">{{ t('asr.routing.title') }}</h3>
          <p class="text-xs text-ink-secondary mt-1 leading-relaxed">
            {{ t('asr.routing.desc') }}
          </p>
        </header>

        <div class="space-y-1 py-2 border-t border-soft">
          <label for="asr-fallback" class="text-xs font-medium text-ink">
            {{ t('asr.routing.fallbackLabel') }}
          </label>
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
          <p class="text-xs leading-relaxed" :class="fallbackBoundLocalMissing ? 'text-rose-700 dark:text-rose-300' : 'text-ink-muted'">
            <template v-if="fallbackBoundLocalMissing">
              {{ t('asr.routing.fallbackMissing', { model: labelForRef(fallbackRef) }) }}
            </template>
            <template v-else-if="!fallbackRef">
              {{ t('asr.routing.fallbackRequired') }}
            </template>
            <template v-else>
              {{ t('asr.routing.fallbackHint') }}
            </template>
          </p>
        </div>

        <div class="flex flex-wrap items-center justify-between gap-2 py-2 border-t border-soft">
          <div class="min-w-0">
            <p class="text-xs font-medium text-ink">{{ t('asr.routing.autoPreDetect') }}</p>
            <p class="text-xs text-ink-muted leading-relaxed">
              {{ probe.blockedByMissingCli ? t('asr.probe.blocked') : t('asr.routing.autoPreDetectHint') }}
            </p>
          </div>
          <button
            type="button"
            data-testid="asr-auto-pre-detect-switch"
            role="switch"
            :aria-checked="autoPreDetectEnabled(settings)"
            :disabled="!whisperBinReady"
            class="clarity-switch disabled:opacity-50"
            @click="toggleAutoPreDetect(!autoPreDetectEnabled(settings))"
          >
            <span class="clarity-switch-track"><span /></span>
          </button>
        </div>

        <div class="flex flex-wrap items-center justify-between gap-2 py-2 border-t border-soft">
          <p class="text-xs font-medium text-ink">{{ t('asr.routing.rulesTitle') }}</p>
          <div class="flex items-center gap-1.5">
            <button
              type="button"
              data-testid="toggle-lock-lang-help-btn"
              class="px-2 py-1 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              :aria-expanded="ruleHelpOpen"
              @click="ruleHelpOpen = !ruleHelpOpen"
            >
              {{ t('asr.routing.lockHelp') }}
            </button>
            <button
              type="button"
              data-testid="add-language-rule-btn"
              class="inline-flex items-center gap-1 px-2 py-1 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="addLanguageRule"
            >
              <Plus class="w-3 h-3" />
              <span>{{ t('asr.routing.addRule') }}</span>
            </button>
          </div>
        </div>

        <AccordionPanel :open="ruleHelpOpen">
          <p class="px-3 py-2 text-xs text-ink-muted leading-relaxed">
            {{ t('asr.routing.lockHelpText') }}
          </p>
        </AccordionPanel>

        <ul v-if="Object.keys(routes).length > 0" class="divide-y divide-soft border-t border-hairline">
          <li
            v-for="(route, lang) in routes"
            :key="lang"
            :data-testid="`asr-rule-row-${lang}`"
            class="py-2.5 space-y-2"
          >
            <div class="flex flex-wrap items-center justify-between gap-2">
              <div class="flex items-center gap-2 min-w-0">
                <span class="text-sm font-medium text-ink tabular-nums">{{ lang }}</span>
                <span
                  v-if="healthOf(lang)?.status === 'degraded'"
                  data-testid="rule-degraded-badge"
                  class="px-1.5 py-0.5 rounded-[6px] border border-amber-500/30 bg-amber-500/12 text-xs text-amber-700 dark:text-amber-300"
                >
                  {{ t('asr.routing.degraded', { reason: healthOf(lang)?.reason ?? '' }) }}
                </span>
              </div>
              <div class="flex items-center gap-2">
                <label class="inline-flex items-center gap-1.5 text-xs text-ink-secondary">
                  <input
                    :data-testid="`rule-lock-${lang}`"
                    type="checkbox"
                    :checked="route.lock_detected_language"
                    class="accent-[var(--accent)]"
                    @change="toggleLock(lang, ($event.target as HTMLInputElement).checked)"
                  />
                  <span>{{ t('asr.routing.lockLang') }}</span>
                </label>
                <button
                  type="button"
                  role="switch"
                  :aria-checked="route.enabled"
                  :data-testid="`rule-enabled-${lang}`"
                  class="clarity-switch"
                  @click="toggleRoute(lang, !route.enabled)"
                >
                  <span class="clarity-switch-track"><span /></span>
                </button>
                <button
                  type="button"
                  :data-testid="`delete-rule-${lang}`"
                  class="inline-flex items-center gap-1 px-2 py-1 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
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
                    {{ formatBytes(model.size_bytes) }} · {{ model.quantization }}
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
      @close="downloadModalOpen = false"
      @open-storage="openStorage('model')"
      @imported="downloadModalOpen = false"
    />
    <StorageDirModal
      :open="storageModalOpen"
      :initial-target="storageTarget"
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
