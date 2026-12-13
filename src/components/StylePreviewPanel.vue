<script setup lang="ts">
import { computed, nextTick, onActivated, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import {
  BookmarkPlus,
  ChevronDown,
  Download,
  Image as ImageIcon,
  Layers,
  RefreshCw,
  Search,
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
import ResizableRightDock from '@/components/ResizableRightDock.vue';
import SubtitleTimelineNavigator from '@/components/SubtitleTimelineNavigator.vue';
import ToastBanner from '@/components/ToastBanner.vue';
import { useEscapeToClose } from '@/composables/useEscapeToClose';
import { useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import { useTaskStore } from '@/stores/useTaskStore';
import { formatCueTimestamp, formatEncoderLabel } from '@/utils/format';
import { formatTimelineHms } from '@/utils/timeline';
import { cloneData, generateClientId } from '@/utils/workflow';

const DEFAULT_PREVIEW_SCALE = 0.48;
const MIN_PREVIEW_SCALE = 0.25;
const DEFAULT_VIDEO_WIDTH = 1920;
const DEFAULT_VIDEO_HEIGHT = 1080;
const FRAME_SCRUB_DEBOUNCE_MS = 180;
const CUE_PICKER_PAGE_SIZE = 100;

type ExportFormatId = 'srt' | 'ass' | 'soft_sub_mkv' | 'soft_sub_mp4' | 'hard_sub_mp4';
type TrackMode = 'both' | 'primary' | 'secondary';

const EXPORT_FORMATS: ExportFormatId[] = [
  'srt',
  'ass',
  'soft_sub_mkv',
  'soft_sub_mp4',
  'hard_sub_mp4',
];

const EXPORT_FORMAT_TEST_IDS: Record<ExportFormatId, string> = {
  srt: 'export-format-srt',
  ass: 'export-format-ass',
  soft_sub_mkv: 'export-format-soft-mkv',
  soft_sub_mp4: 'export-format-soft-mp4',
  hard_sub_mp4: 'export-format-hard-mp4',
};

const props = withDefaults(
  defineProps<{
    task?: TaskRecord | null;
    cues?: SubtitleCue[];
    /** Single entry point for collapse lives in the view header; defaults to open. */
    dockOpen?: boolean;
  }>(),
  {
    task: undefined,
    cues: undefined,
    dockOpen: true,
  },
);

const emit = defineEmits<{
  (e: 'update:dockOpen', open: boolean): void;
}>();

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

const cuePickerOpen = ref(false);
const cueSearchQuery = ref('');
const cuePickerLimit = ref(CUE_PICKER_PAGE_SIZE);
const highlightedPickerIndex = ref(0);
const cuePickerRef = ref<HTMLElement | null>(null);
const cueSearchInputRef = ref<HTMLInputElement | null>(null);

const exporting = ref(false);
const exportedNotice = ref<string | null>(null);
const selectedFormat = ref<ExportFormatId>('ass');
const trackMode = ref<TrackMode>('both');

const previewStageRef = ref<HTMLElement | null>(null);
const stageWidth = ref<number>(0);
const stageHeight = ref<number>(0);
let stageResizeObserver: ResizeObserver | null = null;

function updateStageMetrics(el: HTMLElement | null): void {
  if (!el) {
    stageWidth.value = 0;
    stageHeight.value = 0;
    return;
  }
  const rect = el.getBoundingClientRect?.();
  const rectWidth = rect?.width ?? 0;
  const rectHeight = rect?.height ?? 0;
  const boxWidth = rectWidth > 0 ? rectWidth : el.clientWidth || 0;
  const boxHeight = rectHeight > 0 ? rectHeight : el.clientHeight || 0;
  // `ResizeObserver` reports the *content* box, so subtract padding here as well; otherwise
  // the first paint (which uses getBoundingClientRect) would be larger than the callback value
  // and the frame would visibly jump once the observer fires.
  let padX = 0;
  let padY = 0;
  if (typeof window !== 'undefined' && typeof window.getComputedStyle === 'function') {
    const style = window.getComputedStyle(el);
    padX =
      (Number.parseFloat(style.paddingLeft) || 0) + (Number.parseFloat(style.paddingRight) || 0);
    padY =
      (Number.parseFloat(style.paddingTop) || 0) + (Number.parseFloat(style.paddingBottom) || 0);
  }
  const measuredWidth = boxWidth - padX;
  const measuredHeight = boxHeight - padY;
  stageWidth.value = Number.isFinite(measuredWidth) && measuredWidth > 0 ? measuredWidth : 0;
  stageHeight.value = Number.isFinite(measuredHeight) && measuredHeight > 0 ? measuredHeight : 0;
}

watch(
  previewStageRef,
  (el, _prev, onCleanup) => {
    if (stageResizeObserver) {
      stageResizeObserver.disconnect();
      stageResizeObserver = null;
    }
    updateStageMetrics(el);
    if (!el || typeof ResizeObserver === 'undefined') {
      return;
    }
    const observer = new ResizeObserver((entries) => {
      const contentRect = entries[0]?.contentRect;
      const entryWidth = contentRect?.width;
      const entryHeight = contentRect?.height;
      if (typeof entryWidth === 'number' && Number.isFinite(entryWidth) && entryWidth > 0) {
        stageWidth.value = entryWidth;
      } else {
        stageWidth.value = 0;
      }
      if (typeof entryHeight === 'number' && Number.isFinite(entryHeight) && entryHeight > 0) {
        stageHeight.value = entryHeight;
      } else {
        stageHeight.value = 0;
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
  updateStageMetrics(previewStageRef.value);
});

onBeforeUnmount(() => {
  stageResizeObserver?.disconnect();
  stageResizeObserver = null;
  cancelPendingFrameDebounce();
  ++frameLoadSeq;
  ++preciseLoadSeq;
  if (typeof document !== 'undefined') {
    document.removeEventListener('pointerdown', onDocumentPointerDown);
  }
  teardownPreviousFrame();
});

/** Real source resolution with width-only / height-only fallbacks and a safe default. */
const sourceDimensions = computed<{ width: number; height: number }>(() => {
  const probe = effectiveTask.value?.media_probe;
  let width = probe?.width ?? 0;
  let height = probe?.height ?? 0;
  if (!Number.isFinite(width) || width <= 0) {
    width = 0;
  }
  if (!Number.isFinite(height) || height <= 0) {
    height = 0;
  }
  if (width > 0 && height > 0) {
    return { width: Math.max(1, Math.round(width)), height: Math.max(1, Math.round(height)) };
  }
  if (width > 0) {
    return { width: Math.round(width), height: Math.max(1, Math.round((width * 9) / 16)) };
  }
  if (height > 0) {
    return { width: Math.max(1, Math.round((height * 16) / 9)), height: Math.round(height) };
  }
  return { width: DEFAULT_VIDEO_WIDTH, height: DEFAULT_VIDEO_HEIGHT };
});

function greatestCommonDivisor(a: number, b: number): number {
  let x = Math.abs(Math.round(a));
  let y = Math.abs(Math.round(b));
  while (y > 0) {
    const rest = x % y;
    x = y;
    y = rest;
  }
  return x > 0 ? x : 1;
}

const sourceRatioLabel = computed(() => {
  const { width, height } = sourceDimensions.value;
  const divisor = greatestCommonDivisor(width, height);
  return `${Math.round(width / divisor)}:${Math.round(height / divisor)}`;
});

/** `min(availW / W, availH / H)`; 0 signals "not measurable yet". */
const measuredFitScale = computed<number>(() => {
  const { width: sourceWidth, height: sourceHeight } = sourceDimensions.value;
  const candidates: number[] = [];
  if (stageWidth.value > 0) {
    candidates.push(stageWidth.value / sourceWidth);
  }
  if (stageHeight.value > 0) {
    candidates.push(stageHeight.value / sourceHeight);
  }
  const usable = candidates.filter((value) => Number.isFinite(value) && value > 0);
  if (usable.length === 0) {
    return 0;
  }
  return Math.min(...usable);
});

/**
 * Text/margin scale for the live overlay, derived from the rendered frame height ratio
 * (`frameH / H`) with a `0.48` fallback and a hard `0.25` floor so nothing becomes `NaN`.
 */
const previewScale = computed<number>(() => {
  const fit = measuredFitScale.value;
  if (!Number.isFinite(fit) || fit <= 0) {
    return DEFAULT_PREVIEW_SCALE;
  }
  return Math.max(MIN_PREVIEW_SCALE, fit);
});

/** Equal-ratio canvas sized from the real source resolution. */
const canvasSize = computed<{ width: number; height: number }>(() => {
  const fit = measuredFitScale.value;
  const scale = Number.isFinite(fit) && fit > 0 ? fit : DEFAULT_PREVIEW_SCALE;
  const { width: sourceWidth, height: sourceHeight } = sourceDimensions.value;
  return {
    width: Math.max(1, Math.round(sourceWidth * scale)),
    height: Math.max(1, Math.round(sourceHeight * scale)),
  };
});

const canvasStyle = computed<Record<string, string>>(() => ({
  width: `${canvasSize.value.width}px`,
  height: `${canvasSize.value.height}px`,
}));

let frameLoadSeq = 0;
let preciseLoadSeq = 0;
let frameDebounceTimer: ReturnType<typeof setTimeout> | null = null;
let nextCueFrameMode: 'immediate' | 'debounce' | 'skip' = 'immediate';
let initializedTaskId: string | null = null;

function cancelPendingFrameDebounce(): void {
  if (frameDebounceTimer !== null) {
    clearTimeout(frameDebounceTimer);
    frameDebounceTimer = null;
  }
}

function scheduleDebouncedFrameLoad(): void {
  cancelPendingFrameDebounce();
  frameDebounceTimer = setTimeout(() => {
    frameDebounceTimer = null;
    void loadRawFrame();
  }, FRAME_SCRUB_DEBOUNCE_MS);
}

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

const filteredPickerCues = computed<SubtitleCue[]>(() => {
  const cues = effectiveCues.value;
  const q = cueSearchQuery.value.trim().toLowerCase();
  if (!q) {
    return cues;
  }
  return cues.filter((cue) => {
    if (`#${cue.id}`.includes(q) || String(cue.id) === q) {
      return true;
    }
    if (
      formatCueTimestamp(cue.start_ms).toLowerCase().includes(q) ||
      formatTimelineHms(cue.start_ms).toLowerCase().includes(q)
    ) {
      return true;
    }
    if (cue.source_text.toLowerCase().includes(q)) {
      return true;
    }
    return (cue.target_text ?? '').toLowerCase().includes(q);
  });
});

const visiblePickerCues = computed<SubtitleCue[]>(() =>
  filteredPickerCues.value.slice(0, cuePickerLimit.value),
);

const hasMorePickerCues = computed(
  () => visiblePickerCues.value.length < filteredPickerCues.value.length,
);

const remainingPickerCues = computed(() =>
  Math.max(0, filteredPickerCues.value.length - visiblePickerCues.value.length),
);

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

const selectedCueTimecode = computed(() => {
  const cue = selectedCue.value;
  if (!cue) {
    return '';
  }
  return `${formatCueTimestamp(cue.start_ms)} → ${formatCueTimestamp(cue.end_ms)}`;
});

const selectedCuePickerLabel = computed(() => {
  const cue = selectedCue.value;
  if (!cue) {
    return t('styleExport.noPreviewCue');
  }
  const snippet = (cue.target_text?.trim() || cue.source_text.trim()).replace(/\s+/g, ' ');
  return `#${cue.id} · ${formatCueTimestamp(cue.start_ms)} · ${snippet}`;
});

const selectedCueIndex = computed(() => {
  const cues = effectiveCues.value;
  if (!cues.length) {
    return -1;
  }
  const index = cues.findIndex((cue) => cue.id === selectedCueId.value);
  return index >= 0 ? index : 0;
});

function closeCuePicker(): void {
  cuePickerOpen.value = false;
}

function toggleCuePicker(): void {
  if (cuePickerOpen.value) {
    closeCuePicker();
    return;
  }
  cueSearchQuery.value = '';
  cuePickerLimit.value = CUE_PICKER_PAGE_SIZE;
  cuePickerOpen.value = true;
  const idx = filteredPickerCues.value.findIndex((cue) => cue.id === selectedCueId.value);
  if (idx >= CUE_PICKER_PAGE_SIZE) {
    cuePickerLimit.value = Math.ceil((idx + 1) / CUE_PICKER_PAGE_SIZE) * CUE_PICKER_PAGE_SIZE;
  }
  highlightedPickerIndex.value = idx >= 0 ? idx : 0;
  void nextTick(() => {
    cueSearchInputRef.value?.focus();
  });
}

function selectCueFromPicker(cueId: number): void {
  closeCuePicker();
  cancelPendingFrameDebounce();
  if (selectedCueId.value === cueId) {
    void loadRawFrame();
    return;
  }
  nextCueFrameMode = 'immediate';
  selectedCueId.value = cueId;
}

function loadMorePickerCues(): void {
  cuePickerLimit.value += CUE_PICKER_PAGE_SIZE;
}

function onPickerListScroll(event: Event): void {
  const el = event.target as HTMLElement | null;
  if (!el || !hasMorePickerCues.value) {
    return;
  }
  if (el.scrollTop + el.clientHeight >= el.scrollHeight - 40) {
    loadMorePickerCues();
  }
}

/** Keeps the keyboard-highlighted cue option visible without scrolling the whole panel (P2-9). */
function scrollHighlightedPickerIntoView(): void {
  const list = visiblePickerCues.value;
  const targetCue = list[highlightedPickerIndex.value];
  if (!targetCue) {
    return;
  }
  void nextTick(() => {
    cuePickerRef.value
      ?.querySelector<HTMLElement>(`[data-testid="preview-cue-option-${targetCue.id}"]`)
      ?.scrollIntoView?.({ block: 'nearest' });
  });
}

function onPickerSearchKeydown(event: KeyboardEvent): void {
  if (event.key === 'Escape') {
    event.preventDefault();
    closeCuePicker();
    return;
  }
  const list = visiblePickerCues.value;
  if (list.length === 0) {
    return;
  }
  if (event.key === 'ArrowDown') {
    event.preventDefault();
    highlightedPickerIndex.value = Math.min(list.length - 1, highlightedPickerIndex.value + 1);
    scrollHighlightedPickerIntoView();
    return;
  }
  if (event.key === 'ArrowUp') {
    event.preventDefault();
    highlightedPickerIndex.value = Math.max(0, highlightedPickerIndex.value - 1);
    scrollHighlightedPickerIntoView();
    return;
  }
  if (event.key === 'Enter') {
    event.preventDefault();
    const chosen = list[highlightedPickerIndex.value] ?? list[0];
    if (chosen) {
      selectCueFromPicker(chosen.id);
    }
  }
}

function onDocumentPointerDown(event: PointerEvent): void {
  if (!cuePickerOpen.value) {
    return;
  }
  const root = cuePickerRef.value;
  if (root && !root.contains(event.target as Node)) {
    closeCuePicker();
  }
}

useEscapeToClose(
  () => cuePickerOpen.value,
  () => {
    closeCuePicker();
  },
);

watch(cuePickerOpen, (open) => {
  if (typeof document === 'undefined') {
    return;
  }
  if (open) {
    document.addEventListener('pointerdown', onDocumentPointerDown);
  } else {
    document.removeEventListener('pointerdown', onDocumentPointerDown);
  }
});

watch(cueSearchQuery, () => {
  cuePickerLimit.value = CUE_PICKER_PAGE_SIZE;
  highlightedPickerIndex.value = 0;
});

function stepCue(delta: number): void {
  const cues = effectiveCues.value;
  if (!cues.length) {
    return;
  }
  const current = selectedCueIndex.value < 0 ? 0 : selectedCueIndex.value;
  const nextIndex = Math.min(cues.length - 1, Math.max(0, current + delta));
  const nextCue = cues[nextIndex];
  if (nextCue && nextCue.id !== selectedCueId.value) {
    nextCueFrameMode = 'debounce';
    selectedCueId.value = nextCue.id;
  }
}

function handleTimelineJump(payload: {
  index: number;
  cue: SubtitleCue;
  ms: number;
  commit: boolean;
}): void {
  ++preciseLoadSeq;
  precisePreviewUrl.value = null;
  renderingPrecise.value = false;

  if (!payload.commit) {
    cancelPendingFrameDebounce();
    ++frameLoadSeq;
    if (selectedCueId.value !== payload.cue.id) {
      nextCueFrameMode = 'skip';
      selectedCueId.value = payload.cue.id;
    }
    return;
  }

  if (selectedCueId.value === payload.cue.id) {
    scheduleDebouncedFrameLoad();
    return;
  }
  nextCueFrameMode = 'debounce';
  selectedCueId.value = payload.cue.id;
}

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

/** Precise libass frames still allow a press-and-hold peek at the live CSS layer. */
const holdCompareLive = ref(false);
const preciseFrameActive = computed(() => Boolean(precisePreviewUrl.value));

/**
 * Outgoing frame keeps painting on top for exactly one fade so the opaque swap never
 * exposes the dark canvas. `previousFrameFading` only flips after a paint, otherwise the
 * browser would collapse `opacity-100 -> opacity-0` into a single style and skip the fade.
 */
const previousFrameUrl = ref<string | null>(null);
const previousFrameFading = ref(false);
/** Fade length doubles as the teardown delay: precise libass frames settle slower. */
const previousFrameFadeMs = computed(() => (preciseFrameActive.value ? 200 : 160));
let previousFrameTimer: ReturnType<typeof setTimeout> | null = null;
let previousFrameRaf: number | null = null;

function teardownPreviousFrame(): void {
  if (previousFrameTimer !== null) {
    clearTimeout(previousFrameTimer);
    previousFrameTimer = null;
  }
  if (previousFrameRaf !== null) {
    cancelAnimationFrame(previousFrameRaf);
    previousFrameRaf = null;
  }
}

watch(displayedFrameUrl, (next, prev) => {
  if (!next || !prev || next === prev) {
    return;
  }
  teardownPreviousFrame();
  previousFrameUrl.value = prev;
  previousFrameFading.value = false;
  const fade = previousFrameFadeMs.value;
  // The fade only starts on the next paint, so the teardown timer starts there too —
  // anchoring it to the swap would remove the layer ~1 frame before it is finished.
  previousFrameRaf = requestAnimationFrame(() => {
    previousFrameRaf = null;
    previousFrameFading.value = true;
    previousFrameTimer = setTimeout(() => {
      previousFrameTimer = null;
      previousFrameUrl.value = null;
      previousFrameFading.value = false;
    }, fade);
  });
});

const showLiveOverlay = computed(
  () => (!precisePreviewUrl.value || holdCompareLive.value) && selectedCue.value !== null,
);

async function loadRawFrame(): Promise<void> {
  cancelPendingFrameDebounce();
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
      cuePickerOpen.value = false;
      nextCueFrameMode = 'immediate';
    }
    const mode = nextCueFrameMode;
    nextCueFrameMode = 'immediate';
    if (mode === 'skip') {
      return;
    }
    if (mode === 'debounce') {
      scheduleDebouncedFrameLoad();
      return;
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

/** Selecting a peer card only changes the desired format; the CTA runs the same handler. */
function runSelectedExport(): void {
  const format = selectedFormat.value;
  if (format === 'srt' || format === 'ass') {
    void exportSubtitleFile(format);
    return;
  }
  void queueVideoSynthesis(format);
}

function onDockResize(width: number): void {
  if (!Number.isFinite(width) || width <= 0) {
    return;
  }
  // Dock resize/open-close changes the middle column; re-measure right after layout settles.
  void nextTick(() => updateStageMetrics(previewStageRef.value));
}

const selectedFormatMeta = computed(() => ({
  pill: t(`styleExport.formats.${selectedFormat.value}.pill`),
  desc: t(`styleExport.formats.${selectedFormat.value}.desc`),
  cta: t(`styleExport.formats.${selectedFormat.value}.cta`),
}));

function formatTitle(format: ExportFormatId): string {
  return t(`styleExport.formats.${format}.title`);
}

function formatSub(format: ExportFormatId): string {
  return t(`styleExport.formats.${format}.sub`);
}

function formatPill(format: ExportFormatId): string {
  return t(`styleExport.formats.${format}.pill`);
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
    style.padding = `${Math.max(1, Math.round(2 * scaleFactor))}px ${Math.max(
      4,
      Math.round(10 * scaleFactor),
    )}px`;
    style.borderRadius = `${Math.max(2, Math.round(4 * scaleFactor))}px`;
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
  const horizontalInset = `${Math.max(8, Math.round(canvasSize.value.width * 0.04))}px`;
  return {
    paddingTop: align >= 7 ? marginScaled : '10px',
    paddingBottom: align <= 3 ? marginScaled : '10px',
    paddingLeft: horizontalInset,
    paddingRight: horizontalInset,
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

const bilingualOptions: Array<{ value: BilingualOrder; labelKey: string }> = [
  { value: 'target_top', labelKey: 'styleExport.orderOptions.target_top' },
  { value: 'source_top', labelKey: 'styleExport.orderOptions.source_top' },
  { value: 'target_only', labelKey: 'styleExport.orderOptions.target_only' },
  { value: 'source_only', labelKey: 'styleExport.orderOptions.source_only' },
];

const trackModeOptions: Array<{ value: TrackMode; labelKey: string }> = [
  { value: 'both', labelKey: 'styleExport.trackMode.both' },
  { value: 'primary', labelKey: 'styleExport.trackMode.primary' },
  { value: 'secondary', labelKey: 'styleExport.trackMode.secondary' },
];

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

function isTrackSectionVisible(key: 'primary' | 'secondary'): boolean {
  return trackMode.value === 'both' || trackMode.value === key;
}

function presetMiniLineStyle(track: TrackStyle): Record<string, string> {
  const style: Record<string, string> = {
    color: track.primary_color,
    fontWeight: track.bold ? '700' : '400',
    fontStyle: track.italic ? 'italic' : 'normal',
    textShadow:
      track.outline_width > 0
        ? `-1px -1px 0 ${track.outline_color}, 1px 1px 0 ${track.outline_color}`
        : 'none',
  };
  if (track.background_opacity > 0) {
    style.backgroundColor = hexToRgba(
      track.background_color || '#000000',
      Math.max(0.45, track.background_opacity),
    );
  }
  return style;
}

function presetPreviewLines(tpl: SubtitleStyleTemplate): {
  topText: string | null;
  topStyle: Record<string, string>;
  bottomText: string | null;
  bottomStyle: Record<string, string>;
} {
  const primaryText = t('styleExport.presetPreviewPrimary');
  const secondaryText = t('styleExport.presetPreviewSecondary');
  const primaryStyle = presetMiniLineStyle(tpl.primary);
  const secondaryStyle = presetMiniLineStyle(tpl.secondary);

  if (tpl.bilingual_order === 'target_only') {
    return { topText: primaryText, topStyle: primaryStyle, bottomText: null, bottomStyle: {} };
  }
  if (tpl.bilingual_order === 'source_only') {
    return { topText: secondaryText, topStyle: secondaryStyle, bottomText: null, bottomStyle: {} };
  }
  if (tpl.bilingual_order === 'source_top') {
    return {
      topText: secondaryText,
      topStyle: secondaryStyle,
      bottomText: primaryText,
      bottomStyle: primaryStyle,
    };
  }
  return {
    topText: primaryText,
    topStyle: primaryStyle,
    bottomText: secondaryText,
    bottomStyle: secondaryStyle,
  };
}

const presetCards = computed(() =>
  configStore.styleTemplates.map((tpl) => ({
    tpl,
    label: translateBuiltinName(tpl.i18n_key, tpl.name),
    preview: presetPreviewLines(tpl),
  })),
);
</script>

<template>
  <div v-if="effectiveTask" class="flex-1 min-h-0 flex flex-col overflow-hidden">
    <div class="flex flex-1 min-h-0 overflow-hidden">
      <!-- Middle column: darkroom preview stage + 5 peer export cards -->
      <div class="flex-1 min-w-0 flex flex-col overflow-hidden">
        <div class="stage-inner h-full py-4 flex flex-col gap-4 overflow-hidden">
          <!-- Unit card 1: real source-ratio darkroom preview -->
          <section
            class="clarity-card flex-1 min-h-0 p-4 flex flex-col gap-2 overflow-hidden"
          >
            <div class="flex items-center justify-between gap-2 flex-wrap shrink-0">
              <div class="flex items-center gap-2 min-w-0 flex-wrap">
                <ImageIcon class="w-4 h-4 text-ink-secondary shrink-0" />
                <h2 class="text-sm font-semibold text-ink">{{ t('styleExport.previewTitle') }}</h2>
                <span
                  class="text-xs px-2 py-0.5 rounded-full whitespace-nowrap"
                  :class="
                    precisePreviewUrl
                      ? 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300'
                      : 'bg-accent-soft text-accent-text'
                  "
                >
                  {{
                    precisePreviewUrl
                      ? t('styleExport.precisePreviewActive')
                      : t('styleExport.liveSyncBadge')
                  }}
                </span>
                <span
                  class="text-xs px-2 py-0.5 rounded-full bg-surface-muted border border-hairline text-ink-secondary tabular-nums whitespace-nowrap"
                >
                  {{
                    t('styleExport.originalRatioBadge', {
                      ratio: sourceRatioLabel,
                      width: sourceDimensions.width,
                      height: sourceDimensions.height,
                    })
                  }}
                </span>
              </div>

              <div class="flex items-center gap-2 flex-wrap justify-end">
                <button
                  type="button"
                  data-testid="extract-frame-btn"
                  :disabled="loadingFrame"
                  :aria-label="t('styleExport.extractFrame')"
                  :title="t('styleExport.extractFrame')"
                  class="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="loadRawFrame"
                >
                  <RefreshCw class="w-3.5 h-3.5" :class="loadingFrame ? 'animate-spin' : ''" />
                  <span class="hidden xl:inline">{{ t('styleExport.extractFrame') }}</span>
                </button>

                <button
                  type="button"
                  data-testid="precise-preview-btn"
                  :disabled="renderingPrecise"
                  :aria-label="t('styleExport.precisePreview')"
                  class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="triggerPrecisePreview"
                >
                  <Sparkles class="w-3.5 h-3.5" />
                  <span class="hidden xl:inline">
                    {{
                      renderingPrecise
                        ? t('styleExport.precisePreviewLoading')
                        : t('styleExport.precisePreview')
                    }}
                  </span>
                </button>

                <button
                  v-if="preciseFrameActive"
                  type="button"
                  data-testid="hold-compare-live-btn"
                  :aria-pressed="holdCompareLive"
                  :aria-label="t('styleExport.holdToCompareLive')"
                  :title="t('styleExport.holdToCompareLive')"
                  class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-[10px] border text-xs font-medium interactive-press-sm focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  :class="
                    holdCompareLive
                      ? 'border-accent bg-active-bg text-active-fg'
                      : 'border-hairline bg-surface-muted text-ink hover:border-hairline-strong hover:bg-hover-bg'
                  "
                  @pointerdown="holdCompareLive = true"
                  @pointerup="holdCompareLive = false"
                  @pointerleave="holdCompareLive = false"
                  @pointercancel="holdCompareLive = false"
                  @keydown.enter.prevent="holdCompareLive = true"
                  @keydown.space.prevent="holdCompareLive = true"
                  @keyup.enter="holdCompareLive = false"
                  @keyup.space="holdCompareLive = false"
                  @blur="holdCompareLive = false"
                >
                  <Layers class="w-3.5 h-3.5" />
                  <span class="hidden xl:inline">{{ t('styleExport.holdToCompareLive') }}</span>
                </button>
              </div>
            </div>

            <!-- Searchable full-cue combobox + timecode + timeline scrubber -->
            <div class="space-y-1 shrink-0">
              <div class="flex items-center justify-between gap-2 flex-wrap">
                <div
                  v-if="effectiveCues.length > 0"
                  ref="cuePickerRef"
                  class="relative min-w-0 flex-1 sm:max-w-[360px]"
                >
                  <button
                    type="button"
                    data-testid="preview-cue-picker"
                    role="combobox"
                    aria-haspopup="listbox"
                    :aria-expanded="cuePickerOpen"
                    :aria-controls="cuePickerOpen ? 'preview-cue-listbox' : undefined"
                    :aria-label="t('styleExport.previewCueSelect')"
                    class="w-full min-w-0 h-8 rounded-[10px] border border-hairline bg-input-bg px-2.5 flex items-center justify-between gap-2 text-xs text-ink hover:border-hairline-strong focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                    @click="toggleCuePicker"
                  >
                    <span class="truncate text-left min-w-0 flex-1">{{ selectedCuePickerLabel }}</span>
                    <ChevronDown
                      class="w-3.5 h-3.5 text-ink-muted shrink-0 transition-transform duration-fast ease-out-expo"
                      :class="cuePickerOpen ? 'rotate-180' : ''"
                    />
                  </button>

                  <div
                    v-if="cuePickerOpen"
                    data-testid="preview-cue-popover"
                    class="absolute left-0 top-full mt-1 z-40 w-full min-w-[240px] max-w-[380px] rounded-[12px] border border-hairline bg-surface shadow-clarity p-2 space-y-1.5"
                  >
                    <div class="relative">
                      <Search class="w-3.5 h-3.5 text-ink-muted absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
                      <input
                        ref="cueSearchInputRef"
                        v-model="cueSearchQuery"
                        data-testid="preview-cue-search"
                        type="search"
                        :aria-label="t('styleExport.searchCuePlaceholder')"
                        :placeholder="t('styleExport.searchCuePlaceholder')"
                        class="w-full pl-8 pr-2.5 py-1.5 rounded-[8px] border border-hairline bg-input-bg text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                        @keydown="onPickerSearchKeydown"
                      />
                    </div>

                    <div class="flex items-center justify-between px-1 text-xs text-ink-muted tabular-nums">
                      <span>
                        {{
                          t('styleExport.cuePickerCount', {
                            shown: visiblePickerCues.length,
                            total: filteredPickerCues.length,
                          })
                        }}
                      </span>
                    </div>

                    <div
                      id="preview-cue-listbox"
                      role="listbox"
                      :aria-label="t('styleExport.previewCueSelect')"
                      class="max-h-56 overflow-y-auto thin-scroll space-y-0.5"
                      @scroll="onPickerListScroll"
                    >
                      <button
                        v-for="(cue, idx) in visiblePickerCues"
                        :key="cue.id"
                        type="button"
                        role="option"
                        :aria-selected="cue.id === selectedCueId"
                        :data-testid="`preview-cue-option-${cue.id}`"
                        class="w-full px-2 py-1.5 rounded-[8px] text-left text-xs flex items-center gap-2 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                        :class="
                          cue.id === selectedCueId
                            ? 'bg-active-bg text-active-fg font-semibold'
                            : idx === highlightedPickerIndex
                              ? 'bg-hover-bg text-ink'
                              : 'text-ink hover:bg-hover-bg'
                        "
                        @click="selectCueFromPicker(cue.id)"
                      >
                        <span class="font-mono tabular-nums text-ink-muted shrink-0">#{{ cue.id }}</span>
                        <span class="font-mono tabular-nums text-ink-muted shrink-0">
                          {{ formatTimelineHms(cue.start_ms) }}
                        </span>
                        <span class="truncate min-w-0 flex-1">
                          {{ cue.target_text || cue.source_text }}
                        </span>
                      </button>

                      <p
                        v-if="visiblePickerCues.length === 0"
                        class="px-2 py-3 text-center text-xs text-ink-muted"
                      >
                        {{ t('styleExport.cuePickerEmpty') }}
                      </p>

                      <button
                        v-if="hasMorePickerCues"
                        type="button"
                        data-testid="preview-cue-load-more"
                        class="w-full px-2 py-1.5 rounded-[8px] border border-hairline bg-surface-muted text-xs text-ink-secondary hover:text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                        @click="loadMorePickerCues"
                      >
                        {{ t('styleExport.cuePickerLoadMore', { remaining: remainingPickerCues }) }}
                      </button>
                    </div>
                  </div>
                </div>
                <p v-else class="text-xs text-ink-muted">{{ t('styleExport.noPreviewCue') }}</p>

                <span
                  v-if="selectedCueTimecode"
                  class="text-xs font-mono tabular-nums text-ink-muted whitespace-nowrap"
                >
                  {{ selectedCueTimecode }}
                </span>
              </div>

              <SubtitleTimelineNavigator
                v-if="effectiveCues.length > 0"
                variant="compact"
                :cues="effectiveCues"
                :total-duration-ms="effectiveTask.media_probe?.duration_ms ?? null"
                :current-cue-id="selectedCueId"
                :show-step-buttons="true"
                :show-jump-input="false"
                prev-button-test-id="preview-prev-cue-btn"
                next-button-test-id="preview-next-cue-btn"
                @jump="handleTimelineJump"
                @step="stepCue"
              />
            </div>

            <!-- Darkroom viewport: canvas is sized from the real source ratio -->
            <div
              ref="previewStageRef"
              data-testid="style-preview-stage"
              class="flex-1 min-h-[96px] flex items-center justify-center rounded-[12px] bg-surface-muted border border-border-soft p-3 overflow-hidden relative"
            >
              <div
                class="relative overflow-hidden rounded-lg bg-[#0f172a] border border-black/20 shadow-md shrink-0 select-none"
                :style="canvasStyle"
              >
                <!-- Outgoing frame sits ABOVE the incoming one and fades out: an opaque swap flashes black. -->
                <img
                  v-if="previousFrameUrl"
                  :src="previousFrameUrl"
                  alt=""
                  aria-hidden="true"
                  class="absolute inset-0 z-[1] h-full w-full object-cover pointer-events-none transition-opacity ease-out-expo"
                  :class="previousFrameFading ? 'opacity-0' : 'opacity-100'"
                  :style="{ transitionDuration: `${previousFrameFadeMs}ms` }"
                />
                <img
                  v-if="displayedFrameUrl"
                  data-testid="preview-frame-img"
                  :src="displayedFrameUrl"
                  alt="Video Frame Preview"
                  class="absolute inset-0 w-full h-full object-cover"
                />

                <div
                  v-if="showLiveOverlay"
                  data-testid="preview-subtitle-overlay"
                  class="absolute inset-0 z-[2] flex flex-col pointer-events-none"
                  :class="overlayAlignClass"
                  :style="overlayContainerStyle"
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
            </div>
          </section>

          <!-- Unit card 2: 5 equal-peer export formats + background jobs -->
          <section class="clarity-card shrink-0 p-4 space-y-2">
            <div class="flex items-center justify-between gap-2 flex-wrap">
              <h3 class="text-sm font-semibold text-ink">{{ t('styleExport.selectFormatTitle') }}</h3>
              <span class="text-xs text-ink-muted">{{ t('styleExport.equalPeerHint') }}</span>
            </div>

            <div
              role="radiogroup"
              :aria-label="t('styleExport.selectFormatTitle')"
              class="grid grid-cols-2 sm:grid-cols-3 xl:grid-cols-5 gap-2"
            >
              <button
                v-for="format in EXPORT_FORMATS"
                :key="format"
                type="button"
                role="radio"
                :aria-checked="selectedFormat === format"
                :data-testid="EXPORT_FORMAT_TEST_IDS[format]"
                class="min-w-0 rounded-[10px] border px-2.5 py-1.5 text-left interactive-press focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                :class="
                  selectedFormat === format
                    ? 'border-accent bg-active-bg text-active-fg'
                    : 'border-hairline bg-surface text-ink hover:bg-hover-bg'
                "
                @click="selectedFormat = format"
              >
                <span class="block truncate text-xs leading-4 font-semibold">{{ formatTitle(format) }}</span>
                <span class="block truncate text-xs leading-4 text-ink-muted">{{ formatSub(format) }}</span>
                <span
                  class="mt-0.5 hidden xl:inline-block max-w-full truncate rounded-full border border-hairline bg-surface-muted px-1.5 py-0 text-xs leading-4 text-ink-secondary"
                >
                  {{ formatPill(format) }}
                </span>
              </button>
            </div>

            <div class="flex items-center justify-between gap-3 pt-1 flex-wrap">
              <div class="flex items-center gap-2 min-w-0">
                <span
                  class="text-xs px-2 py-0.5 rounded-full bg-accent-soft text-accent-text shrink-0 whitespace-nowrap"
                >
                  {{ selectedFormatMeta.pill }}
                </span>
                <span class="text-xs text-ink-muted truncate min-w-0">{{ selectedFormatMeta.desc }}</span>
              </div>

              <button
                type="button"
                data-testid="export-submit-btn"
                :disabled="exporting || effectiveCues.length === 0"
                class="btn-accent inline-flex items-center justify-center gap-1.5 h-[34px] px-4 text-sm font-semibold shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click="runSelectedExport"
              >
                <Download class="w-3.5 h-3.5" />
                <span>{{ selectedFormatMeta.cta }}</span>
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
                    class="h-full w-full bg-[var(--accent)] progress-track-scale"
                    :class="job.progress < 1 ? 'progress-shimmer' : ''"
                    :style="{ transform: `scaleX(${Math.min(1, job.progress)})` }"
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
      </div>

      <!-- Right docked style inspector: header template picker + scrolling 8+8 controls -->
      <ResizableRightDock
        storage-key="dock-width-style"
        :open="dockOpen"
        :default-width="400"
        :min-width="320"
        :resizer-label="t('dock.resizerTitle')"
        @width-change="onDockResize"
      >
        <template #header>
          <!-- Template picker stays pinned above the 8+8 controls so switching templates never
               requires scrolling back up. Two compact rows keep the scroll body tall enough on
               1024x680. -->
          <div class="w-full min-w-0 space-y-2">
            <div class="flex items-center justify-between gap-2 min-w-0">
              <h3 class="text-sm font-semibold text-ink truncate">
                {{ t('dock.toggleStyleParams') }}
              </h3>
              <span
                class="text-xs px-2 py-0.5 rounded-full bg-surface-muted border border-hairline text-ink-secondary whitespace-nowrap"
              >
                {{ t('styleExport.liveSyncBadge') }}
              </span>
            </div>

            <label class="block min-w-0">
              <span class="sr-only">{{ t('styleExport.styleTemplates') }}</span>
              <select
                :value="activeStyle.id"
                data-testid="style-template-select"
                class="w-full min-w-0 h-8 rounded-[10px] border border-hairline bg-input-bg px-2.5 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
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
            </label>

            <div class="flex items-center gap-1.5 min-w-0">
              <label class="flex-1 min-w-0">
                <span class="sr-only">{{ t('styleExport.saveAsTemplate') }}</span>
                <input
                  v-model="newTemplateName"
                  data-testid="style-template-name-input"
                  type="text"
                  :placeholder="t('styleExport.templateNamePlaceholder')"
                  class="w-full min-w-0 h-8 rounded-[10px] border border-hairline bg-input-bg px-2.5 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                />
              </label>
              <button
                type="button"
                data-testid="save-style-template-btn"
                :disabled="!newTemplateName.trim() || savingTemplate"
                class="inline-flex items-center gap-1 h-8 px-2.5 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg disabled:opacity-45 shrink-0 whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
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
        </template>

        <div class="space-y-5">
          <!-- Visual mini-cards for all built-in + custom templates -->
          <div class="space-y-1.5">
            <span class="text-xs font-medium text-ink-secondary">
              {{ t('styleExport.presetCardsTitle') }}
            </span>
            <div
              data-testid="style-preset-grid"
              class="grid grid-cols-2 gap-2"
            >
              <button
                v-for="card in presetCards"
                :key="card.tpl.id"
                type="button"
                :data-testid="`style-preset-card-${card.tpl.id}`"
                :aria-pressed="activeStyle.id === card.tpl.id"
                class="min-w-0 rounded-[10px] border p-1.5 text-left space-y-1 interactive-press-sm focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                :class="
                  activeStyle.id === card.tpl.id
                    ? 'border-accent bg-active-bg text-active-fg'
                    : 'border-hairline bg-surface text-ink hover:bg-hover-bg'
                "
                @click="selectTemplate(card.tpl.id)"
              >
                <span
                  aria-hidden="true"
                  class="h-11 w-full rounded-[7px] bg-[#0f172a] border border-black/25 px-1.5 py-1 flex flex-col items-center justify-end overflow-hidden gap-0.5"
                >
                  <span
                    v-if="card.preview.topText"
                    class="text-xs leading-4 truncate max-w-full px-1 rounded-[4px]"
                    :style="card.preview.topStyle"
                  >
                    {{ card.preview.topText }}
                  </span>
                  <span
                    v-if="card.preview.bottomText"
                    class="text-xs leading-4 truncate max-w-full px-1 rounded-[4px]"
                    :style="card.preview.bottomStyle"
                  >
                    {{ card.preview.bottomText }}
                  </span>
                </span>
                <span class="block w-full truncate text-xs font-medium text-center">
                  {{ card.label }}
                </span>
              </button>
            </div>
          </div>

          <!-- Layout: bilingual order + alignment / margin / line gap -->
          <div class="space-y-3">
            <div class="space-y-1">
              <span class="text-xs font-medium text-ink-secondary">
                {{ t('styleExport.bilingualOrder') }}
              </span>
              <div
                role="group"
                data-testid="style-bilingual-order"
                :aria-label="t('styleExport.bilingualOrder')"
                class="grid grid-cols-2 sm:grid-cols-4 gap-0.5 p-0.5 rounded-[10px] bg-surface-muted border border-hairline"
              >
                <button
                  v-for="option in bilingualOptions"
                  :key="option.value"
                  type="button"
                  :data-testid="`style-bilingual-order-${option.value}`"
                  :aria-pressed="activeStyle.bilingual_order === option.value"
                  class="min-w-0 px-2 py-1 rounded-[8px] text-xs whitespace-nowrap truncate focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  :class="
                    activeStyle.bilingual_order === option.value
                      ? 'bg-surface text-ink shadow-tab'
                      : 'text-ink-muted hover:bg-hover-bg'
                  "
                  @click="activeStyle.bilingual_order = option.value"
                >
                  {{ t(option.labelKey) }}
                </button>
              </div>
            </div>

            <div class="grid grid-cols-12 gap-2.5 items-end">
              <label class="block space-y-1 col-span-5 min-w-0">
                <span class="text-xs font-medium text-ink-secondary">
                  {{ t('styleExport.alignment') }}
                </span>
                <select
                  v-model.number="activeStyle.alignment"
                  data-testid="style-alignment"
                  class="w-full min-w-0 rounded-[10px] border border-hairline bg-input-bg px-2.5 py-1.5 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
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

              <label class="block space-y-1 col-span-4 min-w-0">
                <div class="flex items-center justify-between gap-1 text-xs">
                  <span class="font-medium text-ink-secondary truncate">{{ t('styleExport.marginBottom') }}</span>
                  <span class="tabular-nums text-ink shrink-0">{{ activeStyle.margin_bottom }}px</span>
                </div>
                <input
                  v-model.number="activeStyle.margin_bottom"
                  data-testid="style-margin-bottom"
                  type="range"
                  min="8"
                  max="160"
                  class="w-full range-native"
                />
              </label>

              <label class="block space-y-1 col-span-3 min-w-0">
                <div class="flex items-center justify-between gap-1 text-xs">
                  <span class="font-medium text-ink-secondary truncate">{{ t('styleExport.lineSpacing') }}</span>
                  <span class="tabular-nums text-ink shrink-0">{{ activeStyle.line_spacing }}px</span>
                </div>
                <input
                  v-model.number="activeStyle.line_spacing"
                  data-testid="style-line-spacing"
                  type="range"
                  min="0"
                  max="32"
                  class="w-full range-native"
                />
              </label>
            </div>
          </div>

          <!-- 3-segment track switcher directly above the 8+8 track controls -->
          <div class="pt-4 border-t border-border-soft space-y-4">
            <div
              role="group"
              data-testid="style-track-mode"
              :aria-label="t('styleExport.primaryTrack')"
              class="grid grid-cols-3 gap-0.5 p-0.5 rounded-[10px] bg-surface-muted border border-hairline"
            >
              <button
                v-for="option in trackModeOptions"
                :key="option.value"
                type="button"
                :data-testid="`style-track-mode-${option.value}`"
                :aria-pressed="trackMode === option.value"
                class="min-w-0 px-2 py-1 rounded-[8px] text-xs whitespace-nowrap truncate focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                :class="
                  trackMode === option.value
                    ? 'bg-surface text-ink shadow-tab'
                    : 'text-ink-muted hover:bg-hover-bg'
                "
                @click="trackMode = option.value"
              >
                {{ t(option.labelKey) }}
              </button>
            </div>

            <section
              v-for="section in trackSections"
              v-show="isTrackSectionVisible(section.key)"
              :key="section.key"
              class="space-y-2.5"
              :class="section.key === 'secondary' ? 'pt-4 border-t border-border-soft' : ''"
            >
              <h4 class="text-sm font-semibold text-ink">{{ section.title }}</h4>

              <label class="block space-y-1">
                <span class="text-xs font-medium text-ink-secondary">{{ t('styleExport.fontFamily') }}</span>
                <select
                  v-model="activeStyle[section.key].font_name"
                  :data-testid="section.fontTestId"
                  class="w-full min-w-0 rounded-[10px] border border-hairline bg-input-bg px-2.5 py-1.5 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                >
                  <option v-for="font in fontOptions" :key="font" :value="font">
                    {{ font }}
                  </option>
                </select>
              </label>

              <label class="block space-y-1">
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
                  class="w-full range-native"
                />
              </label>

              <div class="grid grid-cols-2 gap-3 pt-0.5">
                <label class="flex items-center justify-between gap-2 text-xs text-ink-secondary min-w-0">
                  <span class="truncate">{{ t('styleExport.primaryColor') }}</span>
                  <span class="color-box-wrap">
                    <input
                      v-model="activeStyle[section.key].primary_color"
                      :data-testid="`style-${section.key}-color`"
                      type="color"
                      class="focus-visible:outline-none"
                    />
                  </span>
                </label>

                <label class="flex items-center justify-between gap-2 text-xs text-ink-secondary min-w-0">
                  <span class="truncate">{{ t('styleExport.outlineColor') }}</span>
                  <span class="color-box-wrap">
                    <input
                      v-model="activeStyle[section.key].outline_color"
                      :data-testid="`style-${section.key}-outline-color`"
                      type="color"
                      class="focus-visible:outline-none"
                    />
                  </span>
                </label>
              </div>

              <div class="grid grid-cols-2 gap-3">
                <label class="block space-y-1 min-w-0">
                  <div class="flex items-center justify-between text-xs">
                    <span class="font-medium text-ink-secondary truncate">{{ t('styleExport.outlineWidth') }}</span>
                    <span class="tabular-nums text-ink shrink-0">{{ activeStyle[section.key].outline_width }}</span>
                  </div>
                  <input
                    v-model.number="activeStyle[section.key].outline_width"
                    :data-testid="`style-${section.key}-outline-width`"
                    type="range"
                    min="0"
                    max="6"
                    step="0.2"
                    class="w-full range-native"
                  />
                </label>

                <label class="block space-y-1 min-w-0">
                  <div class="flex items-center justify-between text-xs">
                    <span class="font-medium text-ink-secondary truncate">{{ t('styleExport.shadowDepth') }}</span>
                    <span class="tabular-nums text-ink shrink-0">{{ activeStyle[section.key].shadow_depth }}</span>
                  </div>
                  <input
                    v-model.number="activeStyle[section.key].shadow_depth"
                    :data-testid="`style-${section.key}-shadow-depth`"
                    type="range"
                    min="0"
                    max="6"
                    step="0.5"
                    class="w-full range-native"
                  />
                </label>
              </div>

              <div class="grid grid-cols-2 gap-3 items-center">
                <label class="flex items-center justify-between gap-2 text-xs text-ink-secondary min-w-0">
                  <span class="truncate">{{ t('styleExport.backgroundColor') }}</span>
                  <span class="color-box-wrap">
                    <input
                      :value="activeStyle[section.key].background_color || '#000000'"
                      :data-testid="`style-${section.key}-bg-color`"
                      type="color"
                      class="focus-visible:outline-none"
                      @input="
                        setTrackBgColor(
                          activeStyle[section.key],
                          ($event.target as HTMLInputElement).value,
                        )
                      "
                    />
                  </span>
                </label>

                <label class="block space-y-1 min-w-0">
                  <div class="flex items-center justify-between text-xs">
                    <span class="font-medium text-ink-secondary truncate">{{ t('styleExport.backgroundOpacity') }}</span>
                    <span class="tabular-nums text-ink shrink-0">
                      {{ Math.round(activeStyle[section.key].background_opacity * 100) }}%
                    </span>
                  </div>
                  <input
                    v-model.number="activeStyle[section.key].background_opacity"
                    :data-testid="`style-${section.key}-bg-opacity`"
                    type="range"
                    min="0"
                    max="1"
                    step="0.05"
                    class="w-full range-native"
                    @input="onTrackBgOpacityInput(activeStyle[section.key])"
                  />
                </label>
              </div>

              <div class="grid grid-cols-2 gap-3 pt-0.5">
                <label class="flex items-center justify-between gap-2 text-xs text-ink cursor-pointer">
                  <span>{{ t('styleExport.bold') }}</span>
                  <span class="clarity-switch">
                    <input
                      v-model="activeStyle[section.key].bold"
                      :data-testid="`style-${section.key}-bold`"
                      type="checkbox"
                    />
                    <span class="clarity-switch-track" />
                  </span>
                </label>

                <label class="flex items-center justify-between gap-2 text-xs text-ink cursor-pointer">
                  <span>{{ t('styleExport.italic') }}</span>
                  <span class="clarity-switch">
                    <input
                      v-model="activeStyle[section.key].italic"
                      :data-testid="`style-${section.key}-italic`"
                      type="checkbox"
                    />
                    <span class="clarity-switch-track" />
                  </span>
                </label>
              </div>
            </section>
          </div>
        </div>
      </ResizableRightDock>
    </div>
  </div>
</template>
