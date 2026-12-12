<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { Download, HardDrive, Loader2, Pause, X } from 'lucide-vue-next';
import { CoreClientError } from '@/api/client';
import type { DownloadableAssetDto } from '@/bindings';
import SegmentedControl from '@/components/SegmentedControl.vue';
import { useEscapeToClose } from '@/composables/useEscapeToClose';
import { useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import { formatBytes } from '@/utils/format';

const props = defineProps<{ open: boolean }>();
const emit = defineEmits<{ close: []; openStorage: []; imported: [] }>();

const { t, translateCoreError, currentLocale } = useI18n();
const appStore = useAppStore();
const configStore = useConfigStore();

const titleId = 'download-whisper-models-title';
const actionError = ref<string | null>(null);
const archiveVariant = ref<'q5_0' | 'fp16'>('q5_0');

const models = computed(() =>
  configStore.downloadCatalog.filter((asset) => asset.kind === 'whisper_model'),
);

/** Featured picks: the official fast/balanced/flagship recommendations from manifest v2. */
const featured = computed<DownloadableAssetDto[]>(() => {
  const list = models.value.filter((asset) => asset.featured);
  const bySlot = (slot: string) => list.filter((asset) => asset.slot === slot);
  const fast = bySlot('fast')[0] ?? null;
  const balanced = bySlot('balanced')[0] ?? null;
  const flagshipPool = bySlot('flagship');
  const flagship =
    flagshipPool.find((asset) =>
      archiveVariant.value === 'fp16'
        ? asset.quantization === 'FP16'
        : asset.quantization !== 'FP16',
    ) ?? flagshipPool[0] ?? null;
  return [fast, balanced, flagship].filter((asset): asset is DownloadableAssetDto =>
    Boolean(asset),
  );
});

const hardware = computed(() => configStore.hardwareProfile);
const recommendedSlot = computed(() => hardware.value?.recommended_slot ?? null);
const hasFlagshipFp16 = computed(() =>
  models.value.some((asset) => asset.slot === 'flagship' && asset.quantization === 'FP16'),
);

const storageDir = computed(
  () => configStore.engineStatus?.effective_model_download_dir ?? '',
);

const variantOptions = computed(() => [
  { id: 'q5_0', label: 'Q5_0' },
  { id: 'fp16', label: 'FP16' },
]);

function downloadState(asset: DownloadableAssetDto) {
  return configStore.activeDownloads[asset.id] ?? null;
}

function percentOf(asset: DownloadableAssetDto): number {
  const state = downloadState(asset);
  if (!state || state.totalBytes <= 0) {
    return 0;
  }
  return Math.min(100, Math.round((state.downloadedBytes / state.totalBytes) * 100));
}

function slotLabel(asset: DownloadableAssetDto): string {
  if (asset.slot === 'fast') {
    return t('asr.modal.download.slotFast');
  }
  if (asset.slot === 'flagship') {
    return t('asr.modal.download.slotFlagship');
  }
  return t('asr.modal.download.slotBalanced');
}

/** Display title resolved against the ACTIVE UI locale (never a hardcoded zh-CN fallback). */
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

/** Locale-key lookup following the same fallback chain the backend uses. */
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

/** Manifest models that are not headline picks (e.g. Large v3 Turbo), behind a collapsible. */
const archiveModels = computed<DownloadableAssetDto[]>(() =>
  models.value.filter((asset) => !asset.featured),
);

async function start(asset: DownloadableAssetDto): Promise<void> {
  actionError.value = null;
  try {
    await configStore.startAssetDownload(asset.id);
    await Promise.all([configStore.refreshEngineStatus(), configStore.loadSettings()]);
    // Only a completed download adds a pool entry: never close on pause/failure.
    if (downloadState(asset)?.phase === 'completed') {
      emit('imported');
    }
  } catch (err) {
    actionError.value =
      err instanceof CoreClientError
        ? translateCoreError(err.payload)
        : translateCoreError({ error_code: 'other', params: { detail: String(err) } });
  }
}

async function pause(assetId: string): Promise<void> {
  await configStore.pauseAssetDownload(assetId).catch((err) => appStore.setError(err));
}

watch(
  () => props.open,
  (isOpen) => {
    if (isOpen) {
      actionError.value = null;
      void configStore.loadHardwareProfile().catch(() => undefined);
      void configStore.refreshRemoteManifest(false).catch(() => undefined);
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
        <div class="flex items-start justify-between gap-3">
          <div class="min-w-0">
            <h2 :id="titleId" class="text-sm font-semibold text-ink">
              {{ t('asr.modal.download.title') }}
            </h2>
            <p class="text-xs text-ink-secondary mt-1 leading-relaxed">
              {{ t('asr.modal.download.desc') }}
            </p>
          </div>
          <button
            type="button"
            data-testid="download-models-close"
            :aria-label="t('common.dismiss')"
            class="p-1.5 rounded-[8px] text-ink-muted hover:text-ink hover:bg-hover-bg shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="emit('close')"
          >
            <X class="w-4 h-4" />
          </button>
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

        <div
          v-if="hardware?.detected"
          data-testid="download-models-hardware-strip"
          class="flex flex-wrap items-center gap-x-3 gap-y-1 px-3 py-2 rounded-[10px] border border-hairline bg-surface text-xs text-ink-secondary"
        >
          <span class="font-medium text-ink">{{ t('asr.modal.download.hardwareTitle') }}</span>
          <span class="tabular-nums break-all">{{ hardware.tier_label }}</span>
          <span v-if="recommendedSlot" class="text-accent-text font-medium">
            {{ t('asr.modal.download.recommended', { slot: recommendedSlot }) }}
          </span>
        </div>

        <div
          data-testid="download-models-source-hint"
          class="px-3 py-2 rounded-[10px] border border-hairline bg-surface-muted text-xs text-ink-muted"
        >
          {{ t('asr.modal.download.sourceHint') }}
        </div>

        <div v-if="hasFlagshipFp16" class="flex items-center justify-between gap-2">
          <span class="text-xs text-ink-secondary">{{ t('asr.modal.download.quantization') }}</span>
          <SegmentedControl
            v-model="archiveVariant"
            :options="variantOptions"
            size="sm"
            :aria-label="t('asr.modal.download.quantization')"
          />
        </div>

        <ul class="divide-y divide-soft border-t border-hairline">
          <li
            v-for="asset in featured"
            :key="asset.id"
            :data-testid="`download-models-row-${asset.id}`"
            class="py-3 space-y-2"
          >
            <div class="flex flex-wrap items-start justify-between gap-2">
              <div class="min-w-0">
                <p class="text-sm font-medium text-ink">{{ titleOf(asset) }}</p>
                <p class="text-xs text-ink-muted tabular-nums">
                  {{ slotLabel(asset) }}
                  <span v-if="asset.params_label"> · {{ asset.params_label }}</span>
                  <span v-if="asset.quantization"> · {{ asset.quantization }}</span>
                  <span> · {{ formatBytes(asset.size_bytes) }}</span>
                </p>
              </div>
              <button
                v-if="!downloadState(asset)"
                type="button"
                :data-testid="`download-models-btn-${asset.id}`"
                class="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click="start(asset)"
              >
                <Download class="w-3.5 h-3.5" />
                <span>{{ asset.already_installed ? t('asr.modal.download.redownload') : t('asr.modal.download.action') }}</span>
              </button>
              <button
                v-else-if="downloadState(asset)?.phase === 'downloading'"
                type="button"
                :data-testid="`download-models-pause-${asset.id}`"
                class="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click="pause(asset.id)"
              >
                <Pause class="w-3.5 h-3.5" />
                <span>{{ t('asr.modal.download.pause') }}</span>
              </button>
              <span
                v-else-if="downloadState(asset)?.phase === 'verifying' || downloadState(asset)?.phase === 'extracting'"
                class="inline-flex items-center gap-1.5 text-xs text-ink-secondary tabular-nums"
              >
                <Loader2 class="w-3.5 h-3.5 animate-spin" />
                <span>{{ percentOf(asset) }}%</span>
              </span>
              <button
                v-else-if="downloadState(asset)?.phase === 'paused'"
                type="button"
                :data-testid="`download-models-resume-${asset.id}`"
                class="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click="start(asset)"
              >
                <Download class="w-3.5 h-3.5" />
                <span>{{ t('asr.modal.download.resume') }} ({{ percentOf(asset) }}%)</span>
              </button>
              <button
                v-else-if="downloadState(asset)?.phase === 'failed'"
                type="button"
                :data-testid="`download-models-retry-${asset.id}`"
                class="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-[8px] border border-rose-500/30 bg-rose-500/10 text-xs font-medium text-rose-700 dark:text-rose-300 hover:bg-rose-500/20 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click="start(asset)"
              >
                <Download class="w-3.5 h-3.5" />
                <span>{{ t('asr.modal.download.retry') }}</span>
              </button>
            </div>

            <p v-if="descriptionOf(asset)" class="text-xs text-ink-muted leading-relaxed">
              {{ descriptionOf(asset) }}
            </p>

            <div
              v-if="downloadState(asset)"
              class="h-1 rounded-full bg-surface-muted overflow-hidden"
            >
              <div
                class="progress-track-scale h-full bg-[var(--accent)]"
                :class="{ 'progress-shimmer': downloadState(asset)?.phase === 'downloading' }"
                :style="{ transform: `scaleX(${percentOf(asset) / 100})` }"
              />
            </div>
          </li>
        </ul>

        <details
          v-if="archiveModels.length > 0"
          data-testid="download-models-archive"
          class="rounded-[10px] border border-hairline bg-surface-muted"
        >
          <summary class="cursor-pointer px-3 py-2 text-xs font-medium text-ink select-none">
            {{ t('asr.modal.download.archiveTitle', { count: archiveModels.length }) }}
          </summary>
          <ul class="divide-y divide-soft border-t border-hairline px-3 pb-2">
            <li
              v-for="asset in archiveModels"
              :key="asset.id"
              :data-testid="`download-models-archive-row-${asset.id}`"
              class="py-2 flex flex-wrap items-start justify-between gap-2"
            >
              <div class="min-w-0">
                <p class="text-sm text-ink">{{ titleOf(asset) }}</p>
                <p class="text-xs text-ink-muted tabular-nums">
                  {{ slotLabel(asset) }}
                  <span v-if="asset.params_label"> · {{ asset.params_label }}</span>
                  <span v-if="asset.quantization"> · {{ asset.quantization }}</span>
                  <span> · {{ formatBytes(asset.size_bytes) }}</span>
                </p>
              </div>
              <button
                v-if="downloadState(asset)?.phase !== 'downloading'"
                type="button"
                :data-testid="`download-models-btn-${asset.id}`"
                class="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click="start(asset)"
              >
                <Download class="w-3.5 h-3.5" />
                <span>{{ asset.already_installed ? t('asr.modal.download.redownload') : t('asr.modal.download.action') }}</span>
              </button>
              <span v-else class="text-xs text-ink-secondary tabular-nums">
                {{ percentOf(asset) }}%
              </span>
            </li>
          </ul>
        </details>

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
