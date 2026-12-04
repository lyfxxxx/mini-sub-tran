<script setup lang="ts">
import { computed, onActivated, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import {
  BookmarkPlus,
  Download,
  Film,
  Image as ImageIcon,
  RefreshCw,
  Sparkles,
} from 'lucide-vue-next';
import { apiClient } from '@/api/client';
import type {
  BilingualOrder,
  ExportFormat,
  SubtitleCue,
  SubtitleStyleTemplate,
  SynthesisMode,
  TaskRecord,
  TrackStyle,
} from '@/bindings';
import ToastBanner from '@/components/ToastBanner.vue';
import { useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import { useTaskStore } from '@/stores/useTaskStore';
import { formatCueTimestamp, formatEncoderLabel } from '@/utils/format';
import { cloneData, generateClientId } from '@/utils/workflow';

const DEFAULT_PREVIEW_SCALE = 0.48;
const MIN_PREVIEW_SCALE = 0.25;
const DEFAULT_VIDEO_WIDTH = 1920;
const MAX_CUE_OPTIONS = 200;

const props = withDefaults(
  defineProps<{
    task?: TaskRecord | null;
    cues?: SubtitleCue[];
  }>(),
  {
    task: undefined,
    cues: undefined,
  },
);

function createFallbackStyle(): SubtitleStyleTemplate {
  return {
    id: 'style-classic',
    name: 'Classic',
    i18n_key: 'style.template.classic',
    is_builtin: true,
    bilingual_order: 'target_top',
    margin_bottom: 48,
    line_spacing: 6,
    alignment: 2,
    primary: {
      font_name: 'Microsoft YaHei',
      font_size: 52,
      primary_color: '#FFFFFF',
      outline_color: '#000000',
      outline_width: 2.2,
      shadow_depth: 1.0,
      background_color: null,
      background_opacity: 0.0,
      bold: false,
      italic: false,
    },
    secondary: {
      font_name: 'Microsoft YaHei',
      font_size: 36,
      primary_color: '#E5E7EB',
      outline_color: '#000000',
      outline_width: 1.6,
      shadow_depth: 1.0,
      background_color: null,
      background_opacity: 0.0,
      bold: false,
      italic: false,
    },
  };
}

const { t, translateBuiltinName, translateCoreError } = useI18n();
const appStore = useAppStore();
const configStore = useConfigStore();
const taskStore = useTaskStore();

const effectiveTask = computed(
  () => props.task ?? taskStore.activeTaskDetail?.task ?? null,
);
const effectiveCues = computed(
  () => props.cues ?? taskStore.activeProofreadDoc?.doc.cues ?? [],
);

const activeStyle = ref<SubtitleStyleTemplate>(createFallbackStyle());
const newTemplateName = ref('');
const savingTemplate = ref(false);
const templateSavedToast = ref(false);

const selectedCueId = ref<number | null>(null);
const rawFrameUrl = ref<string | null>(null);
const precisePreviewUrl = ref<string | null>(null);
const loadingFrame = ref(false);
const renderingPrecise = ref(false);

const exporting = ref(false);
const exportedNotice = ref<string | null>(null);

const previewStageRef = ref<HTMLElement | null>(null);
const stageWidth = ref<number>(0);
let stageResizeObserver: ResizeObserver | null = null;

function updateStageWidth(el: HTMLElement | null): void {
  if (!el) {
    stageWidth.value = 0;
    return;
  }
  const rectWidth = el.getBoundingClientRect?.().width ?? 0;
  const measured = rectWidth > 0 ? rectWidth : el.clientWidth || 0;
  stageWidth.value = Number.isFinite(measured) && measured > 0 ? measured : 0;
}

watch(
  previewStageRef,
  (el, _prev, onCleanup) => {
    if (stageResizeObserver) {
      stageResizeObserver.disconnect();
      stageResizeObserver = null;
    }
    updateStageWidth(el);
    if (!el || typeof ResizeObserver === 'undefined') {
      return;
    }
    const observer = new ResizeObserver((entries) => {
      const entryWidth = entries[0]?.contentRect?.width;
      if (typeof entryWidth === 'number' && Number.isFinite(entryWidth) && entryWidth > 0) {
        stageWidth.value = entryWidth;
      } else {
        updateStageWidth(el);
      }
    });
    observer.observe(el);
    stageResizeObserver = observer;
    onCleanup(() => {
      observer.disconnect();
      if (stageResizeObserver === observer) {
        stageResizeObserver = null;
      }
    });
  },
  { immediate: true, flush: 'post' },
);

onActivated(() => {
  updateStageWidth(previewStageRef.value);
});

onBeforeUnmount(() => {
  stageResizeObserver?.disconnect();
  stageResizeObserver = null;
});

const previewScale = computed<number>(() => {
  const width = stageWidth.value;
  if (!Number.isFinite(width) || width <= 0) {
    return DEFAULT_PREVIEW_SCALE;
  }
  const rawVideoWidth = effectiveTask.value?.media_probe?.width ?? 0;
  const baseWidth =
    Number.isFinite(rawVideoWidth) && rawVideoWidth > 0
      ? rawVideoWidth
      : DEFAULT_VIDEO_WIDTH;
  const ratio = width / baseWidth;
  if (!Number.isFinite(ratio) || ratio <= 0) {
    return DEFAULT_PREVIEW_SCALE;
  }
  return Math.max(MIN_PREVIEW_SCALE, ratio);
});

let frameLoadSeq = 0;
let preciseLoadSeq = 0;
let initializedTaskId: string | null = null;

onMounted(async () => {
  const tasks: Promise<unknown>[] = [];
  if (configStore.styleTemplates.length === 0) {
    tasks.push(configStore.loadStyleTemplates());
  }
  if (configStore.systemFonts.length === 0) {
    tasks.push(configStore.loadSystemFonts());
  }
  if (tasks.length > 0) {
    try {
      await Promise.all(tasks);
    } catch (err) {
      appStore.setError(err);
    }
  }
});

watch(
  [() => effectiveTask.value?.id ?? null, () => configStore.styleTemplates],
  ([taskId, templates]) => {
    if (!templates.length) {
      return;
    }
    if (taskId !== initializedTaskId || !templates.some((tpl) => tpl.id === activeStyle.value.id)) {
      const preferredId = effectiveTask.value?.style_template_id;
      const matched =
        (preferredId ? templates.find((tpl) => tpl.id === preferredId) : undefined) ??
        templates[0];
      activeStyle.value = cloneData(matched);
      precisePreviewUrl.value = null;
      initializedTaskId = taskId;
    }
  },
  { immediate: true },
);

watch(
  [() => effectiveTask.value?.id ?? null, effectiveCues],
  ([taskId, cues], prev) => {
    const prevTaskId = prev?.[0];
    if (taskId !== prevTaskId) {
      ++preciseLoadSeq;
      precisePreviewUrl.value = null;
      renderingPrecise.value = false;
      rawFrameUrl.value = null;
      selectedCueId.value = null;
      exportedNotice.value = null;
      templateSavedToast.value = false;
      newTemplateName.value = '';
    }
    if (!cues.length) {
      selectedCueId.value = null;
      return;
    }
    if (selectedCueId.value !== null && cues.some((c) => c.id === selectedCueId.value)) {
      return;
    }
    const balanced =
      cues.find((c) => c.target_text?.trim() && c.source_text.trim().length >= 15) ??
      cues[0];
    selectedCueId.value = balanced.id;
  },
  { immediate: true },
);

const cueSelectOptions = computed(() => {
  const cues = effectiveCues.value;
  if (cues.length <= MAX_CUE_OPTIONS) {
    return cues;
  }
  const head = cues.slice(0, MAX_CUE_OPTIONS);
  if (
    selectedCueId.value !== null &&
    !head.some((c) => c.id === selectedCueId.value)
  ) {
    const selected = cues.find((c) => c.id === selectedCueId.value);
    if (selected) {
      return [...head, selected];
    }
  }
  return head;
});

const selectedCue = computed<SubtitleCue | null>(() => {
  if (!effectiveCues.value.length) {
    return null;
  }
  if (selectedCueId.value !== null) {
    const found = effectiveCues.value.find((c) => c.id === selectedCueId.value);
    if (found) {
      return found;
    }
  }
  return effectiveCues.value[0];
});

const selectedCueMidpointMs = computed(() => {
  const cue = selectedCue.value;
  if (!cue) {
    return 1500;
  }
  return Math.round((cue.start_ms + cue.end_ms) / 2);
});

const fontOptions = computed(() => {
  const names = new Set<string>();
  for (const font of configStore.systemFonts) {
    if (font.family.trim()) {
      names.add(font.family.trim());
    }
  }
  if (activeStyle.value.primary.font_name.trim()) {
    names.add(activeStyle.value.primary.font_name.trim());
  }
  if (activeStyle.value.secondary.font_name.trim()) {
    names.add(activeStyle.value.secondary.font_name.trim());
  }
  return Array.from(names);
});

const displayedFrameUrl = computed(
  () => precisePreviewUrl.value || rawFrameUrl.value || null,
);

const showLiveOverlay = computed(
  () => !precisePreviewUrl.value && selectedCue.value !== null,
);

async function loadRawFrame(): Promise<void> {
  const task = effectiveTask.value;
  if (!task) {
    rawFrameUrl.value = null;
    return;
  }
  const seq = ++frameLoadSeq;
  loadingFrame.value = true;
  try {
    const path = await apiClient.extractPreviewFrame(
      task.id,
      selectedCueMidpointMs.value,
    );
    if (seq === frameLoadSeq) {
      rawFrameUrl.value = apiClient.resolvePreviewUrl(path);
    }
  } catch (err) {
    if (seq === frameLoadSeq) {
      appStore.setError(err);
    }
  } finally {
    if (seq === frameLoadSeq) {
      loadingFrame.value = false;
    }
  }
}

watch(
  [() => effectiveTask.value?.id ?? null, selectedCueId],
  ([taskId], prev) => {
    const prevTaskId = prev?.[0];
    ++preciseLoadSeq;
    precisePreviewUrl.value = null;
    renderingPrecise.value = false;
    if (taskId !== prevTaskId) {
      exportedNotice.value = null;
      templateSavedToast.value = false;
      newTemplateName.value = '';
    }
    void loadRawFrame();
  },
  { immediate: true },
);

watch(
  activeStyle,
  () => {
    ++preciseLoadSeq;
    precisePreviewUrl.value = null;
    renderingPrecise.value = false;
  },
  { deep: true },
);

function selectTemplate(templateId: string): void {
  const found = configStore.styleTemplates.find((tpl) => tpl.id === templateId);
  if (!found) {
    return;
  }
  ++preciseLoadSeq;
  activeStyle.value = cloneData(found);
  precisePreviewUrl.value = null;
  renderingPrecise.value = false;
  templateSavedToast.value = false;
}

async function saveAsNewTemplate(): Promise<void> {
  const trimmed = newTemplateName.value.trim();
  if (!trimmed || savingTemplate.value) {
    return;
  }
  savingTemplate.value = true;
  appStore.clearError();
  try {
    const created: SubtitleStyleTemplate = {
      ...cloneData(activeStyle.value),
      id: generateClientId('style'),
      name: trimmed,
      i18n_key: null,
      is_builtin: false,
    };
    await configStore.saveStyleTemplate(created);
    activeStyle.value = cloneData(created);
    newTemplateName.value = '';
    templateSavedToast.value = true;
  } catch (err) {
    appStore.setError(err);
  } finally {
    savingTemplate.value = false;
  }
}

async function triggerPrecisePreview(): Promise<void> {
  const task = effectiveTask.value;
  if (!task || renderingPrecise.value) {
    return;
  }
  const seq = ++preciseLoadSeq;
  renderingPrecise.value = true;
  appStore.clearError();
  try {
    const path = await apiClient.renderPrecisePreview(
      task.id,
      selectedCue.value?.id ?? null,
      selectedCueMidpointMs.value,
      cloneData(activeStyle.value),
    );
    if (seq === preciseLoadSeq) {
      precisePreviewUrl.value = apiClient.resolvePreviewUrl(path);
    }
  } catch (err) {
    if (seq === preciseLoadSeq) {
      appStore.setError(err);
    }
  } finally {
    if (seq === preciseLoadSeq) {
      renderingPrecise.value = false;
    }
  }
}

async function exportSubtitleFile(format: ExportFormat): Promise<void> {
  const task = effectiveTask.value;
  if (!task || exporting.value) {
    return;
  }
  exporting.value = true;
  appStore.clearError();
  try {
    const outPath = await apiClient.exportSubtitles(
      task.id,
      format,
      null,
      cloneData(activeStyle.value),
    );
    exportedNotice.value = t('styleExport.exportSuccess', { path: outPath });
    await appStore.refreshHistory();
    if (taskStore.activeTaskId === task.id) {
      await taskStore.refreshActiveTask();
    }
  } catch (err) {
    appStore.setError(err);
  } finally {
    exporting.value = false;
  }
}

async function queueVideoSynthesis(mode: SynthesisMode): Promise<void> {
  const task = effectiveTask.value;
  if (!task || exporting.value) {
    return;
  }
  exporting.value = true;
  appStore.clearError();
  try {
    await apiClient.queueExportJobs([
      {
        task_id: task.id,
        output_path: null,
        target: {
          kind: 'video_synthesis',
          mode,
          style_template_id: activeStyle.value.id || null,
          style_override: cloneData(activeStyle.value),
        },
      },
    ]);
    exportedNotice.value = t('styleExport.exportQueued');
    await appStore.refreshHistory();
    if (taskStore.activeTaskId === task.id) {
      await taskStore.refreshActiveTask();
    }
  } catch (err) {
    appStore.setError(err);
  } finally {
    exporting.value = false;
  }
}

function hexToRgba(hex: string, opacity: number): string {
  const clean = hex.trim().replace(/^#/, '');
  let r = 0;
  let g = 0;
  let b = 0;
  if (clean.length === 3) {
    r = Number.parseInt(clean[0] + clean[0], 16) || 0;
    g = Number.parseInt(clean[1] + clean[1], 16) || 0;
    b = Number.parseInt(clean[2] + clean[2], 16) || 0;
  } else if (clean.length >= 6) {
    r = Number.parseInt(clean.slice(0, 2), 16) || 0;
    g = Number.parseInt(clean.slice(2, 4), 16) || 0;
    b = Number.parseInt(clean.slice(4, 6), 16) || 0;
  }
  return `rgba(${r}, ${g}, ${b}, ${Math.min(1, Math.max(0, opacity))})`;
}

function buildTrackCss(track: TrackStyle): Record<string, string> {
  const scale = previewScale.value;
  const scaleFactor = scale / DEFAULT_PREVIEW_SCALE;
  const scaledFontPx = Math.max(8, track.font_size * scale);
  const outlinePx = Math.max(0, track.outline_width * 0.65 * scaleFactor);
  const shadowPx = Math.max(0, track.shadow_depth * 0.75 * scaleFactor);
  const shadows: string[] = [];
  if (outlinePx > 0) {
    const c = track.outline_color;
    shadows.push(
      `${-outlinePx}px ${-outlinePx}px 0 ${c}`,
      `${outlinePx}px ${-outlinePx}px 0 ${c}`,
      `${-outlinePx}px ${outlinePx}px 0 ${c}`,
      `${outlinePx}px ${outlinePx}px 0 ${c}`,
    );
  }
  if (shadowPx > 0) {
    shadows.push(`${shadowPx}px ${shadowPx}px ${Math.max(1, shadowPx)}px rgba(0,0,0,0.78)`);
  }

  const style: Record<string, string> = {
    fontFamily: track.font_name || 'sans-serif',
    fontSize: `${scaledFontPx.toFixed(2)}px`,
    color: track.primary_color,
    fontWeight: track.bold ? '700' : '400',
    fontStyle: track.italic ? 'italic' : 'normal',
    lineHeight: '1.25',
    textShadow: shadows.length > 0 ? shadows.join(', ') : 'none',
    display: 'inline-block',
    maxWidth: '100%',
    wordBreak: 'break-word',
  };

  if (track.background_opacity > 0) {
    style.backgroundColor = hexToRgba(
      track.background_color || '#000000',
      track.background_opacity,
    );
    style.padding = '2px 10px';
    style.borderRadius = '4px';
  }
  return style;
}

const primaryCss = computed(() => buildTrackCss(activeStyle.value.primary));
const secondaryCss = computed(() => buildTrackCss(activeStyle.value.secondary));

const overlayContainerStyle = computed<Record<string, string>>(() => {
  const align = activeStyle.value.alignment;
  const scale = previewScale.value;
  const marginScaled = `${Math.max(6, Math.round(activeStyle.value.margin_bottom * scale))}px`;
  const rowGapScaled = Math.max(
    0,
    Math.round(activeStyle.value.line_spacing * 0.5 * (scale / DEFAULT_PREVIEW_SCALE)),
  );
  return {
    paddingTop: align >= 7 ? marginScaled : '12px',
    paddingBottom: align <= 3 ? marginScaled : '12px',
    rowGap: `${rowGapScaled}px`,
  };
});

const overlayAlignClass = computed(() => {
  const align = activeStyle.value.alignment;
  const h =
    align === 1 || align === 4 || align === 7
      ? 'items-start text-left'
      : align === 3 || align === 6 || align === 9
        ? 'items-end text-right'
        : 'items-center text-center';
  const v =
    align >= 7 ? 'justify-start' : align >= 4 ? 'justify-center' : 'justify-end';
  return `${h} ${v}`;
});

const overlayLines = computed(() => {
  const cue = selectedCue.value;
  if (!cue) {
    return { primaryText: null as string | null, secondaryText: null as string | null, secondaryFirst: false };
  }
  const source = cue.source_text.trim() || null;
  const target = cue.target_text?.trim() || null;
  const order: BilingualOrder = activeStyle.value.bilingual_order;

  if (order === 'target_only') {
    return { primaryText: target ?? source, secondaryText: null, secondaryFirst: false };
  }
  if (order === 'source_only') {
    return { primaryText: source, secondaryText: null, secondaryFirst: false };
  }
  if (order === 'source_top') {
    if (source && target) {
      return { primaryText: target, secondaryText: source, secondaryFirst: true };
    }
    return { primaryText: source ?? target, secondaryText: null, secondaryFirst: false };
  }
  // target_top
  if (target && source) {
    return { primaryText: target, secondaryText: source, secondaryFirst: false };
  }
  return { primaryText: target ?? source, secondaryText: null, secondaryFirst: false };
});

const taskExportJobs = computed(() => {
  const tid = effectiveTask.value?.id;
  if (!tid) {
    return [];
  }
  return Object.values(appStore.exportJobs).filter((job) => job.task_id === tid);
});

function setTrackBgColor(track: TrackStyle, color: string): void {
  track.background_color = color;
  if (track.background_opacity <= 0) {
    track.background_opacity = 0.65;
  }
}

function onTrackBgOpacityInput(track: TrackStyle): void {
  if (track.background_opacity > 0 && !track.background_color) {
    track.background_color = '#000000';
  }
}

const trackSections = computed<
  Array<{
    key: 'primary' | 'secondary';
    title: string;
    fontTestId: string;
    fontSizeTestId: string;
    minFontSize: number;
    maxFontSize: number;
  }>
>(() => [
  {
    key: 'primary',
    title: t('styleExport.primaryTrack'),
    fontTestId: 'style-primary-font',
    fontSizeTestId: 'style-primary-font-size',
    minFontSize: 16,
    maxFontSize: 96,
  },
  {
    key: 'secondary',
    title: t('styleExport.secondaryTrack'),
    fontTestId: 'style-secondary-font',
    fontSizeTestId: 'style-secondary-font-size',
    minFontSize: 12,
    maxFontSize: 72,
  },
]);
</script>

<template>
  <div v-if="effectiveTask" class="grid grid-cols-1 lg:grid-cols-12 gap-5">
    <!-- Left / Main: Sticky Live Frame Preview Stage & Export Actions -->
    <div class="lg:col-span-7 lg:sticky lg:top-16 lg:self-start space-y-4">
      <section class="clarity-card p-4 space-y-3">
        <div class="flex flex-wrap items-center justify-between gap-2">
          <div class="flex items-center gap-2">
            <ImageIcon class="w-4 h-4 text-ink-secondary" />
            <h2 class="text-sm font-semibold text-ink">{{ t('styleExport.previewTitle') }}</h2>
            <span
              class="text-xs px-2 py-0.5 rounded-full"
              :class="
                precisePreviewUrl
                  ? 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300'
                  : 'bg-accent-soft text-accent-text'
              "
            >
              {{
                precisePreviewUrl
                  ? t('styleExport.precisePreviewActive')
                  : t('styleExport.liveOverlayActive')
              }}
            </span>
          </div>

          <div class="flex flex-wrap items-center gap-2">
            <button
              type="button"
              data-testid="extract-frame-btn"
              :disabled="loadingFrame"
              class="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="loadRawFrame"
            >
              <RefreshCw class="w-3.5 h-3.5" :class="loadingFrame ? 'animate-spin' : ''" />
              <span>{{ t('styleExport.extractFrame') }}</span>
            </button>

            <button
              type="button"
              data-testid="precise-preview-btn"
              :disabled="renderingPrecise"
              class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="triggerPrecisePreview"
            >
              <Sparkles class="w-3.5 h-3.5" />
              <span>
                {{
                  renderingPrecise
                    ? t('styleExport.precisePreviewLoading')
                    : t('styleExport.precisePreview')
                }}
              </span>
            </button>
          </div>
        </div>

        <!-- Cue Selector -->
        <label class="block space-y-1">
          <span class="text-xs font-medium text-ink-secondary">
            {{ t('styleExport.previewCueSelect') }}
          </span>
          <select
            v-if="cueSelectOptions.length > 0"
            v-model.number="selectedCueId"
            data-testid="preview-cue-select"
            class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-1.5 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          >
            <option
              v-for="cue in cueSelectOptions"
              :key="cue.id"
              :value="cue.id"
            >
              #{{ cue.id }} · {{ formatCueTimestamp(cue.start_ms) }} · {{ cue.target_text || cue.source_text }}
            </option>
          </select>
          <p v-else class="text-xs text-ink-muted">{{ t('styleExport.noPreviewCue') }}</p>
        </label>

        <!-- 16:9 Preview Stage -->
        <div
          ref="previewStageRef"
          data-testid="style-preview-stage"
          class="relative w-full aspect-video rounded-[12px] overflow-hidden bg-slate-900 border border-hairline select-none"
        >
          <img
            v-if="displayedFrameUrl"
            data-testid="preview-frame-img"
            :src="displayedFrameUrl"
            alt="Video Frame Preview"
            class="w-full h-full object-cover"
          />

          <div
            v-if="showLiveOverlay"
            data-testid="preview-subtitle-overlay"
            class="absolute inset-0 px-6 flex flex-col pointer-events-none"
            :class="overlayAlignClass"
            :style="{
              paddingTop: overlayContainerStyle.paddingTop,
              paddingBottom: overlayContainerStyle.paddingBottom,
              rowGap: overlayContainerStyle.rowGap,
            }"
          >
            <template v-if="overlayLines.secondaryFirst">
              <div
                v-if="overlayLines.secondaryText"
                data-testid="preview-secondary-line"
                :style="secondaryCss"
              >
                {{ overlayLines.secondaryText }}
              </div>
              <div
                v-if="overlayLines.primaryText"
                data-testid="preview-primary-line"
                :style="primaryCss"
              >
                {{ overlayLines.primaryText }}
              </div>
            </template>
            <template v-else>
              <div
                v-if="overlayLines.primaryText"
                data-testid="preview-primary-line"
                :style="primaryCss"
              >
                {{ overlayLines.primaryText }}
              </div>
              <div
                v-if="overlayLines.secondaryText"
                data-testid="preview-secondary-line"
                :style="secondaryCss"
              >
                {{ overlayLines.secondaryText }}
              </div>
            </template>
          </div>
        </div>
      </section>

      <!-- Export & Video Synthesis Actions -->
      <section class="clarity-card p-4 space-y-3">
        <div class="flex items-center gap-2">
          <Film class="w-4 h-4 text-ink-secondary" />
          <h3 class="text-sm font-semibold text-ink">{{ t('styleExport.exportActions') }}</h3>
        </div>

        <div class="space-y-2.5">
          <div class="grid grid-cols-1 sm:grid-cols-2 gap-2">
            <button
              type="button"
              data-testid="export-srt-btn"
              :disabled="exporting || effectiveCues.length === 0"
              class="inline-flex items-center justify-center gap-1.5 px-3 py-2 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg disabled:opacity-45 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="exportSubtitleFile('srt')"
            >
              <Download class="w-3.5 h-3.5" />
              <span>{{ t('styleExport.exportSrt') }}</span>
            </button>

            <button
              type="button"
              data-testid="export-ass-btn"
              :disabled="exporting || effectiveCues.length === 0"
              class="inline-flex items-center justify-center gap-1.5 px-3 py-2 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg disabled:opacity-45 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="exportSubtitleFile('ass')"
            >
              <Download class="w-3.5 h-3.5" />
              <span>{{ t('styleExport.exportAss') }}</span>
            </button>

            <button
              type="button"
              data-testid="export-soft-mkv-btn"
              :disabled="exporting || effectiveCues.length === 0"
              class="inline-flex items-center justify-center gap-1.5 px-3 py-2 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg disabled:opacity-45 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="queueVideoSynthesis('soft_sub_mkv')"
            >
              <Film class="w-3.5 h-3.5" />
              <span>{{ t('styleExport.synthesizeSoftMkv') }}</span>
            </button>

            <button
              type="button"
              data-testid="export-soft-mp4-btn"
              :disabled="exporting || effectiveCues.length === 0"
              class="inline-flex items-center justify-center gap-1.5 px-3 py-2 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg disabled:opacity-45 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="queueVideoSynthesis('soft_sub_mp4')"
            >
              <Film class="w-3.5 h-3.5" />
              <span>{{ t('styleExport.synthesizeSoftMp4') }}</span>
            </button>
          </div>

          <button
            type="button"
            data-testid="export-hard-mp4-btn"
            :disabled="exporting || effectiveCues.length === 0"
            class="btn-accent w-full inline-flex items-center justify-center gap-1.5 px-4 py-2.5 text-sm font-semibold shadow-clarity focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="queueVideoSynthesis('hard_sub_mp4')"
          >
            <Film class="w-4 h-4" />
            <span>{{ t('styleExport.synthesizeHardMp4') }}</span>
          </button>
        </div>

        <ToastBanner
          data-testid="export-notice"
          :message="exportedNotice"
          tone="success"
          @close="exportedNotice = null"
        />

        <!-- Live Export Jobs Progress -->
        <div v-if="taskExportJobs.length > 0" class="space-y-2 pt-1">
          <div class="text-xs font-medium text-ink-secondary">
            {{ t('styleExport.exportJobStatus') }}
          </div>
          <div
            v-for="job in taskExportJobs"
            :key="job.job_id"
            :data-testid="`export-job-${job.job_id}`"
            class="px-3 py-2 rounded-[10px] border border-hairline bg-surface-muted/50 space-y-1.5 text-xs"
          >
            <div class="flex items-center justify-between gap-2">
              <span class="tabular-nums font-medium text-ink">
                {{ t('styleExport.exportProgress', { percent: Math.round(job.progress * 100) }) }}
              </span>
              <span
                v-if="job.encoder"
                class="text-xs px-2 py-0.5 rounded-full bg-surface border border-hairline text-ink-secondary"
              >
                {{ formatEncoderLabel(t, job.encoder) }}
              </span>
            </div>

            <div class="w-full h-1.5 rounded-full bg-surface overflow-hidden">
              <div
                class="h-full bg-[var(--accent)] transition-[width] duration-200 ease-[cubic-bezier(0.22,1,0.36,1)]"
                :style="{ width: `${Math.min(100, Math.round(job.progress * 100))}%` }"
              />
            </div>

            <div
              v-if="job.output_path"
              class="text-xs text-emerald-700 dark:text-emerald-300 truncate"
            >
              {{ t('styleExport.exportSuccess', { path: job.output_path }) }}
            </div>
            <div
              v-if="job.error"
              class="text-xs text-rose-600 dark:text-rose-400"
            >
              {{ translateCoreError(job.error) }}
            </div>
          </div>
        </div>
      </section>
    </div>

    <!-- Right: Style Template & Controls -->
    <div class="lg:col-span-5 space-y-4">
      <!-- Style Template Selection & Save -->
      <section class="clarity-card p-4 space-y-3">
        <div class="space-y-1.5">
          <span class="block text-xs font-medium text-ink-secondary">
            {{ t('styleExport.styleTemplates') }}
          </span>
          <select
            :value="activeStyle.id"
            data-testid="style-template-select"
            class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-[13px] text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @change="selectTemplate(($event.target as HTMLSelectElement).value)"
          >
            <option
              v-for="tpl in configStore.styleTemplates"
              :key="tpl.id"
              :value="tpl.id"
            >
              {{ translateBuiltinName(tpl.i18n_key, tpl.name) }}
            </option>
          </select>
        </div>

        <div class="pt-2 border-t border-border-soft space-y-1.5">
          <span class="block text-xs font-medium text-ink-secondary">
            {{ t('styleExport.saveAsTemplate') }}
          </span>
          <div class="flex items-center gap-2">
            <input
              v-model="newTemplateName"
              data-testid="style-template-name-input"
              type="text"
              :placeholder="t('styleExport.templateNamePlaceholder')"
              class="flex-1 min-w-0 rounded-[10px] border border-hairline bg-input-bg px-2.5 py-1.5 text-[13px] text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            />
            <button
              type="button"
              data-testid="save-style-template-btn"
              :disabled="!newTemplateName.trim() || savingTemplate"
              class="inline-flex items-center gap-1 px-3 py-1.5 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg disabled:opacity-45 shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="saveAsNewTemplate"
            >
              <BookmarkPlus class="w-3.5 h-3.5" />
              <span>{{ t('styleExport.saveTemplateAction') }}</span>
            </button>
          </div>
          <ToastBanner
            :message="templateSavedToast ? t('styleExport.templateSaved') : null"
            tone="success"
            @close="templateSavedToast = false"
          />
        </div>
      </section>

      <!-- Layout Controls -->
      <section class="clarity-card p-4 space-y-3">
        <div class="grid grid-cols-2 gap-3 items-center">
          <label class="block space-y-1 col-span-2">
            <span class="text-xs font-medium text-ink-secondary">
              {{ t('styleExport.bilingualOrder') }}
            </span>
            <select
              v-model="activeStyle.bilingual_order"
              data-testid="style-bilingual-order"
              class="w-full rounded-[10px] border border-hairline bg-input-bg px-2.5 py-1.5 text-[13px] text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            >
              <option value="target_top">{{ t('styleExport.orderOptions.target_top') }}</option>
              <option value="source_top">{{ t('styleExport.orderOptions.source_top') }}</option>
              <option value="target_only">{{ t('styleExport.orderOptions.target_only') }}</option>
              <option value="source_only">{{ t('styleExport.orderOptions.source_only') }}</option>
            </select>
          </label>

          <label class="block space-y-1">
            <span class="text-xs font-medium text-ink-secondary">
              {{ t('styleExport.alignment') }}
            </span>
            <select
              v-model.number="activeStyle.alignment"
              data-testid="style-alignment"
              class="w-full rounded-[10px] border border-hairline bg-input-bg px-2.5 py-1.5 text-[13px] text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            >
              <option
                v-for="pos in [1, 2, 3, 4, 5, 6, 7, 8, 9]"
                :key="pos"
                :value="pos"
              >
                {{ pos }} · {{ t(`styleExport.alignmentOptions.${pos}`) }}
              </option>
            </select>
          </label>

          <label class="block space-y-1">
            <div class="flex items-center justify-between text-xs">
              <span class="font-medium text-ink-secondary">{{ t('styleExport.marginBottom') }}</span>
              <span class="tabular-nums text-ink">{{ activeStyle.margin_bottom }}px</span>
            </div>
            <input
              v-model.number="activeStyle.margin_bottom"
              data-testid="style-margin-bottom"
              type="range"
              min="8"
              max="160"
              class="w-full accent-[var(--accent)]"
            />
          </label>

          <label class="block space-y-1 col-span-2">
            <div class="flex items-center justify-between text-xs">
              <span class="font-medium text-ink-secondary">{{ t('styleExport.lineSpacing') }}</span>
              <span class="tabular-nums text-ink">{{ activeStyle.line_spacing }}px</span>
            </div>
            <input
              v-model.number="activeStyle.line_spacing"
              data-testid="style-line-spacing"
              type="range"
              min="0"
              max="32"
              class="w-full accent-[var(--accent)]"
            />
          </label>
        </div>
      </section>

      <!-- Primary & Secondary Track Controls -->
      <section
        v-for="section in trackSections"
        :key="section.key"
        class="clarity-card p-4 space-y-3"
      >
        <h3 class="text-sm font-semibold text-ink">
          {{ section.title }}
        </h3>

        <div class="grid grid-cols-2 gap-3 items-center">
          <label class="block space-y-1 col-span-2">
            <span class="text-xs font-medium text-ink-secondary">{{ t('styleExport.fontFamily') }}</span>
            <select
              v-model="activeStyle[section.key].font_name"
              :data-testid="section.fontTestId"
              class="w-full rounded-[10px] border border-hairline bg-input-bg px-2.5 py-1.5 text-[13px] text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            >
              <option v-for="font in fontOptions" :key="font" :value="font">
                {{ font }}
              </option>
            </select>
          </label>

          <label class="block space-y-1 col-span-2">
            <div class="flex items-center justify-between text-xs">
              <span class="font-medium text-ink-secondary">{{ t('styleExport.fontSize') }}</span>
              <span class="tabular-nums text-ink">{{ activeStyle[section.key].font_size }}</span>
            </div>
            <input
              v-model.number="activeStyle[section.key].font_size"
              :data-testid="section.fontSizeTestId"
              type="range"
              :min="section.minFontSize"
              :max="section.maxFontSize"
              class="w-full accent-[var(--accent)]"
            />
          </label>

          <label class="flex items-center justify-between gap-2 text-xs text-ink-secondary">
            <span>{{ t('styleExport.primaryColor') }}</span>
            <input
              v-model="activeStyle[section.key].primary_color"
              type="color"
              class="h-7 w-10 rounded-[8px] border border-hairline bg-input-bg p-0.5 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            />
          </label>

          <label class="flex items-center justify-between gap-2 text-xs text-ink-secondary">
            <span>{{ t('styleExport.outlineColor') }}</span>
            <input
              v-model="activeStyle[section.key].outline_color"
              type="color"
              class="h-7 w-10 rounded-[8px] border border-hairline bg-input-bg p-0.5 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            />
          </label>

          <label class="block space-y-1">
            <div class="flex items-center justify-between text-xs">
              <span class="font-medium text-ink-secondary">{{ t('styleExport.outlineWidth') }}</span>
              <span class="tabular-nums text-ink">{{ activeStyle[section.key].outline_width }}</span>
            </div>
            <input
              v-model.number="activeStyle[section.key].outline_width"
              type="range"
              min="0"
              max="6"
              step="0.2"
              class="w-full accent-[var(--accent)]"
            />
          </label>

          <label class="block space-y-1">
            <div class="flex items-center justify-between text-xs">
              <span class="font-medium text-ink-secondary">{{ t('styleExport.shadowDepth') }}</span>
              <span class="tabular-nums text-ink">{{ activeStyle[section.key].shadow_depth }}</span>
            </div>
            <input
              v-model.number="activeStyle[section.key].shadow_depth"
              type="range"
              min="0"
              max="6"
              step="0.5"
              class="w-full accent-[var(--accent)]"
            />
          </label>

          <label class="flex items-center justify-between gap-2 text-xs text-ink-secondary">
            <span>{{ t('styleExport.backgroundColor') }}</span>
            <input
              :value="activeStyle[section.key].background_color || '#000000'"
              type="color"
              class="h-7 w-10 rounded-[8px] border border-hairline bg-input-bg p-0.5 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @input="
                setTrackBgColor(
                  activeStyle[section.key],
                  ($event.target as HTMLInputElement).value,
                )
              "
            />
          </label>

          <label class="block space-y-1">
            <div class="flex items-center justify-between text-xs">
              <span class="font-medium text-ink-secondary">{{ t('styleExport.backgroundOpacity') }}</span>
              <span class="tabular-nums text-ink">
                {{ Math.round(activeStyle[section.key].background_opacity * 100) }}%
              </span>
            </div>
            <input
              v-model.number="activeStyle[section.key].background_opacity"
              type="range"
              min="0"
              max="1"
              step="0.05"
              class="w-full accent-[var(--accent)]"
              @input="onTrackBgOpacityInput(activeStyle[section.key])"
            />
          </label>

          <label class="inline-flex items-center gap-2 text-xs text-ink cursor-pointer">
            <input
              v-model="activeStyle[section.key].bold"
              type="checkbox"
              class="rounded accent-[var(--accent)]"
            />
            <span>{{ t('styleExport.bold') }}</span>
          </label>

          <label class="inline-flex items-center gap-2 text-xs text-ink cursor-pointer">
            <input
              v-model="activeStyle[section.key].italic"
              type="checkbox"
              class="rounded accent-[var(--accent)]"
            />
            <span>{{ t('styleExport.italic') }}</span>
          </label>
        </div>
      </section>
    </div>
  </div>
</template>
