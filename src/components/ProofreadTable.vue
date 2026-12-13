<script setup lang="ts">
import {
  computed,
  nextTick,
  onBeforeUnmount,
  onMounted,
  ref,
  shallowRef,
  triggerRef,
  watch,
} from 'vue';
import {
  observeElementRect as defaultObserveElementRect,
  useVirtualizer,
  type Virtualizer,
} from '@tanstack/vue-virtual';
import { ArrowRight, ChevronDown, ChevronUp, GitMerge, Save, Search, Trash2 } from 'lucide-vue-next';
import NumericTick from '@/components/NumericTick.vue';
import SubtitleTimelineNavigator from '@/components/SubtitleTimelineNavigator.vue';
import { apiClient } from '@/api/client';
import type { SubtitleCue, SubtitleDocument, SubtitleQualityReport } from '@/bindings';
import { useI18n } from '@/composables/useI18n';
import { hideTooltip, showTooltip } from '@/composables/useTooltip';
import { useAppStore } from '@/stores/useAppStore';
import { useTaskStore } from '@/stores/useTaskStore';
import { formatCueTimestamp, parseCueTimestamp } from '@/utils/format';
import type { TimelineIssueMarker } from '@/utils/timeline';

/** Bilingual rows grew to `14px` body copy, so the virtual row must grow with it. */
const ROW_HEIGHT = 68;
const QUALITY_DEBOUNCE_MS = 300;

type IssueSeverity = 'danger' | 'warning';
type IssueReason =
  | 'overlap'
  | 'inverted'
  | 'duration'
  | 'lineLength'
  | 'cps'
  | 'leak'
  | 'script';

interface CueIssue {
  severity: IssueSeverity;
  reasons: IssueReason[];
}

const ISSUE_SHORT_KEY: Record<IssueReason, string> = {
  overlap: 'proofread.qualityShortOverlap',
  inverted: 'proofread.qualityShortInverted',
  duration: 'proofread.qualityShortDuration',
  lineLength: 'proofread.qualityShortLineLength',
  cps: 'proofread.qualityShortCps',
  leak: 'proofread.qualityShortLeak',
  script: 'proofread.qualityShortScript',
};

const ISSUE_LABEL_KEY: Record<IssueReason, string> = {
  overlap: 'proofread.qualityIssueOverlap',
  inverted: 'proofread.qualityIssueInverted',
  duration: 'proofread.qualityIssueDuration',
  lineLength: 'proofread.qualityIssueLineLength',
  cps: 'proofread.qualityIssueCps',
  leak: 'proofread.qualityIssueLeak',
  script: 'proofread.qualityIssueScript',
};

const props = withDefaults(
  defineProps<{
    cues?: SubtitleCue[];
    taskId?: string | null;
    durationMs?: number | null;
    language?: string | null;
    hasWordTimestamps?: boolean;
    isManual?: boolean;
    disabled?: boolean;
  }>(),
  {
    cues: undefined,
    taskId: null,
    durationMs: null,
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

const rootRef = ref<HTMLElement | null>(null);
const searchInputRef = ref<HTMLInputElement | null>(null);
const scrollContainerRef = ref<HTMLElement | null>(null);
const localCues = shallowRef<SubtitleCue[]>([]);
const searchQuery = ref('');
const filterMode = ref<'all' | 'issues'>('all');
const hasUnsavedEdits = ref(false);
const saving = ref(false);
const savedNotice = ref(false);
const timeDrafts = ref<Record<number, { start?: string; end?: string }>>({});
const timeErrors = ref<Record<number, string>>({});
const qualityReport = ref<SubtitleQualityReport | null>(null);
const qualityChecking = ref(false);
const currentTimelineCueId = ref<number | null>(null);
const jumpHighlightCueId = ref<number | null>(null);
let isEchoSave = false;
let lastSavedCuesRef: SubtitleCue[] | null = null;

let qualitySeq = 0;
let qualityTimer: ReturnType<typeof setTimeout> | null = null;
let jumpHighlightTimer: ReturnType<typeof setTimeout> | null = null;
let skipNextFilterScrollReset = false;
let scrollSyncRaf: number | null = null;
let suppressScrollSyncUntil = 0;

const effectiveCuesSource = computed(
  () => props.cues ?? taskStore.activeProofreadDoc?.doc.cues ?? [],
);
const effectiveTaskId = computed(
  () => props.taskId ?? taskStore.activeTaskId ?? null,
);
const effectiveDurationMs = computed(
  () => props.durationMs ?? taskStore.activeTaskDetail?.task.media_probe?.duration_ms ?? null,
);
const effectiveIsManual = computed(
  () => props.isManual || Boolean(taskStore.activeProofreadDoc?.is_manual),
);

function resetLocalState(next: SubtitleCue[] | undefined | null): void {
  localCues.value = next ? next.slice() : [];
  hasUnsavedEdits.value = false;
  savedNotice.value = false;
  timeDrafts.value = {};
  timeErrors.value = {};
  currentTimelineCueId.value = localCues.value[0]?.id ?? null;
  jumpHighlightCueId.value = null;
  if (jumpHighlightTimer !== null) {
    clearTimeout(jumpHighlightTimer);
    jumpHighlightTimer = null;
  }
}

watch(
  [effectiveTaskId, effectiveCuesSource],
  ([taskId, next], prev) => {
    const prevTaskId = prev?.[0];
    if (taskId !== prevTaskId) {
      isEchoSave = false;
      lastSavedCuesRef = null;
      filterMode.value = 'all';
      searchQuery.value = '';
      qualityReport.value = null;
      resetLocalState(next);
      void refreshQuality();
      return;
    }
    if (isEchoSave || (lastSavedCuesRef !== null && next === lastSavedCuesRef)) {
      hasUnsavedEdits.value = false;
      return;
    }
    resetLocalState(next);
    void refreshQuality();
  },
  { immediate: true },
);

/**
 * Maps `quality.rs` report entries onto cue ids, keeping the worst severity per row.
 * Only cues still present in the editor are considered flagged.
 */
const cueIssues = computed<Map<number, CueIssue>>(() => {
  const map = new Map<number, CueIssue>();
  const report = qualityReport.value;
  if (!report) {
    return map;
  }
  const add = (cueId: number, severity: IssueSeverity, reason: IssueReason): void => {
    const existing = map.get(cueId);
    if (!existing) {
      map.set(cueId, { severity, reasons: [reason] });
      return;
    }
    if (severity === 'danger') {
      existing.severity = 'danger';
    }
    if (!existing.reasons.includes(reason)) {
      existing.reasons.push(reason);
    }
  };

  for (const overlap of report.timeline_overlaps) {
    add(overlap.first_cue_id, 'danger', 'overlap');
    add(overlap.second_cue_id, 'danger', 'overlap');
  }
  for (const cueId of report.inverted_cues) {
    add(cueId, 'danger', 'inverted');
  }
  for (const leak of report.llm_artifact_leaks) {
    add(leak.cue_id, 'danger', 'leak');
  }
  for (const cueId of report.script_mismatch_cues) {
    add(cueId, 'danger', 'script');
  }
  for (const violation of report.too_short_or_long_cues) {
    add(violation.cue_id, 'warning', 'duration');
  }
  for (const violation of report.line_length_violations) {
    add(violation.cue_id, 'warning', 'lineLength');
  }
  for (const violation of report.cps_violations) {
    add(violation.cue_id, 'warning', 'cps');
  }
  return map;
});

const issueCueIds = computed<number[]>(() => {
  const issues = cueIssues.value;
  if (issues.size === 0) {
    return [];
  }
  return localCues.value.filter((cue) => issues.has(cue.id)).map((cue) => cue.id);
});

/** Backend-parity count: distinct affected subtitle rows, exactly as `quality.rs` reports them. */
const issueCount = computed(() => issueCueIds.value.length);

const timelineIssueMarkers = computed<TimelineIssueMarker[]>(() => {
  const issues = cueIssues.value;
  if (issues.size === 0) {
    return [];
  }
  const markers: TimelineIssueMarker[] = [];
  for (const cue of localCues.value) {
    const issue = issues.get(cue.id);
    if (issue) {
      markers.push({
        cueId: cue.id,
        startMs: cue.start_ms,
        severity: issue.severity,
      });
    }
  }
  return markers;
});

/** Single-node label for `NumericTick`; `data-issue-count` keeps the numeric source of truth. */
const qualitySummaryText = computed(() =>
  t('proofread.qualitySummary', { count: issueCount.value }),
);

function issueFor(cueId: number): CueIssue | null {
  return cueIssues.value.get(cueId) ?? null;
}

function issueTitle(issue: CueIssue): string {
  return issue.reasons.map((reason) => t(ISSUE_LABEL_KEY[reason])).join(' · ');
}

function issueShortLabel(issue: CueIssue): string {
  return t(ISSUE_SHORT_KEY[issue.reasons[0]]);
}

const filteredCues = computed<SubtitleCue[]>(() => {
  const q = searchQuery.value.trim().toLowerCase();
  const issues = cueIssues.value;
  return localCues.value.filter((cue) => {
    if (filterMode.value === 'issues' && !issues.has(cue.id)) {
      return false;
    }
    if (!q) {
      return true;
    }
    return (
      cue.source_text.toLowerCase().includes(q) ||
      (cue.target_text ?? '').toLowerCase().includes(q)
    );
  });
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

/** Joins virtual rows with their cue + quality issue so the template stays branch-free. */
const renderedRows = computed(() =>
  virtualRows.value.map((vRow) => {
    const cue = filteredCues.value[vRow.index] ?? null;
    return {
      vRow,
      cue,
      issue: cue ? issueFor(cue.id) : null,
      timeError: cue ? (timeErrors.value[cue.id] ?? null) : null,
    };
  }),
);

watch([searchQuery, filterMode], () => {
  if (skipNextFilterScrollReset) {
    return;
  }
  if (filteredCues.value.length > 0) {
    rowVirtualizer.value.scrollToOffset(0);
  }
});

function buildDocFromLocal(): SubtitleDocument {
  return {
    cues: localCues.value.map((c) => ({ ...c })),
    language: props.language ?? taskStore.activeProofreadDoc?.doc.language ?? null,
    has_word_timestamps:
      props.hasWordTimestamps ||
      Boolean(taskStore.activeProofreadDoc?.doc.has_word_timestamps),
  };
}

/** Fetches the single-sourced backend report; stale responses are dropped instead of overwriting. */
async function refreshQuality(): Promise<void> {
  const taskId = effectiveTaskId.value;
  if (!taskId || localCues.value.length === 0) {
    qualityReport.value = null;
    qualityChecking.value = false;
    return;
  }
  const seq = ++qualitySeq;
  qualityChecking.value = true;
  try {
    const payload = hasUnsavedEdits.value ? buildDocFromLocal() : null;
    const report = await apiClient.evaluateProofreadQuality(taskId, payload);
    if (seq !== qualitySeq || effectiveTaskId.value !== taskId) {
      return;
    }
    qualityReport.value = report;
  } catch {
    // Quality hints are advisory: a failed evaluation must never block proofreading.
  } finally {
    if (seq === qualitySeq) {
      qualityChecking.value = false;
    }
  }
}

function scheduleQualityRefresh(): void {
  if (qualityTimer !== null) {
    clearTimeout(qualityTimer);
  }
  qualityTimer = setTimeout(() => {
    qualityTimer = null;
    void refreshQuality();
  }, QUALITY_DEBOUNCE_MS);
}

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
  scheduleQualityRefresh();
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
  scheduleQualityRefresh();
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
  scheduleQualityRefresh();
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
  scheduleQualityRefresh();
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
  scheduleQualityRefresh();
}

async function saveChanges(): Promise<void> {
  if (props.disabled || saving.value || hasTimeErrors.value || localCues.value.length === 0) {
    return;
  }
  saving.value = true;
  isEchoSave = true;
  appStore.clearError();
  try {
    const doc = buildDocFromLocal();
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
  await refreshQuality();
}

function focusSearch(): void {
  const input = searchInputRef.value;
  input?.focus();
  input?.select();
}

/** Issue ids currently reachable through the active filter + search combination. */
function navigableIssueIds(): number[] {
  const visible = new Set(filteredCues.value.map((cue) => cue.id));
  return issueCueIds.value.filter((id) => visible.has(id));
}

function activeCueId(): number | null {
  const el = document.activeElement as HTMLElement | null;
  const row = el?.closest<HTMLElement>('[data-cue-id]');
  if (!row) {
    return null;
  }
  const raw = row.dataset.cueId;
  const parsed = raw ? Number.parseInt(raw, 10) : Number.NaN;
  return Number.isFinite(parsed) ? parsed : null;
}

function triggerJumpHighlight(cueId: number): void {
  if (jumpHighlightTimer !== null) {
    clearTimeout(jumpHighlightTimer);
    jumpHighlightTimer = null;
  }
  jumpHighlightCueId.value = cueId;
  jumpHighlightTimer = setTimeout(() => {
    jumpHighlightTimer = null;
    if (jumpHighlightCueId.value === cueId) {
      jumpHighlightCueId.value = null;
    }
  }, 600);
}

async function revealCue(cueId: number): Promise<void> {
  const index = filteredCues.value.findIndex((cue) => cue.id === cueId);
  if (index < 0) {
    return;
  }
  currentTimelineCueId.value = cueId;
  suppressScrollSyncUntil = Date.now() + 200;
  rowVirtualizer.value.scrollToIndex(index, { align: 'center' });
  triggerJumpHighlight(cueId);
  await nextTick();
  await nextTick();
  // Scope the DOM lookup to this instance: KeepAlive may mount several proofread surfaces.
  const el = rootRef.value?.querySelector<HTMLTextAreaElement>(
    `[data-testid="cue-target-${cueId}"]`,
  );
  el?.focus();
  el?.select();
}

async function handleTimelineJump(payload: {
  index: number;
  cue: SubtitleCue;
  ms: number;
  commit: boolean;
}): Promise<void> {
  currentTimelineCueId.value = payload.cue.id;
  let filteredIndex = filteredCues.value.findIndex((cue) => cue.id === payload.cue.id);
  if (filteredIndex < 0) {
    if (!payload.commit) {
      return;
    }
    skipNextFilterScrollReset = true;
    filterMode.value = 'all';
    searchQuery.value = '';
    await nextTick();
    skipNextFilterScrollReset = false;
    filteredIndex = filteredCues.value.findIndex((cue) => cue.id === payload.cue.id);
  }
  if (filteredIndex < 0) {
    return;
  }
  suppressScrollSyncUntil = Date.now() + 200;
  rowVirtualizer.value.scrollToIndex(filteredIndex, { align: 'center' });
  if (payload.commit) {
    triggerJumpHighlight(payload.cue.id);
  }
}

function syncTimelineCueFromScroll(): void {
  if (Date.now() < suppressScrollSyncUntil) {
    return;
  }
  const container = scrollContainerRef.value;
  const vRows = virtualRows.value;
  if (!container || vRows.length === 0) {
    return;
  }
  const anchorY = container.scrollTop + (container.clientHeight || 600) * 0.5;
  let best = vRows[0];
  let bestDist = Math.abs(best.start - anchorY);
  for (const vRow of vRows) {
    const dist = Math.abs(vRow.start - anchorY);
    if (dist < bestDist) {
      best = vRow;
      bestDist = dist;
    }
  }
  const cue = filteredCues.value[best.index];
  if (cue) {
    currentTimelineCueId.value = cue.id;
  }
}

function onVirtualScroll(): void {
  if (scrollSyncRaf !== null) {
    return;
  }
  if (typeof requestAnimationFrame !== 'function') {
    syncTimelineCueFromScroll();
    return;
  }
  scrollSyncRaf = requestAnimationFrame(() => {
    scrollSyncRaf = null;
    syncTimelineCueFromScroll();
  });
}

async function jumpToAdjacentIssue(direction: 1 | -1): Promise<void> {
  let ids = navigableIssueIds();
  if (ids.length === 0 && issueCueIds.value.length > 0) {
    skipNextFilterScrollReset = true;
    searchQuery.value = '';
    await nextTick();
    skipNextFilterScrollReset = false;
    ids = navigableIssueIds();
  }
  if (ids.length === 0) {
    return;
  }
  const current = activeCueId() ?? currentTimelineCueId.value;
  const currentIndex = current === null ? -1 : ids.indexOf(current);
  let targetId: number | undefined;
  if (currentIndex >= 0) {
    targetId = ids[(currentIndex + direction + ids.length) % ids.length];
  } else if (current !== null) {
    const anchorCueIdx = filteredCues.value.findIndex((cue) => cue.id === current);
    const issueSet = new Set(ids);
    if (anchorCueIdx >= 0) {
      if (direction > 0) {
        for (let i = anchorCueIdx + 1; i < filteredCues.value.length; i += 1) {
          if (issueSet.has(filteredCues.value[i].id)) {
            targetId = filteredCues.value[i].id;
            break;
          }
        }
      } else {
        for (let i = anchorCueIdx - 1; i >= 0; i -= 1) {
          if (issueSet.has(filteredCues.value[i].id)) {
            targetId = filteredCues.value[i].id;
            break;
          }
        }
      }
    }
  }
  if (targetId === undefined) {
    targetId = direction > 0 ? ids[0] : ids[ids.length - 1];
  }
  await revealCue(targetId);
}

function focusAdjacentTarget(cueId: number, direction: 1 | -1): void {
  const index = filteredCues.value.findIndex((cue) => cue.id === cueId);
  if (index < 0) {
    return;
  }
  const nextIndex = index + direction;
  if (nextIndex < 0 || nextIndex >= filteredCues.value.length) {
    return;
  }
  void revealCue(filteredCues.value[nextIndex].id);
}

/** `Enter` / `Tab` move between target boxes while never hijacking IME composition. */
function onTargetKeydown(event: KeyboardEvent, cueId: number): void {
  if (event.isComposing || event.keyCode === 229) {
    return;
  }
  if (event.key === 'Enter' && !event.shiftKey && !event.altKey && !event.ctrlKey && !event.metaKey) {
    event.preventDefault();
    focusAdjacentTarget(cueId, 1);
    return;
  }
  if (event.key === 'Tab' && !event.altKey && !event.ctrlKey && !event.metaKey) {
    event.preventDefault();
    focusAdjacentTarget(cueId, event.shiftKey ? -1 : 1);
  }
}

function onWindowKeydown(event: KeyboardEvent): void {
  // KeepAlive keeps cached copies of this view mounted but detached; only the visible
  // surface may claim global shortcuts. The root stays mounted even when filters empty the
  // table, so Cmd/Ctrl+S and Cmd/Ctrl+F keep working on an empty result set.
  if (!rootRef.value?.isConnected) {
    return;
  }
  const mod = event.metaKey || event.ctrlKey;
  if (mod && !event.altKey && event.key.toLowerCase() === 's') {
    event.preventDefault();
    void saveChanges();
    return;
  }
  if (mod && !event.altKey && event.key.toLowerCase() === 'f') {
    event.preventDefault();
    focusSearch();
    return;
  }
  if (event.altKey && (event.key === 'ArrowDown' || event.key === 'ArrowUp')) {
    event.preventDefault();
    void jumpToAdjacentIssue(event.key === 'ArrowDown' ? 1 : -1);
  }
}

onMounted(() => {
  window.addEventListener('keydown', onWindowKeydown);
});

/** Tooltip source for the issue step buttons (the native `title` was removed to avoid doubles). */
function onIssueBtnEnter(event: MouseEvent | FocusEvent, text: string): void {
  const el = event.currentTarget as HTMLElement | null;
  if (el) {
    showTooltip(el, text, { placement: 'top' });
  }
}

function onIssueBtnLeave(): void {
  hideTooltip();
}

onBeforeUnmount(() => {
  window.removeEventListener('keydown', onWindowKeydown);
  hideTooltip(true);
  if (qualityTimer !== null) {
    clearTimeout(qualityTimer);
    qualityTimer = null;
  }
  if (jumpHighlightTimer !== null) {
    clearTimeout(jumpHighlightTimer);
    jumpHighlightTimer = null;
  }
  if (scrollSyncRaf !== null && typeof cancelAnimationFrame === 'function') {
    cancelAnimationFrame(scrollSyncRaf);
    scrollSyncRaf = null;
  }
  qualitySeq += 1;
});
</script>

<template>
  <div ref="rootRef" class="flex-1 min-h-0 flex flex-col overflow-hidden bg-app">
    <!-- Cardless toolbar -->
    <div class="shrink-0 border-b border-hairline bg-app">
      <div class="stage-inner py-2.5 space-y-1.5">
        <div class="flex flex-wrap items-center justify-between gap-3">
          <div class="flex flex-wrap items-center gap-2.5 min-w-0">
            <span class="text-[13px] font-semibold tabular-nums text-ink whitespace-nowrap">
              {{ t('proofread.cueCount', { count: localCues.length }) }}
            </span>

            <div class="relative">
              <Search class="w-3.5 h-3.5 text-ink-muted absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
              <input
                ref="searchInputRef"
                v-model="searchQuery"
                data-testid="proofread-search"
                type="search"
                :placeholder="t('proofread.searchPlaceholder')"
                class="pl-8 pr-3 py-1.5 rounded-[10px] border border-hairline bg-input-bg text-xs text-ink w-52 xl:w-56 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              />
            </div>

            <div
              role="group"
              :aria-label="t('proofread.title')"
              class="inline-flex p-0.5 rounded-[10px] bg-surface-muted border border-hairline gap-0.5 shrink-0"
            >
              <button
                type="button"
                data-testid="proofread-filter-all"
                :aria-pressed="filterMode === 'all'"
                class="px-2.5 py-1 rounded-[8px] text-xs whitespace-nowrap transition-[background-color,color,box-shadow] duration-fast ease-out-expo focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                :class="
                  filterMode === 'all'
                    ? 'bg-surface text-ink shadow-tab font-semibold'
                    : 'text-ink-muted hover:text-ink font-medium'
                "
                @click="filterMode = 'all'"
              >
                {{ t('proofread.filterAll') }}
              </button>
              <button
                type="button"
                data-testid="proofread-filter-issues"
                :data-issue-count="issueCount"
                :aria-pressed="filterMode === 'issues'"
                class="px-2.5 py-1 rounded-[8px] text-xs whitespace-nowrap tabular-nums transition-[background-color,color,box-shadow] duration-fast ease-out-expo focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                :class="
                  filterMode === 'issues'
                    ? 'bg-surface text-ink shadow-tab font-semibold'
                    : 'text-ink-muted hover:text-ink font-medium'
                "
                @click="filterMode = 'issues'"
              >
                {{ t('proofread.filterIssues', { count: issueCount }) }}
              </button>
            </div>

            <div class="inline-flex items-center gap-0.5 shrink-0">
              <button
                type="button"
                data-testid="proofread-prev-issue-btn"
                :disabled="issueCount === 0"
                :aria-label="t('proofread.prevIssue')"
                class="inline-flex items-center justify-center w-7 h-7 rounded-[8px] border border-hairline bg-surface-muted text-ink-secondary hover:text-ink hover:bg-hover-bg disabled:opacity-40 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click="jumpToAdjacentIssue(-1)"
                @mouseenter="onIssueBtnEnter($event, t('proofread.prevIssue'))"
                @focus="onIssueBtnEnter($event, t('proofread.prevIssue'))"
                @mouseleave="onIssueBtnLeave"
                @blur="onIssueBtnLeave"
              >
                <ChevronUp class="w-3.5 h-3.5" />
              </button>
              <button
                type="button"
                data-testid="proofread-next-issue-btn"
                :disabled="issueCount === 0"
                :aria-label="t('proofread.nextIssue')"
                class="inline-flex items-center justify-center w-7 h-7 rounded-[8px] border border-hairline bg-surface-muted text-ink-secondary hover:text-ink hover:bg-hover-bg disabled:opacity-40 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click="jumpToAdjacentIssue(1)"
                @mouseenter="onIssueBtnEnter($event, t('proofread.nextIssue'))"
                @focus="onIssueBtnEnter($event, t('proofread.nextIssue'))"
                @mouseleave="onIssueBtnLeave"
                @blur="onIssueBtnLeave"
              >
                <ChevronDown class="w-3.5 h-3.5" />
              </button>
            </div>

            <span
              v-if="qualityChecking"
              data-testid="proofread-quality-checking"
              class="text-xs px-2 py-0.5 rounded-full bg-surface-muted text-ink-muted whitespace-nowrap"
            >
              {{ t('proofread.qualityChecking') }}
            </span>
            <span
              v-else-if="qualityReport && issueCount === 0"
              data-testid="proofread-quality-passed"
              class="text-xs px-2 py-0.5 rounded-full bg-emerald-500/15 text-emerald-700 dark:text-emerald-300 whitespace-nowrap"
            >
              {{ t('proofread.qualityPassed') }}
            </span>
            <NumericTick
              v-else-if="issueCount > 0"
              data-testid="proofread-quality-summary"
              :value="qualitySummaryText"
              class="text-xs px-2 py-0.5 rounded-full bg-amber-500/15 text-amber-700 dark:text-amber-300 tabular-nums whitespace-nowrap"
            />

            <span
              v-if="searchQuery.trim()"
              class="text-xs px-2 py-0.5 rounded-full bg-accent-soft text-accent-text tabular-nums whitespace-nowrap"
            >
              {{ t('proofread.filterMatches', { count: filteredCues.length }) }}
            </span>

            <span
              v-if="isDirtyOrManual"
              data-testid="proofread-manual-badge"
              class="text-xs px-2 py-0.5 rounded-full bg-amber-500/15 text-amber-700 dark:text-amber-300 border border-amber-500/25 whitespace-nowrap"
            >
              {{ t('proofread.manualDirtyBadge') }}
            </span>

            <span
              v-if="hasUnsavedEdits"
              class="text-xs text-amber-600 dark:text-amber-400 whitespace-nowrap"
            >
              {{ t('proofread.unsavedChanges') }}
            </span>

            <Transition v-else name="badge-pop">
              <span
                v-if="savedNotice"
                data-testid="proofread-saved-badge"
                class="text-xs text-emerald-600 dark:text-emerald-400 whitespace-nowrap"
              >
                {{ t('proofread.saved') }}
              </span>
            </Transition>
          </div>

          <div class="flex flex-wrap items-center gap-2 shrink-0">
            <button
              type="button"
              data-testid="save-proofread-btn"
              :disabled="disabled || saving || hasTimeErrors || localCues.length === 0"
              class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-[10px] border border-hairline bg-surface text-xs font-medium text-ink-secondary hover:text-ink hover:bg-hover-bg disabled:opacity-45 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="saveChanges"
            >
              <Save class="w-3.5 h-3.5" />
              <span>{{ t('proofread.save') }}</span>
            </button>

            <button
              type="button"
              data-testid="proofread-next-style-btn"
              class="btn-accent inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-semibold focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="emit('next-step')"
            >
              <span>{{ t('proofread.nextToStyle') }}</span>
              <ArrowRight class="w-3.5 h-3.5" />
            </button>
          </div>
        </div>

        <SubtitleTimelineNavigator
          v-if="localCues.length > 0"
          variant="bar"
          :cues="localCues"
          :total-duration-ms="effectiveDurationMs"
          :current-cue-id="currentTimelineCueId"
          :issue-markers="timelineIssueMarkers"
          @jump="handleTimelineJump"
        />

        <p class="text-xs text-ink-muted" data-testid="proofread-shortcuts-hint">
          {{ t('proofread.shortcutsHint') }}
        </p>
      </div>
    </div>

    <!-- Empty State -->
    <div
      v-if="localCues.length === 0"
      class="flex-1 min-h-0 flex items-center justify-center px-6 py-12 text-center text-sm text-ink-muted"
    >
      {{ t('proofread.empty') }}
    </div>

    <!-- No rows left after filtering -->
    <div
      v-else-if="filteredCues.length === 0"
      data-testid="proofread-filter-empty"
      class="flex-1 min-h-0 flex items-center justify-center px-6 py-12 text-center text-sm text-ink-muted"
    >
      {{ t('proofread.filterMatches', { count: 0 }) }}
    </div>

    <!-- Virtualized bilingual sheet (cardless, zero transitions) -->
    <div v-else class="flex-1 min-h-0 flex flex-col overflow-hidden">
      <div class="stage-inner flex-1 min-h-0 flex flex-col">
        <div
          class="grid grid-cols-12 gap-2 px-2 py-2 bg-app border-b border-hairline text-xs font-semibold text-ink-muted shrink-0 sticky top-0 z-10"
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
          class="flex-1 min-h-0 overflow-y-auto thin-scroll relative"
          @scroll="onVirtualScroll"
        >
          <div
            :style="{
              height: `${totalSize}px`,
              position: 'relative',
              width: '100%',
            }"
          >
            <div
              v-for="row in renderedRows"
              :key="String(row.vRow.key)"
              :data-index="row.vRow.index"
              :data-cue-id="row.cue?.id"
              :data-issue-severity="row.issue?.severity"
              :data-jump-highlighted="row.cue?.id === jumpHighlightCueId ? 'true' : undefined"
              data-testid="cue-row"
              class="grid grid-cols-12 gap-2 items-center px-2 py-1.5 border-b border-border-soft border-l-[3px] bg-app hover:bg-hover-bg"
              :class="[
                row.timeError ? 'z-20' : 'z-0',
                row.issue
                  ? row.issue.severity === 'danger'
                    ? 'border-l-[color:var(--color-danger)]'
                    : 'border-l-[color:var(--color-warning)]'
                  : 'border-l-transparent',
              ]"
              :style="{
                position: 'absolute',
                top: 0,
                left: 0,
                width: '100%',
                height: `${row.vRow.size}px`,
                transform: `translateY(${row.vRow.start}px)`,
              }"
            >
              <template v-if="row.cue">
                <div
                  v-if="row.cue.id === jumpHighlightCueId"
                  aria-hidden="true"
                  data-testid="cue-jump-highlight"
                  class="pointer-events-none absolute inset-0 cue-jump-pulse"
                />
                <div class="col-span-1 min-w-0 flex flex-col items-start gap-0.5">
                  <span class="text-xs font-medium tabular-nums text-ink-muted">
                    #{{ row.cue.id }}
                  </span>
                  <span
                    v-if="row.issue"
                    :data-testid="`cue-issue-${row.cue.id}`"
                    :title="issueTitle(row.issue)"
                    :aria-label="issueTitle(row.issue)"
                    class="inline-flex items-center px-1 rounded-[4px] text-xs font-medium whitespace-nowrap"
                    :class="
                      row.issue.severity === 'danger'
                        ? 'bg-rose-500/15 text-rose-700 dark:text-rose-300'
                        : 'bg-amber-500/15 text-amber-700 dark:text-amber-300'
                    "
                  >
                    {{ issueShortLabel(row.issue) }}
                    <span v-if="row.issue.reasons.length > 1" class="ml-0.5 tabular-nums">
                      +{{ row.issue.reasons.length - 1 }}
                    </span>
                  </span>
                </div>

                <div class="col-span-2 relative space-y-0.5">
                  <div class="flex items-center gap-1">
                    <input
                      :data-testid="`cue-start-${row.cue.id}`"
                      type="text"
                      :disabled="disabled"
                      :aria-label="t('proofread.startTime')"
                      :value="displayStartTime(row.cue)"
                      class="w-full rounded-[6px] border px-1.5 py-0.5 text-xs tabular-nums text-ink focus:outline-none focus:border-accent focus:bg-input-bg"
                      :class="
                        row.timeError
                          ? 'border-rose-500 bg-rose-500/5'
                          : 'border-transparent bg-transparent hover:border-hairline hover:bg-input-bg/70'
                      "
                      @input="
                        onTimestampInput(
                          row.cue.id,
                          'start',
                          ($event.target as HTMLInputElement).value,
                        )
                      "
                      @blur="onTimestampBlur(row.cue.id)"
                    />
                  </div>
                  <div class="flex items-center gap-1">
                    <input
                      :data-testid="`cue-end-${row.cue.id}`"
                      type="text"
                      :disabled="disabled"
                      :aria-label="t('proofread.endTime')"
                      :value="displayEndTime(row.cue)"
                      class="w-full rounded-[6px] border px-1.5 py-0.5 text-xs tabular-nums text-ink focus:outline-none focus:border-accent focus:bg-input-bg"
                      :class="
                        row.timeError
                          ? 'border-rose-500 bg-rose-500/5'
                          : 'border-transparent bg-transparent hover:border-hairline hover:bg-input-bg/70'
                      "
                      @input="
                        onTimestampInput(
                          row.cue.id,
                          'end',
                          ($event.target as HTMLInputElement).value,
                        )
                      "
                      @blur="onTimestampBlur(row.cue.id)"
                    />
                  </div>
                  <div
                    v-if="row.timeError"
                    :data-testid="`cue-time-error-${row.cue.id}`"
                    role="alert"
                    class="absolute left-0 z-20 w-max max-w-[260px] rounded-[8px] bg-surface shadow-clarity pointer-events-none"
                    :class="
                      row.vRow.index > 0 && row.vRow.index === filteredCues.length - 1
                        ? 'bottom-full mb-1'
                        : 'top-full mt-1'
                    "
                  >
                    <p
                      class="px-2.5 py-1 rounded-[8px] border border-rose-500/35 bg-rose-500/10 text-xs font-medium text-rose-600 dark:text-rose-400 leading-snug"
                    >
                      {{ row.timeError }}
                    </p>
                  </div>
                </div>

                <div class="col-span-4">
                  <textarea
                    :data-testid="`cue-source-${row.cue.id}`"
                    rows="2"
                    :disabled="disabled"
                    :placeholder="t('proofread.sourcePlaceholder')"
                    :value="row.cue.source_text"
                    class="block w-full resize-none rounded-[8px] border border-transparent bg-transparent hover:border-hairline hover:bg-input-bg/70 focus:border-accent focus:bg-input-bg focus:outline-none px-2 py-1 text-sm leading-snug text-ink disabled:opacity-60"
                    @input="
                      updateSourceText(row.cue.id, ($event.target as HTMLTextAreaElement).value)
                    "
                  />
                </div>

                <div class="col-span-4">
                  <textarea
                    :data-testid="`cue-target-${row.cue.id}`"
                    rows="2"
                    :disabled="disabled"
                    :placeholder="t('proofread.targetPlaceholder')"
                    :value="row.cue.target_text ?? ''"
                    class="block w-full resize-none rounded-[8px] border border-transparent bg-transparent hover:border-hairline hover:bg-input-bg/70 focus:border-accent focus:bg-input-bg focus:outline-none px-2 py-1 text-sm leading-snug text-ink disabled:opacity-60"
                    @input="
                      updateTargetText(row.cue.id, ($event.target as HTMLTextAreaElement).value)
                    "
                    @keydown="onTargetKeydown($event, row.cue.id)"
                  />
                </div>

                <div class="col-span-1 flex items-center justify-end gap-1">
                  <button
                    type="button"
                    :data-testid="`cue-merge-${row.cue.id}`"
                    :disabled="disabled || row.cue.id === lastCueId"
                    :title="t('proofread.mergeNext')"
                    :aria-label="t('proofread.mergeNext')"
                    class="p-1.5 rounded-[8px] border border-hairline text-ink-secondary hover:bg-hover-bg disabled:opacity-35 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                    @click="mergeWithNext(row.cue.id)"
                  >
                    <GitMerge class="w-3.5 h-3.5" />
                  </button>
                  <button
                    type="button"
                    :data-testid="`cue-delete-${row.cue.id}`"
                    :disabled="disabled"
                    :title="t('proofread.deleteCue')"
                    :aria-label="t('proofread.deleteCue')"
                    class="p-1.5 rounded-[8px] border border-hairline text-rose-600 dark:text-rose-400 hover:bg-rose-500/10 disabled:opacity-35 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                    @click="deleteCue(row.cue.id)"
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
  </div>
</template>
