<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue';
import {
  AlertCircle,
  CheckCircle2,
  Download,
  FolderInput,
  Loader2,
  Pause,
  Play,
  Plus,
  Save,
} from 'lucide-vue-next';
import { CoreClientError } from '@/api/client';
import type { AsrProviderDto, Currency, DownloadableAssetDto } from '@/bindings';
import DownloadChannelBar from '@/components/config-modules/DownloadChannelBar.vue';
import EngineImportModal, {
  type ImportAssetKind,
} from '@/components/config-modules/EngineImportModal.vue';
import { useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import { formatBytes } from '@/utils/format';
import { READINESS_STATUS_TONE } from '@/utils/readiness';
import { cloneData } from '@/utils/workflow';

const props = withDefaults(
  defineProps<{
    host?: 'wizard' | 'workbench';
  }>(),
  { host: 'workbench' },
);

const { t, translateCoreError } = useI18n();
const appStore = useAppStore();
const configStore = useConfigStore();

const whisperImportOpen = ref(false);
const modelImportOpen = ref(false);
const whisperImportKind = ref<ImportAssetKind>('whisper_cli');
const actionError = ref<string | null>(null);
const modelSource = ref<'download' | 'import'>('download');
const lastTestFailed = ref(false);
const lastTestError = ref<string | null>(null);
const lastTestSuccess = ref<string | null>(null);
const saving = ref(false);
const saveNotice = ref<string | null>(null);

const asrDraft = reactive({
  id: '',
  name: '',
  base_url: '',
  model: '',
  api_key: '',
  has_api_key: false,
  max_file_size_mb: 25,
  price_per_minute: '',
  currency: 'usd' as Currency,
  enabled: true,
  isNew: false,
});
const selectedAsrId = ref('');
/** Incremented on every draft switch/edit so a late probe result can never paint a stale error. */
let probeSeq = 0;
/** A probe of an unsaved draft, remembered so saving the same draft can promote it to verified. */
const draftProbe = ref<{ snapshot: string; granularity: 'word' | 'segment' | null } | null>(null);

/** Identity of the form state a probe covered; any later edit invalidates it. */
function draftSnapshot(): string {
  return [
    asrDraft.base_url.trim(),
    asrDraft.model.trim(),
    proxyDraft.value.trim(),
    asrDraft.api_key.trim(),
  ].join('|');
}
const proxyDraft = ref(configStore.settings.proxy_url ?? '');

const mode = computed(() => configStore.settings.active_asr_mode);
const asrReadiness = computed(() => configStore.readiness.asr);
const isTesting = computed(() => {
  const key = asrDraft.id ? `asr:${asrDraft.id}` : '';
  return Boolean(key && configStore.testingProviderIds[key]);
});

const whisperBinAsset = computed(() =>
  configStore.downloadCatalog.find((asset) => asset.kind === 'whisper_cli'),
);

const whisperBinDownload = computed(() => {
  const asset = whisperBinAsset.value;
  return asset ? configStore.activeDownloads[asset.id] ?? null : null;
});

const largeV3Variant = ref<'q5_0' | 'fp16'>('q5_0');

/** Only the three main tiers are rendered; the flagship row swaps quantization inline. */
const tierAssets = computed<DownloadableAssetDto[]>(() => {
  const models = configStore.downloadCatalog.filter(
    (asset) => asset.kind === 'whisper_model',
  );
  const pick = (tier: string, quantization?: string) =>
    models.find(
      (asset) =>
        asset.tier === tier &&
        (quantization === undefined || asset.quantization === quantization),
    );
  return [
    pick('base'),
    pick('medium'),
    pick('large-v3', largeV3Variant.value) ?? pick('large-v3'),
  ].filter((asset): asset is DownloadableAssetDto => Boolean(asset));
});


function downloadStateOf(assetId: string | undefined) {
  if (!assetId) {
    return null;
  }
  return configStore.activeDownloads[assetId] ?? null;
}

function percentOf(asset: DownloadableAssetDto): number {
  const state = downloadStateOf(asset.id);
  if (!state || state.totalBytes <= 0) {
    return 0;
  }
  return Math.min(100, Math.round((state.downloadedBytes / state.totalBytes) * 100));
}

/** A specific `.bin` asset is installed only when the backend says that very file is present. */
function isInstalled(asset: DownloadableAssetDto): boolean {
  return asset.already_installed;
}

/** Case-insensitive file stem of a path (`/a/b/ggml-large-v3-q5_0.bin` -> `ggml-large-v3-q5_0`). */
function pathStem(path: string | null | undefined): string {
  const base = (path ?? '').trim().split(/[/\\]/).pop() ?? '';
  return base.replace(/\.bin$/i, '').toLowerCase();
}

/**
 * The active model is decided by the exact file on disk, so `large-v3` `q5_0` and `fp16` never
 * claim each other's slot.
 */
function isActive(asset: DownloadableAssetDto): boolean {
  const active = pathStem(configStore.engineStatus?.whisper_model_path);
  if (!active) {
    return false;
  }
  return active === asset.id.toLowerCase() || active === pathStem(asset.display_name);
}

function loadAsrDraft(provider: AsrProviderDto): void {
  probeSeq++;
  selectedAsrId.value = provider.id;
  asrDraft.id = provider.id;
  asrDraft.name = provider.name;
  asrDraft.base_url = provider.base_url;
  asrDraft.model = provider.model;
  asrDraft.api_key = '';
  asrDraft.has_api_key = provider.has_api_key;
  asrDraft.max_file_size_mb = Math.max(
    1,
    Math.round(provider.max_file_size_bytes / (1024 * 1024)),
  );
  asrDraft.price_per_minute =
    provider.price_per_minute !== null ? String(provider.price_per_minute) : '';
  asrDraft.currency = provider.currency;
  asrDraft.enabled = provider.enabled;
  asrDraft.isNew = false;
  lastTestFailed.value = false;
  lastTestError.value = null;
  lastTestSuccess.value = null;
  saveNotice.value = null;
}

function startNewAsrProvider(): void {
  probeSeq++;
  const id = `asr-${Date.now()}`;
  selectedAsrId.value = id;
  asrDraft.id = id;
  asrDraft.name = '';
  asrDraft.base_url = 'https://api.openai.com/v1';
  asrDraft.model = 'whisper-1';
  asrDraft.api_key = '';
  asrDraft.has_api_key = false;
  asrDraft.max_file_size_mb = 25;
  asrDraft.price_per_minute = '0.006';
  asrDraft.currency = 'usd';
  asrDraft.enabled = true;
  asrDraft.isNew = true;
  lastTestFailed.value = false;
  lastTestError.value = null;
  lastTestSuccess.value = null;
};

watch(
  () => configStore.asrProviders,
  (list) => {
    if (!asrDraft.id && list.length > 0) {
      const preferred =
        list.find((p) => p.id === configStore.settings.active_cloud_asr_id) ?? list[0];
      loadAsrDraft(preferred);
      return;
    }
    if (!asrDraft.isNew && asrDraft.id && !list.some((p) => p.id === asrDraft.id)) {
      if (list.length > 0) {
        loadAsrDraft(list[0]);
      } else {
        asrDraft.id = '';
        asrDraft.name = '';
      }
    }
  },
  { immediate: true },
);

watch(
  () => configStore.settings.proxy_url,
  (next) => {
    proxyDraft.value = next ?? '';
  },
);

/** Any edit invalidates the previous probe result for this draft. */
watch(
  [
    () => asrDraft.name,
    () => asrDraft.base_url,
    () => asrDraft.model,
    () => asrDraft.api_key,
    proxyDraft,
  ],
  () => {
    probeSeq++;
    draftProbe.value = null;
    lastTestFailed.value = false;
    lastTestError.value = null;
    lastTestSuccess.value = null;
  },
);

async function switchMode(next: 'local' | 'cloud'): Promise<void> {
  if (mode.value === next) {
    return;
  }
  try {
    await configStore.patchSettings({ active_asr_mode: next });
  } catch (err) {
    appStore.setError(err);
  }
}

async function setBackend(next: 'auto' | 'cpu_only'): Promise<void> {
  await configStore
    .patchSettings({ local_asr: { ...configStore.settings.local_asr, backend: next } })
    .catch((err) => appStore.setError(err));
}

async function startWhisperDownload(asset: DownloadableAssetDto): Promise<void> {
  actionError.value = null;
  try {
    await configStore.startAssetDownload(asset.id);
    await configStore.refreshEngineStatus();
  } catch (err) {
    actionError.value =
      err instanceof CoreClientError
        ? translateCoreError(err.payload)
        : translateCoreError({ error_code: 'other', params: { detail: String(err) } });
  }
}

async function pauseDownload(assetId: string): Promise<void> {
  await configStore.pauseAssetDownload(assetId).catch((err) => appStore.setError(err));
}

/** Marks an already-downloaded GGML file as the active model. */
async function activateModel(asset: DownloadableAssetDto): Promise<void> {
  try {
    // Ask the backend to re-resolve by the exact asset id; it writes the precise `model_path`
    // through `heal_local_asr`/`find_model_by_name`. Never recycle the previously active path.
    await configStore.patchSettings({
      local_asr: {
        ...configStore.settings.local_asr,
        model_name: asset.id,
        model_path: null,
      },
    });
    await configStore.refreshEngineStatus();
    await configStore.loadSettings();
  } catch (err) {
    appStore.setError(err);
  }
}

function openWhisperImport(): void {
  whisperImportKind.value = 'whisper_cli';
  whisperImportOpen.value = true;
}

function openModelImport(): void {
  modelImportOpen.value = true;
  modelSource.value = 'import';
}

function canSaveAsr(): boolean {
  return (
    !isTesting.value &&
    !saving.value &&
    !lastTestFailed.value &&
    asrDraft.name.trim().length > 0 &&
    asrDraft.base_url.trim().length > 0 &&
    asrDraft.model.trim().length > 0
  );
}

async function testAsrConnection(): Promise<void> {
  const seq = ++probeSeq;
  lastTestFailed.value = false;
  lastTestError.value = null;
  lastTestSuccess.value = null;
  try {
    const outcome = await configStore.testAndPersistProvider({
      kind: 'asr',
      provider_id: asrDraft.id.trim() ? asrDraft.id.trim() : null,
      base_url: asrDraft.base_url.trim(),
      model: asrDraft.model.trim(),
      api_key: asrDraft.api_key.trim() ? asrDraft.api_key.trim() : null,
      supports_thinking: null,
      proxy_url: proxyDraft.value.trim(),
    });
    if (seq !== probeSeq) {
      return;
    }
    // A draft probe cannot mark the saved provider ready: remember it and promote it on save.
    draftProbe.value = outcome.persisted
      ? null
      : {
          snapshot: draftSnapshot(),
          granularity: outcome.result.timestamp_granularity ?? null,
        };
    lastTestSuccess.value = `${t('models.testSuccess')} (${outcome.result.timestamp_granularity ?? 'segment'})`;
  } catch (err) {
    if (seq !== probeSeq) {
      return;
    }
    lastTestFailed.value = true;
    lastTestError.value =
      err instanceof CoreClientError
        ? translateCoreError(err.payload)
        : translateCoreError({ error_code: 'other', params: { detail: String(err) } });
  }
}

async function saveAsrProvider(): Promise<void> {
  if (!canSaveAsr()) {
    return;
  }
  saving.value = true;
  saveNotice.value = null;
  appStore.clearError();
  try {
    const parsedPrice = asrDraft.price_per_minute.trim()
      ? Number.parseFloat(asrDraft.price_per_minute)
      : null;
    const savedId = asrDraft.id.trim();
    await configStore.saveProvider({
      provider: {
        kind: 'asr',
        id: savedId,
        name: asrDraft.name.trim(),
        base_url: asrDraft.base_url.trim(),
        model: asrDraft.model.trim(),
        max_file_size_bytes: Math.max(1, asrDraft.max_file_size_mb) * 1024 * 1024,
        price_per_minute:
          parsedPrice !== null && Number.isFinite(parsedPrice) ? parsedPrice : null,
        currency: asrDraft.currency,
        enabled: asrDraft.enabled,
      },
      api_key: asrDraft.api_key.trim() ? asrDraft.api_key.trim() : null,
    });
    if (proxyDraft.value.trim() !== (configStore.settings.proxy_url ?? '')) {
      await configStore.patchSettings({
        proxy_url: proxyDraft.value.trim() ? proxyDraft.value.trim() : null,
      });
    }
    // Promote a draft probe that covered exactly this saved payload: the backend now exposes the
    // persisted key fingerprint, so no second round-trip is needed.
    const probe = draftProbe.value;
    if (probe && probe.snapshot === draftSnapshot()) {
      await configStore.confirmProviderVerified('asr', savedId, probe.granularity);
    }
    draftProbe.value = null;
    const persisted = configStore.asrProviders.find((p) => p.id === savedId);
    if (persisted) {
      loadAsrDraft(persisted);
    } else {
      asrDraft.isNew = false;
      asrDraft.api_key = '';
    }
    saveNotice.value = t('models.providerSaved');
  } catch (err) {
    appStore.setError(err);
  } finally {
    saving.value = false;
  }
}

async function setActiveProvider(id: string): Promise<void> {
  if (!id.trim()) {
    return;
  }
  await configStore
    .patchSettings({ active_asr_mode: 'cloud', active_cloud_asr_id: id })
    .catch((err) => appStore.setError(err));
}

/** `true` when this module owns the single primary action of the current screen. */
const saveButtonClass = computed(() => props.host === 'workbench');

const whisperReady = computed(() => Boolean(configStore.engineStatus?.whisper_bin_available));
const whisperPath = computed(() => configStore.engineStatus?.whisper_bin_path ?? '');
</script>

<template>
  <div class="space-y-4">
    <!-- Compact inline mode selector -->
    <div
      data-testid="asr-mode-row"
      class="rounded-[12px] border border-hairline bg-surface px-4 py-3 flex flex-wrap items-center justify-between gap-3"
    >
      <div class="flex items-center gap-2 min-w-0">
        <span class="text-xs font-medium text-ink-secondary whitespace-nowrap">
          {{ t('models.asrMode') }}
        </span>
        <div
          role="radiogroup"
          :aria-label="t('models.asrMode')"
          class="inline-flex p-0.5 rounded-[9px] bg-surface-muted border border-hairline"
        >
          <button
            type="button"
            role="radio"
            data-testid="asr-mode-local"
            :aria-checked="mode === 'local'"
            class="px-3 py-1 rounded-[7px] text-xs font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            :class="
              mode === 'local'
                ? 'bg-surface shadow-tab text-ink font-semibold'
                : 'text-ink-secondary hover:text-ink'
            "
            @click="switchMode('local')"
          >
            {{ t('models.asrModes.local') }}
          </button>
          <button
            type="button"
            role="radio"
            data-testid="asr-mode-cloud"
            :aria-checked="mode === 'cloud'"
            class="px-3 py-1 rounded-[7px] text-xs font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            :class="
              mode === 'cloud'
                ? 'bg-surface shadow-tab text-ink font-semibold'
                : 'text-ink-secondary hover:text-ink'
            "
            @click="switchMode('cloud')"
          >
            {{ t('models.asrModes.cloud') }}
          </button>
        </div>
      </div>

      <span
        data-testid="asr-readiness-pill"
        class="inline-flex items-center gap-1.5 px-2.5 py-0.5 rounded-full text-xs font-medium border shrink-0"
        :class="READINESS_STATUS_TONE[asrReadiness.status]"
      >
        <Loader2 v-if="asrReadiness.status === 'checking'" class="w-3 h-3 animate-spin" />
        <CheckCircle2 v-else-if="asrReadiness.status === 'ready'" class="w-3 h-3" />
        <AlertCircle v-else class="w-3 h-3" />
        <span>{{ t(`readiness.status.${asrReadiness.status}`) }}</span>
      </span>
    </div>

    <!-- Local Whisper branch -->
    <template v-if="mode === 'local'">
      <DownloadChannelBar mode="both" :host="host" />

      <section data-testid="whisper-cli-card" class="clarity-card p-5 space-y-3">
        <div class="flex flex-wrap items-start justify-between gap-3">
          <div class="min-w-0 space-y-1">
            <h3 class="text-sm font-semibold text-ink">{{ t('models.whisperStatus') }}</h3>
            <p class="text-xs text-ink-secondary truncate" data-testid="whisper-cli-path">
              {{ whisperPath || t('models.missing') }}
            </p>
          </div>
          <label class="flex items-center gap-2 shrink-0">
            <span class="text-xs font-medium text-ink-secondary">
              {{ t('models.backend') }}
            </span>
            <select
              data-testid="whisper-backend-select"
              :value="configStore.settings.local_asr.backend"
              class="rounded-[8px] border border-hairline bg-input-bg px-2 py-1 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @change="setBackend(($event.target as HTMLSelectElement).value as 'auto' | 'cpu_only')"
            >
              <option value="auto">{{ t('models.backends.auto') }}</option>
              <option value="cpu_only">{{ t('models.backends.cpu_only') }}</option>
            </select>
          </label>
        </div>

        <div v-if="whisperBinAsset" class="space-y-2">
          <div class="flex flex-wrap items-center gap-2">
            <button
              v-if="!whisperBinDownload || whisperBinDownload.phase === 'failed' || whisperBinDownload.phase === 'paused'"
              type="button"
              data-testid="download-whisper-cli-btn"
              class="inline-flex items-center gap-1.5 px-3 py-2 rounded-[10px] border border-hairline bg-surface-muted text-xs font-semibold text-ink hover:border-hairline-strong hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="startWhisperDownload(whisperBinAsset)"
            >
              <Play v-if="whisperBinDownload?.phase === 'paused'" class="w-3.5 h-3.5" />
              <Download v-else class="w-3.5 h-3.5" />
              <span>
                {{
                  whisperBinDownload?.phase === 'paused'
                    ? t('models.resumeDownload')
                    : t('models.downloadWhisperCli')
                }}
              </span>
              <span class="text-ink-muted tabular-nums">
                ({{ formatBytes(whisperBinAsset.size_bytes) }})
              </span>
            </button>

            <button
              v-else-if="!whisperReady"
              type="button"
              data-testid="pause-whisper-cli-btn"
              class="inline-flex items-center gap-1.5 px-3 py-2 rounded-[10px] border border-hairline text-xs font-medium text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="pauseDownload(whisperBinAsset.id)"
            >
              <Pause class="w-3.5 h-3.5" />
              <span>{{ t('models.pauseDownload') }}</span>
            </button>

            <button
              type="button"
              data-testid="import-whisper-cli-btn"
              class="inline-flex items-center gap-1.5 px-3 py-2 rounded-[10px] border border-hairline text-xs font-medium text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="openWhisperImport"
            >
              <FolderInput class="w-3.5 h-3.5" />
              <span>{{ t('models.importLocal') }}</span>
            </button>
          </div>

          <div v-if="whisperBinDownload && !whisperReady" class="space-y-1">
            <div class="h-1.5 rounded-full bg-surface-muted overflow-hidden">
              <div
                class="h-full w-full bg-accent progress-track-scale"
                :class="percentOf(whisperBinAsset) < 100 ? 'progress-shimmer' : ''"
                :style="{ transform: `scaleX(${percentOf(whisperBinAsset) / 100})` }"
              />
            </div>
            <p class="text-xs text-ink-secondary tabular-nums">
              {{ t(`models.downloadPhases.${whisperBinDownload.phase}`) }} ·
              {{ percentOf(whisperBinAsset) }}%
            </p>
          </div>
        </div>
      </section>

      <!-- Model source + 3 main tiers -->
      <section data-testid="whisper-model-card" class="clarity-card p-5 space-y-3">
        <div class="flex flex-wrap items-center justify-between gap-3">
          <h3 class="text-sm font-semibold text-ink">{{ t('models.whisperModelStatus') }}</h3>
          <div
            role="radiogroup"
            :aria-label="t('models.whisperModelStatus')"
            class="inline-flex p-0.5 rounded-[9px] bg-surface-muted border border-hairline"
          >
            <button
              type="button"
              role="radio"
              data-testid="whisper-source-download"
              :aria-checked="modelSource === 'download'"
              class="px-3 py-1 rounded-[7px] text-xs font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              :class="
                modelSource === 'download'
                  ? 'bg-surface shadow-tab text-ink font-semibold'
                  : 'text-ink-secondary hover:text-ink'
              "
              @click="modelSource = 'download'"
            >
              {{ t('models.whisperTiers.onlineSource') }}
            </button>
            <button
              type="button"
              role="radio"
              data-testid="whisper-source-import"
              :aria-checked="modelSource === 'import'"
              class="px-3 py-1 rounded-[7px] text-xs font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              :class="
                modelSource === 'import'
                  ? 'bg-surface shadow-tab text-ink font-semibold'
                  : 'text-ink-secondary hover:text-ink'
              "
              @click="modelSource = 'import'"
            >
              {{ t('models.whisperTiers.importSource') }}
            </button>
          </div>
        </div>

        <p class="text-xs text-ink-secondary truncate" data-testid="whisper-model-path">
          {{ configStore.engineStatus?.whisper_model_path || t('models.modelMissingHint') }}
        </p>

        <ul v-if="modelSource === 'download'" class="space-y-2">
          <li
            v-for="asset in tierAssets"
            :key="asset.id"
            :data-testid="`whisper-tier-${asset.tier}-${asset.quantization ?? 'default'}`"
            class="rounded-[10px] border border-hairline bg-surface px-3.5 py-3 flex flex-wrap items-center gap-3"
            :class="isInstalled(asset) ? 'border-emerald-500/30' : ''"
          >
            <div class="min-w-0 flex-1">
              <div class="flex items-center gap-2 min-w-0">
                <span class="text-xs font-semibold text-ink truncate">
                  {{ t(`models.whisperTiers.${asset.tier}.title`) }}
                </span>
                <span
                  v-if="asset.recommended"
                  class="px-1.5 py-0.5 rounded-full bg-emerald-500/12 text-emerald-700 dark:text-emerald-300 text-xs border border-emerald-500/30 shrink-0"
                >
                  {{ t('models.whisperTiers.recommended') }}
                </span>
                <span
                  v-if="isActive(asset)"
                  class="px-1.5 py-0.5 rounded-full bg-surface-muted text-ink-secondary text-xs border border-hairline shrink-0"
                >
                  {{ t('models.whisperTiers.active') }}
                </span>
              </div>
              <p class="text-xs text-ink-muted mt-0.5 leading-relaxed">
                {{ t(`models.whisperTiers.${asset.tier}.desc`) }} ·
                {{ formatBytes(asset.size_bytes) }}
                <template v-if="asset.tier === 'large-v3'">
                  · {{ asset.quantization?.toUpperCase() }}
                </template>
              </p>

              <div
                v-if="downloadStateOf(asset.id) && !isInstalled(asset)"
                class="mt-2 space-y-1"
              >
                <div class="h-1.5 rounded-full bg-surface-muted overflow-hidden">
                  <div
                    class="h-full w-full bg-accent progress-track-scale"
                    :class="percentOf(asset) < 100 ? 'progress-shimmer' : ''"
                    :style="{ transform: `scaleX(${percentOf(asset) / 100})` }"
                  />
                </div>
                <p class="text-xs text-ink-secondary tabular-nums">
                  {{ t(`models.downloadPhases.${downloadStateOf(asset.id)!.phase}`) }} ·
                  {{ percentOf(asset) }}%
                </p>
              </div>
            </div>

            <div v-if="asset.tier === 'large-v3'" class="flex items-center gap-1 shrink-0">
              <button
                v-for="variant in (['q5_0', 'fp16'] as const)"
                :key="variant"
                type="button"
                class="px-2 py-0.5 rounded-[7px] text-xs font-medium border focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                :class="
                  (asset.quantization === variant)
                    ? 'bg-active-bg text-ink border-accent'
                    : 'bg-surface text-ink-secondary border-hairline hover:bg-hover-bg'
                "
                @click="largeV3Variant = variant"
              >
                {{ variant.toUpperCase() }}
              </button>
            </div>

            <div class="flex items-center gap-2 shrink-0">
              <!-- Active row: nothing to do. Installed but inactive: offer the switch. -->
              <span
                v-if="isActive(asset)"
                :data-testid="`active-whisper-tier-${asset.tier}`"
                class="text-xs font-medium text-emerald-700 dark:text-emerald-300"
              >
                {{ t('models.whisperTiers.active') }}
              </span>
              <button
                v-else-if="isInstalled(asset)"
                type="button"
                :data-testid="`activate-whisper-tier-${asset.tier}`"
                class="px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click="activateModel(asset)"
              >
                {{ t('models.whisperTiers.setActive') }}
              </button>
              <button
                v-else-if="downloadStateOf(asset.id)?.phase === 'downloading'"
                type="button"
                class="px-2.5 py-1.5 rounded-[8px] border border-hairline text-xs font-medium text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click="pauseDownload(asset.id)"
              >
                {{ t('models.pauseDownload') }}
              </button>
              <button
                v-else
                type="button"
                :data-testid="`download-whisper-tier-${asset.tier}`"
                class="px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click="startWhisperDownload(asset)"
              >
                {{
                  downloadStateOf(asset.id)?.phase === 'paused'
                    ? t('models.resumeDownload')
                    : t('models.downloadWhisperModel')
                }}
              </button>
            </div>
          </li>
        </ul>

        <div v-else class="space-y-2">
          <p class="text-xs text-ink-secondary leading-relaxed">
            {{ t('models.whisperTiers.importHint') }}
          </p>
          <button
            type="button"
            data-testid="pick-whisper-model-btn"
            class="inline-flex items-center gap-1.5 px-3 py-2 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="openModelImport"
          >
            <FolderInput class="w-3.5 h-3.5" />
            <span>{{ t('models.whisperTiers.chooseLocalFile') }}</span>
          </button>
        </div>
      </section>
    </template>

    <!-- Cloud ASR branch -->
    <template v-else>
      <div class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-3">
        <button
          v-for="provider in configStore.asrProviders"
          :key="provider.id"
          type="button"
          :data-testid="`asr-provider-${provider.id}`"
          class="min-w-0 rounded-[10px] border p-3.5 text-left transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          :class="
            asrDraft.id === provider.id && !asrDraft.isNew
              ? 'bg-active-bg text-ink border-accent'
              : 'bg-surface border-hairline text-ink hover:bg-hover-bg shadow-clarity'
          "
          @click="loadAsrDraft(provider)"
        >
          <div class="flex items-center justify-between gap-2 min-w-0">
            <span class="text-sm font-semibold truncate">{{ provider.name }}</span>
            <span
              v-if="configStore.settings.active_cloud_asr_id === provider.id"
              class="text-xs px-1.5 py-0.5 rounded-full bg-surface text-ink border border-hairline shrink-0"
            >
              {{ t('models.activeCloudAsr') }}
            </span>
          </div>
          <div class="text-xs truncate mt-1 text-ink-secondary">{{ provider.model }}</div>
        </button>

        <button
          type="button"
          data-testid="add-asr-provider-btn"
          class="min-w-0 min-h-[76px] inline-flex items-center justify-center gap-1.5 px-3 py-2 rounded-[10px] border border-dashed border-hairline-strong text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="startNewAsrProvider"
        >
          <Plus class="w-3.5 h-3.5" />
          <span>{{ t('models.addProvider') }}</span>
        </button>
      </div>

      <div
        v-if="configStore.asrProviders.length === 0 && !asrDraft.isNew"
        data-testid="empty-asr-providers"
        class="clarity-card p-8 flex flex-col items-center justify-center text-center"
      >
        <p class="text-sm text-ink-secondary">{{ t('models.emptyAsrProviders') }}</p>
      </div>

      <section v-else data-testid="asr-cloud-form" class="clarity-card p-5 space-y-4">
        <div class="grid grid-cols-12 gap-4">
          <label class="col-span-12 sm:col-span-6 lg:col-span-4 block min-w-0 space-y-1.5">
            <span class="text-xs font-medium text-ink-secondary">
              {{ t('models.providerName') }}
            </span>
            <input
              v-model="asrDraft.name"
              data-testid="asr-provider-name"
              type="text"
              class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            />
          </label>

          <label class="col-span-12 sm:col-span-6 lg:col-span-8 block min-w-0 space-y-1.5">
            <span class="text-xs font-medium text-ink-secondary">{{ t('models.baseUrl') }}</span>
            <input
              v-model="asrDraft.base_url"
              data-testid="asr-provider-base-url"
              type="text"
              class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            />
          </label>

          <label class="col-span-12 sm:col-span-6 lg:col-span-4 block min-w-0 space-y-1.5">
            <span class="text-xs font-medium text-ink-secondary">{{ t('models.modelId') }}</span>
            <input
              v-model="asrDraft.model"
              data-testid="asr-provider-model"
              type="text"
              class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            />
          </label>

          <label class="col-span-12 sm:col-span-6 lg:col-span-4 block min-w-0 space-y-1.5">
            <span class="text-xs font-medium text-ink-secondary">{{ t('models.apiKey') }}</span>
            <input
              v-model="asrDraft.api_key"
              data-testid="asr-provider-api-key"
              type="password"
              :placeholder="asrDraft.has_api_key ? t('models.apiKeySavedHint') : ''"
              class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            />
          </label>

          <label class="col-span-12 block min-w-0 space-y-1.5">
            <span class="text-xs font-medium text-ink-secondary">
              {{ t('models.proxyContext.asrLabel') }}
            </span>
            <input
              v-model="proxyDraft"
              data-testid="asr-provider-proxy"
              type="text"
              placeholder="http://127.0.0.1:7890"
              class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            />
            <span class="block text-xs text-ink-muted leading-relaxed">
              {{ t('models.proxyContext.asrHint') }}
            </span>
          </label>

          <label class="col-span-12 sm:col-span-4 block min-w-0 space-y-1.5">
            <span class="text-xs font-medium text-ink-secondary">
              {{ t('models.maxFileSizeMb') }}
            </span>
            <input
              v-model.number="asrDraft.max_file_size_mb"
              data-testid="asr-max-file-mb"
              type="number"
              min="1"
              class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm tabular-nums text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            />
          </label>

          <label class="col-span-6 sm:col-span-4 block min-w-0 space-y-1.5">
            <span class="text-xs font-medium text-ink-secondary">
              {{ t('models.pricePerMinute') }}
            </span>
            <input
              v-model="asrDraft.price_per_minute"
              data-testid="asr-price-per-minute"
              type="text"
              class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm tabular-nums text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            />
          </label>

          <label class="col-span-6 sm:col-span-4 block min-w-0 space-y-1.5">
            <span class="text-xs font-medium text-ink-secondary">{{ t('models.currency') }}</span>
            <select
              v-model="asrDraft.currency"
              data-testid="asr-currency"
              class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            >
              <option value="usd">USD</option>
              <option value="cny">CNY</option>
            </select>
          </label>
        </div>

        <div
          v-if="lastTestError"
          data-testid="asr-test-error"
          role="alert"
          class="flex items-start gap-2 px-3.5 py-2.5 rounded-[10px] bg-rose-500/12 border border-rose-500/30 text-xs text-rose-700 dark:text-rose-300"
        >
          <AlertCircle class="w-4 h-4 shrink-0 mt-0.5" />
          <span>{{ lastTestError }}</span>
        </div>

        <div
          v-if="lastTestSuccess"
          data-testid="asr-test-success"
          class="flex items-center gap-2 px-3.5 py-2.5 rounded-[10px] bg-emerald-500/12 border border-emerald-500/30 text-xs text-emerald-700 dark:text-emerald-300"
        >
          <CheckCircle2 class="w-4 h-4 shrink-0" />
          <span>{{ lastTestSuccess }}</span>
        </div>

        <p
          v-if="saveNotice"
          data-testid="asr-save-notice"
          class="text-xs text-emerald-700 dark:text-emerald-300"
        >
          {{ saveNotice }}
        </p>

        <div class="flex flex-wrap items-center justify-end gap-2 pt-1">
          <button
            v-if="!asrDraft.isNew && asrDraft.id"
            type="button"
            data-testid="set-active-asr-btn"
            class="mr-auto px-3 py-2 rounded-[10px] border border-hairline text-xs font-medium text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="setActiveProvider(asrDraft.id)"
          >
            {{ t('models.setActive') }}
          </button>

          <button
            type="button"
            data-testid="test-asr-btn"
            :disabled="isTesting"
            class="px-3.5 py-2 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="testAsrConnection"
          >
            {{
              isTesting ? t('models.testing') : t('models.testConnectionWithTimestamps')
            }}
          </button>

          <button
            type="button"
            data-testid="save-asr-btn"
            :disabled="!canSaveAsr()"
            :class="saveButtonClass ? 'btn-accent inline-flex items-center gap-1.5 px-4 py-2 text-xs font-semibold disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]' : 'inline-flex items-center gap-1.5 px-4 py-2 rounded-[10px] border border-hairline bg-surface-muted text-xs font-semibold text-ink hover:border-hairline-strong hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]'"
            @click="saveAsrProvider"
          >
            <Save class="w-3.5 h-3.5" />
            <span>{{ t('models.saveProvider') }}</span>
          </button>
        </div>
      </section>
    </template>

    <div
      v-if="actionError"
      data-testid="asr-module-error"
      role="alert"
      class="flex items-start gap-2 px-3 py-2.5 rounded-[10px] bg-rose-500/12 border border-rose-500/30 text-xs text-rose-700 dark:text-rose-300"
    >
      <AlertCircle class="w-4 h-4 shrink-0 mt-0.5" />
      <span>{{ actionError }}</span>
    </div>

    <EngineImportModal
      :open="whisperImportOpen"
      :asset-kind="whisperImportKind"
      @close="whisperImportOpen = false"
    />
    <EngineImportModal
      :open="modelImportOpen"
      asset-kind="whisper_model"
      :hint="t('models.whisperTiers.importHint')"
      @close="modelImportOpen = false"
    />
  </div>
</template>
