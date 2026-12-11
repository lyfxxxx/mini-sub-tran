<script setup lang="ts">
import { computed, ref } from 'vue';
import { AlertCircle, CheckCircle2, Download, FolderInput, Pause, Play, RefreshCw } from 'lucide-vue-next';
import { CoreClientError } from '@/api/client';
import type { DownloadableAssetDto, HardwareEncoder } from '@/bindings';
import DownloadChannelBar from '@/components/config-modules/DownloadChannelBar.vue';
import EngineImportModal, {
  type ImportAssetKind,
} from '@/components/config-modules/EngineImportModal.vue';
import { useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import { formatBytes, formatEncoderLabel } from '@/utils/format';

const props = withDefaults(
  defineProps<{
    host?: 'wizard' | 'workbench';
  }>(),
  { host: 'workbench' },
);

const { t, translateCoreError } = useI18n();
const appStore = useAppStore();
const configStore = useConfigStore();

const importOpen = ref(false);
const importKind = ref<ImportAssetKind>('ffmpeg');
const actionError = ref<string | null>(null);

const ffmpegAsset = computed<DownloadableAssetDto | undefined>(() =>
  configStore.downloadCatalog.find((asset) => asset.kind === 'ffmpeg'),
);

const enginesReady = computed(
  () =>
    Boolean(configStore.engineStatus?.ffmpeg_available) &&
    Boolean(configStore.engineStatus?.ffprobe_available),
);

const encoders = computed<HardwareEncoder[]>(
  () => configStore.engineStatus?.available_encoders ?? [],
);

function downloadStateOf(assetId: string | undefined) {
  if (!assetId) {
    return null;
  }
  return configStore.activeDownloads[assetId] ?? null;
}

const ffmpegDownload = computed(() => downloadStateOf(ffmpegAsset.value?.id));

const ffmpegPhaseLabel = computed(() => {
  const state = ffmpegDownload.value;
  if (!state) {
    return '';
  }
  switch (state.phase) {
    case 'verifying':
      return t('models.downloadPhases.verifying');
    case 'extracting':
      return t('models.downloadPhases.extracting');
    case 'paused':
      return t('models.downloadPhases.paused');
    case 'failed':
      return t('models.downloadPhases.failed');
    case 'completed':
      return t('models.downloadPhases.completed');
    default:
      return t('models.downloadPhases.downloading');
  }
});

const ffmpegPercent = computed(() => {
  const state = ffmpegDownload.value;
  if (!state || state.totalBytes <= 0) {
    return 0;
  }
  return Math.min(100, Math.round((state.downloadedBytes / state.totalBytes) * 100));
});

function openImport(kind: ImportAssetKind): void {
  importKind.value = kind;
  importOpen.value = true;
}

async function startOrResume(asset: DownloadableAssetDto): Promise<void> {
  actionError.value = null;
  appStore.clearError();
  try {
    await configStore.startAssetDownload(asset.id);
  } catch (err) {
    actionError.value =
      err instanceof CoreClientError
        ? translateCoreError(err.payload)
        : translateCoreError({ error_code: 'other', params: { detail: String(err) } });
  }
}

async function pause(assetId: string): Promise<void> {
  try {
    await configStore.pauseAssetDownload(assetId);
  } catch (err) {
    appStore.setError(err);
  }
}

async function refreshAll(): Promise<void> {
  await Promise.all([
    configStore.refreshEngineStatus(),
    configStore.loadSettings(),
    configStore.loadDownloadCatalog(),
  ]);
}
</script>

<template>
  <div class="space-y-4">
    <DownloadChannelBar mode="github" :host="host" />

    <!-- FFmpeg / ffprobe status -->
    <section data-testid="base-engines-card" class="clarity-card p-5 space-y-4">
      <div class="flex flex-wrap items-start justify-between gap-3">
        <div class="min-w-0 space-y-1">
          <h3 class="text-sm font-semibold text-ink">{{ t('models.coreComponentsTitle') }}</h3>
          <p class="text-xs text-ink-secondary leading-relaxed">
            {{ t('models.coreComponentsHint') }}
          </p>
        </div>
        <span
          class="inline-flex items-center gap-1.5 px-2.5 py-0.5 rounded-full text-xs font-medium border shrink-0"
          :class="
            enginesReady
              ? 'bg-emerald-500/12 text-emerald-700 dark:text-emerald-300 border-emerald-500/30'
              : 'bg-amber-500/12 text-amber-700 dark:text-amber-300 border-amber-500/30'
          "
          data-testid="base-engines-status"
        >
          <CheckCircle2 v-if="enginesReady" class="w-3 h-3" />
          <AlertCircle v-else class="w-3 h-3" />
          <span>{{ enginesReady ? t('models.available') : t('models.missing') }}</span>
        </span>
      </div>

      <dl class="grid grid-cols-1 sm:grid-cols-2 gap-3">
        <div class="rounded-[10px] border border-hairline bg-surface-muted px-3.5 py-2.5 min-w-0">
          <dt class="text-xs font-medium text-ink-secondary">{{ t('models.ffmpegStatus') }}</dt>
          <dd class="text-xs text-ink mt-1 truncate" data-testid="ffmpeg-path">
            {{ configStore.engineStatus?.ffmpeg_path || t('models.missing') }}
          </dd>
        </div>
        <div class="rounded-[10px] border border-hairline bg-surface-muted px-3.5 py-2.5 min-w-0">
          <dt class="text-xs font-medium text-ink-secondary">{{ t('models.ffprobeStatus') }}</dt>
          <dd class="text-xs text-ink mt-1 truncate" data-testid="ffprobe-path">
            {{ configStore.engineStatus?.ffprobe_path || t('models.missing') }}
          </dd>
        </div>
      </dl>

      <div class="min-w-0">
        <p class="text-xs font-medium text-ink-secondary">{{ t('models.hardwareEncoders') }}</p>
        <div v-if="encoders.length" class="flex flex-wrap gap-1.5 mt-1.5">
          <span
            v-for="(encoder, index) in encoders"
            :key="`${index}-${formatEncoderLabel(t, encoder)}`"
            class="px-2 py-0.5 rounded-full bg-surface-muted border border-hairline text-xs text-ink-secondary"
          >
            {{ formatEncoderLabel(t, encoder) }}
          </span>
        </div>
        <p v-else class="text-xs text-ink-muted mt-1.5">{{ t('models.noEncoders') }}</p>
      </div>

      <!-- Download / progress -->
      <div v-if="ffmpegAsset" class="space-y-2">
        <div class="flex flex-wrap items-center gap-2">
          <button
            v-if="!ffmpegDownload || ffmpegDownload.phase === 'failed'"
            type="button"
            data-testid="download-ffmpeg-btn"
            :class="
              host === 'workbench'
                ? 'btn-accent inline-flex items-center gap-1.5 px-3 py-2 text-xs font-semibold focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]'
                : 'inline-flex items-center gap-1.5 px-3 py-2 rounded-[10px] border border-hairline bg-surface-muted text-xs font-semibold text-ink hover:border-hairline-strong hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]'
            "
            @click="startOrResume(ffmpegAsset)"
          >
            <Download class="w-3.5 h-3.5" />
            <span>
              {{
                (ffmpegAsset.partial_bytes ?? 0) > 0
                  ? t('models.resumeDownload')
                  : t('models.downloadFfmpeg')
              }}
            </span>
            <span class="tabular-nums opacity-85">
              ({{ formatBytes(ffmpegAsset.size_bytes) }})
            </span>
          </button>

          <button
            v-else-if="ffmpegDownload.phase === 'paused'"
            type="button"
            data-testid="resume-ffmpeg-btn"
            class="inline-flex items-center gap-1.5 px-3 py-2 rounded-[10px] border border-hairline bg-surface-muted text-xs font-semibold text-ink hover:border-hairline-strong hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="startOrResume(ffmpegAsset)"
          >
            <Play class="w-3.5 h-3.5" />
            <span>{{ t('models.resumeDownload') }}</span>
          </button>

          <button
            v-else-if="!ffmpegAsset.already_installed"
            type="button"
            data-testid="pause-ffmpeg-btn"
            class="inline-flex items-center gap-1.5 px-3 py-2 rounded-[10px] border border-hairline text-xs font-medium text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="pause(ffmpegAsset.id)"
          >
            <Pause class="w-3.5 h-3.5" />
            <span>{{ t('models.pauseDownload') }}</span>
          </button>

          <button
            type="button"
            data-testid="import-ffmpeg-btn"
            class="inline-flex items-center gap-1.5 px-3 py-2 rounded-[10px] border border-hairline text-xs font-medium text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="openImport('ffmpeg')"
          >
            <FolderInput class="w-3.5 h-3.5" />
            <span>{{ t('models.importLocal') }}</span>
          </button>

          <button
            type="button"
            data-testid="refresh-engines-btn"
            class="ml-auto inline-flex items-center gap-1.5 px-2.5 py-2 rounded-[10px] text-xs font-medium text-ink-secondary hover:text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="refreshAll"
          >
            <RefreshCw class="w-3.5 h-3.5" />
            <span>{{ t('models.refreshStatus') }}</span>
          </button>
        </div>

        <div v-if="ffmpegDownload && !ffmpegAsset.already_installed" class="space-y-1">
          <div class="h-1.5 rounded-full bg-surface-muted overflow-hidden" role="presentation">
            <div
              class="h-full w-full bg-accent progress-track-scale"
              :class="ffmpegPercent < 100 ? 'progress-shimmer' : ''"
              :style="{ transform: `scaleX(${ffmpegPercent / 100})` }"
            />
          </div>
          <p class="text-xs text-ink-secondary tabular-nums" data-testid="ffmpeg-download-phase">
            {{ ffmpegPhaseLabel }} · {{ ffmpegPercent }}% ·
            {{ formatBytes(ffmpegDownload.downloadedBytes) }} /
            {{ formatBytes(ffmpegDownload.totalBytes || ffmpegAsset.size_bytes) }}
          </p>
        </div>
      </div>

      <div
        v-if="actionError"
        data-testid="base-engines-error"
        role="alert"
        class="flex items-start gap-2 px-3 py-2.5 rounded-[10px] bg-rose-500/10 border border-rose-500/30 text-xs text-rose-700 dark:text-rose-300"
      >
        <AlertCircle class="w-4 h-4 shrink-0 mt-0.5" />
        <span>{{ actionError }}</span>
      </div>
    </section>

    <EngineImportModal
      :open="importOpen"
      :asset-kind="importKind"
      @close="importOpen = false"
    />
  </div>
</template>
