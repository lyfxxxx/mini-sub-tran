<script setup lang="ts">
import { computed, nextTick, ref, shallowRef, triggerRef, watch } from 'vue';
import {
  observeElementRect as defaultObserveElementRect,
  useVirtualizer,
  type Virtualizer,
} from '@tanstack/vue-virtual';
import { ArrowRight, GitMerge, Save, Search, Trash2 } from 'lucide-vue-next';
import { apiClient } from '@/api/client';
import type { SubtitleCue, SubtitleDocument } from '@/bindings';
import { useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useTaskStore } from '@/stores/useTaskStore';
import { formatCueTimestamp, parseCueTimestamp } from '@/utils/format';

const ROW_HEIGHT = 64;

const props = withDefaults(
  defineProps<{
    cues?: SubtitleCue[];
    taskId?: string | null;
    language?: string | null;
    hasWordTimestamps?: boolean;
    isManual?: boolean;
    disabled?: boolean;
  }>(),
  {
    cues: undefined,
    taskId: null,
    language: null,
    hasWordTimestamps: false,
    isManual: false,
    disabled: false,
  },
);

const emit = defineEmits<{
  (e: 'save', doc: SubtitleDocument): void;
  (e: 'next-step'): void;
}>();

const { t } = useI18n();
const appStore = useAppStore();
const taskStore = useTaskStore();

const scrollContainerRef = ref<HTMLElement | null>(null);
const localCues = shallowRef<SubtitleCue[]>([]);
const searchQuery = ref('');
const hasUnsavedEdits = ref(false);
const saving = ref(false);
const savedNotice = ref(false);
const timeDrafts = ref<Record<number, { start?: string; end?: string }>>({});
const timeErrors = ref<Record<number, string>>({});
let isEchoSave = false;
let lastSavedCuesRef: SubtitleCue[] | null = null;

const effectiveCuesSource = computed(
  () => props.cues ?? taskStore.activeProofreadDoc?.doc.cues ?? [],
);
const effectiveTaskId = computed(
  () => props.taskId ?? taskStore.activeTaskId ?? null,
);
const effectiveIsManual = computed(
  () => props.isManual || Boolean(taskStore.activeProofreadDoc?.is_manual),
);

watch(
  [effectiveTaskId, effectiveCuesSource],
  ([taskId, next], prev) => {
    const prevTaskId = prev?.[0];
    if (taskId !== prevTaskId) {
      isEchoSave = false;
      lastSavedCuesRef = null;
      localCues.value = next ? next.slice() : [];
      hasUnsavedEdits.value = false;
      savedNotice.value = false;
      timeDrafts.value = {};
      timeErrors.value = {};
      return;
    }
    if (isEchoSave || (lastSavedCuesRef !== null && next === lastSavedCuesRef)) {
      hasUnsavedEdits.value = false;
      return;
    }
    localCues.value = next ? next.slice() : [];
    hasUnsavedEdits.value = false;
    savedNotice.value = false;
    timeDrafts.value = {};
    timeErrors.value = {};
  },
  { immediate: true },
);

const filteredCues = computed<SubtitleCue[]>(() => {
  const q = searchQuery.value.trim().toLowerCase();
  if (!q) {
    return localCues.value;
  }
  return localCues.value.filter(
    (cue) =>
      cue.source_text.toLowerCase().includes(q) ||
      (cue.target_text ?? '').toLowerCase().includes(q),
  );
});

const lastCueId = computed(
  () => localCues.value[localCues.value.length - 1]?.id ?? null,
);
const hasTimeErrors = computed(() => Object.keys(timeErrors.value).length > 0);
const isDirtyOrManual = computed(() => effectiveIsManual.value || hasUnsavedEdits.value);

const virtualizerOptions = computed(() => ({
  count: filteredCues.value.length,
  getScrollElement: () => scrollContainerRef.value,
  estimateSize: () => ROW_HEIGHT,
  overscan: 8,
  initialRect: { width: 800, height: 600 },
  // In jsdom clientHeight defaults to 0, which would otherwise overwrite initialRect to 0 and render 0 rows
  observeElementRect: (
    instance: Virtualizer<HTMLElement, Element>,
    cb: (rect: { width: number; height: number }) => void,
  ) =>
    defaultObserveElementRect(instance, (rect) => {
      cb(rect.height > 0 ? rect : { width: rect.width || 800, height: 600 });
    }),
  getItemKey: (index: number) => filteredCues.value[index]?.id ?? index,
}));

const rowVirtualizer = useVirtualizer<HTMLElement, Element>(virtualizerOptions);
const virtualRows = computed(() => rowVirtualizer.value.getVirtualItems());
const totalSize = computed(() => rowVirtualizer.value.getTotalSize());

watch(searchQuery, () => {
  if (filteredCues.value.length > 0) {
    rowVirtualizer.value.scrollToOffset(0);
  }
});

function findCueIndexById(cueId: number): number {
  return localCues.value.findIndex((c) => c.id === cueId);
}

function updateSourceText(cueId: number, value: string): void {
  const idx = findCueIndexById(cueId);
  if (idx < 0) {
    return;
  }
  localCues.value[idx] = { ...localCues.value[idx], source_text: value };
  triggerRef(localCues);
  hasUnsavedEdits.value = true;
  savedNotice.value = false;
}

function updateTargetText(cueId: number, value: string): void {
  const idx = findCueIndexById(cueId);
  if (idx < 0) {
    return;
  }
  localCues.value[idx] = { ...localCues.value[idx], target_text: value };
  triggerRef(localCues);
  hasUnsavedEdits.value = true;
  savedNotice.value = false;
}

function displayStartTime(cue: SubtitleCue): string {
  return timeDrafts.value[cue.id]?.start ?? formatCueTimestamp(cue.start_ms);
}

function displayEndTime(cue: SubtitleCue): string {
  return timeDrafts.value[cue.id]?.end ?? formatCueTimestamp(cue.end_ms);
}

function onTimestampInput(cueId: number, field: 'start' | 'end', raw: string): void {
  const idx = findCueIndexById(cueId);
  if (idx < 0) {
    return;
  }
  const cue = localCues.value[idx];
  const prevDraft = timeDrafts.value[cueId] ?? {};
  const nextDraft = { ...prevDraft, [field]: raw };
  timeDrafts.value = { ...timeDrafts.value, [cueId]: nextDraft };

  const startStr = nextDraft.start ?? formatCueTimestamp(cue.start_ms);
  const endStr = nextDraft.end ?? formatCueTimestamp(cue.end_ms);
  const parsedStart = parseCueTimestamp(startStr);
  const parsedEnd = parseCueTimestamp(endStr);

  if (parsedStart === null || parsedEnd === null || parsedStart >= parsedEnd) {
    timeErrors.value = {
      ...timeErrors.value,
      [cueId]: t('proofread.invalidTimeRange'),
    };
    return;
  }

  if (timeErrors.value[cueId]) {
    const nextErrs = { ...timeErrors.value };
    delete nextErrs[cueId];
    timeErrors.value = nextErrs;
  }
  localCues.value[idx] = {
    ...cue,
    start_ms: parsedStart,
    end_ms: parsedEnd,
  };
  triggerRef(localCues);
  hasUnsavedEdits.value = true;
  savedNotice.value = false;
}

function onTimestampBlur(cueId: number): void {
  if (!timeErrors.value[cueId] && timeDrafts.value[cueId]) {
    const nextDrafts = { ...timeDrafts.value };
    delete nextDrafts[cueId];
    timeDrafts.value = nextDrafts;
  }
}

function mergeWithNext(cueId: number): void {
  if (props.disabled) {
    return;
  }
  const idx = findCueIndexById(cueId);
  if (idx < 0 || idx >= localCues.value.length - 1) {
    return;
  }
  const cur = localCues.value[idx];
  const nxt = localCues.value[idx + 1];
  const mergedSource = [cur.source_text.trim(), nxt.source_text.trim()]
    .filter(Boolean)
    .join(' ');
  const hasAnyTarget = cur.target_text !== null || nxt.target_text !== null;
  const mergedTarget = hasAnyTarget
    ? [cur.target_text?.trim() ?? '', nxt.target_text?.trim() ?? '']
        .filter(Boolean)
        .join(' ')
    : null;
  const mergedWords =
    cur.words && nxt.words ? [...cur.words, ...nxt.words] : null;

  const nextArr = localCues.value.slice();
  nextArr[idx] = {
    ...cur,
    end_ms: Math.max(cur.end_ms, nxt.end_ms),
    source_text: mergedSource,
    target_text: mergedTarget,
    words: mergedWords,
  };
  nextArr.splice(idx + 1, 1);
  localCues.value = nextArr;

  if (
    timeErrors.value[cur.id] ||
    timeErrors.value[nxt.id] ||
    timeDrafts.value[cur.id] ||
    timeDrafts.value[nxt.id]
  ) {
    const errs = { ...timeErrors.value };
    delete errs[cur.id];
    delete errs[nxt.id];
    timeErrors.value = errs;
    const drafts = { ...timeDrafts.value };
    delete drafts[cur.id];
    delete drafts[nxt.id];
    timeDrafts.value = drafts;
  }
  hasUnsavedEdits.value = true;
  savedNotice.value = false;
}

function deleteCue(cueId: number): void {
  if (props.disabled) {
    return;
  }
  localCues.value = localCues.value.filter((c) => c.id !== cueId);
  if (timeErrors.value[cueId]) {
    const errs = { ...timeErrors.value };
    delete errs[cueId];
    timeErrors.value = errs;
  }
  if (timeDrafts.value[cueId]) {
    const drafts = { ...timeDrafts.value };
    delete drafts[cueId];
    timeDrafts.value = drafts;
  }
  hasUnsavedEdits.value = true;
  savedNotice.value = false;
}

async function saveChanges(): Promise<void> {
  if (props.disabled || saving.value || hasTimeErrors.value || localCues.value.length === 0) {
    return;
  }
  saving.value = true;
  isEchoSave = true;
  appStore.clearError();
  try {
    const doc: SubtitleDocument = {
      cues: localCues.value.map((c) => ({ ...c })),
      language: props.language ?? taskStore.activeProofreadDoc?.doc.language ?? null,
      has_word_timestamps:
        props.hasWordTimestamps ||
        Boolean(taskStore.activeProofreadDoc?.doc.has_word_timestamps),
    };
    lastSavedCuesRef = doc.cues;
    const tid = effectiveTaskId.value;
    if (tid) {
      if (taskStore.activeTaskId === tid) {
        await taskStore.saveProofread(doc, true);
      } else {
        await apiClient.saveProofread(tid, doc, true);
      }
    }
    emit('save', doc);
    hasUnsavedEdits.value = false;
    savedNotice.value = true;
  } catch (err) {
    appStore.setError(err);
  } finally {
    saving.value = false;
    await nextTick();
    isEchoSave = false;
  }
}
</script>

<template>
  <div class="clarity-card p-4 flex-1 min-h-0 flex flex-col gap-3">
    <!-- Header & Toolbar -->
    <div class="flex flex-wrap items-center justify-between gap-3 shrink-0">
      <div class="flex flex-wrap items-center gap-2.5">
        <h2 class="text-sm font-semibold text-ink">{{ t('proofread.title') }}</h2>

        <span class="text-xs px-2 py-0.5 rounded-full bg-surface-muted text-ink-secondary tabular-nums">
          {{ t('proofread.cueCount', { count: localCues.length }) }}
        </span>

        <span
          v-if="searchQuery.trim()"
          class="text-xs px-2 py-0.5 rounded-full bg-accent-soft text-accent-text tabular-nums"
        >
          {{ t('proofread.filterMatches', { count: filteredCues.length }) }}
        </span>

        <span
          v-if="isDirtyOrManual"
          data-testid="proofread-manual-badge"
          class="text-xs px-2 py-0.5 rounded-full bg-amber-500/15 text-amber-700 dark:text-amber-300 border border-amber-500/25"
        >
          {{ t('proofread.manualDirtyBadge') }}
        </span>

        <span
          v-if="hasUnsavedEdits"
          class="text-xs text-amber-600 dark:text-amber-400"
        >
          {{ t('proofread.unsavedChanges') }}
        </span>

        <span
          v-else-if="savedNotice"
          data-testid="proofread-saved-badge"
          class="text-xs text-emerald-600 dark:text-emerald-400"
        >
          {{ t('proofread.saved') }}
        </span>
      </div>

      <div class="flex flex-wrap items-center gap-2.5">
        <div class="relative">
          <Search class="w-3.5 h-3.5 text-ink-muted absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
          <input
            v-model="searchQuery"
            data-testid="proofread-search"
            type="search"
            :placeholder="t('proofread.searchPlaceholder')"
            class="pl-8 pr-3 py-1.5 rounded-[10px] border border-hairline bg-input-bg text-xs text-ink w-56 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          />
        </div>

        <button
          type="button"
          data-testid="save-proofread-btn"
          :disabled="disabled || saving || hasTimeErrors || localCues.length === 0"
          class="btn-accent inline-flex items-center gap-1.5 px-3.5 py-1.5 text-xs font-semibold focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="saveChanges"
        >
          <Save class="w-3.5 h-3.5" />
          <span>{{ t('proofread.save') }}</span>
        </button>

        <button
          type="button"
          data-testid="proofread-next-style-btn"
          class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="emit('next-step')"
        >
          <span>{{ t('proofread.nextToStyle') }}</span>
          <ArrowRight class="w-3.5 h-3.5" />
        </button>
      </div>
    </div>

    <!-- Empty State -->
    <div
      v-if="localCues.length === 0"
      class="flex-1 min-h-[240px] flex items-center justify-center py-12 text-center text-sm text-ink-muted border border-dashed border-hairline rounded-[12px]"
    >
      {{ t('proofread.empty') }}
    </div>

    <!-- Virtualized Bilingual Table -->
    <div
      v-else
      class="flex-1 min-h-0 flex flex-col rounded-[12px] border border-hairline overflow-hidden bg-surface"
    >
      <div
        class="grid grid-cols-12 gap-2 px-3 py-2 bg-surface-muted/80 border-b border-hairline text-[13px] font-medium text-ink-muted shrink-0"
      >
        <div class="col-span-1">{{ t('proofread.colIndex') }}</div>
        <div class="col-span-2">{{ t('proofread.colTime') }}</div>
        <div class="col-span-4">{{ t('proofread.colSource') }}</div>
        <div class="col-span-4">{{ t('proofread.colTarget') }}</div>
        <div class="col-span-1 text-right"></div>
      </div>

      <div
        ref="scrollContainerRef"
        data-testid="proofread-scroll-container"
        class="flex-1 min-h-[360px] overflow-y-auto thin-scroll relative"
      >
        <div
          :style="{
            height: `${totalSize}px`,
            position: 'relative',
            width: '100%',
          }"
        >
          <div
            v-for="vRow in virtualRows"
            :key="String(vRow.key)"
            :data-index="vRow.index"
            :data-cue-id="filteredCues[vRow.index]?.id"
            data-testid="cue-row"
            class="grid grid-cols-12 gap-2 items-center px-3 py-1.5 border-b border-border-soft bg-surface hover:bg-hover-bg"
            :class="
              filteredCues[vRow.index] && timeErrors[filteredCues[vRow.index].id]
                ? 'z-20'
                : 'z-0'
            "
            :style="{
              position: 'absolute',
              top: 0,
              left: 0,
              width: '100%',
              height: `${vRow.size}px`,
              transform: `translateY(${vRow.start}px)`,
            }"
          >
            <template v-if="filteredCues[vRow.index]">
              <div class="col-span-1 text-xs font-medium tabular-nums text-ink-muted">
                #{{ filteredCues[vRow.index].id }}
              </div>

              <div class="col-span-2 relative space-y-0.5">
                <div class="flex items-center gap-1">
                  <input
                    :data-testid="`cue-start-${filteredCues[vRow.index].id}`"
                    type="text"
                    :disabled="disabled"
                    :aria-label="t('proofread.startTime')"
                    :value="displayStartTime(filteredCues[vRow.index])"
                    class="w-full rounded-[6px] border px-1.5 py-0.5 text-xs tabular-nums text-ink transition-[background-color,border-color] duration-150 focus:outline-none focus:border-accent focus:bg-input-bg"
                    :class="
                      timeErrors[filteredCues[vRow.index].id]
                        ? 'border-rose-500 bg-rose-500/5'
                        : 'border-transparent bg-transparent hover:border-hairline hover:bg-input-bg/70'
                    "
                    @input="
                      onTimestampInput(
                        filteredCues[vRow.index].id,
                        'start',
                        ($event.target as HTMLInputElement).value,
                      )
                    "
                    @blur="onTimestampBlur(filteredCues[vRow.index].id)"
                  />
                </div>
                <div class="flex items-center gap-1">
                  <input
                    :data-testid="`cue-end-${filteredCues[vRow.index].id}`"
                    type="text"
                    :disabled="disabled"
                    :aria-label="t('proofread.endTime')"
                    :value="displayEndTime(filteredCues[vRow.index])"
                    class="w-full rounded-[6px] border px-1.5 py-0.5 text-xs tabular-nums text-ink transition-[background-color,border-color] duration-150 focus:outline-none focus:border-accent focus:bg-input-bg"
                    :class="
                      timeErrors[filteredCues[vRow.index].id]
                        ? 'border-rose-500 bg-rose-500/5'
                        : 'border-transparent bg-transparent hover:border-hairline hover:bg-input-bg/70'
                    "
                    @input="
                      onTimestampInput(
                        filteredCues[vRow.index].id,
                        'end',
                        ($event.target as HTMLInputElement).value,
                      )
                    "
                    @blur="onTimestampBlur(filteredCues[vRow.index].id)"
                  />
                </div>
                <div
                  v-if="timeErrors[filteredCues[vRow.index].id]"
                  :data-testid="`cue-time-error-${filteredCues[vRow.index].id}`"
                  role="alert"
                  class="absolute left-0 z-20 w-max max-w-[260px] rounded-[8px] bg-surface shadow-clarity pointer-events-none"
                  :class="
                    vRow.index > 0 && vRow.index === filteredCues.length - 1
                      ? 'bottom-full mb-1'
                      : 'top-full mt-1'
                  "
                >
                  <p
                    class="px-2.5 py-1 rounded-[8px] border border-rose-500/35 bg-rose-500/10 text-xs font-medium text-rose-600 dark:text-rose-400 leading-snug"
                  >
                    {{ timeErrors[filteredCues[vRow.index].id] }}
                  </p>
                </div>
              </div>

              <div class="col-span-4">
                <textarea
                  :data-testid="`cue-source-${filteredCues[vRow.index].id}`"
                  rows="2"
                  :disabled="disabled"
                  :placeholder="t('proofread.sourcePlaceholder')"
                  :value="filteredCues[vRow.index].source_text"
                  class="block w-full resize-none rounded-[8px] border border-transparent bg-transparent hover:border-hairline hover:bg-input-bg/70 focus:border-accent focus:bg-input-bg focus:outline-none px-2 py-1 text-[13px] leading-snug text-ink transition-[background-color,border-color] duration-150 disabled:opacity-60"
                  @input="
                    updateSourceText(
                      filteredCues[vRow.index].id,
                      ($event.target as HTMLTextAreaElement).value,
                    )
                  "
                />
              </div>

              <div class="col-span-4">
                <textarea
                  :data-testid="`cue-target-${filteredCues[vRow.index].id}`"
                  rows="2"
                  :disabled="disabled"
                  :placeholder="t('proofread.targetPlaceholder')"
                  :value="filteredCues[vRow.index].target_text ?? ''"
                  class="block w-full resize-none rounded-[8px] border border-transparent bg-transparent hover:border-hairline hover:bg-input-bg/70 focus:border-accent focus:bg-input-bg focus:outline-none px-2 py-1 text-[13px] leading-snug text-ink transition-[background-color,border-color] duration-150 disabled:opacity-60"
                  @input="
                    updateTargetText(
                      filteredCues[vRow.index].id,
                      ($event.target as HTMLTextAreaElement).value,
                    )
                  "
                />
              </div>

              <div class="col-span-1 flex items-center justify-end gap-1">
                <button
                  type="button"
                  :data-testid="`cue-merge-${filteredCues[vRow.index].id}`"
                  :disabled="disabled || filteredCues[vRow.index].id === lastCueId"
                  :title="t('proofread.mergeNext')"
                  :aria-label="t('proofread.mergeNext')"
                  class="p-1.5 rounded-[8px] border border-hairline text-ink-secondary hover:bg-hover-bg disabled:opacity-35 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="mergeWithNext(filteredCues[vRow.index].id)"
                >
                  <GitMerge class="w-3.5 h-3.5" />
                </button>
                <button
                  type="button"
                  :data-testid="`cue-delete-${filteredCues[vRow.index].id}`"
                  :disabled="disabled"
                  :title="t('proofread.deleteCue')"
                  :aria-label="t('proofread.deleteCue')"
                  class="p-1.5 rounded-[8px] border border-hairline text-rose-600 dark:text-rose-400 hover:bg-rose-500/10 disabled:opacity-35 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="deleteCue(filteredCues[vRow.index].id)"
                >
                  <Trash2 class="w-3.5 h-3.5" />
                </button>
              </div>
            </template>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>
