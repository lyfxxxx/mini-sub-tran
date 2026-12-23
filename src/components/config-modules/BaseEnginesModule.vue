<script setup lang="ts">
import { computed, ref } from 'vue';
import {
  AlertCircle,
  Check,
  CheckCircle2,
  ChevronRight,
  Copy,
  Download,
  FolderInput,
  Pause,
  Play,
  RefreshCw,
} from 'lucide-vue-next';
import { CoreClientError } from '@/api/client';
import type {
  BinarySource,
  DownloadableAssetDto,
  EncoderProbeResult,
  HardwareEncoder,
} from '@/bindings';
import AccordionPanel from '@/components/AccordionPanel.vue';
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
const detailsOpen = ref(false);
const overrideOpen = ref(false);
const refreshing = ref(false);
const reprobing = ref(false);
const copiedKey = ref<'ffmpeg' | 'ffprobe' | null>(null);

let copiedTimer: number | undefined;

const status = computed(() => configStore.engineStatus);

const ffmpegAsset = computed<DownloadableAssetDto | undefined>(() =>
  configStore.downloadCatalog.find((asset) => asset.kind === 'ffmpeg'),
);

const ffmpegReady = computed(() => Boolean(status.value?.ffmpeg_available));
const ffprobeReady = computed(() => Boolean(status.value?.ffprobe_available));
const libassSupported = computed(() =>
  status.value ? status.value.ffmpeg_supports_libass !== false : false,
);
const ffmpegLimited = computed(() => ffmpegReady.value && !libassSupported.value);
const enginesHealthy = computed(
  () => ffmpegReady.value && ffprobeReady.value && libassSupported.value,
);

function downloadStateOf(assetId: string | undefined) {
  if (!assetId) {
    return null;
  }
  return configStore.activeDownloads[assetId] ?? null;
}

const ffmpegDownload = computed(() => downloadStateOf(ffmpegAsset.value?.id));

const isDownloading = computed(() => {
  const phase = ffmpegDownload.value?.phase;
  return Boolean(phase && phase !== 'completed' && phase !== 'failed');
});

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

const headerDesc = computed(() => {
  if (isDownloading.value) {
    return t('models.engines.descDownloading');
  }
  if (enginesHealthy.value) {
    return t('models.engines.descReady');
  }
  if (ffmpegLimited.value) {
    return t('models.engines.descLimitedLibass');
  }
  if (ffmpegReady.value && !ffprobeReady.value) {
    return t('models.engines.descPartialMissing');
  }
  return t('models.engines.descMissing');
});

const overallBadge = computed(() => {
  if (isDownloading.value) {
    return {
      text: t('models.engines.badgeDownloading'),
      tone: 'sky' as const,
    };
  }
  if (enginesHealthy.value) {
    return {
      text: t('models.engines.badgeReady'),
      tone: 'emerald' as const,
    };
  }
  if (ffmpegLimited.value) {
    return {
      text: t('models.engines.badgeLimited'),
      tone: 'amber' as const,
    };
  }
  if (ffmpegReady.value && !ffprobeReady.value) {
    return {
      text: t('models.engines.badgePartial'),
      tone: 'amber' as const,
    };
  }
  return {
    text: t('models.engines.badgeMissing'),
    tone: 'amber' as const,
  };
});

function sourceLabel(source: BinarySource | null | undefined): string {
  switch (source) {
    case 'managed':
      return t('models.engines.sources.managed');
    case 'manual':
      return t('models.engines.sources.manual');
    case 'system':
      return t('models.engines.sources.system');
    default:
      return '';
  }
}

function metaLabel(
  source: BinarySource | null | undefined,
  version: string | null | undefined,
): string {
  const parts: string[] = [];
  const src = sourceLabel(source);
  if (src) {
    parts.push(src);
  }
  if (version?.trim()) {
    const v = version.trim();
    parts.push(v.startsWith('v') ? v : `v${v}`);
  }
  return parts.join(' · ');
}

const ffmpegMeta = computed(() =>
  metaLabel(status.value?.ffmpeg_source, status.value?.ffmpeg_version),
);
const ffprobeMeta = computed(() =>
  metaLabel(status.value?.ffprobe_source, status.value?.ffprobe_version),
);

const isCustomOverride = computed(() => {
  const src = status.value?.ffmpeg_source;
  return src === 'managed' || src === 'manual';
});

function fallbackCodecName(encoder: HardwareEncoder): string {
  if (typeof encoder !== 'string') {
    return encoder.custom;
  }
  switch (encoder) {
    case 'nvenc':
      return 'h264_nvenc';
    case 'qsv':
      return 'h264_qsv';
    case 'amf':
      return 'h264_amf';
    case 'video_toolbox':
      return 'h264_videotoolbox';
    case 'vaapi':
      return 'h264_vaapi';
    case 'software_libx264':
      return 'libx264';
    default:
      return encoder;
  }
}

const encoderProbes = computed<EncoderProbeResult[]>(() => {
  const direct = status.value?.encoder_probes;
  if (direct && direct.length > 0) {
    return direct;
  }
  const legacy = status.value?.available_encoders ?? [];
  return legacy.map((encoder) => ({
    encoder,
    codec_name: fallbackCodecName(encoder),
    status: encoder === 'software_libx264' ? 'fallback' : 'available',
    probe_duration_ms: null,
    reason: null,
  }));
});

const hasAvailableHardware = computed(() =>
  encoderProbes.value.some((item) => item.status === 'available'),
);

const detailsSummary = computed(() => {
  if (reprobing.value) {
    return {
      dotClass: 'bg-sky-500 animate-status-pulse',
      text: t('models.engines.summaryProbing'),
    };
  }
  if (!ffmpegReady.value) {
    return {
      dotClass: 'bg-ink-muted',
      text: t('models.engines.summaryNeedFfmpeg'),
    };
  }
  const firstHw = encoderProbes.value.find((item) => item.status === 'available');
  if (firstHw) {
    return {
      dotClass: 'bg-emerald-500',
      text: t('models.engines.summaryHardwareReady', {
        encoder: formatEncoderLabel(t, firstHw.encoder),
      }),
    };
  }
  return {
    dotClass: 'bg-ink-muted',
    text: t('models.engines.summarySoftwareOnly'),
  };
});

function probeBadgeText(item: EncoderProbeResult, index: number): string {
  if (item.status === 'available') {
    const firstAvailableIdx = encoderProbes.value.findIndex((p) => p.status === 'available');
    return index === firstAvailableIdx
      ? t('models.engines.encoderBadgePrimary')
      : t('models.engines.encoderBadgeAvailable');
  }
  if (item.status === 'fallback') {
    return hasAvailableHardware.value
      ? t('models.engines.encoderBadgeFallback')
      : t('models.engines.encoderBadgeFallbackOnly');
  }
  return t('models.engines.encoderBadgeUnavailable');
}

function probeDetailText(item: EncoderProbeResult): string {
  if (item.status === 'available') {
    return item.probe_duration_ms !== null
      ? t('models.engines.probePassedMs', { ms: item.probe_duration_ms })
      : '';
  }
  if (item.status === 'fallback') {
    if (!hasAvailableHardware.value && item.probe_duration_ms !== null) {
      return t('models.engines.probePassedMs', { ms: item.probe_duration_ms });
    }
    return t('models.engines.probeFallbackDetail');
  }
  const reason = item.reason?.trim();
  return reason
    ? t('models.engines.probeUnavailableWithReason', { reason })
    : t('models.engines.probeUnavailableDefault');
}

const libassText = computed(() => {
  if (!ffmpegReady.value) {
    return t('models.engines.libassPending');
  }
  return libassSupported.value
    ? t('models.engines.libassSupported')
    : t('models.engines.libassUnsupported');
});

function openImport(kind: ImportAssetKind): void {
  importKind.value = kind;
  importOpen.value = true;
}

async function copyPath(key: 'ffmpeg' | 'ffprobe', path: string | null | undefined): Promise<void> {
  if (!path) {
    return;
  }
  try {
    await navigator.clipboard.writeText(path);
    copiedKey.value = key;
    if (copiedTimer) {
      window.clearTimeout(copiedTimer);
    }
    copiedTimer = window.setTimeout(() => {
      copiedKey.value = null;
    }, 1800);
  } catch {
    copiedKey.value = null;
  }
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
  if (refreshing.value) {
    return;
  }
  refreshing.value = true;
  actionError.value = null;
  try {
    await Promise.all([
      configStore.reprobeMediaEngines(),
      configStore.loadSettings(),
      configStore.loadDownloadCatalog(),
    ]);
  } catch (err) {
    actionError.value =
      err instanceof CoreClientError
        ? translateCoreError(err.payload)
        : translateCoreError({ error_code: 'other', params: { detail: String(err) } });
  } finally {
    refreshing.value = false;
  }
}

async function reprobeEncoders(): Promise<void> {
  if (reprobing.value || !ffmpegReady.value) {
    return;
  }
  reprobing.value = true;
  actionError.value = null;
  try {
    await configStore.reprobeMediaEngines();
  } catch (err) {
    actionError.value =
      err instanceof CoreClientError
        ? translateCoreError(err.payload)
        : translateCoreError({ error_code: 'other', params: { detail: String(err) } });
  } finally {
    reprobing.value = false;
  }
}

async function restoreSystemDetect(): Promise<void> {
  actionError.value = null;
  appStore.clearError();
  try {
    await configStore.resetMediaEnginePaths();
    overrideOpen.value = false;
  } catch (err) {
    actionError.value =
      err instanceof CoreClientError
        ? translateCoreError(err.payload)
        : translateCoreError({ error_code: 'other', params: { detail: String(err) } });
  }
}
</script>

<template>
  <div class="space-y-4">
    <!-- Scheme A: download channel bar appears only when engines need installation/replacement -->
    <DownloadChannelBar
      v-if="!enginesHealthy || isDownloading"
      mode="github"
      :host="host"
    />

    <!-- Core media engines card -->
    <section data-testid="base-engines-card" class="clarity-card overflow-hidden">
      <div class="p-5 space-y-4">
        <div class="flex flex-wrap items-start justify-between gap-3">
          <div class="min-w-0 space-y-1">
            <h3 class="text-base font-semibold text-ink">
              {{ t('models.engines.title') }}
            </h3>
            <p
              v-if="!enginesHealthy || isDownloading"
              class="text-[13px] text-ink-secondary leading-relaxed max-w-[65ch]"
            >
              {{ headerDesc }}
            </p>
          </div>

          <div class="flex items-center gap-2 shrink-0">
            <span
              class="inline-flex items-center gap-1.5 px-2.5 py-0.5 rounded-full text-xs font-medium border shrink-0"
              :class="
                overallBadge.tone === 'emerald'
                  ? 'bg-emerald-500/12 text-emerald-700 dark:text-emerald-300 border-emerald-500/30'
                  : overallBadge.tone === 'sky'
                    ? 'bg-sky-500/12 text-sky-700 dark:text-sky-300 border-sky-500/30'
                    : 'bg-amber-500/12 text-amber-700 dark:text-amber-300 border-amber-500/30'
              "
              data-testid="base-engines-status"
            >
              <CheckCircle2 v-if="overallBadge.tone === 'emerald'" class="w-3.5 h-3.5" />
              <span
                v-else-if="overallBadge.tone === 'sky'"
                class="w-2 h-2 rounded-full bg-sky-500 animate-status-pulse"
                aria-hidden="true"
              />
              <AlertCircle v-else class="w-3.5 h-3.5" />
              <span>{{ overallBadge.text }}</span>
            </span>

            <button
              type="button"
              data-testid="refresh-engines-btn"
              :disabled="refreshing"
              class="inline-flex items-center gap-1.5 px-2 py-1 rounded-[8px] text-xs font-medium text-ink-secondary hover:text-ink hover:bg-hover-bg disabled:opacity-50 transition-[background-color,color] duration-[150ms] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="refreshAll"
            >
              <RefreshCw class="w-3.5 h-3.5" :class="refreshing ? 'animate-spin' : ''" />
              <span>{{ t('models.refreshStatus') }}</span>
            </button>
          </div>
        </div>

        <!-- FFmpeg & FFprobe readiness tiles (no truncated paths here; full paths live in details) -->
        <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
          <div
            class="rounded-[10px] border px-3.5 py-3 min-w-0 space-y-1.5"
            :class="
              ffmpegReady && !ffmpegLimited
                ? 'border-hairline bg-surface-muted'
                : 'border-amber-500/30 bg-amber-500/10'
            "
            data-testid="ffmpeg-status-tile"
          >
            <div class="flex items-center justify-between gap-2">
              <div class="flex items-center gap-2 min-w-0">
                <span
                  class="w-2 h-2 rounded-full shrink-0"
                  :class="ffmpegReady && !ffmpegLimited ? 'bg-emerald-500' : 'bg-amber-500'"
                  aria-hidden="true"
                />
                <span class="text-sm font-semibold text-ink">FFmpeg</span>
                <span
                  class="text-[13px] font-medium whitespace-nowrap"
                  :class="
                    ffmpegReady && !ffmpegLimited
                      ? 'text-emerald-700 dark:text-emerald-300'
                      : 'text-amber-700 dark:text-amber-300'
                  "
                >
                  {{
                    ffmpegLimited
                      ? t('models.engines.statusLimited')
                      : ffmpegReady
                        ? t('models.engines.statusReady')
                        : t('models.engines.statusMissing')
                  }}
                </span>
              </div>
              <span class="text-xs text-ink-muted tabular-nums whitespace-nowrap shrink-0">
                {{ ffmpegReady ? ffmpegMeta : t('models.engines.requiredBadge') }}
              </span>
            </div>
            <p class="text-xs text-ink-secondary leading-relaxed">
              {{
                ffmpegLimited
                  ? t('models.engines.ffmpegLimitedLibassRole')
                  : ffmpegReady
                    ? t('models.engines.ffmpegRole')
                    : t('models.engines.ffmpegMissingRole')
              }}
            </p>
          </div>

          <div
            class="rounded-[10px] border px-3.5 py-3 min-w-0 space-y-1.5"
            :class="
              ffprobeReady
                ? 'border-hairline bg-surface-muted'
                : 'border-amber-500/30 bg-amber-500/10'
            "
            data-testid="ffprobe-status-tile"
          >
            <div class="flex items-center justify-between gap-2">
              <div class="flex items-center gap-2 min-w-0">
                <span
                  class="w-2 h-2 rounded-full shrink-0"
                  :class="ffprobeReady ? 'bg-emerald-500' : 'bg-amber-500'"
                  aria-hidden="true"
                />
                <span class="text-sm font-semibold text-ink">FFprobe</span>
                <span
                  class="text-[13px] font-medium whitespace-nowrap"
                  :class="
                    ffprobeReady
                      ? 'text-emerald-700 dark:text-emerald-300'
                      : 'text-amber-700 dark:text-amber-300'
                  "
                >
                  {{
                    ffprobeReady
                      ? t('models.engines.statusReady')
                      : t('models.engines.statusMissing')
                  }}
                </span>
              </div>
              <span class="text-xs text-ink-muted tabular-nums whitespace-nowrap shrink-0">
                {{ ffprobeReady ? ffprobeMeta : t('models.engines.requiredBadge') }}
              </span>
            </div>
            <p class="text-xs text-ink-secondary leading-relaxed">
              {{
                ffprobeReady
                  ? t('models.engines.ffprobeRole')
                  : t('models.engines.ffprobeMissingRole')
              }}
            </p>
          </div>
        </div>

        <!-- Download progress box (only while downloading/paused/extracting) -->
        <div
          v-if="ffmpegDownload && isDownloading"
          class="rounded-[10px] border border-hairline bg-surface-muted p-3.5 space-y-2.5"
        >
          <div class="flex flex-wrap items-center justify-between gap-2">
            <span class="text-[13px] font-medium text-ink" data-testid="ffmpeg-download-phase">
              {{ ffmpegPhaseLabel }}
            </span>
            <span class="text-xs text-ink-muted tabular-nums">
              {{ ffmpegPercent }}% · {{ formatBytes(ffmpegDownload.downloadedBytes) }} /
              {{ formatBytes(ffmpegDownload.totalBytes || ffmpegAsset?.size_bytes || 0) }}
            </span>
          </div>
          <div class="h-1.5 rounded-full bg-hairline overflow-hidden" role="presentation">
            <div
              class="h-full w-full bg-accent progress-track-scale"
              :class="ffmpegPercent < 100 ? 'progress-shimmer' : ''"
              :style="{ transform: `scaleX(${ffmpegPercent / 100})` }"
            />
          </div>
          <div class="flex flex-wrap items-center gap-2">
            <button
              v-if="ffmpegDownload.phase === 'paused' && ffmpegAsset"
              type="button"
              data-testid="resume-ffmpeg-btn"
              class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-[10px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg transition-[background-color,border-color] duration-[150ms] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="startOrResume(ffmpegAsset)"
            >
              <Play class="w-3.5 h-3.5" />
              <span>{{ t('models.resumeDownload') }}</span>
            </button>
            <button
              v-else-if="ffmpegAsset"
              type="button"
              data-testid="pause-ffmpeg-btn"
              class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-[10px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg transition-[background-color,border-color] duration-[150ms] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="pause(ffmpegAsset.id)"
            >
              <Pause class="w-3.5 h-3.5" />
              <span>{{ t('models.pauseDownload') }}</span>
            </button>
          </div>
        </div>

        <!-- Primary install CTA: rendered only when missing or capability-limited -->
        <div
          v-else-if="!enginesHealthy && ffmpegAsset"
          class="flex flex-wrap items-center gap-2.5"
        >
          <button
            type="button"
            data-testid="download-ffmpeg-btn"
            :class="
              host === 'workbench'
                ? 'btn-accent inline-flex items-center gap-1.5 px-3.5 py-2 text-[13px] font-semibold focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]'
                : 'inline-flex items-center gap-1.5 px-3.5 py-2 rounded-[10px] border border-hairline bg-surface-muted text-[13px] font-semibold text-ink hover:border-hairline-strong hover:bg-hover-bg transition-[background-color,border-color] duration-[150ms] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]'
            "
            @click="startOrResume(ffmpegAsset)"
          >
            <Download class="w-4 h-4" />
            <span>
              {{
                (ffmpegAsset.partial_bytes ?? 0) > 0
                  ? t('models.resumeDownload')
                  : t('models.engines.oneClickDownload')
              }}
            </span>
            <span class="tabular-nums opacity-85">
              ({{ formatBytes(ffmpegAsset.size_bytes) }})
            </span>
          </button>

          <button
            type="button"
            data-testid="import-ffmpeg-btn"
            class="inline-flex items-center gap-1.5 px-3 py-2 rounded-[10px] border border-hairline bg-surface text-[13px] font-medium text-ink hover:bg-hover-bg hover:border-hairline-strong transition-[background-color,border-color] duration-[150ms] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="openImport('ffmpeg')"
          >
            <FolderInput class="w-4 h-4" />
            <span>{{ t('models.importLocal') }}</span>
          </button>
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
      </div>

      <!-- Accordion 1: Environment details & real hardware encoder probe -->
      <div class="border-t border-hairline">
        <button
          type="button"
          data-testid="engines-details-toggle"
          :data-open="detailsOpen ? 'true' : 'false'"
          :aria-expanded="detailsOpen"
          class="w-full flex flex-wrap items-center justify-between gap-2 px-5 py-3 text-left hover:bg-hover-bg transition-[background-color] duration-[150ms] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-[var(--accent)]"
          @click="detailsOpen = !detailsOpen"
        >
          <span class="inline-flex items-center gap-2 min-w-0">
            <ChevronRight class="w-4 h-4 text-ink-muted chevron-rotate shrink-0" />
            <span class="text-[13px] font-semibold text-ink">
              {{ t('models.engines.detailsTitle') }}
            </span>
          </span>
          <span class="inline-flex items-center gap-1.5 text-xs text-ink-secondary min-w-0">
            <span
              class="w-2 h-2 rounded-full shrink-0"
              :class="detailsSummary.dotClass"
              aria-hidden="true"
            />
            <span>{{ detailsSummary.text }}</span>
          </span>
        </button>

        <AccordionPanel :open="detailsOpen">
          <div class="px-5 pt-1 pb-5 space-y-4">
            <!-- Full paths & libass -->
            <div class="space-y-2.5">
              <div>
                <h4 class="text-[13px] font-semibold text-ink">
                  {{ t('models.engines.pathsHeading') }}
                </h4>
              </div>

              <div class="rounded-[10px] bg-surface-muted px-3.5 divide-y divide-hairline-soft">
                <div class="grid grid-cols-1 sm:grid-cols-[120px_minmax(0,1fr)_auto] items-start gap-2 sm:gap-3 py-2.5">
                  <span class="text-xs font-medium text-ink-secondary">
                    {{ t('models.ffmpegStatus') }}
                  </span>
                  <span class="text-xs text-ink break-all">
                    <span class="font-mono" data-testid="ffmpeg-path">
                      {{ status?.ffmpeg_path || t('models.missing') }}
                    </span>
                    <span v-if="status?.ffmpeg_source" class="text-ink-muted ml-1.5">
                      ({{ sourceLabel(status.ffmpeg_source) }})
                    </span>
                  </span>
                  <button
                    v-if="status?.ffmpeg_path"
                    type="button"
                    data-testid="copy-ffmpeg-path-btn"
                    :title="copiedKey === 'ffmpeg' ? t('models.engines.copied') : t('models.engines.copyPath')"
                    :aria-label="t('models.engines.copyPath')"
                    class="p-1 rounded-[7px] text-ink-muted hover:text-ink hover:bg-hover-bg transition-[background-color,color] duration-[150ms] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                    @click="copyPath('ffmpeg', status?.ffmpeg_path)"
                  >
                    <Check v-if="copiedKey === 'ffmpeg'" class="w-3.5 h-3.5 text-emerald-600 dark:text-emerald-400" />
                    <Copy v-else class="w-3.5 h-3.5" />
                  </button>
                </div>

                <div class="grid grid-cols-1 sm:grid-cols-[120px_minmax(0,1fr)_auto] items-start gap-2 sm:gap-3 py-2.5">
                  <span class="text-xs font-medium text-ink-secondary">
                    {{ t('models.ffprobeStatus') }}
                  </span>
                  <span class="text-xs text-ink break-all">
                    <span class="font-mono" data-testid="ffprobe-path">
                      {{ status?.ffprobe_path || t('models.missing') }}
                    </span>
                    <span v-if="status?.ffprobe_source" class="text-ink-muted ml-1.5">
                      ({{ sourceLabel(status.ffprobe_source) }})
                    </span>
                  </span>
                  <button
                    v-if="status?.ffprobe_path"
                    type="button"
                    data-testid="copy-ffprobe-path-btn"
                    :title="copiedKey === 'ffprobe' ? t('models.engines.copied') : t('models.engines.copyPath')"
                    :aria-label="t('models.engines.copyPath')"
                    class="p-1 rounded-[7px] text-ink-muted hover:text-ink hover:bg-hover-bg transition-[background-color,color] duration-[150ms] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                    @click="copyPath('ffprobe', status?.ffprobe_path)"
                  >
                    <Check v-if="copiedKey === 'ffprobe'" class="w-3.5 h-3.5 text-emerald-600 dark:text-emerald-400" />
                    <Copy v-else class="w-3.5 h-3.5" />
                  </button>
                </div>

                <div class="grid grid-cols-1 sm:grid-cols-[120px_minmax(0,1fr)] items-start gap-2 sm:gap-3 py-2.5">
                  <span class="text-xs font-medium text-ink-secondary">
                    {{ t('models.engines.libassLabel') }}
                  </span>
                  <span class="text-xs" data-testid="ffmpeg-libass-status">
                    <span
                      :class="
                        !ffmpegReady
                          ? 'text-ink-muted'
                          : libassSupported
                            ? 'text-emerald-700 dark:text-emerald-300 font-medium'
                            : 'text-amber-700 dark:text-amber-300 font-medium'
                      "
                    >
                      {{ libassText }}
                    </span>
                    <span v-if="ffmpegReady" class="text-ink-muted ml-1.5">
                      {{ t('models.engines.libassNote') }}
                    </span>
                  </span>
                </div>
              </div>
            </div>

            <!-- Real hardware encoder probe results -->
            <div class="pt-4 border-t border-hairline-soft space-y-2.5">
              <div class="flex flex-wrap items-start justify-between gap-2">
                <div class="min-w-0 space-y-0.5">
                  <h4 class="text-[13px] font-semibold text-ink">
                    {{ t('models.engines.encodersHeading') }}
                  </h4>
                  <p class="text-xs text-ink-muted leading-relaxed max-w-[65ch]">
                    {{ t('models.engines.encodersDesc') }}
                  </p>
                </div>

                <button
                  type="button"
                  data-testid="reprobe-encoders-btn"
                  :disabled="!ffmpegReady || reprobing"
                  class="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-[10px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg hover:border-hairline-strong disabled:opacity-50 shrink-0 transition-[background-color,border-color] duration-[150ms] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="reprobeEncoders"
                >
                  <RefreshCw class="w-3.5 h-3.5" :class="reprobing ? 'animate-spin' : ''" />
                  <span>
                    {{ reprobing ? t('models.engines.reprobingBtn') : t('models.engines.reprobeBtn') }}
                  </span>
                </button>
              </div>

              <div
                class="rounded-[10px] bg-surface-muted px-3.5 divide-y divide-hairline-soft"
                data-testid="encoder-probe-list"
              >
                <div
                  v-if="!ffmpegReady || encoderProbes.length === 0"
                  class="flex items-start gap-2.5 py-3"
                >
                  <span class="w-2 h-2 rounded-full bg-ink-muted shrink-0 mt-1.5" aria-hidden="true" />
                  <div class="space-y-0.5 min-w-0">
                    <p class="text-[13px] font-medium text-ink">
                      {{ t('models.engines.encodersEmptyTitle') }}
                    </p>
                    <p class="text-xs text-ink-muted leading-relaxed">
                      {{ t('models.engines.encodersEmptyDesc') }}
                    </p>
                  </div>
                </div>

                <div
                  v-for="(item, index) in encoderProbes"
                  v-else
                  :key="`${index}-${item.codec_name}`"
                  class="flex flex-wrap items-center justify-between gap-2.5 py-2.5"
                  :class="item.status === 'unavailable' ? 'opacity-75' : ''"
                >
                  <div class="flex items-start gap-2.5 min-w-0 flex-1">
                    <span
                      class="w-2 h-2 rounded-full shrink-0 mt-1.5"
                      :class="
                        item.status === 'available'
                          ? 'bg-emerald-500'
                          : 'bg-ink-muted'
                      "
                      aria-hidden="true"
                    />
                    <div class="min-w-0 space-y-0.5">
                      <div class="flex flex-wrap items-center gap-2">
                        <span class="text-[13px] font-medium text-ink">
                          {{ formatEncoderLabel(t, item.encoder) }}
                        </span>
                        <span class="text-xs font-mono text-ink-muted">
                          {{ item.codec_name }}
                        </span>
                      </div>
                      <p
                        v-if="probeDetailText(item)"
                        class="text-xs text-ink-muted leading-relaxed tabular-nums break-words"
                      >
                        {{ probeDetailText(item) }}
                      </p>
                    </div>
                  </div>
                  <span
                    class="text-xs font-medium whitespace-nowrap shrink-0"
                    :class="
                      item.status === 'available'
                        ? 'text-emerald-700 dark:text-emerald-300'
                        : 'text-ink-secondary'
                    "
                  >
                    {{ probeBadgeText(item, index) }}
                  </span>
                </div>
              </div>
            </div>
          </div>
        </AccordionPanel>
      </div>

      <!-- Accordion 2: Manual path override (Scheme A: no download button when healthy ready) -->
      <div v-if="enginesHealthy && !isDownloading" class="border-t border-hairline">
        <button
          type="button"
          data-testid="engines-override-toggle"
          :data-open="overrideOpen ? 'true' : 'false'"
          :aria-expanded="overrideOpen"
          class="w-full flex flex-wrap items-center justify-between gap-2 px-5 py-3 text-left hover:bg-hover-bg transition-[background-color] duration-[150ms] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-[var(--accent)]"
          @click="overrideOpen = !overrideOpen"
        >
          <span class="inline-flex items-center gap-2 min-w-0">
            <ChevronRight class="w-4 h-4 text-ink-muted chevron-rotate shrink-0" />
            <span class="text-[13px] font-semibold text-ink">
              {{ t('models.engines.overrideTitle') }}
            </span>
          </span>
          <span class="text-xs text-ink-muted">
            {{ t('models.engines.overrideSummary') }}
          </span>
        </button>

        <AccordionPanel :open="overrideOpen">
          <div class="px-5 pt-1 pb-5 space-y-2.5">
            <div class="flex flex-wrap items-center gap-2.5">
              <button
                type="button"
                data-testid="import-ffmpeg-btn"
                class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-[10px] border border-hairline bg-surface text-[13px] font-medium text-ink hover:bg-hover-bg hover:border-hairline-strong transition-[background-color,border-color] duration-[150ms] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click="openImport('ffmpeg')"
              >
                <FolderInput class="w-4 h-4" />
                <span>{{ t('models.engines.manualPickBtn') }}</span>
              </button>

              <button
                v-if="isCustomOverride"
                type="button"
                data-testid="restore-system-ffmpeg-btn"
                class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-[10px] border border-hairline bg-surface text-[13px] font-medium text-ink hover:bg-hover-bg hover:border-hairline-strong transition-[background-color,border-color] duration-[150ms] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click="restoreSystemDetect"
              >
                <RefreshCw class="w-3.5 h-3.5" />
                <span>{{ t('models.engines.restoreAutoBtn') }}</span>
              </button>
            </div>
            <p v-if="isCustomOverride" class="text-xs text-ink-muted leading-relaxed">
              {{ t('models.engines.overrideNoteCustom') }}
            </p>
          </div>
        </AccordionPanel>
      </div>
    </section>

    <EngineImportModal
      :open="importOpen"
      :asset-kind="importKind"
      @close="importOpen = false"
    />
  </div>
</template>
