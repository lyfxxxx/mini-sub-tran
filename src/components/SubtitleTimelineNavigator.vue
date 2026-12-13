<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from 'vue';
import { ChevronLeft, ChevronRight } from 'lucide-vue-next';
import type { SubtitleCue } from '@/bindings';
import { useI18n } from '@/composables/useI18n';
import { hideTooltip, showTooltip, updateTooltip } from '@/composables/useTooltip';
import {
  clusterIssueMarkers,
  computeDensityBuckets,
  effectiveTimelineDurationMs,
  findCueIndexByTimeMs,
  formatTimelineHms,
  parseTimelineJumpQuery,
  type TimelineIssueMarker,
  type TimelineJumpMatch,
} from '@/utils/timeline';

const props = withDefaults(
  defineProps<{
    cues: SubtitleCue[];
    totalDurationMs?: number | null;
    currentCueId: number | null;
    variant?: 'bar' | 'compact';
    issueMarkers?: TimelineIssueMarker[];
    showStepButtons?: boolean;
    showJumpInput?: boolean;
    prevButtonTestId?: string;
    nextButtonTestId?: string;
    disabled?: boolean;
  }>(),
  {
    totalDurationMs: null,
    variant: 'bar',
    issueMarkers: () => [],
    showStepButtons: false,
    showJumpInput: undefined,
    prevButtonTestId: 'timeline-step-prev',
    nextButtonTestId: 'timeline-step-next',
    disabled: false,
  },
);

const emit = defineEmits<{
  (e: 'jump', payload: { index: number; cue: SubtitleCue; ms: number; commit: boolean }): void;
  (e: 'step', delta: -1 | 1): void;
}>();

const { t } = useI18n();

const trackRef = ref<HTMLElement | null>(null);
const jumpQuery = ref('');
const jumpError = ref(false);
const isDragging = ref(false);
let activePointerId: number | null = null;
let lastDragMatch: TimelineJumpMatch | null = null;

const effectiveShowJumpInput = computed(
  () => props.showJumpInput ?? props.variant === 'bar',
);

const durationMs = computed(() =>
  effectiveTimelineDurationMs(props.cues, props.totalDurationMs),
);

const currentCueIndex = computed(() => {
  if (props.cues.length === 0) {
    return -1;
  }
  if (props.currentCueId !== null) {
    const idx = props.cues.findIndex((cue) => cue.id === props.currentCueId);
    if (idx >= 0) {
      return idx;
    }
  }
  return 0;
});

const currentCue = computed<SubtitleCue | null>(() => {
  const idx = currentCueIndex.value;
  return idx >= 0 ? props.cues[idx] : null;
});

const currentMs = computed(() => currentCue.value?.start_ms ?? 0);

const playheadPercent = computed(() => {
  if (props.cues.length === 0) {
    return 0;
  }
  const ratio = currentMs.value / Math.max(1, durationMs.value);
  return Math.max(0, Math.min(100, ratio * 100));
});

const densityBuckets = computed(() =>
  computeDensityBuckets(
    props.cues,
    durationMs.value,
    props.variant === 'compact' ? 48 : 72,
  ),
);

const renderedIssueMarkers = computed(() =>
  clusterIssueMarkers(props.issueMarkers ?? [], durationMs.value, 120),
);

const canStepPrev = computed(() => !props.disabled && currentCueIndex.value > 0);
const canStepNext = computed(
  () => !props.disabled && currentCueIndex.value >= 0 && currentCueIndex.value < props.cues.length - 1,
);

const trackValueText = computed(() => {
  const cue = currentCue.value;
  if (!cue) {
    return '00:00:00';
  }
  return t('timeline.cuePosition', {
    id: cue.id,
    time: formatTimelineHms(cue.start_ms),
  });
});

function cueSnippet(cue: SubtitleCue): string {
  const text = (cue.target_text?.trim() || cue.source_text.trim()).replace(/\s+/g, ' ');
  return text.length > 48 ? `${text.slice(0, 48)}…` : text;
}

function resolveMatchFromClientX(clientX: number): {
  match: TimelineJumpMatch;
  rect: DOMRect;
  clampedX: number;
} | null {
  const track = trackRef.value;
  if (!track || props.cues.length === 0) {
    return null;
  }
  const rect = track.getBoundingClientRect();
  if (!rect || rect.width <= 0 || !Number.isFinite(clientX)) {
    return null;
  }
  const ratio = Math.max(0, Math.min(1, (clientX - rect.left) / rect.width));
  const ms = Math.round(ratio * durationMs.value);
  const index = findCueIndexByTimeMs(props.cues, ms);
  if (index < 0) {
    return null;
  }
  const clampedX = Math.max(rect.left, Math.min(rect.right, clientX));
  return {
    match: { index, cue: props.cues[index], ms },
    rect,
    clampedX,
  };
}

function showTrackTooltip(clientX: number, rect: DOMRect, match: TimelineJumpMatch): void {
  const label = t('timeline.cuePosition', {
    id: match.cue.id,
    time: formatTimelineHms(match.ms),
  });
  updateTooltip(
    { left: clientX, top: rect.top, width: 1, height: rect.height },
    label,
    {
      placement: 'top',
      instant: true,
      detail: cueSnippet(match.cue),
    },
  );
}

function removeWindowDragListeners(): void {
  if (typeof window === 'undefined') {
    return;
  }
  window.removeEventListener('pointermove', onWindowPointerMove);
  window.removeEventListener('pointerup', onWindowPointerUp);
  window.removeEventListener('pointercancel', onWindowPointerCancel);
}

function releaseActivePointer(): void {
  if (activePointerId !== null && trackRef.value && typeof trackRef.value.releasePointerCapture === 'function') {
    try {
      trackRef.value.releasePointerCapture(activePointerId);
    } catch {
      // Ignore if capture was already released or unsupported in tests.
    }
  }
  activePointerId = null;
}

function onTrackPointerDown(event: PointerEvent): void {
  if (props.disabled || props.cues.length === 0 || event.button !== 0) {
    return;
  }
  const resolved = resolveMatchFromClientX(event.clientX);
  const fallbackMatch =
    resolved?.match ??
    (currentCue.value && currentCueIndex.value >= 0
      ? { index: currentCueIndex.value, cue: currentCue.value, ms: currentCue.value.start_ms }
      : null);
  if (!fallbackMatch) {
    return;
  }

  isDragging.value = true;
  activePointerId = event.pointerId;
  lastDragMatch = fallbackMatch;
  if (trackRef.value && typeof trackRef.value.setPointerCapture === 'function') {
    try {
      trackRef.value.setPointerCapture(event.pointerId);
    } catch {
      // Ignore synthetic PointerEvent capture errors in tests.
    }
  }
  if (typeof window !== 'undefined') {
    window.addEventListener('pointermove', onWindowPointerMove);
    window.addEventListener('pointerup', onWindowPointerUp);
    window.addEventListener('pointercancel', onWindowPointerCancel);
  }

  if (resolved) {
    showTrackTooltip(resolved.clampedX, resolved.rect, fallbackMatch);
  }
  emit('jump', { ...fallbackMatch, commit: false });
}

function onTrackPointerMove(event: PointerEvent): void {
  if (props.disabled || props.cues.length === 0 || isDragging.value) {
    return;
  }
  const resolved = resolveMatchFromClientX(event.clientX);
  if (resolved) {
    showTrackTooltip(resolved.clampedX, resolved.rect, resolved.match);
  }
}

function onWindowPointerMove(event: PointerEvent): void {
  if (!isDragging.value || props.disabled || props.cues.length === 0) {
    return;
  }
  const resolved = resolveMatchFromClientX(event.clientX);
  if (!resolved) {
    return;
  }
  lastDragMatch = resolved.match;
  showTrackTooltip(resolved.clampedX, resolved.rect, resolved.match);
  emit('jump', { ...resolved.match, commit: false });
}

function onWindowPointerUp(event: PointerEvent): void {
  if (!isDragging.value) {
    return;
  }
  const resolved = resolveMatchFromClientX(event.clientX);
  const finalMatch = resolved?.match ?? lastDragMatch;
  isDragging.value = false;
  lastDragMatch = null;
  releaseActivePointer();
  removeWindowDragListeners();

  if (finalMatch) {
    emit('jump', { ...finalMatch, commit: true });
  }
  hideTooltip(true);
}

function onWindowPointerCancel(): void {
  if (!isDragging.value) {
    return;
  }
  isDragging.value = false;
  lastDragMatch = null;
  releaseActivePointer();
  removeWindowDragListeners();
  hideTooltip(true);
}

function onTrackPointerLeave(): void {
  if (!isDragging.value) {
    hideTooltip(true);
  }
}

function jumpToIndex(targetIndex: number, commit = true): void {
  if (props.disabled || props.cues.length === 0) {
    return;
  }
  const bounded = Math.max(0, Math.min(props.cues.length - 1, targetIndex));
  const cue = props.cues[bounded];
  emit('jump', { index: bounded, cue, ms: cue.start_ms, commit });
}

function onTrackKeydown(event: KeyboardEvent): void {
  if (props.disabled || props.cues.length === 0) {
    return;
  }
  const current = currentCueIndex.value < 0 ? 0 : currentCueIndex.value;
  if (event.key === 'ArrowLeft' || event.key === 'ArrowUp') {
    event.preventDefault();
    jumpToIndex(current - 1, true);
    return;
  }
  if (event.key === 'ArrowRight' || event.key === 'ArrowDown') {
    event.preventDefault();
    jumpToIndex(current + 1, true);
    return;
  }
  if (event.key === 'Home') {
    event.preventDefault();
    jumpToIndex(0, true);
    return;
  }
  if (event.key === 'End') {
    event.preventDefault();
    jumpToIndex(props.cues.length - 1, true);
  }
}

function submitQuickJump(): void {
  if (props.disabled || props.cues.length === 0) {
    return;
  }
  const match = parseTimelineJumpQuery(jumpQuery.value, props.cues);
  if (!match) {
    jumpError.value = true;
    return;
  }
  jumpError.value = false;
  jumpQuery.value = '';
  emit('jump', { ...match, commit: true });
}

/** Single tooltip source for the step buttons (the native `title` was removed to avoid doubles). */
function onStepBtnEnter(event: MouseEvent | FocusEvent, text: string): void {
  const el = event.currentTarget as HTMLElement | null;
  if (el) {
    showTooltip(el, text, { placement: 'top' });
  }
}

function onStepBtnLeave(): void {
  hideTooltip();
}

onBeforeUnmount(() => {
  releaseActivePointer();
  removeWindowDragListeners();
  hideTooltip(true);
});
</script>

<template>
  <div
    data-testid="subtitle-timeline-navigator"
    class="flex flex-wrap items-center gap-2 min-w-0 w-full"
    :class="variant === 'compact' ? 'py-1' : 'py-1'"
  >
    <div v-if="showStepButtons" class="flex items-center gap-1 shrink-0">
      <button
        type="button"
        :data-testid="prevButtonTestId"
        :disabled="!canStepPrev"
        :aria-label="t('timeline.prevCue')"
        class="inline-flex items-center justify-center w-7 h-7 rounded-[8px] border border-hairline bg-surface-muted text-xs font-semibold text-ink hover:bg-hover-bg disabled:opacity-40 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
        @click="emit('step', -1)"
        @mouseenter="onStepBtnEnter($event, t('timeline.prevCue'))"
        @focus="onStepBtnEnter($event, t('timeline.prevCue'))"
        @mouseleave="onStepBtnLeave"
        @blur="onStepBtnLeave"
      >
        <ChevronLeft class="w-3.5 h-3.5" />
      </button>
      <button
        type="button"
        :data-testid="nextButtonTestId"
        :disabled="!canStepNext"
        :aria-label="t('timeline.nextCue')"
        class="inline-flex items-center justify-center w-7 h-7 rounded-[8px] border border-hairline bg-surface-muted text-xs font-semibold text-ink hover:bg-hover-bg disabled:opacity-40 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
        @click="emit('step', 1)"
        @mouseenter="onStepBtnEnter($event, t('timeline.nextCue'))"
        @focus="onStepBtnEnter($event, t('timeline.nextCue'))"
        @mouseleave="onStepBtnLeave"
        @blur="onStepBtnLeave"
      >
        <ChevronRight class="w-3.5 h-3.5" />
      </button>
    </div>

    <div
      ref="trackRef"
      data-testid="timeline-track"
      role="slider"
      :tabindex="disabled || cues.length === 0 ? -1 : 0"
      :aria-label="t('timeline.trackAriaLabel')"
      :aria-valuemin="0"
      :aria-valuemax="durationMs"
      :aria-valuenow="currentMs"
      :aria-valuetext="trackValueText"
      :aria-disabled="disabled || cues.length === 0 ? 'true' : undefined"
      class="relative flex-1 min-w-[140px] rounded-[8px] border border-hairline bg-surface-muted overflow-hidden select-none touch-none cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
      :class="[
        variant === 'compact' ? 'h-7 px-1.5' : 'h-8 px-1.5',
        disabled || cues.length === 0 ? 'opacity-50 cursor-not-allowed' : '',
      ]"
      @pointerdown="onTrackPointerDown"
      @pointermove="onTrackPointerMove"
      @pointerleave="onTrackPointerLeave"
      @keydown="onTrackKeydown"
    >
      <!-- Cue density bars -->
      <div
        aria-hidden="true"
        class="h-full w-full flex items-end gap-[1px] py-1 pointer-events-none"
      >
        <span
          v-for="(level, idx) in densityBuckets"
          :key="idx"
          class="flex-1 min-w-0 rounded-[1px] bg-ink/20 dark:bg-ink/25"
          :style="{ height: `${Math.round(level * 100)}%` }"
        />
      </div>

      <!-- Semantic issue markers -->
      <span
        v-for="marker in renderedIssueMarkers"
        :key="`marker-${marker.cueId}`"
        data-testid="timeline-issue-marker"
        :data-severity="marker.severity"
        aria-hidden="true"
        class="absolute top-0 bottom-0 w-[2px] -translate-x-1/2 pointer-events-none"
        :class="marker.severity === 'danger' ? 'bg-rose-500' : 'bg-amber-500'"
        :style="{ left: `${marker.leftPercent}%` }"
      />

      <!-- Playhead needle (instant 1:1 follow, zero CSS transition) -->
      <span
        data-testid="timeline-playhead"
        aria-hidden="true"
        class="absolute top-0 bottom-0 w-[2px] -translate-x-1/2 bg-[var(--accent)] pointer-events-none"
        :style="{ left: `${playheadPercent}%` }"
      />
    </div>

    <span
      data-testid="timeline-readout"
      class="text-xs font-mono tabular-nums text-ink-muted whitespace-nowrap shrink-0"
    >
      {{ formatTimelineHms(currentMs) }} / {{ formatTimelineHms(durationMs) }}
    </span>

    <form
      v-if="effectiveShowJumpInput"
      class="flex items-center gap-1 shrink-0"
      @submit.prevent="submitQuickJump"
    >
      <input
        v-model="jumpQuery"
        data-testid="timeline-jump-input"
        type="text"
        :disabled="disabled || cues.length === 0"
        :aria-label="t('timeline.jumpAriaLabel')"
        :aria-invalid="jumpError ? 'true' : undefined"
        :placeholder="t('timeline.jumpPlaceholder')"
        class="w-28 rounded-[8px] border bg-input-bg px-2 py-1 text-xs font-mono tabular-nums text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
        :class="jumpError ? 'border-rose-500' : 'border-hairline'"
        @input="jumpError = false"
      />
      <button
        type="submit"
        data-testid="timeline-jump-btn"
        :disabled="disabled || cues.length === 0 || !jumpQuery.trim()"
        class="px-2.5 py-1 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink-secondary hover:text-ink hover:bg-hover-bg disabled:opacity-45 whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
      >
        {{ t('timeline.jumpAction') }}
      </button>
    </form>
  </div>
</template>
