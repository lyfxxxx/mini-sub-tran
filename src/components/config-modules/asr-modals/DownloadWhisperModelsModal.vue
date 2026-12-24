<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue';
import { Check, Download, HardDrive, Loader2, Pause, RefreshCw, X } from 'lucide-vue-next';
import { CoreClientError } from '@/api/client';
import type { DownloadableAssetDto } from '@/bindings';
import SegmentedControl from '@/components/SegmentedControl.vue';
import DownloadChannelBar from '@/components/config-modules/DownloadChannelBar.vue';
import { useEscapeToClose } from '@/composables/useEscapeToClose';
import { useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import { formatBytes, formatQuantizationLabel } from '@/utils/format';
import { localModels } from '@/utils/readiness';

const props = defineProps<{ open: boolean }>();
const emit = defineEmits<{ close: []; openStorage: []; imported: [] }>();

const { t, translateCoreError, currentLocale } = useI18n();
const appStore = useAppStore();
const configStore = useConfigStore();

const titleId = 'download-whisper-models-title';
const actionError = ref<string | null>(null);
const itemErrors = reactive<Record<string, string>>({});
const categoryTab = ref<'general' | 'language'>('general');
const selectedLang = ref<string>('zh');
const largeV3Quant = ref<'q5_0' | 'fp16'>('q5_0');
const refreshing = ref(false);
const channelBarRef = ref<InstanceType<typeof DownloadChannelBar> | null>(null);

const allWhisperModels = computed(() =>
  configStore.downloadCatalog.filter(
    (asset) => asset.kind === 'whisper_model' && !asset.probe_candidate,
  ),
);

const categoryOptions = computed(() => [
  { id: 'general', label: t('asr.modal.download.tabGeneral'), testId: 'download-tab-general' },
  { id: 'language', label: t('asr.modal.download.tabLanguage'), testId: 'download-tab-language' },
]);

const languageChips = computed(() => [
  { id: 'zh', label: t('asr.modal.download.langZh') },
  { id: 'en', label: t('asr.modal.download.langEn') },
  { id: 'ja', label: t('asr.modal.download.langJa') },
  { id: 'ko', label: t('asr.modal.download.langKo') },
  { id: 'fr', label: t('asr.modal.download.langFr') },
  { id: 'de', label: t('asr.modal.download.langDe') },
  { id: 'es', label: t('asr.modal.download.langEs') },
  { id: 'ru', label: t('asr.modal.download.langRu') },
  { id: 'pt', label: t('asr.modal.download.langPt') },
  { id: 'it', label: t('asr.modal.download.langIt') },
  { id: 'yue', label: t('asr.modal.download.langYue') },
  { id: 'other', label: t('asr.modal.download.langOther') },
]);

const generalAssets = computed<DownloadableAssetDto[]>(() =>
  allWhisperModels.value.filter((asset) => asset.category !== 'language_specific'),
);

const largeV3Variants = computed<DownloadableAssetDto[]>(() =>
  generalAssets.value.filter((asset) => asset.tier === 'large-v3' && asset.slot === 'flagship'),
);

const hasLargeV3Fp16 = computed(() =>
  largeV3Variants.value.some((asset) => asset.quantization?.toUpperCase() === 'FP16'),
);

const largeV3VariantOptions = computed(() => {
  const q5 = largeV3Variants.value.find((asset) => asset.quantization?.toUpperCase() !== 'FP16');
  const fp16 = largeV3Variants.value.find((asset) => asset.quantization?.toUpperCase() === 'FP16');
  const out: Array<{ id: string; label: string }> = [];
  if (q5) {
    out.push({ id: 'q5_0', label: `Q5_0 · ${formatBytes(q5.size_bytes)}` });
  }
  if (fp16) {
    out.push({ id: 'fp16', label: `FP16 · ${formatBytes(fp16.size_bytes)}` });
  }
  return out;
});

const displayGeneralList = computed<Array<{ asset: DownloadableAssetDto; isLargeV3Group: boolean }>>(() => {
  const order = (asset: DownloadableAssetDto) => {
    if (asset.slot === 'fast') return 0;
    if (asset.tier === 'medium') return 1;
    if (asset.tier === 'large-v3-turbo') return 2;
    if (asset.slot === 'flagship') return 3;
    return 4;
  };

  const out: Array<{ asset: DownloadableAssetDto; isLargeV3Group: boolean }> = [];
  let addedLargeV3 = false;

  for (const asset of generalAssets.value) {
    const isLargeV3 = asset.tier === 'large-v3' && asset.slot === 'flagship';
    if (isLargeV3) {
      if (addedLargeV3) {
        continue;
      }
      const chosen =
        largeV3Variants.value.find((item) =>
          largeV3Quant.value === 'fp16'
            ? item.quantization?.toUpperCase() === 'FP16'
            : item.quantization?.toUpperCase() !== 'FP16',
        ) ?? asset;
      out.push({ asset: chosen, isLargeV3Group: true });
      addedLargeV3 = true;
    } else {
      out.push({ asset, isLargeV3Group: false });
    }
  }

  return out.sort((a, b) => order(a.asset) - order(b.asset));
});

const languageModels = computed<DownloadableAssetDto[]>(() => {
  const lang = selectedLang.value;
  return allWhisperModels.value
    .filter((asset) => {
      const langs = asset.recommended_languages ?? [];
      return langs.includes(lang);
    })
    .sort((a, b) => {
      const aSpec = a.category === 'language_specific' ? 0 : 1;
      const bSpec = b.category === 'language_specific' ? 0 : 1;
      return aSpec - bSpec;
    });
});

const hardware = computed(() => configStore.hardwareProfile);
const recommendedSlot = computed(() => hardware.value?.recommended_slot ?? null);

const recommendedLabel = computed(() => {
  switch (recommendedSlot.value) {
    case 'fast':
      return t('asr.modal.download.recommendedFast');
    case 'flagship':
      return t('asr.modal.download.recommendedFlagship');
    case 'balanced':
      return t('asr.modal.download.recommendedBalanced');
    default:
      return '';
  }
});

const ramGb = computed(() => {
  const mb = hardware.value?.total_ram_mb ?? 0;
  return mb > 0 ? Math.round(mb / 1024) : 0;
});

const vramGb = computed(() => {
  const mb = hardware.value?.vram_mb ?? 0;
  return mb > 0 ? Math.round(mb / 1024) : 0;
});

const storageDir = computed(
  () => configStore.engineStatus?.effective_model_download_dir ?? '',
);

function isHardwareFit(asset: DownloadableAssetDto): boolean {
  return Boolean(recommendedSlot.value && asset.slot === recommendedSlot.value && asset.tier !== 'medium');
}

function installedStateOf(asset: DownloadableAssetDto): { exact: boolean; variantQuant: string | null } {
  const pool = localModels(configStore.settings);
  if (asset.already_installed) {
    return { exact: true, variantQuant: null };
  }
  const managedId = `managed-${asset.id.toLowerCase().replace(/[^a-z0-9]+/g, '-')}`;
  const exactMatch = pool.find(
    (model) =>
      model.id.toLowerCase() === managedId ||
      model.file_name.toLowerCase().includes(asset.id.toLowerCase()),
  );
  if (exactMatch) {
    return { exact: true, variantQuant: null };
  }
  if (asset.category !== 'language_specific' && asset.tier) {
    const sameTier = pool.find(
      (model) =>
        model.official_tier &&
        model.official_tier.toLowerCase() === asset.tier.toLowerCase(),
    );
    if (sameTier) {
      return { exact: false, variantQuant: formatQuantizationLabel(sameTier.quantization) || null };
    }
  }
  return { exact: false, variantQuant: null };
}

function downloadState(asset: DownloadableAssetDto) {
  return configStore.activeDownloads[asset.id] ?? null;
}

function isInProgress(asset: DownloadableAssetDto): boolean {
  const phase = downloadState(asset)?.phase;
  return phase === 'downloading' || phase === 'verifying' || phase === 'extracting';
}

function isPaused(asset: DownloadableAssetDto): boolean {
  return downloadState(asset)?.phase === 'paused';
}

function isFailed(asset: DownloadableAssetDto): boolean {
  return downloadState(asset)?.phase === 'failed';
}

function percentOf(asset: DownloadableAssetDto): number {
  const state = downloadState(asset);
  if (!state || state.totalBytes <= 0) {
    return 0;
  }
  return Math.min(100, Math.round((state.downloadedBytes / state.totalBytes) * 100));
}

function titleOf(asset: DownloadableAssetDto): string {
  return (
    pickLocalized(asset.display_titles) ??
    asset.display_name ??
    asset.id
  );
}

function descriptionOf(asset: DownloadableAssetDto): string {
  return pickLocalized(asset.descriptions) ?? '';
}

function pickLocalized(map: Partial<Record<string, string>>): string | null {
  const key = currentLocale.value;
  return (
    map[key] ??
    map[key.split('-')[0]] ??
    map['en-US'] ??
    Object.values(map).find((value): value is string => Boolean(value)) ??
    null
  );
}

function itemErrorText(asset: DownloadableAssetDto): string | null {
  if (itemErrors[asset.id]) {
    return itemErrors[asset.id];
  }
  const errCode = downloadState(asset)?.error;
  if (isFailed(asset) && errCode) {
    return translateCoreError({ error_code: errCode, params: {} });
  }
  return null;
}

function expandChannelBar(): void {
  channelBarRef.value?.expand();
}

function onOpenGlobalNetworkSettings(): void {
  emit('close');
}

function actionLabelFor(asset: DownloadableAssetDto, showVariantQuant: boolean): string {
  const inst = installedStateOf(asset);
  const quant = showVariantQuant && asset.quantization ? asset.quantization : null;
  if (inst.variantQuant && quant) {
    return t('asr.modal.download.downloadQuantBtn', { quant });
  }
  return quant ? t('asr.modal.download.downloadVariant', { quant }) : t('asr.modal.download.action');
}

async function refreshManifest(): Promise<void> {
  if (refreshing.value) {
    return;
  }
  refreshing.value = true;
  actionError.value = null;
  try {
    await configStore.refreshRemoteManifest(true);
  } catch (err) {
    actionError.value =
      err instanceof CoreClientError
        ? translateCoreError(err.payload)
        : translateCoreError({ error_code: 'other', params: { detail: String(err) } });
  } finally {
    refreshing.value = false;
  }
}

async function start(asset: DownloadableAssetDto): Promise<void> {
  actionError.value = null;
  delete itemErrors[asset.id];
  try {
    await configStore.startAssetDownload(asset.id);
    await Promise.all([
      configStore.refreshEngineStatus(),
      configStore.loadSettings(),
      configStore.loadDownloadCatalog(),
    ]);
    const current = downloadState(asset);
    if (!current || current.phase === 'completed') {
      emit('imported');
    }
  } catch (err) {
    itemErrors[asset.id] =
      err instanceof CoreClientError
        ? translateCoreError(err.payload)
        : translateCoreError({ error_code: 'other', params: { detail: String(err) } });
  }
}

async function pause(assetId: string): Promise<void> {
  await configStore.pauseAssetDownload(assetId).catch((err) => appStore.setError(err));
}

async function cancel(assetId: string): Promise<void> {
  delete itemErrors[assetId];
  await configStore.cancelAssetDownload(assetId).catch((err) => appStore.setError(err));
}

function clearLocalFailures(): void {
  for (const key of Object.keys(itemErrors)) {
    delete itemErrors[key];
  }
  configStore.clearFailedDownloads();
}

watch(
  () => props.open,
  (isOpen) => {
    if (isOpen) {
      actionError.value = null;
      void configStore.loadHardwareProfile().catch(() => undefined);
      void configStore.refreshRemoteManifest(false).catch(() => undefined);
    } else {
      clearLocalFailures();
    }
  },
);

useEscapeToClose(
  () => props.open,
  () => emit('close'),
  () => true,
);
</script>

<template>
  <Transition name="modal">
    <div
      v-if="open"
      class="fixed inset-0 z-40 flex items-center justify-center bg-black/40 px-4 py-6"
      @click.self="emit('close')"
    >
      <div
        role="dialog"
        aria-modal="true"
        :aria-labelledby="titleId"
        data-testid="download-whisper-models-modal"
        class="clarity-card w-full max-w-2xl max-h-[calc(100vh-48px)] overflow-y-auto p-5 space-y-4"
      >
        <div class="flex items-center justify-between gap-3">
          <h2 :id="titleId" class="text-sm font-semibold text-ink">
            {{ t('asr.modal.download.title') }}
          </h2>
          <div class="flex items-center gap-1.5 shrink-0">
            <button
              type="button"
              data-testid="download-models-refresh-btn"
              :disabled="refreshing"
              class="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink-secondary hover:text-ink hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="refreshManifest"
            >
              <RefreshCw class="w-3.5 h-3.5" :class="refreshing ? 'animate-spin' : ''" />
              <span>{{ t('asr.modal.download.refreshManifest') }}</span>
            </button>
            <button
              type="button"
              data-testid="download-models-close"
              :aria-label="t('common.dismiss')"
              class="p-1.5 rounded-[8px] text-ink-muted hover:text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="emit('close')"
            >
              <X class="w-4 h-4" />
            </button>
          </div>
        </div>

        <div
          class="flex flex-wrap items-center justify-between gap-2 px-3 py-2.5 rounded-[10px] border border-hairline bg-surface-muted"
          data-testid="download-models-storage-row"
        >
          <div class="flex items-start gap-2 min-w-0">
            <HardDrive class="w-4 h-4 shrink-0 mt-0.5 text-ink-muted" />
            <div class="min-w-0">
              <p class="text-xs font-medium text-ink">{{ t('asr.modal.download.storageLabel') }}</p>
              <p class="text-xs text-ink-muted font-mono break-all">{{ storageDir }}</p>
            </div>
          </div>
          <button
            type="button"
            data-testid="download-models-changedir-btn"
            class="px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="emit('openStorage')"
          >
            {{ t('asr.modal.download.changeDir') }}
          </button>
        </div>

        <!-- Embedded Mirror / Proxy Channel Bar with inline connectivity test -->
        <DownloadChannelBar
          ref="channelBarRef"
          mode="hf"
          host="workbench"
          :show-global-settings-link="true"
          @open-settings="onOpenGlobalNetworkSettings"
        />

        <!-- Structured Hardware List -->
        <div
          v-if="hardware?.detected"
          data-testid="download-models-hardware-strip"
          class="rounded-[10px] border border-hairline bg-surface-muted overflow-hidden"
        >
          <div class="flex flex-wrap items-center justify-between gap-2 px-3 py-2 border-b border-soft">
            <span class="text-xs font-semibold text-ink">{{ t('asr.modal.download.hardwareTitle') }}</span>
            <span
              v-if="recommendedLabel"
              class="px-2 py-0.5 rounded-full bg-active-bg text-active-fg text-xs font-semibold"
            >
              {{ recommendedLabel }}
            </span>
          </div>
          <div class="px-3 divide-y divide-soft text-xs">
            <div class="grid grid-cols-[120px_minmax(0,1fr)] gap-2 py-2">
              <span class="text-ink-muted">{{ t('asr.modal.download.cpuLabel') }}</span>
              <span class="text-ink font-medium tabular-nums">
                {{ hardware.cpu_model || '-' }}
                <span v-if="hardware.cpu_cores > 0" class="text-ink-muted font-normal">
                  · {{ t('asr.modal.download.coresUnit', { count: hardware.cpu_cores }) }}
                </span>
              </span>
            </div>
            <div v-if="ramGb > 0" class="grid grid-cols-[120px_minmax(0,1fr)] gap-2 py-2">
              <span class="text-ink-muted">{{ t('asr.modal.download.ramLabel') }}</span>
              <span class="text-ink font-medium tabular-nums">{{ ramGb }} GB</span>
            </div>
            <div v-if="hardware.gpu_summary" class="grid grid-cols-[120px_minmax(0,1fr)] gap-2 py-2">
              <span class="text-ink-muted">{{ t('asr.modal.download.gpuLabel') }}</span>
              <span class="text-ink font-medium tabular-nums">
                {{ hardware.gpu_summary }}
                <span v-if="vramGb > 0 && !hardware.gpu_summary.includes('GB')" class="text-ink-muted font-normal">
                  · {{ t('asr.modal.download.vramUnit', { gb: vramGb }) }}
                </span>
              </span>
            </div>
          </div>
        </div>

        <!-- Functional Category Tabs -->
        <SegmentedControl
          v-model="categoryTab"
          data-testid="download-models-category-tabs"
          :options="categoryOptions"
          size="sm"
          :aria-label="t('asr.modal.download.title')"
        />

        <!-- Tab 1: General Multilingual (flat list, inline Large v3 quantization) -->
        <ul v-if="categoryTab === 'general'" class="space-y-2.5">
          <li
            v-for="{ asset, isLargeV3Group } in displayGeneralList"
            :key="asset.id"
            :data-testid="`download-models-row-${asset.id}`"
            class="rounded-[10px] border bg-surface p-3 space-y-2"
            :class="isHardwareFit(asset) ? 'border-[var(--accent)]/40' : 'border-hairline'"
          >
            <div class="flex flex-wrap items-start justify-between gap-2">
              <div class="min-w-0 space-y-0.5">
                <p class="text-sm font-semibold text-ink flex flex-wrap items-center gap-1.5">
                  <span>{{ titleOf(asset) }}</span>
                  <span
                    v-if="isHardwareFit(asset)"
                    class="px-1.5 py-0.5 rounded-[6px] bg-active-bg text-active-fg text-xs font-semibold"
                  >
                    {{ t('asr.modal.download.fitHardwareBadge') }}
                  </span>
                  <span
                    v-if="installedStateOf(asset).exact"
                    class="inline-flex items-center gap-1 px-1.5 py-0.5 rounded-[6px] border border-emerald-500/30 bg-emerald-500/12 text-xs font-medium text-emerald-700 dark:text-emerald-300"
                  >
                    <Check class="w-3 h-3" />
                    <span>{{ t('asr.modal.download.installedBadge') }}</span>
                  </span>
                  <span
                    v-else-if="installedStateOf(asset).variantQuant"
                    class="inline-flex items-center gap-1 px-1.5 py-0.5 rounded-[6px] border border-emerald-500/30 bg-emerald-500/12 text-xs font-medium text-emerald-700 dark:text-emerald-300"
                  >
                    <Check class="w-3 h-3" />
                    <span>{{ t('asr.modal.download.installedVariantBadge', { quant: installedStateOf(asset).variantQuant ?? '' }) }}</span>
                  </span>
                </p>
                <p class="text-xs text-ink-muted tabular-nums">
                  <span v-if="asset.params_label">{{ asset.params_label }}</span>
                  <span v-if="asset.quantization"> · {{ asset.quantization }}</span>
                  <span> · {{ formatBytes(asset.size_bytes) }}</span>
                </p>
              </div>

              <!-- Unified download / installed / failed action controls -->
              <div class="flex items-center gap-1.5 shrink-0">
                <span
                  v-if="!downloadState(asset) && installedStateOf(asset).exact"
                  :data-testid="`download-models-installed-${asset.id}`"
                  class="inline-flex items-center gap-1 px-2.5 py-1 rounded-full border border-emerald-500/30 bg-emerald-500/12 text-xs font-medium text-emerald-700 dark:text-emerald-300"
                >
                  <Check class="w-3.5 h-3.5" />
                  <span>{{ t('asr.modal.download.installedPill') }}</span>
                </span>
                <button
                  v-else-if="!downloadState(asset)"
                  type="button"
                  :data-testid="`download-models-btn-${asset.id}`"
                  class="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-[8px] border border-hairline text-xs font-medium hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  :class="installedStateOf(asset).variantQuant ? 'bg-surface text-ink-secondary' : 'bg-surface-muted text-ink'"
                  @click="start(asset)"
                >
                  <Download class="w-3.5 h-3.5" />
                  <span>{{ actionLabelFor(asset, isLargeV3Group || Boolean(installedStateOf(asset).variantQuant)) }}</span>
                </button>
                <button
                  v-else-if="isFailed(asset)"
                  type="button"
                  :data-testid="`download-models-retry-${asset.id}`"
                  class="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-[8px] border border-rose-500/30 bg-rose-500/10 text-xs font-medium text-rose-700 dark:text-rose-300 hover:bg-rose-500/20 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="start(asset)"
                >
                  <Download class="w-3.5 h-3.5" />
                  <span>{{ t('asr.modal.download.retry') }}</span>
                </button>
              </div>
            </div>

            <!-- Inline quantization switch directly inside the Large v3 card -->
            <div
              v-if="isLargeV3Group && hasLargeV3Fp16"
              data-testid="large-v3-inline-quant"
              class="flex flex-wrap items-center justify-between gap-2 px-2.5 py-1.5 rounded-[8px] bg-surface-muted"
            >
              <span class="text-xs text-ink-secondary">{{ t('asr.modal.download.quantSelectLabel') }}</span>
              <SegmentedControl
                v-model="largeV3Quant"
                :options="largeV3VariantOptions"
                size="sm"
                :aria-label="t('asr.modal.download.quantSelectLabel')"
              />
            </div>

            <p v-if="descriptionOf(asset)" class="text-xs text-ink-secondary leading-relaxed">
              {{ descriptionOf(asset) }}
            </p>

            <!-- Progress bar ONLY while actively downloading / verifying / extracting / paused -->
            <div
              v-if="isInProgress(asset) || isPaused(asset)"
              :data-testid="`download-models-progress-${asset.id}`"
              class="rounded-[8px] bg-surface-muted p-2.5 space-y-2"
            >
              <div class="h-1.5 rounded-full bg-hairline overflow-hidden">
                <div
                  class="progress-track-scale h-full bg-[var(--accent)]"
                  :class="{ 'progress-shimmer': downloadState(asset)?.phase === 'downloading' }"
                  :style="{ transform: `scaleX(${percentOf(asset) / 100})` }"
                />
              </div>
              <div class="flex flex-wrap items-center justify-between gap-2 text-xs text-ink-secondary">
                <span class="inline-flex items-center gap-1.5 tabular-nums">
                  <Loader2 v-if="downloadState(asset)?.phase === 'verifying' || downloadState(asset)?.phase === 'extracting'" class="w-3 h-3 animate-spin" />
                  <span>{{ percentOf(asset) }}%</span>
                </span>
                <div class="flex items-center gap-1.5">
                  <button
                    v-if="downloadState(asset)?.phase === 'downloading'"
                    type="button"
                    :data-testid="`download-models-pause-${asset.id}`"
                    class="inline-flex items-center gap-1 px-2 py-1 rounded-[7px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg"
                    @click="pause(asset.id)"
                  >
                    <Pause class="w-3 h-3" />
                    <span>{{ t('asr.modal.download.pause') }}</span>
                  </button>
                  <button
                    v-else-if="isPaused(asset)"
                    type="button"
                    :data-testid="`download-models-resume-${asset.id}`"
                    class="inline-flex items-center gap-1 px-2 py-1 rounded-[7px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg"
                    @click="start(asset)"
                  >
                    <Download class="w-3 h-3" />
                    <span>{{ t('asr.modal.download.resume') }}</span>
                  </button>
                  <button
                    type="button"
                    :data-testid="`download-models-cancel-${asset.id}`"
                    class="px-2 py-1 rounded-[7px] border border-hairline bg-surface text-xs font-medium text-rose-600 dark:text-rose-400 hover:bg-rose-500/10"
                    @click="cancel(asset.id)"
                  >
                    {{ isPaused(asset) ? t('asr.modal.download.cancelClean') : t('asr.modal.download.cancel') }}
                  </button>
                </div>
              </div>
            </div>

            <!-- Inline error banner (no stuck progress bar!) -->
            <div
              v-else-if="isFailed(asset) && itemErrorText(asset)"
              role="alert"
              :data-testid="`download-models-error-${asset.id}`"
              class="flex flex-wrap items-center justify-between gap-2 px-3 py-2 rounded-[8px] border border-rose-500/30 bg-rose-500/10 text-xs text-rose-700 dark:text-rose-300"
            >
              <span>{{ itemErrorText(asset) }}</span>
              <button
                type="button"
                class="px-2 py-1 rounded-[7px] border border-rose-500/30 bg-surface text-xs font-medium text-ink hover:bg-hover-bg shrink-0"
                @click="expandChannelBar"
              >
                {{ t('asr.modal.download.checkChannel') }}
              </button>
            </div>
          </li>
        </ul>

        <!-- Tab 2: Language-Specific Recommendations (same complete state machine!) -->
        <div v-else class="space-y-3">
          <div class="flex flex-wrap gap-1.5" role="tablist" :aria-label="t('asr.modal.download.tabLanguage')">
            <button
              v-for="chip in languageChips"
              :key="chip.id"
              type="button"
              role="tab"
              :aria-selected="selectedLang === chip.id"
              :data-testid="`lang-rec-chip-${chip.id}`"
              class="px-2.5 py-1 rounded-[8px] border text-xs font-medium transition-[background-color,border-color,color] duration-[150ms] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              :class="
                selectedLang === chip.id
                  ? 'bg-active-bg text-active-fg border-transparent font-semibold'
                  : 'bg-surface text-ink-secondary border-hairline hover:bg-hover-bg hover:text-ink'
              "
              @click="selectedLang = chip.id"
            >
              {{ chip.label }}
            </button>
          </div>

          <ul class="space-y-2.5">
            <li
              v-for="asset in languageModels"
              :key="asset.id"
              :data-testid="`lang-rec-row-${asset.id}`"
              class="rounded-[10px] border border-hairline bg-surface p-3 space-y-2"
            >
              <div class="flex flex-wrap items-start justify-between gap-2">
                <div class="min-w-0 space-y-0.5">
                  <p class="text-sm font-semibold text-ink flex flex-wrap items-center gap-1.5">
                    <span>{{ titleOf(asset) }}</span>
                    <span
                      class="px-1.5 py-0.5 rounded-[6px] border text-xs font-medium"
                      :class="
                        asset.category === 'language_specific'
                          ? 'border-sky-500/30 bg-sky-500/12 text-sky-700 dark:text-sky-300'
                          : 'border-hairline bg-surface-muted text-ink-secondary'
                      "
                    >
                      {{
                        asset.category === 'language_specific'
                          ? t('asr.modal.download.tagSpecialized')
                          : t('asr.modal.download.tagGeneral')
                      }}
                    </span>
                    <span
                      v-if="installedStateOf(asset).exact"
                      class="inline-flex items-center gap-1 px-1.5 py-0.5 rounded-[6px] border border-emerald-500/30 bg-emerald-500/12 text-xs font-medium text-emerald-700 dark:text-emerald-300"
                    >
                      <Check class="w-3 h-3" />
                      <span>{{ t('asr.modal.download.installedBadge') }}</span>
                    </span>
                    <span
                      v-else-if="installedStateOf(asset).variantQuant"
                      class="inline-flex items-center gap-1 px-1.5 py-0.5 rounded-[6px] border border-emerald-500/30 bg-emerald-500/12 text-xs font-medium text-emerald-700 dark:text-emerald-300"
                    >
                      <Check class="w-3 h-3" />
                      <span>{{ t('asr.modal.download.installedVariantBadge', { quant: installedStateOf(asset).variantQuant ?? '' }) }}</span>
                    </span>
                  </p>
                  <p class="text-xs text-ink-muted tabular-nums">
                    <span v-if="asset.params_label">{{ asset.params_label }}</span>
                    <span v-if="asset.quantization"> · {{ asset.quantization }}</span>
                    <span> · {{ formatBytes(asset.size_bytes) }}</span>
                  </p>
                </div>

                <div class="flex items-center gap-1.5 shrink-0">
                  <span
                    v-if="!downloadState(asset) && installedStateOf(asset).exact"
                    :data-testid="`download-models-installed-${asset.id}`"
                    class="inline-flex items-center gap-1 px-2.5 py-1 rounded-full border border-emerald-500/30 bg-emerald-500/12 text-xs font-medium text-emerald-700 dark:text-emerald-300"
                  >
                    <Check class="w-3.5 h-3.5" />
                    <span>{{ t('asr.modal.download.installedPill') }}</span>
                  </span>
                  <button
                    v-else-if="!downloadState(asset)"
                    type="button"
                    :data-testid="`download-models-btn-${asset.id}`"
                    class="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-[8px] border border-hairline text-xs font-medium hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                    :class="installedStateOf(asset).variantQuant ? 'bg-surface text-ink-secondary' : 'bg-surface-muted text-ink'"
                    @click="start(asset)"
                  >
                    <Download class="w-3.5 h-3.5" />
                    <span>{{ actionLabelFor(asset, Boolean(installedStateOf(asset).variantQuant)) }}</span>
                  </button>
                  <button
                    v-else-if="isFailed(asset)"
                    type="button"
                    :data-testid="`download-models-retry-${asset.id}`"
                    class="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-[8px] border border-rose-500/30 bg-rose-500/10 text-xs font-medium text-rose-700 dark:text-rose-300 hover:bg-rose-500/20 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                    @click="start(asset)"
                  >
                    <Download class="w-3.5 h-3.5" />
                    <span>{{ t('asr.modal.download.retry') }}</span>
                  </button>
                </div>
              </div>

              <p v-if="descriptionOf(asset)" class="text-xs text-ink-secondary leading-relaxed">
                {{ descriptionOf(asset) }}
              </p>

              <div
                v-if="isInProgress(asset) || isPaused(asset)"
                :data-testid="`download-models-progress-${asset.id}`"
                class="rounded-[8px] bg-surface-muted p-2.5 space-y-2"
              >
                <div class="h-1.5 rounded-full bg-hairline overflow-hidden">
                  <div
                    class="progress-track-scale h-full bg-[var(--accent)]"
                    :class="{ 'progress-shimmer': downloadState(asset)?.phase === 'downloading' }"
                    :style="{ transform: `scaleX(${percentOf(asset) / 100})` }"
                  />
                </div>
                <div class="flex flex-wrap items-center justify-between gap-2 text-xs text-ink-secondary">
                  <span class="tabular-nums">{{ percentOf(asset) }}%</span>
                  <div class="flex items-center gap-1.5">
                    <button
                      v-if="downloadState(asset)?.phase === 'downloading'"
                      type="button"
                      :data-testid="`download-models-pause-${asset.id}`"
                      class="inline-flex items-center gap-1 px-2 py-1 rounded-[7px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg"
                      @click="pause(asset.id)"
                    >
                      <Pause class="w-3 h-3" />
                      <span>{{ t('asr.modal.download.pause') }}</span>
                    </button>
                    <button
                      v-else-if="isPaused(asset)"
                      type="button"
                      :data-testid="`download-models-resume-${asset.id}`"
                      class="inline-flex items-center gap-1 px-2 py-1 rounded-[7px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg"
                      @click="start(asset)"
                    >
                      <Download class="w-3 h-3" />
                      <span>{{ t('asr.modal.download.resume') }}</span>
                    </button>
                    <button
                      type="button"
                      :data-testid="`download-models-cancel-${asset.id}`"
                      class="px-2 py-1 rounded-[7px] border border-hairline bg-surface text-xs font-medium text-rose-600 dark:text-rose-400 hover:bg-rose-500/10"
                      @click="cancel(asset.id)"
                    >
                      {{ isPaused(asset) ? t('asr.modal.download.cancelClean') : t('asr.modal.download.cancel') }}
                    </button>
                  </div>
                </div>
              </div>

              <div
                v-else-if="isFailed(asset) && itemErrorText(asset)"
                role="alert"
                :data-testid="`download-models-error-${asset.id}`"
                class="flex flex-wrap items-center justify-between gap-2 px-3 py-2 rounded-[8px] border border-rose-500/30 bg-rose-500/10 text-xs text-rose-700 dark:text-rose-300"
              >
                <span>{{ itemErrorText(asset) }}</span>
                <button
                  type="button"
                  class="px-2 py-1 rounded-[7px] border border-rose-500/30 bg-surface text-xs font-medium text-ink hover:bg-hover-bg shrink-0"
                  @click="expandChannelBar"
                >
                  {{ t('asr.modal.download.checkChannel') }}
                </button>
              </div>
            </li>
          </ul>
        </div>

        <div
          v-if="actionError"
          role="alert"
          data-testid="download-models-error"
          class="px-3 py-2 rounded-[10px] bg-rose-500/10 border border-rose-500/30 text-xs text-rose-700 dark:text-rose-300"
        >
          {{ actionError }}
        </div>
      </div>
    </div>
  </Transition>
</template>
