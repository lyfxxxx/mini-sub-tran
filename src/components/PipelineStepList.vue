<script setup lang="ts">
import { computed, nextTick, onUnmounted, ref, watch } from 'vue';
import {
  AlertTriangle,
  ArrowDown,
  ArrowUp,
  BookmarkPlus,
  Check,
  ChevronDown,
  ChevronRight,
  ChevronUp,
  Clock,
  Coins,
  Copy,
  Info,
  Plus,
  RotateCcw,
  Save,
  Trash2,
  X,
} from 'lucide-vue-next';
import { CoreClientError } from '@/api/client';
import type {
  CoreErrorPayload,
  NodeRunRecord,
  NodeStatus,
  PipelineNode,
  StepCostSummary,
  SubtitleCue,
  TokenUsage,
} from '@/bindings';
import NodeParamsForm from '@/components/NodeParamsForm.vue';
import ResizableRightDock from '@/components/ResizableRightDock.vue';
import AccordionPanel from '@/components/AccordionPanel.vue';
import NumericTick from '@/components/NumericTick.vue';
import SegmentedControl from '@/components/SegmentedControl.vue';
import ToastBanner from '@/components/ToastBanner.vue';
import { useEscapeToClose } from '@/composables/useEscapeToClose';
import { SUPPORTED_MAJOR_LANGUAGES, useI18n } from '@/composables/useI18n';
import { useTooltip } from '@/composables/useTooltip';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import { useTaskStore, type LiveNodeState } from '@/stores/useTaskStore';
import {
  formatDualCurrency,
  formatDualCurrencyRange,
  formatDurationRange,
  formatMixedTotals,
} from '@/utils/currency';
import {
  formatCueTimestamp,
  formatPercent,
  formatStepDuration,
  formatTokenCount,
  resolveStepI18nKey,
  statusBadgeClass,
  sumEstimatedTokens,
} from '@/utils/format';
import {
  canMoveWorkflowNode,
  cloneData,
  createCustomLlmNode,
  createSmartSplitNode,
  generateClientId,
  validateWorkflowNodes,
} from '@/utils/workflow';

const MAX_DIFF_CUES = 50;

const { t, translateBuiltinName, translateCoreError } = useI18n();
const { updateTooltip, hideTooltip } = useTooltip();
const appStore = useAppStore();
const configStore = useConfigStore();
const taskStore = useTaskStore();

const draftNodes = ref<PipelineNode[]>([]);
const draftContext = ref<string>('');
const baselineSnapshotJson = ref<string>('[]');
const baselineContext = ref<string>('');
const savingSnapshot = ref(false);
const snapshotSavedToast = ref(false);
const rerunning = ref(false);
const pendingRerunRequest = ref<{ stepIndex: number | null } | null>(null);

/** Header-owned single entry point for collapsing the step inspector dock. */
const dockOpen = defineModel<boolean>('dockOpen', { default: true });
const dockTab = ref<'run' | 'params'>('run');

/** Segmented options for the docked inspector; the params tab stays disabled for un-parameterised steps. */
const dockTabOptions = computed(() => [
  {
    id: 'run',
    label: t('taskDetail.tabs.runInfo'),
    testId: 'step-detail-tab-run',
  },
  {
    id: 'params',
    label: t('taskDetail.tabs.nodeParams'),
    testId: 'step-detail-tab-params',
    disabled: paramsTabDisabled.value,
  },
]);

const presetModalOpen = ref(false);
const newPresetName = ref('');
const savingPreset = ref(false);
const presetSavedToast = ref(false);
const costBreakdownExpanded = ref(false);
const copiedPath = ref<string | null>(null);
const nowMs = ref(Date.now());
let isSavingSelfSnapshot = false;
let clockTimer: ReturnType<typeof setInterval> | null = null;

function stopRunningClock(): void {
  if (clockTimer !== null) {
    clearInterval(clockTimer);
    clockTimer = null;
  }
}

onUnmounted(() => {
  stopRunningClock();
});

const toastMessage = computed(() => {
  if (snapshotSavedToast.value) {
    return t('taskDetail.snapshotSaved');
  }
  if (presetSavedToast.value) {
    return t('taskDetail.presetSaved');
  }
  return null;
});

function clearToast(): void {
  snapshotSavedToast.value = false;
  presetSavedToast.value = false;
}

const taskDetail = computed(() => taskStore.activeTaskDetail);
const task = computed(() => taskDetail.value?.task ?? null);
const isRunning = computed(() => task.value?.status === 'running');
const costSummary = computed(() => task.value?.cost_summary ?? null);

watch(
  isRunning,
  (running) => {
    stopRunningClock();
    if (!running) {
      return;
    }
    nowMs.value = Date.now();
    clockTimer = setInterval(() => {
      nowMs.value = Date.now();
    }, 1000);
  },
  { immediate: true },
);

const allModels = computed(() =>
  configStore.llmProviders.flatMap((p) =>
    p.models.map((m) => ({
      id: m.id,
      label: `${p.name} · ${m.display_name || m.id}`,
    })),
  ),
);

const hasUnsavedSnapshotChanges = computed(() => {
  if (!task.value) {
    return false;
  }
  return (
    JSON.stringify(draftNodes.value) !== baselineSnapshotJson.value ||
    draftContext.value.trim() !== baselineContext.value
  );
});

watch(
  () => [
    task.value?.id,
    task.value?.updated_at,
    task.value ? JSON.stringify(task.value.workflow_snapshot.nodes) : '',
  ],
  ([nextId], prev) => {
    const prevId = prev?.[0];
    const current = task.value;
    if (!current) {
      draftNodes.value = [];
      draftContext.value = '';
      baselineSnapshotJson.value = '[]';
      baselineContext.value = '';
      snapshotSavedToast.value = false;
      presetSavedToast.value = false;
      pendingRerunRequest.value = null;
      presetModalOpen.value = false;
      costBreakdownExpanded.value = false;
      copiedPath.value = null;
      return;
    }
    const taskChanged = nextId !== prevId;
    if (taskChanged) {
      snapshotSavedToast.value = false;
      presetSavedToast.value = false;
      pendingRerunRequest.value = null;
      presetModalOpen.value = false;
      costBreakdownExpanded.value = false;
      copiedPath.value = null;
    } else if (!isSavingSelfSnapshot) {
      snapshotSavedToast.value = false;
    }

    if (taskChanged || isSavingSelfSnapshot || !hasUnsavedSnapshotChanges.value) {
      const nextNodes = cloneData(current.workflow_snapshot.nodes);
      const nextContext = current.global_context ?? '';
      draftNodes.value = nextNodes;
      draftContext.value = nextContext;
      baselineSnapshotJson.value = JSON.stringify(nextNodes);
      baselineContext.value = nextContext.trim();
    }
  },
  { immediate: true },
);

const snapshotValidationError = computed<string | null>(() => {
  if (!draftNodes.value.length) {
    return null;
  }
  const issue = validateWorkflowNodes(draftNodes.value);
  return issue ? t(issue.key, issue.params) : null;
});

const hasSmartSplit = computed(() =>
  draftNodes.value.some((n) => n.kind === 'smart_split'),
);

const totalTokens = computed(() => {
  if (!costSummary.value) {
    return 0;
  }
  return (
    costSummary.value.total_usage.prompt_tokens +
    costSummary.value.total_usage.completion_tokens
  );
});

const estimatedTokens = computed(() => {
  if (!costSummary.value) {
    return { min: 0, max: 0 };
  }
  return sumEstimatedTokens(costSummary.value);
});

const totalCacheSavings = computed(() => {
  if (!costSummary.value) {
    return [];
  }
  return costSummary.value.totals_by_currency.filter((amt) => amt.cache_savings > 0);
});

/** KPI strings are pre-flattened so `NumericTick` can keep the one-text-node contract. */
const costTotalKpiText = computed(() => {
  const summary = costSummary.value;
  if (!summary) {
    return '—';
  }
  if (summary.totals_by_currency.length > 0) {
    return formatMixedTotals(
      summary.totals_by_currency,
      summary.stage,
      configStore.effectiveDisplayCurrency,
      configStore.effectiveExchangeRates,
    );
  }
  if (summary.has_unconfigured_pricing) {
    return t('cost.unconfigured');
  }
  return t('cost.localFree');
});

const tokenKpiText = computed(() => {
  if (totalTokens.value > 0) {
    const reasoning = costSummary.value?.total_usage.reasoning_tokens
      ? ` (${t('cost.reasoningTokens', { count: formatTokenCount(costSummary.value.total_usage.reasoning_tokens) })})`
      : '';
    return `${formatTokenCount(totalTokens.value)}${reasoning}`;
  }
  if (estimatedTokens.value.max > 0) {
    return t('cost.tokenRange', {
      min: formatTokenCount(estimatedTokens.value.min),
      max: formatTokenCount(estimatedTokens.value.max),
    });
  }
  return '0';
});

const cacheHitKpiText = computed(() => {
  const summary = costSummary.value;
  if (!summary || summary.overall_cache_hit_rate === null) {
    return '—';
  }
  return `${formatPercent(summary.overall_cache_hit_rate)}%`;
});

/* -------------------------------------------------------------------------
   Context Meter (mode D) — four non-overlapping segments that always sum to
   `prompt_tokens + completion_tokens`. Cached tokens are carved out of the
   prompt side and reasoning tokens out of the completion side.
   ------------------------------------------------------------------------- */
type MeterKey = 'input' | 'cache' | 'output' | 'thinking';

interface MeterBreakdown {
  regularInput: number;
  cached: number;
  regularOutput: number;
  thinking: number;
  total: number;
}

function splitUsage(usage: TokenUsage | null | undefined): MeterBreakdown {
  if (!usage) {
    return { regularInput: 0, cached: 0, regularOutput: 0, thinking: 0, total: 0 };
  }
  const prompt = Math.max(0, usage.prompt_tokens || 0);
  const completion = Math.max(0, usage.completion_tokens || 0);
  const cached = Math.min(prompt, Math.max(0, usage.cached_tokens ?? 0));
  const thinking = Math.min(completion, Math.max(0, usage.reasoning_tokens ?? 0));
  return {
    regularInput: prompt - cached,
    cached,
    regularOutput: completion - thinking,
    thinking,
    total: prompt + completion,
  };
}

const hoveredMeter = ref<MeterKey | null>(null);
const meterBreakdown = computed(() => splitUsage(costSummary.value?.total_usage));

const meterParts = computed<
  Array<{ key: MeterKey; value: number; color: string; textClass: string }>
>(() => {
  const m = meterBreakdown.value;
  return [
    { key: 'input', value: m.regularInput, color: '#007AFF', textClass: 'text-ink-secondary' },
    {
      key: 'cache',
      value: m.cached,
      color: '#059669',
      textClass: 'text-emerald-700 dark:text-emerald-300',
    },
    {
      key: 'output',
      value: m.regularOutput,
      color: '#0284C7',
      textClass: 'text-sky-700 dark:text-sky-300',
    },
    {
      key: 'thinking',
      value: m.thinking,
      color: '#D97706',
      textClass: 'text-amber-700 dark:text-amber-300',
    },
  ];
});

function meterLabel(key: MeterKey): string {
  return t(`taskDetail.meter.${key}`);
}

function meterPercent(value: number): number {
  const total = meterBreakdown.value.total;
  return total > 0 ? (value / total) * 100 : 0;
}

function meterTitle(key: MeterKey): string {
  const value = meterParts.value.find((part) => part.key === key)?.value ?? 0;
  // `formatPercent` expects a 0..1 ratio, while `meterPercent` already returns 0..100.
  return `${meterLabel(key)} ${formatTokenCount(value)} (${formatPercent(meterPercent(value) / 100)}%)`;
}

function dimmedMeter(key: MeterKey): boolean {
  return hoveredMeter.value !== null && hoveredMeter.value !== key;
}

/* -------------------------------------------------------------------------
   Stage Duration Proportion Bar & Live Telemetry
   ------------------------------------------------------------------------- */
const LLM_STAGE_COLORS = ['#007AFF', '#8B5CF6', '#D97706'] as const;

interface DurationSegment {
  nodeId: string;
  name: string;
  ms: number;
  isEstimated: boolean;
  isRunning: boolean;
  color: string;
  durationText: string;
}

const hoveredDurationNode = ref<string | null>(null);

function formatElapsedClock(ms: number): string {
  const totalSec = Math.max(0, Math.floor(ms / 1000));
  const hours = Math.floor(totalSec / 3600);
  const mins = Math.floor((totalSec % 3600) / 60);
  const secs = totalSec % 60;
  const pad = (n: number) => String(n).padStart(2, '0');
  return hours > 0 ? `${hours}:${pad(mins)}:${pad(secs)}` : `${pad(mins)}:${pad(secs)}`;
}

function durationSegmentColor(node: PipelineNode, llmCounter: number): string {
  if (node.kind === 'extract_audio') {
    return '#64748B';
  }
  if (node.kind === 'asr') {
    return '#6366F1';
  }
  if (node.kind === 'smart_split') {
    return '#0D9488';
  }
  return LLM_STAGE_COLORS[llmCounter % LLM_STAGE_COLORS.length];
}

function parseTimestampMs(raw: string | null | undefined): number | null {
  if (!raw) {
    return null;
  }
  const ts = Date.parse(raw);
  return Number.isFinite(ts) ? ts : null;
}

function stepElapsedMs(nodeId: string): number | null {
  const live = getLiveNodeState(nodeId);
  const run = getNodeRun(nodeId);
  const startedMs = parseTimestampMs(live?.started_at ?? run?.started_at ?? null);
  if (startedMs === null) {
    return null;
  }
  return Math.max(0, nowMs.value - startedMs);
}

function stepRemainingEtaText(nodeId: string): string | null {
  if (getLiveNodeState(nodeId)?.status !== 'running' && getNodeRun(nodeId)?.status !== 'running') {
    return null;
  }
  const progress = liveNodeProgress(nodeId);
  const elapsed = stepElapsedMs(nodeId);
  if (progress === null || elapsed === null || progress < 0.1 || progress >= 0.995 || elapsed < 1000) {
    return null;
  }
  const totalEst = elapsed / progress;
  const remaining = Math.max(0, totalEst - elapsed);
  return formatElapsedClock(remaining);
}

function stepBatchLabel(nodeId: string): string | null {
  const live = getLiveNodeState(nodeId);
  if (!live?.total_batches || live.total_batches <= 0) {
    return null;
  }
  return t('taskDetail.liveTelemetry.batchProgress', {
    completed: live.completed_batches ?? 0,
    total: live.total_batches,
  });
}

function stepLivePartialTokens(nodeId: string): number {
  const usage = getLiveNodeState(nodeId)?.partial_usage;
  if (!usage) {
    return 0;
  }
  return usage.prompt_tokens + usage.completion_tokens;
}

const stageDurationSegments = computed<DurationSegment[]>(() => {
  const out: DurationSegment[] = [];
  let llmIdx = 0;

  for (let i = 0; i < draftNodes.value.length; i++) {
    const node = draftNodes.value[i];
    if (!node.enabled) {
      continue;
    }
    const color = durationSegmentColor(node, llmIdx);
    if (node.kind === 'llm_transform') {
      llmIdx++;
    }

    const displayStatus = resolveDisplayStatus(node, i);
    const run = getNodeRun(node.id);
    const stepCost = resolveStepCost(node.id);
    let ms = 0;
    let isEstimated = false;
    let durationText = '';

    if (displayStatus === 'running') {
      const elapsed = stepElapsedMs(node.id);
      if (elapsed !== null && elapsed > 0) {
        ms = elapsed;
        durationText = formatElapsedClock(elapsed);
      } else if (stepCost?.estimated_duration_ms_max) {
        const min = stepCost.estimated_duration_ms_min ?? stepCost.estimated_duration_ms_max;
        ms = Math.max(100, Math.round((min + stepCost.estimated_duration_ms_max) / 2));
        isEstimated = true;
        durationText = formatDurationRange(min, stepCost.estimated_duration_ms_max) ?? '';
      }
    } else if (run && run.status === 'completed' && run.duration_ms > 0) {
      ms = run.duration_ms;
      durationText = formatStepDuration(ms);
    } else if (stepCost?.estimated_duration_ms_max && stepCost.estimated_duration_ms_max > 0) {
      const min = stepCost.estimated_duration_ms_min ?? stepCost.estimated_duration_ms_max;
      ms = Math.round((min + stepCost.estimated_duration_ms_max) / 2);
      isEstimated = true;
      durationText = formatDurationRange(min, stepCost.estimated_duration_ms_max) ?? '';
    }

    if (ms > 0) {
      out.push({
        nodeId: node.id,
        name: stepDisplayName(node),
        ms,
        isEstimated,
        isRunning: displayStatus === 'running',
        color,
        durationText,
      });
    }
  }
  return out;
});

const stageDurationTotalMs = computed(() =>
  stageDurationSegments.value.reduce((acc, seg) => acc + seg.ms, 0),
);

const stageDurationTotalLabel = computed(() => {
  const segments = stageDurationSegments.value;
  if (segments.length === 0) {
    return '';
  }
  const allEstimated = segments.every((s) => s.isEstimated);
  if (allEstimated && costSummary.value) {
    const estText = formatDurationRange(
      costSummary.value.estimated_total_duration_ms_min,
      costSummary.value.estimated_total_duration_ms_max,
    );
    if (estText) {
      return t('taskDetail.durationBar.totalEstimated', { duration: estText });
    }
  }
  const formatted =
    stageDurationTotalMs.value >= 60_000
      ? formatElapsedClock(stageDurationTotalMs.value)
      : formatStepDuration(stageDurationTotalMs.value);
  return allEstimated
    ? t('taskDetail.durationBar.totalEstimated', { duration: formatted })
    : t('taskDetail.durationBar.totalActual', { duration: formatted });
});

function durationPercent(ms: number): number {
  return stageDurationTotalMs.value > 0 ? (ms / stageDurationTotalMs.value) * 100 : 0;
}

function onDurationSegHover(event: MouseEvent | FocusEvent, seg: DurationSegment): void {
  hoveredDurationNode.value = seg.nodeId;
  const el = event.currentTarget as HTMLElement | null;
  if (!el) {
    return;
  }
  const pct = formatPercent(durationPercent(seg.ms) / 100);
  const tag = seg.isEstimated ? ` (${t('taskDetail.durationBar.estimatedTag')})` : '';
  const detail = `${seg.durationText} · ${pct}%${tag}`;
  updateTooltip(el, seg.name, { detail, placement: 'top', instant: true });
}

function onDurationBarLeave(): void {
  hoveredDurationNode.value = null;
  hideTooltip(true);
}

function onMeterSegEnter(key: MeterKey): void {
  // The native `title` on each segment is the single tooltip source (Spec §R9.4); a floating
  // tooltip here would double-render on hover.
  hoveredMeter.value = key;
}

function onMeterBarLeave(): void {
  hoveredMeter.value = null;
}

/* -------------------------------------------------------------------------
   Selected step + dock tabs
   ------------------------------------------------------------------------- */
const selectedNode = computed<PipelineNode | null>(
  () => draftNodes.value.find((n) => n.id === taskStore.selectedNodeId) ?? null,
);
const selectedIndex = computed(() =>
  selectedNode.value
    ? draftNodes.value.findIndex((n) => n.id === selectedNode.value?.id)
    : -1,
);
/** Only audio extraction has nothing to configure; an ASR node exposes engine overrides. */
const isFixedStage = computed(() => selectedNode.value?.kind === 'extract_audio');
const paramsTabDisabled = computed(() => {
  const node = selectedNode.value;
  if (!node) {
    return true;
  }
  if (node.kind === 'asr') {
    return false;
  }
  return !node.llm_config || isFixedStage.value;
});
const dockTitle = computed(() =>
  selectedNode.value ? `${selectedIndex.value + 1}. ${stepDisplayName(selectedNode.value)}` : '',
);
const selectedNodeId = computed(() => selectedNode.value?.id ?? null);
const selectedLiveError = computed<CoreErrorPayload | null>(() =>
  selectedNodeId.value ? liveNodeError(selectedNodeId.value) : null,
);

function meterCell(value: number): string {
  return value > 0 ? formatTokenCount(value) : '—';
}


watch(
  () => [taskStore.selectedNodeId, paramsTabDisabled.value] as const,
  () => {
    if (paramsTabDisabled.value && dockTab.value === 'params') {
      dockTab.value = 'run';
    }
  },
);

function getNodeRun(nodeId: string): NodeRunRecord | null {
  return taskDetail.value?.node_runs.find((r) => r.node_id === nodeId) ?? null;
}

function getLiveNodeState(nodeId: string): LiveNodeState | null {
  return taskStore.liveNodeStates[nodeId] ?? null;
}

function liveNodeProgress(nodeId: string): number | null {
  const progress = getLiveNodeState(nodeId)?.progress;
  return typeof progress === 'number' && Number.isFinite(progress) ? progress : null;
}

function liveNodeError(nodeId: string): CoreErrorPayload | null {
  return getLiveNodeState(nodeId)?.error ?? null;
}

const invalidationReason = computed(() => taskDetail.value?.invalidation_reason ?? null);
const invalidatedFrom = computed(() => taskDetail.value?.invalidated_from ?? null);
const isAdvisoryDrift = computed(
  () =>
    invalidationReason.value === 'global_asr_changed' ||
    invalidationReason.value === 'cache_missing',
);

const showInvalidationBanner = computed(() => {
  if (isRunning.value || !task.value || task.value.status === 'pending') {
    return false;
  }
  if ((taskDetail.value?.node_runs.length ?? 0) === 0) {
    return false;
  }
  return (
    invalidatedFrom.value !== null &&
    invalidationReason.value !== null &&
    invalidationReason.value !== 'previous_run_incomplete'
  );
});

const invalidatedStepName = computed(() => {
  const idx = invalidatedFrom.value;
  if (idx === null) {
    return '';
  }
  if (!draftNodes.value[idx]) {
    // Topology shrank below `invalidated_from`: fall back to the last known step so the
    // banner never renders empty quotes (`「」` / `""`).
    const fallback = draftNodes.value[draftNodes.value.length - 1];
    return fallback ? stepDisplayName(fallback) : '';
  }
  return stepDisplayName(draftNodes.value[idx]);
});

/** `null` when the invalidation point no longer maps to a step in the (possibly shrunken) draft. */
const bannerRerunStepIndex = computed<number | null>(() =>
  invalidatedFrom.value !== null && invalidatedFrom.value < draftNodes.value.length
    ? invalidatedFrom.value
    : null,
);

function isNodeCacheHit(node: PipelineNode, idx: number): boolean {
  if (!showInvalidationBanner.value || invalidatedFrom.value === null || idx >= invalidatedFrom.value) {
    return false;
  }
  const run = getNodeRun(node.id);
  return run?.status === 'completed' || run?.status === 'skipped';
}

function isNodeWillRerun(node: PipelineNode, idx: number): boolean {
  if (!showInvalidationBanner.value || invalidatedFrom.value === null || idx < invalidatedFrom.value) {
    return false;
  }
  return !isAdvisoryDrift.value && node.enabled;
}

function resolveDisplayStatus(node: PipelineNode, idx: number): NodeStatus {
  const live = getLiveNodeState(node.id);
  if (live) {
    return live.status;
  }
  const run = getNodeRun(node.id);
  if (run?.status === 'running') {
    return 'running';
  }
  if (run?.status === 'failed' || run?.status === 'cancelled') {
    return run.status;
  }
  const hasAnyRuns = run !== null || (taskDetail.value?.node_runs.length ?? 0) > 0;
  const invIdx = invalidatedFrom.value;
  if (
    task.value?.status !== 'pending' &&
    hasAnyRuns &&
    invIdx !== null &&
    idx >= invIdx &&
    !isRunning.value
  ) {
    if (isAdvisoryDrift.value && !hasUnsavedSnapshotChanges.value && run?.status === 'completed') {
      return 'completed';
    }
    if (invalidationReason.value === 'previous_run_incomplete' && !run) {
      return node.enabled ? 'pending' : 'skipped';
    }
    return node.enabled ? 'invalidated' : 'skipped';
  }
  if (run) {
    return run.status;
  }
  return node.enabled ? 'pending' : 'skipped';
}

function resolveStepCost(nodeId: string): StepCostSummary | null {
  const run = getNodeRun(nodeId);
  if (run?.cost_summary) {
    return run.cost_summary;
  }
  return costSummary.value?.steps.find((s) => s.node_id === nodeId) ?? null;
}

function stepDisplayName(node: PipelineNode): string {
  const key = resolveStepI18nKey(node.id, draftNodes.value) ?? node.i18n_key;
  return translateBuiltinName(key, node.name);
}

function breakdownStepName(step: StepCostSummary): string {
  const key =
    resolveStepI18nKey(step.node_id, draftNodes.value) ??
    resolveStepI18nKey(step.node_id, task.value?.workflow_snapshot.nodes);
  return translateBuiltinName(key, step.node_name);
}

function stepSubtitle(node: PipelineNode): string {
  const run = getNodeRun(node.id);
  if (node.kind === 'extract_audio') {
    const trackIdx = task.value?.selected_audio_track ?? 0;
    const track = task.value?.media_probe?.audio_tracks.find(
      (tr) => tr.index === trackIdx,
    );
    if (track) {
      return `FFmpeg · ${t('newTask.audioTrack')} #${track.index + 1} (${track.codec_name.toUpperCase()})`;
    }
    return 'FFmpeg';
  }
  if (node.kind === 'asr') {
    if (run?.backend_used || run?.model_used) {
      return [run.backend_used, run.model_used].filter(Boolean).join(' · ');
    }
    if (configStore.settings.active_asr_mode === 'local') {
      const modelName = configStore.settings.local_asr.model_name.trim();
      return modelName
        ? `${t('models.asrModes.local')} · ${modelName}`
        : t('models.asrModes.local');
    }
    return t('models.asrModes.cloud');
  }
  const parts: string[] = [];
  if (node.llm_config) {
    parts.push(t(`presets.ioModes.${node.llm_config.io_mode}`));
    parts.push(t(`presets.strategies.${node.llm_config.strategy}`));
  }
  const modelLabel =
    run?.model_used ||
    node.llm_config?.model_override_id ||
    configStore.settings.default_llm_model_id;
  if (modelLabel) {
    parts.push(modelLabel);
  }
  if (run && run.batches > 0) {
    parts.push(`${run.batches} ${t('taskDetail.stepDetail.batches')}`);
  }
  if (run && run.status === 'completed' && run.duration_ms > 0) {
    parts.push(formatStepDuration(run.duration_ms));
  }
  return parts.join(' · ');
}

function statusDotClass(status: NodeStatus): string {
  if (status === 'completed') {
    return 'bg-emerald-500';
  }
  if (status === 'running') {
    return 'bg-[var(--accent)] animate-status-pulse';
  }
  if (status === 'failed') {
    return 'bg-rose-500';
  }
  if (status === 'invalidated') {
    return 'bg-amber-500';
  }
  return 'bg-ink-muted/50';
}

function formatStepCostLabel(step: StepCostSummary): string {
  const ps = step.price_state;
  if (ps.kind === 'local_free') {
    return t('cost.localFree');
  }
  if (ps.kind === 'unconfigured') {
    return t('cost.unconfigured');
  }
  const cur = step.currency ?? 'usd';
  if (ps.kind === 'estimated_range') {
    return formatDualCurrencyRange(
      ps.min,
      ps.max,
      cur,
      configStore.effectiveDisplayCurrency,
      configStore.effectiveExchangeRates,
    );
  }
  return formatDualCurrency(
    step.actual_cost ?? 0,
    cur,
    configStore.effectiveDisplayCurrency,
    configStore.effectiveExchangeRates,
  );
}

function formatStepTokenLabel(step: StepCostSummary): string | null {
  if (step.usage) {
    const total = step.usage.prompt_tokens + step.usage.completion_tokens;
    return `${formatTokenCount(total)} tok`;
  }
  if (step.estimated_tokens_max !== null && step.estimated_tokens_min !== null) {
    return t('cost.tokenRange', {
      min: formatTokenCount(step.estimated_tokens_min),
      max: formatTokenCount(step.estimated_tokens_max),
    });
  }
  return null;
}

async function inspectStep(nodeId: string): Promise<void> {
  try {
    if (taskStore.selectedNodeId === nodeId) {
      if (!dockOpen.value) {
        dockOpen.value = true;
        return;
      }
      await taskStore.selectStep(null);
      return;
    }
    dockOpen.value = true;
    await taskStore.selectStep(nodeId);
  } catch (err) {
    appStore.setError(err);
  }
}

/**
 * A freshly inserted node has no run record yet, so the step-detail IPC may reject until the
 * snapshot is saved. Selection itself must still land so the params tab can edit it.
 */
async function selectDraftNode(node: PipelineNode): Promise<void> {
  dockOpen.value = true;
  dockTab.value = 'params';
  try {
    await taskStore.selectStep(node.id);
  } catch {
    /* unsaved nodes legitimately have no step detail to load */
  }
}

function addSmartSplitStep(): void {
  if (isRunning.value || hasSmartSplit.value) {
    return;
  }
  const asrIdx = draftNodes.value.findIndex((n) => n.kind === 'asr');
  const insertAt = asrIdx >= 0 ? asrIdx + 1 : 0;
  const node = createSmartSplitNode();
  draftNodes.value.splice(insertAt, 0, node);
  void selectDraftNode(node);
}

function addCustomLlmStep(): void {
  if (isRunning.value) {
    return;
  }
  const node = createCustomLlmNode(
    draftNodes.value,
    `Step ${draftNodes.value.length + 1}`,
  );
  draftNodes.value.push(node);
  void selectDraftNode(node);
}

function moveNode(index: number, direction: -1 | 1): void {
  if (isRunning.value || !canMoveWorkflowNode(draftNodes.value, index, direction)) {
    return;
  }
  const target = index + direction;
  const tmp = draftNodes.value[index];
  draftNodes.value[index] = draftNodes.value[target];
  draftNodes.value[target] = tmp;
}

function removeNode(index: number): void {
  if (isRunning.value) {
    return;
  }
  const node = draftNodes.value[index];
  if (!node || node.kind === 'extract_audio' || node.kind === 'asr') {
    return;
  }
  draftNodes.value.splice(index, 1);
}

function rerunSelectedStep(): void {
  if (selectedIndex.value < 0) {
    return;
  }
  void handleRerunFromStep(selectedIndex.value);
}

async function saveSnapshotChanges(): Promise<boolean> {
  if (!task.value || isRunning.value || snapshotValidationError.value || savingSnapshot.value) {
    return false;
  }
  savingSnapshot.value = true;
  isSavingSelfSnapshot = true;
  appStore.clearError();
  try {
    await taskStore.updateTaskSnapshot({
      task_id: task.value.id,
      workflow_snapshot: {
        preset_id: task.value.workflow_snapshot.preset_id,
        preset_name: task.value.workflow_snapshot.preset_name,
        nodes: cloneData(draftNodes.value),
      },
      source_language: null,
      target_language: null,
      global_context: draftContext.value.trim(),
      selected_audio_track: null,
      style_template_id: null,
    });
    await taskStore.refreshActiveTask();
    snapshotSavedToast.value = true;
    return true;
  } catch (err) {
    appStore.setError(err);
    return false;
  } finally {
    savingSnapshot.value = false;
    await nextTick();
    isSavingSelfSnapshot = false;
  }
}

function openSaveAsPresetModal(): void {
  if (!task.value || snapshotValidationError.value) {
    return;
  }
  newPresetName.value = `${task.value.title} Flow`;
  presetModalOpen.value = true;
  presetSavedToast.value = false;
}

async function confirmSaveAsPreset(): Promise<void> {
  const trimmed = newPresetName.value.trim();
  if (!trimmed || snapshotValidationError.value || savingPreset.value) {
    return;
  }
  savingPreset.value = true;
  appStore.clearError();
  try {
    await configStore.saveWorkflowPreset({
      id: generateClientId('preset'),
      name: trimmed,
      i18n_key: null,
      description: task.value ? `Cloned from ${task.value.title}` : null,
      is_builtin: false,
      nodes: cloneData(draftNodes.value),
      created_at: new Date().toISOString(),
    });
    presetModalOpen.value = false;
    presetSavedToast.value = true;
  } catch (err) {
    appStore.setError(err);
  } finally {
    savingPreset.value = false;
  }
}

async function handleRerunFromStep(stepIndex: number | null): Promise<void> {
  if (!task.value || isRunning.value || rerunning.value || snapshotValidationError.value) {
    return;
  }
  rerunning.value = true;
  appStore.clearError();
  try {
    if (hasUnsavedSnapshotChanges.value) {
      const ok = await saveSnapshotChanges();
      if (!ok) {
        return;
      }
    }
    await taskStore.rerunFromStep(stepIndex, false);
    await appStore.refreshHistory();
  } catch (err) {
    if (
      err instanceof CoreClientError &&
      err.errorCode === 'proofread_overwrite_requires_confirmation'
    ) {
      pendingRerunRequest.value = { stepIndex };
      return;
    }
    appStore.setError(err);
  } finally {
    rerunning.value = false;
  }
}

function cancelOverwriteRerun(): void {
  pendingRerunRequest.value = null;
}

function closePresetModal(): void {
  if (!savingPreset.value) {
    presetModalOpen.value = false;
  }
}

useEscapeToClose(
  () => pendingRerunRequest.value !== null,
  cancelOverwriteRerun,
  () => !rerunning.value,
);

useEscapeToClose(
  () => presetModalOpen.value,
  closePresetModal,
  () => !savingPreset.value,
);

async function confirmOverwriteRerun(): Promise<void> {
  const req = pendingRerunRequest.value;
  if (!req || rerunning.value) {
    return;
  }
  pendingRerunRequest.value = null;
  rerunning.value = true;
  appStore.clearError();
  try {
    await taskStore.rerunFromStep(req.stepIndex, true);
    await appStore.refreshHistory();
  } catch (err) {
    appStore.setError(err);
  } finally {
    rerunning.value = false;
  }
}

async function copyCachePath(path: string): Promise<void> {
  try {
    await globalThis.navigator?.clipboard?.writeText(path);
    copiedPath.value = path;
  } catch {
    copiedPath.value = path;
  }
}

const activeStepDetail = computed(() =>
  taskStore.activeStepDetail?.node_id === taskStore.selectedNodeId
    ? taskStore.activeStepDetail
    : null,
);
const activeStepRecord = computed(() => activeStepDetail.value?.record ?? null);
/** ASR routing provenance persisted with the node run (null for every other node kind). */
const activeAsrTrace = computed(() => activeStepRecord.value?.asr_trace ?? null);
const asrSamples = computed(() => activeAsrTrace.value?.samples ?? []);
const asrRerunLang = ref('auto');

// Keep the rerun language select in sync with the task being inspected, so switching tasks
// never reruns with the previous task's pinned language.
watch(
  task,
  (next) => {
    asrRerunLang.value = next?.source_language ?? 'auto';
  },
  // Immediate: the dock may mount with a task whose language is already pinned.
  { immediate: true },
);

const asrDecisionLabel = computed(() => {
  const decision = activeAsrTrace.value?.decision;
  return decision ? t(`taskDetail.asrTrace.decisions.${decision}`) : '';
});

/** Index of the ASR node, used by "switch language and rerun from ASR". */
const asrStepIndex = computed(() =>
  task.value ? task.value.workflow_snapshot.nodes.findIndex((node) => node.kind === 'asr') : -1,
);

const asrRerunLangOptions = computed(() => [
  { id: 'auto', label: t('languages.auto') },
  ...SUPPORTED_MAJOR_LANGUAGES.map((code) => ({ id: code, label: t(`languages.${code}`) })),
]);

/** Persists the chosen source language, then reruns from the ASR step (cascades downstream). */
async function rerunFromAsrWithLanguage(): Promise<void> {
  if (!task.value || asrStepIndex.value < 0 || rerunning.value || isRunning.value) {
    return;
  }
  // 'auto' must be sent literally so the backend `clean_source_lang` clears the field; a null
  // here would leave the stale language in place and pin the rerun to the old route.
  const language = asrRerunLang.value === 'auto' ? 'auto' : asrRerunLang.value;
  try {
    await taskStore.updateTaskSnapshot({
      task_id: task.value.id,
      workflow_snapshot: task.value.workflow_snapshot,
      source_language: language,
      target_language: null,
      global_context: null,
      selected_audio_track: null,
      style_template_id: null,
    });
    await handleRerunFromStep(asrStepIndex.value);
  } catch (err) {
    appStore.setError(err);
  }
}
const activeStepUsage = computed(
  () => activeStepRecord.value?.usage ?? activeStepRecord.value?.cost_summary?.usage ?? null,
);
const activeStepCacheRate = computed(() => {
  const costRate = activeStepRecord.value?.cost_summary?.cache_hit_rate;
  if (costRate !== null && costRate !== undefined) {
    return costRate;
  }
  const usage = activeStepUsage.value;
  if (usage && usage.cached_tokens !== null && usage.prompt_tokens > 0) {
    return Math.min(1, Math.max(0, usage.cached_tokens / usage.prompt_tokens));
  }
  return null;
});

interface DiffRow {
  rowKey: string;
  inputCue: SubtitleCue | null;
  outputCue: SubtitleCue | null;
}

const diffStats = computed(() => {
  const inputCues = activeStepDetail.value?.input_doc?.cues ?? [];
  const outputCues = activeStepDetail.value?.output_doc?.cues ?? [];
  const total = Math.max(inputCues.length, outputCues.length);
  const limit = Math.min(total, MAX_DIFF_CUES);
  const outputById = new Map<number, SubtitleCue>();
  for (const cue of outputCues) {
    outputById.set(cue.id, cue);
  }
  const sameCount = inputCues.length > 0 && inputCues.length === outputCues.length;
  const rows: DiffRow[] = [];
  for (let i = 0; i < limit; i++) {
    const inp = inputCues[i] ?? null;
    const out =
      (sameCount && inp ? outputById.get(inp.id) : undefined) ??
      outputCues[i] ??
      null;
    rows.push({
      rowKey: `${i}-${inp?.id ?? 'none'}-${out?.id ?? 'none'}`,
      inputCue: inp,
      outputCue: out,
    });
  }
  return {
    rows,
    total,
    shown: limit,
    hasInput: inputCues.length > 0,
    hasOutput: outputCues.length > 0,
  };
});

async function flushPendingSnapshot(): Promise<boolean> {
  if (!hasUnsavedSnapshotChanges.value) {
    return true;
  }
  return saveSnapshotChanges();
}

defineExpose({
  hasUnsavedChanges: hasUnsavedSnapshotChanges,
  flushPendingSnapshot,
});
</script>

<template>
  <div v-if="task" class="flex flex-1 min-h-0 overflow-hidden">
    <!-- Middle column: cost telemetry + flat pipeline steps -->
    <div class="flex-1 min-w-0 flex flex-col overflow-hidden">
      <div class="fluid-scroll flex-1 min-h-0">
        <div class="stage-inner py-5 space-y-5">
          <!-- Single Expandable Cost & Telemetry Header (mode D) -->
          <section data-testid="task-cost-header" class="clarity-card p-5 space-y-4">
            <div class="flex flex-wrap items-start justify-between gap-4">
              <div class="flex flex-wrap items-start gap-x-9 gap-y-3 min-w-0">
                <div class="space-y-1">
                  <div class="flex flex-wrap items-center gap-2">
                    <Coins class="w-3.5 h-3.5 text-ink-secondary shrink-0" />
                    <span class="text-xs text-ink-muted">{{ t('taskDetail.overviewCost') }}</span>
                    <span
                      v-if="costSummary"
                      class="text-xs font-medium px-2 py-0.5 rounded-full bg-accent-soft text-accent-text"
                    >
                      {{ t(`cost.stage.${costSummary.stage}`) }}
                    </span>
                    <span
                      v-if="costSummary?.has_unconfigured_pricing"
                      class="text-xs font-medium px-2 py-0.5 rounded-full bg-amber-500/15 text-amber-700 dark:text-amber-300"
                    >
                      {{ t('cost.unconfigured') }}
                    </span>
                  </div>
                  <NumericTick
                    data-testid="task-cost-total"
                    :value="costTotalKpiText"
                    class="block text-xl font-semibold tabular-nums text-ink"
                  />
                </div>

                <div class="space-y-1">
                  <div class="text-xs text-ink-muted">{{ t('taskDetail.totalTokens') }}</div>
                  <NumericTick
                    data-testid="task-total-tokens"
                    :value="tokenKpiText"
                    class="block text-xl font-semibold tabular-nums text-ink"
                  />
                </div>

                <div class="space-y-1">
                  <div class="text-xs text-ink-muted">{{ t('taskDetail.cacheHitRate') }}</div>
                  <div class="flex flex-wrap items-baseline gap-2">
                    <NumericTick
                      data-testid="task-cache-hit-rate"
                      :value="cacheHitKpiText"
                      class="text-xl font-semibold tabular-nums"
                      :class="
                        costSummary && costSummary.overall_cache_hit_rate !== null
                          ? 'text-emerald-700 dark:text-emerald-300'
                          : 'text-ink-muted'
                      "
                    />

                    <span
                      v-for="amt in totalCacheSavings"
                      :key="`savings-${amt.currency}`"
                      class="text-xs text-emerald-700 dark:text-emerald-300 tabular-nums"
                    >
                      {{
                        t('cost.cacheSavings', {
                          amount: formatDualCurrency(
                            amt.cache_savings,
                            amt.currency,
                            configStore.effectiveDisplayCurrency,
                            configStore.effectiveExchangeRates,
                          ),
                        })
                      }}
                    </span>
                  </div>
                </div>
              </div>

              <button
                v-if="costSummary && costSummary.steps.length > 0"
                type="button"
                data-testid="cost-breakdown-toggle"
                :aria-expanded="costBreakdownExpanded"
                class="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-[10px] border border-hairline text-xs font-medium text-ink-secondary hover:bg-hover-bg hover:text-ink shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click="costBreakdownExpanded = !costBreakdownExpanded"
              >
                <span>
                  {{ costBreakdownExpanded ? t('newTask.estimatedCostCollapse') : t('newTask.estimatedCostExpand') }}
                </span>
                <ChevronUp v-if="costBreakdownExpanded" class="w-3.5 h-3.5" />
                <ChevronDown v-else class="w-3.5 h-3.5" />
              </button>
            </div>

            <p
              v-if="costSummary?.has_unconfigured_pricing"
              class="text-xs leading-relaxed text-amber-700 dark:text-amber-300"
            >
              {{ t('cost.unconfiguredHint') }}
            </p>

            <!-- 4-segment non-overlapping Context Meter -->
            <div class="space-y-2.5">
              <div
                class="h-2.5 w-full rounded-full overflow-hidden flex gap-0.5 bg-surface-muted"
                @mouseleave="onMeterBarLeave"
              >
                <template v-if="meterBreakdown.total > 0">
                  <div
                    v-for="part in meterParts"
                    :key="part.key"
                    :data-testid="`meter-seg-${part.key}`"
                    class="h-full transition-[width,opacity] duration-normal ease-out-expo"
                    :class="dimmedMeter(part.key) ? 'opacity-30' : 'opacity-100'"
                    :style="{
                      width: `${meterPercent(part.value)}%`,
                      backgroundColor: part.color,
                    }"
                    :title="meterTitle(part.key)"
                    @mouseenter="onMeterSegEnter(part.key)"
                  />
                </template>
                <div v-else class="h-full w-full bg-ink-muted/25" />
              </div>

              <div
                class="flex flex-wrap items-center gap-x-5 gap-y-2 tabular-nums"
                @mouseleave="onMeterBarLeave"
              >
                <span
                  v-for="part in meterParts"
                  :key="part.key"
                  :data-testid="`meter-legend-${part.key}`"
                  class="inline-flex items-center gap-1.5 text-xs transition-opacity duration-fast ease-out-expo"
                  :class="[part.textClass, dimmedMeter(part.key) ? 'opacity-30' : 'opacity-100']"
                  @mouseenter="hoveredMeter = part.key"
                >
                  <span
                    class="w-2 h-2 rounded-full shrink-0"
                    :style="{ backgroundColor: part.color }"
                    aria-hidden="true"
                  />
                  <span>{{ meterLabel(part.key) }} {{ formatTokenCount(part.value) }}</span>
                  <span class="text-ink-muted" :data-testid="`meter-legend-pct-${part.key}`">
                    {{ formatPercent(meterPercent(part.value) / 100) }}%
                  </span>
                </span>
              </div>
            </div>

            <!-- Stage Duration Proportion Bar -->
            <div
              v-if="stageDurationTotalMs > 0"
              data-testid="stage-duration-bar"
              class="pt-3 border-t border-border-soft space-y-2"
            >
              <div class="flex flex-wrap items-center justify-between gap-2">
                <div class="flex items-center gap-2 min-w-0">
                  <Clock class="w-3.5 h-3.5 text-ink-secondary shrink-0" />
                  <span class="text-xs font-medium text-ink-secondary">
                    {{ t('taskDetail.durationBar.title') }}
                  </span>
                  <span
                    v-if="stageDurationSegments.some((s) => s.isEstimated)"
                    class="text-xs px-1.5 py-0.5 rounded-full bg-surface-muted text-ink-muted shrink-0"
                  >
                    {{ t('taskDetail.durationBar.estimatedTag') }}
                  </span>
                </div>
                <span
                  data-testid="stage-duration-total"
                  class="text-xs font-medium tabular-nums text-ink-secondary shrink-0"
                >
                  {{ stageDurationTotalLabel }}
                </span>
              </div>

              <div
                class="h-2 w-full rounded-full overflow-hidden flex gap-0.5 bg-surface-muted"
                @mouseleave="onDurationBarLeave"
              >
                <div
                  v-for="seg in stageDurationSegments"
                  :key="seg.nodeId"
                  :data-testid="`duration-seg-${seg.nodeId}`"
                  tabindex="0"
                  role="img"
                  :aria-label="`${seg.name}: ${seg.durationText}`"
                  class="h-full transition-[width,opacity] duration-normal ease-out-expo focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-[var(--accent)]"
                  :class="
                    hoveredDurationNode !== null && hoveredDurationNode !== seg.nodeId
                      ? 'opacity-30'
                      : 'opacity-100'
                  "
                  :style="{
                    width: `${durationPercent(seg.ms)}%`,
                    backgroundColor: seg.color,
                  }"
                  @mouseenter="onDurationSegHover($event, seg)"
                  @mousemove="onDurationSegHover($event, seg)"
                  @focus="onDurationSegHover($event, seg)"
                  @blur="onDurationBarLeave"
                />
              </div>

              <div
                class="flex flex-wrap items-center gap-x-4 gap-y-1.5 tabular-nums"
                @mouseleave="onDurationBarLeave"
              >
                <span
                  v-for="seg in stageDurationSegments"
                  :key="seg.nodeId"
                  class="inline-flex items-center gap-1.5 text-xs text-ink-secondary transition-opacity duration-fast ease-out-expo"
                  :class="
                    hoveredDurationNode !== null && hoveredDurationNode !== seg.nodeId
                      ? 'opacity-30'
                      : 'opacity-100'
                  "
                  @mouseenter="hoveredDurationNode = seg.nodeId"
                >
                  <span
                    class="w-2 h-2 rounded-full shrink-0"
                    :style="{ backgroundColor: seg.color }"
                    aria-hidden="true"
                  />
                  <span class="truncate max-w-[140px]">{{ seg.name }}</span>
                  <span class="text-ink-muted">{{ seg.durationText }}</span>
                </span>
              </div>
            </div>

            <!-- Per-step breakdown -->
            <AccordionPanel v-if="costSummary && costSummary.steps.length > 0" :open="costBreakdownExpanded">
              <div class="pt-3 border-t border-border-soft overflow-x-auto thin-scroll">
              <table class="clarity-table tabular-nums">
                <thead>
                  <tr>
                    <th>{{ t('cost.stepBreakdown') }}</th>
                    <th>{{ t('taskDetail.meter.input') }}</th>
                    <th>{{ t('taskDetail.meter.cache') }}</th>
                    <th>{{ t('taskDetail.meter.output') }}</th>
                    <th>{{ t('taskDetail.meter.thinking') }}</th>
                    <th class="text-right">{{ t('taskDetail.actualCost') }}</th>
                  </tr>
                </thead>
                <tbody>
                  <tr
                    v-for="step in costSummary.steps"
                    :key="step.node_id"
                    :data-testid="`cost-step-${step.node_id}`"
                  >
                    <td class="font-medium text-ink">
                      <span class="inline-block max-w-[180px] truncate align-middle">{{ breakdownStepName(step) }}</span>
                    </td>
                    <td>{{ meterCell(splitUsage(step.usage).regularInput) }}</td>
                    <td class="text-emerald-700 dark:text-emerald-300">
                      {{ meterCell(splitUsage(step.usage).cached) }}
                    </td>
                    <td>{{ meterCell(splitUsage(step.usage).regularOutput) }}</td>
                    <td class="text-amber-700 dark:text-amber-300">
                      {{ meterCell(splitUsage(step.usage).thinking) }}
                    </td>
                    <td
                      class="text-right font-medium"
                      :class="
                        step.price_state.kind === 'local_free'
                          ? 'text-emerald-700 dark:text-emerald-300'
                          : step.price_state.kind === 'unconfigured'
                            ? 'text-amber-700 dark:text-amber-300'
                            : 'text-ink'
                      "
                    >
                      {{ formatStepCostLabel(step) }}
                    </td>
                  </tr>
                </tbody>
              </table>
              </div>
            </AccordionPanel>
          </section>

          <ToastBanner :message="toastMessage" tone="success" @close="clearToast" />

          <!-- Flat pipeline step list (mode C) -->
          <section class="clarity-card overflow-hidden">
            <div class="px-5 py-3.5 border-b border-border-soft flex flex-wrap items-center justify-between gap-3">
              <div class="flex items-center gap-2.5 min-w-0">
                <h2 class="text-sm font-semibold text-ink">{{ t('newTask.pipelinePreview') }}</h2>
                <span
                  v-if="hasUnsavedSnapshotChanges"
                  class="text-xs px-2 py-0.5 rounded-full bg-amber-500/15 text-amber-700 dark:text-amber-300 whitespace-nowrap"
                >
                  {{ t('taskDetail.unsavedSnapshotHint') }}
                </span>
              </div>

              <div class="flex flex-wrap items-center gap-2">
                <button
                  v-if="!hasSmartSplit"
                  type="button"
                  data-testid="add-smart-split-step-btn"
                  :disabled="isRunning"
                  class="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg disabled:opacity-45 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="addSmartSplitStep"
                >
                  <Plus class="w-3.5 h-3.5" />
                  <span>{{ t('presets.addSmartSplit') }}</span>
                </button>

                <button
                  type="button"
                  data-testid="add-llm-step-btn"
                  :disabled="isRunning"
                  class="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg disabled:opacity-45 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="addCustomLlmStep"
                >
                  <Plus class="w-3.5 h-3.5" />
                  <span>{{ t('taskDetail.addNode') }}</span>
                </button>

                <button
                  type="button"
                  data-testid="save-as-preset-btn"
                  :disabled="Boolean(snapshotValidationError)"
                  class="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-[10px] border border-hairline bg-surface text-xs font-medium text-ink-secondary hover:text-ink hover:bg-hover-bg disabled:opacity-45 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="openSaveAsPresetModal"
                >
                  <BookmarkPlus class="w-3.5 h-3.5" />
                  <span>{{ t('taskDetail.saveAsPreset') }}</span>
                </button>

                <button
                  type="button"
                  data-testid="save-snapshot-btn"
                  :disabled="isRunning || Boolean(snapshotValidationError) || !hasUnsavedSnapshotChanges || savingSnapshot"
                  class="btn-accent inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-semibold focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="saveSnapshotChanges"
                >
                  <Save class="w-3.5 h-3.5" />
                  <span>{{ t('taskDetail.saveSnapshot') }}</span>
                </button>
              </div>
            </div>

            <div
              v-if="showInvalidationBanner"
              data-testid="invalidation-reason-banner"
              class="px-5 py-2.5 border-b border-border-soft flex flex-wrap items-center justify-between gap-2 text-xs"
              :class="
                isAdvisoryDrift
                  ? 'bg-sky-500/10 text-sky-700 dark:text-sky-300'
                  : 'bg-amber-500/12 text-amber-700 dark:text-amber-300'
              "
            >
              <div class="flex items-start gap-2 min-w-0 flex-1">
                <Info v-if="isAdvisoryDrift" class="w-4 h-4 shrink-0 mt-0.5" />
                <AlertTriangle v-else class="w-4 h-4 shrink-0 mt-0.5" />
                <span class="leading-relaxed">
                  {{
                    t(`taskDetail.invalidation.reasons.${invalidationReason}`, {
                      step: invalidatedStepName,
                    })
                  }}
                </span>
              </div>
              <button
                type="button"
                data-testid="invalidation-rerun-btn"
                :disabled="rerunning || Boolean(snapshotValidationError)"
                class="inline-flex items-center gap-1 px-2.5 py-1 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg disabled:opacity-45 shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click="handleRerunFromStep(bannerRerunStepIndex)"
              >
                <RotateCcw class="w-3 h-3" />
                <span>{{ t('taskDetail.invalidation.rerunAffected') }}</span>
              </button>
            </div>

            <div
              v-if="snapshotValidationError"
              class="px-5 py-2 bg-rose-500/10 text-xs text-rose-700 dark:text-rose-300 border-b border-border-soft"
            >
              {{ t('presets.validationError') }}: {{ snapshotValidationError }}
            </div>

            <details class="clarity-details border-b border-border-soft">
              <summary class="px-5 py-2.5 flex items-center gap-2 text-xs font-medium text-ink-secondary">
                <ChevronRight class="chev w-3.5 h-3.5 shrink-0" />
                <span>{{ t('taskDetail.globalContext') }}</span>
              </summary>
              <div class="px-5 pb-3.5 pt-1">
                <textarea
                  v-model="draftContext"
                  data-testid="task-global-context"
                  rows="2"
                  :disabled="isRunning"
                  :placeholder="t('newTask.globalContextPlaceholder')"
                  class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] disabled:opacity-60"
                />
              </div>
            </details>

            <div class="divide-y divide-border-soft">
              <div
                v-for="(node, idx) in draftNodes"
                :key="node.id"
                :data-testid="`step-card-${node.id}`"
                class="cursor-pointer"
                :class="taskStore.selectedNodeId === node.id ? 'bg-active-bg' : 'hover:bg-hover-bg'"
                @click="inspectStep(node.id)"
              >
                <div class="px-5 py-3 flex flex-wrap items-center justify-between gap-x-3 gap-y-2">
                  <button
                    type="button"
                    :data-testid="`inspect-step-${node.id}`"
                    class="flex items-center gap-3 min-w-0 flex-1 basis-44 text-left focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] rounded-[8px]"
                    @click.stop="inspectStep(node.id)"
                  >
                    <span
                      v-if="resolveDisplayStatus(node, idx) === 'completed'"
                      :data-testid="`step-status-dot-${node.id}`"
                      data-checked="true"
                      class="w-4 h-4 shrink-0 inline-flex items-center justify-center rounded-full bg-emerald-500 text-white check-pop"
                      aria-hidden="true"
                    >
                      <svg
                        class="w-3 h-3"
                        viewBox="0 0 16 16"
                        fill="none"
                        stroke="currentColor"
                        stroke-width="2"
                        stroke-linecap="round"
                        stroke-linejoin="round"
                      >
                        <path class="check-path" pathLength="24" d="M3.5 8.4 6.6 11.4 12.5 4.8" />
                      </svg>
                    </span>
                    <span
                      v-else
                      :data-testid="`step-status-dot-${node.id}`"
                      class="w-4 h-4 shrink-0 inline-flex items-center justify-center"
                      aria-hidden="true"
                    >
                      <span
                        class="w-2 h-2 rounded-full"
                        :class="statusDotClass(resolveDisplayStatus(node, idx))"
                      />
                    </span>

                    <div class="min-w-0 flex-1 space-y-0.5">
                      <div class="flex items-center gap-2 min-w-0 flex-wrap">
                        <span class="text-xs font-semibold tabular-nums text-ink-muted shrink-0">
                          {{ idx + 1 }}.
                        </span>
                        <span
                          class="text-sm font-semibold truncate min-w-0"
                          :class="[
                            node.enabled ? 'text-ink' : 'text-ink-muted line-through',
                            taskStore.selectedNodeId === node.id ? 'text-active-fg' : '',
                          ]"
                        >
                          {{ stepDisplayName(node) }}
                        </span>
                        <span
                          :data-testid="`step-status-${node.id}`"
                          class="text-xs px-2 py-0.5 rounded-full border font-medium shrink-0 tabular-nums"
                          :class="statusBadgeClass(resolveDisplayStatus(node, idx))"
                        >
                          {{ t(`status.${resolveDisplayStatus(node, idx)}`) }}
                          <template
                            v-if="
                              resolveDisplayStatus(node, idx) === 'running' &&
                              liveNodeProgress(node.id) !== null
                            "
                          >
                            · {{ formatPercent(liveNodeProgress(node.id)!) }}%
                          </template>
                        </span>
                        <span
                          v-if="isNodeCacheHit(node, idx)"
                          :data-testid="`step-cache-tag-${node.id}`"
                          class="text-xs px-2 py-0.5 rounded-full bg-emerald-500/12 text-emerald-700 dark:text-emerald-300 font-medium shrink-0"
                        >
                          {{ t('taskDetail.invalidation.cacheHit') }}
                        </span>
                        <span
                          v-else-if="isNodeWillRerun(node, idx)"
                          :data-testid="`step-rerun-tag-${node.id}`"
                          class="text-xs px-2 py-0.5 rounded-full bg-amber-500/15 text-amber-700 dark:text-amber-300 font-medium shrink-0"
                        >
                          {{ t('taskDetail.invalidation.willRerun') }}
                        </span>
                      </div>

                      <div
                        v-if="resolveDisplayStatus(node, idx) === 'running'"
                        class="flex flex-wrap items-center gap-x-2.5 gap-y-1 text-xs tabular-nums text-ink-secondary"
                      >
                        <span
                          v-if="stepElapsedMs(node.id) !== null"
                          :data-testid="`step-elapsed-${node.id}`"
                          class="text-ink-secondary"
                        >
                          {{
                            t('taskDetail.liveTelemetry.elapsed', {
                              time: formatElapsedClock(stepElapsedMs(node.id)!),
                            })
                          }}
                        </span>
                        <span
                          v-if="stepRemainingEtaText(node.id)"
                          :data-testid="`step-eta-${node.id}`"
                          class="text-ink-muted"
                        >
                          {{
                            t('taskDetail.liveTelemetry.etaRemaining', {
                              eta: stepRemainingEtaText(node.id),
                            })
                          }}
                        </span>
                        <span
                          v-if="stepBatchLabel(node.id)"
                          :data-testid="`step-batches-${node.id}`"
                          class="text-ink-secondary font-medium"
                        >
                          {{ stepBatchLabel(node.id) }}
                        </span>
                        <span
                          v-if="stepLivePartialTokens(node.id) > 0"
                          :data-testid="`step-partial-tokens-${node.id}`"
                          class="text-accent-text font-medium"
                        >
                          {{ formatTokenCount(stepLivePartialTokens(node.id)) }} tok
                        </span>
                      </div>

                      <div v-if="stepSubtitle(node)" class="text-xs text-ink-muted truncate">
                        {{ stepSubtitle(node) }}
                      </div>
                    </div>
                  </button>

                  <div class="flex items-center gap-2 shrink-0" @click.stop>
                    <div
                      v-if="resolveStepCost(node.id)"
                      class="text-right tabular-nums mr-1 hidden xl:block"
                    >
                      <div class="text-xs font-medium text-ink">
                        {{ formatStepCostLabel(resolveStepCost(node.id)!) }}
                      </div>
                      <div v-if="formatStepTokenLabel(resolveStepCost(node.id)!)" class="text-xs text-ink-muted">
                        {{ formatStepTokenLabel(resolveStepCost(node.id)!) }}
                      </div>
                    </div>

                    <label
                      v-if="node.kind === 'smart_split' || node.kind === 'llm_transform'"
                      class="inline-flex items-center gap-1.5 text-xs text-ink-secondary cursor-pointer"
                    >
                      <span class="clarity-switch">
                        <input
                          v-model="node.enabled"
                          :data-testid="`step-toggle-${node.id}`"
                          :aria-label="node.enabled ? t('taskDetail.nodeEnabled') : t('taskDetail.nodeDisabled')"
                          type="checkbox"
                          :disabled="isRunning"
                        />
                        <span class="clarity-switch-track" aria-hidden="true" />
                      </span>
                      <span class="hidden 2xl:inline">
                        {{ node.enabled ? t('taskDetail.nodeEnabled') : t('taskDetail.nodeDisabled') }}
                      </span>
                    </label>

                    <template v-if="!isRunning && node.kind !== 'extract_audio' && node.kind !== 'asr'">
                      <button
                        type="button"
                        :data-testid="`move-up-${node.id}`"
                        :disabled="!canMoveWorkflowNode(draftNodes, idx, -1)"
                        :aria-label="t('taskDetail.moveUp')"
                        class="p-1.5 rounded-[8px] border border-hairline text-ink-secondary hover:bg-hover-bg disabled:opacity-35 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                        @click="moveNode(idx, -1)"
                      >
                        <ArrowUp class="w-3.5 h-3.5" />
                      </button>
                      <button
                        type="button"
                        :data-testid="`move-down-${node.id}`"
                        :disabled="!canMoveWorkflowNode(draftNodes, idx, 1)"
                        :aria-label="t('taskDetail.moveDown')"
                        class="p-1.5 rounded-[8px] border border-hairline text-ink-secondary hover:bg-hover-bg disabled:opacity-35 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                        @click="moveNode(idx, 1)"
                      >
                        <ArrowDown class="w-3.5 h-3.5" />
                      </button>
                      <button
                        type="button"
                        :data-testid="`delete-node-${node.id}`"
                        :aria-label="t('taskDetail.deleteNode')"
                        class="p-1.5 rounded-[8px] border border-hairline text-rose-600 dark:text-rose-400 hover:bg-rose-500/10 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                        @click="removeNode(idx)"
                      >
                        <Trash2 class="w-3.5 h-3.5" />
                      </button>
                    </template>

                    <button
                      type="button"
                      :data-testid="`rerun-step-${idx}`"
                      :disabled="isRunning || rerunning || Boolean(snapshotValidationError)"
                      :aria-label="t('taskDetail.rerunFromHere')"
                      :title="t('taskDetail.rerunFromHere')"
                      class="inline-flex items-center gap-1 px-2.5 py-1 rounded-[8px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg disabled:opacity-40 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                      @click="handleRerunFromStep(idx)"
                    >
                      <RotateCcw class="w-3 h-3" />
                      <span class="hidden 2xl:inline">{{ t('taskDetail.rerunFromHere') }}</span>
                    </button>
                  </div>
                </div>

                <div
                  v-if="resolveDisplayStatus(node, idx) === 'running' && liveNodeProgress(node.id) !== null"
                  class="px-5 pb-2.5"
                >
                  <div class="h-1.5 w-full rounded-full overflow-hidden bg-surface-muted progress-shimmer">
                    <div
                      class="h-full w-full rounded-full bg-[var(--accent)] progress-track-scale"
                      :style="{
                        transform: `scaleX(${Math.max(0.02, Math.min(1, liveNodeProgress(node.id)!))})`,
                      }"
                    />
                  </div>
                </div>

                <div
                  v-if="resolveDisplayStatus(node, idx) === 'failed' && liveNodeError(node.id)"
                  :data-testid="`step-live-error-${node.id}`"
                  class="mx-5 mb-3 px-3 py-1.5 rounded-[8px] bg-rose-500/10 border border-rose-500/25 text-xs text-rose-700 dark:text-rose-300"
                >
                  {{ translateCoreError(liveNodeError(node.id)!) }}
                </div>
              </div>
            </div>
          </section>
        </div>
      </div>
    </div>

    <!-- Docked step inspector: run details or node params -->
    <ResizableRightDock
      storage-key="dock-width-pipeline"
      :open="dockOpen"
      :default-width="390"
      :min-width="300"
      :resizer-label="t('dock.resizerTitle')"
    >
      <template #header>
        <div class="min-w-0 flex flex-col gap-2 w-full">
          <h3 class="text-sm font-semibold text-ink truncate" :title="dockTitle || undefined">
            {{ dockTitle || t('taskDetail.stepDetail.title') }}
          </h3>
          <SegmentedControl
            v-if="selectedNode"
            :model-value="paramsTabDisabled ? 'run' : dockTab"
            :options="dockTabOptions"
            size="sm"
            stretch
            class="border border-hairline"
            @update:model-value="(id) => (dockTab = id as 'run' | 'params')"
          />
        </div>
      </template>

      <div data-testid="step-detail-panel" class="space-y-4">
        <template v-if="dockTab === 'run' || paramsTabDisabled">
          <div v-if="taskStore.loadingStep" class="text-xs text-ink-muted py-2">
            {{ t('common.loading') }}
          </div>

          <div
            v-else-if="
              !selectedNode ||
              (!activeStepDetail && !selectedLiveError) ||
              (activeStepDetail &&
                !activeStepRecord &&
                !activeStepDetail.input_doc &&
                !activeStepDetail.output_doc &&
                !selectedLiveError)
            "
            class="text-xs text-ink-muted py-2"
          >
            {{ t('taskDetail.stepDetail.empty') }}
          </div>

          <template v-else>
            <!-- Telemetry Metadata -->
            <div v-if="activeStepRecord" class="grid grid-cols-2 gap-2.5">
              <div
                v-if="activeStepRecord.model_used"
                class="px-3 py-2 rounded-[10px] bg-surface-muted/60 space-y-0.5 min-w-0"
              >
                <div class="text-xs text-ink-muted">{{ t('taskDetail.stepDetail.modelUsed') }}</div>
                <div class="text-[13px] font-medium text-ink truncate">{{ activeStepRecord.model_used }}</div>
              </div>

              <div
                v-if="activeStepRecord.backend_used"
                class="px-3 py-2 rounded-[10px] bg-surface-muted/60 space-y-0.5 min-w-0"
              >
                <div class="text-xs text-ink-muted">{{ t('taskDetail.stepDetail.backendUsed') }}</div>
                <div class="text-[13px] font-medium text-ink truncate">{{ activeStepRecord.backend_used }}</div>
              </div>

              <div class="px-3 py-2 rounded-[10px] bg-surface-muted/60 space-y-0.5">
                <div class="text-xs text-ink-muted">{{ t('taskDetail.stepDetail.duration') }}</div>
                <div class="text-[13px] font-medium tabular-nums text-ink">
                  {{ formatStepDuration(activeStepRecord.duration_ms) }}
                </div>
              </div>

              <div class="px-3 py-2 rounded-[10px] bg-surface-muted/60 space-y-0.5">
                <div class="text-xs text-ink-muted">{{ t('taskDetail.stepDetail.batches') }}</div>
                <div class="text-[13px] font-medium tabular-nums text-ink">{{ activeStepRecord.batches }}</div>
              </div>

              <div class="px-3 py-2 rounded-[10px] bg-surface-muted/60 space-y-0.5">
                <div class="text-xs text-ink-muted">{{ t('taskDetail.stepDetail.retries') }}</div>
                <div class="text-[13px] font-medium tabular-nums text-ink">{{ activeStepRecord.retries }}</div>
              </div>
            </div>

            <!-- ASR routing provenance (two-layer decoupled routing) -->
            <section
              v-if="activeAsrTrace"
              data-testid="asr-trace-panel"
              class="space-y-2 px-3 py-2.5 rounded-[10px] border border-hairline bg-surface-muted/50"
            >
              <div class="flex flex-wrap items-center justify-between gap-2">
                <span class="text-xs font-medium text-ink">{{ t('taskDetail.asrTrace.title') }}</span>
                <span
                  data-testid="asr-trace-decision"
                  class="px-1.5 py-0.5 rounded-[6px] border border-sky-500/30 bg-sky-500/12 text-xs text-sky-700 dark:text-sky-300"
                >
                  {{ asrDecisionLabel }}
                </span>
              </div>
              <dl class="grid grid-cols-1 sm:grid-cols-2 gap-x-3 gap-y-1 text-xs">
                <div class="flex gap-1 min-w-0">
                  <dt class="text-ink-muted shrink-0">{{ t('taskDetail.asrTrace.engine') }}</dt>
                  <dd class="text-ink truncate" :title="activeAsrTrace.engine_path">
                    {{ activeAsrTrace.engine_display }}
                  </dd>
                </div>
                <div class="flex gap-1 min-w-0">
                  <dt class="text-ink-muted shrink-0">{{ t('taskDetail.asrTrace.langParam') }}</dt>
                  <dd class="text-ink tabular-nums">{{ activeAsrTrace.lang_param ?? 'auto' }}</dd>
                </div>
                <div class="flex gap-1 min-w-0 sm:col-span-2">
                  <dt class="text-ink-muted shrink-0">{{ t('taskDetail.asrTrace.path') }}</dt>
                  <dd class="text-ink font-mono break-all">{{ activeAsrTrace.engine_path }}</dd>
                </div>
                <div
                  v-if="activeAsrTrace.resolved_model_ref"
                  class="flex gap-1 min-w-0 sm:col-span-2"
                >
                  <dt class="text-ink-muted shrink-0">{{ t('taskDetail.asrTrace.modelRef') }}</dt>
                  <dd class="text-ink font-mono break-all">{{ activeAsrTrace.resolved_model_ref }}</dd>
                </div>
              </dl>
              <p class="text-xs text-ink-muted leading-relaxed">
                {{ t('taskDetail.asrTrace.preLid') }}: {{ activeAsrTrace.pre_lid_summary }}
              </p>
              <p
                v-if="activeAsrTrace.degraded_reason"
                class="text-xs text-amber-700 dark:text-amber-300 leading-relaxed"
              >
                {{ t('taskDetail.asrTrace.degraded') }}: {{ activeAsrTrace.degraded_reason }}
              </p>

              <table
                v-if="asrSamples.length > 0"
                data-testid="asr-trace-samples-table"
                class="w-full text-xs tabular-nums"
              >
                <thead class="text-ink-muted">
                  <tr class="text-left">
                    <th class="py-1 font-medium">{{ t('taskDetail.asrTrace.position') }}</th>
                    <th class="py-1 font-medium">{{ t('taskDetail.asrTrace.range') }}</th>
                    <th class="py-1 font-medium">{{ t('taskDetail.asrTrace.lang') }}</th>
                    <th class="py-1 font-medium text-right">{{ t('taskDetail.asrTrace.probability') }}</th>
                    <th class="py-1 font-medium text-right">{{ t('taskDetail.asrTrace.rms') }}</th>
                  </tr>
                </thead>
                <tbody>
                  <tr
                    v-for="sample in asrSamples"
                    :key="`${sample.position_label}-${sample.start_ms}`"
                    class="border-t border-soft"
                  >
                    <td class="py-1 text-ink">{{ sample.position_label }}</td>
                    <td class="py-1 text-ink-secondary">
                      {{ formatStepDuration(sample.start_ms) }}–{{ formatStepDuration(sample.end_ms) }}
                      <span v-if="sample.shifted" class="text-ink-muted">· {{ t('taskDetail.asrTrace.shifted') }}</span>
                    </td>
                    <td class="py-1 text-ink">{{ sample.detected_lang || '—' }}</td>
                    <td class="py-1 text-ink text-right">{{ sample.probability.toFixed(2) }}</td>
                    <td class="py-1 text-ink-secondary text-right">{{ sample.rms_dbfs.toFixed(1) }}</td>
                  </tr>
                </tbody>
              </table>

              <div class="flex flex-wrap items-center gap-2">
                <select
                  v-model="asrRerunLang"
                  data-testid="asr-rerun-lang-select"
                  class="rounded-[8px] border border-hairline bg-surface px-2 py-1.5 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  :aria-label="t('taskDetail.asrTrace.rerunLang')"
                >
                  <option v-for="option in asrRerunLangOptions" :key="option.id" :value="option.id">
                    {{ option.label }}
                  </option>
                </select>
                <button
                  type="button"
                  data-testid="asr-rerun-btn"
                  class="px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  :disabled="rerunning || isRunning"
                  @click="rerunFromAsrWithLanguage"
                >
                  {{ t('taskDetail.asrTrace.rerun') }}
                </button>
              </div>
            </section>

            <!-- Token & Prompt Cache Telemetry -->
            <div
              v-if="activeStepUsage"
              class="flex flex-wrap items-center gap-x-3 gap-y-1 px-3 py-2 rounded-[10px] bg-surface-muted/50 text-xs tabular-nums"
            >
              <span class="font-medium text-ink-secondary">
                {{ t('taskDetail.stepDetail.tokens') }}:
              </span>
              <span class="text-ink">
                {{ t('cost.promptTokens', { count: formatTokenCount(activeStepUsage.prompt_tokens) }) }}
              </span>
              <span class="text-ink">
                {{ t('cost.completionTokens', { count: formatTokenCount(activeStepUsage.completion_tokens) }) }}
              </span>
              <span
                v-if="activeStepUsage.cached_tokens !== null"
                class="text-emerald-700 dark:text-emerald-300 font-medium"
              >
                {{ t('taskDetail.stepDetail.cacheHits') }}: {{ formatTokenCount(activeStepUsage.cached_tokens) }}
                <template v-if="activeStepCacheRate !== null">
                  ({{ formatPercent(activeStepCacheRate) }}%)
                </template>
              </span>
              <span
                v-if="activeStepUsage.reasoning_tokens !== null && activeStepUsage.reasoning_tokens > 0"
                class="text-amber-700 dark:text-amber-300"
              >
                {{ t('taskDetail.stepDetail.reasoningTokens') }}: {{ formatTokenCount(activeStepUsage.reasoning_tokens) }}
              </span>
            </div>

            <!-- ASR timestamp granularity & language badge -->
            <div
              v-if="selectedNode?.kind === 'asr' && activeStepDetail?.output_doc"
              class="flex flex-wrap items-center gap-2 text-xs text-ink-secondary"
            >
              <span class="px-2 py-0.5 rounded-full bg-surface-muted border border-hairline">
                {{
                  activeStepDetail.output_doc.has_word_timestamps
                    ? t('taskDetail.stepDetail.wordTimestamps')
                    : t('taskDetail.stepDetail.segmentTimestamps')
                }}
              </span>
              <span
                v-if="activeStepDetail.output_doc.language"
                class="px-2 py-0.5 rounded-full bg-surface-muted border border-hairline"
              >
                {{ activeStepDetail.output_doc.language }}
              </span>
            </div>

            <!-- Sanitized error & log summary -->
            <div
              v-if="activeStepRecord?.sanitized_error || selectedLiveError"
              data-testid="step-error-log"
              class="px-3 py-2 rounded-[10px] bg-rose-500/10 border border-rose-500/25 text-xs text-rose-700 dark:text-rose-300 whitespace-pre-wrap break-words"
            >
              <div class="font-semibold mb-0.5">{{ t('taskDetail.stepDetail.errorLog') }}</div>
              {{
                activeStepRecord?.sanitized_error ||
                (selectedLiveError ? translateCoreError(selectedLiveError) : '')
              }}
            </div>

            <div
              v-if="activeStepRecord?.log_summary"
              class="text-xs text-ink-secondary break-words"
            >
              <span class="font-medium">{{ t('taskDetail.stepDetail.logSummary') }}:</span>
              {{ activeStepRecord.log_summary }}
            </div>

            <!-- Cache path -->
            <div
              v-if="activeStepDetail?.cache_path || activeStepRecord?.output_cache_path"
              class="flex items-center justify-between gap-2 px-3 py-2 rounded-[10px] border border-hairline bg-surface-muted/40 text-xs"
            >
              <div class="min-w-0 flex-1 truncate text-ink-secondary">
                <span class="font-medium text-ink mr-1.5">{{ t('taskDetail.stepDetail.cachePath') }}:</span>
                <span
                  class="font-mono"
                  :title="activeStepDetail?.cache_path || activeStepRecord?.output_cache_path || undefined"
                >
                  {{ activeStepDetail?.cache_path || activeStepRecord?.output_cache_path }}
                </span>
              </div>
              <button
                type="button"
                class="inline-flex items-center gap-1 px-2 py-1 rounded-[8px] border border-hairline text-xs font-medium text-ink-secondary hover:bg-hover-bg shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click="copyCachePath(activeStepDetail?.cache_path || activeStepRecord?.output_cache_path || '')"
              >
                <Check
                  v-if="copiedPath === (activeStepDetail?.cache_path || activeStepRecord?.output_cache_path)"
                  class="w-3 h-3 text-emerald-600"
                />
                <Copy v-else class="w-3 h-3" />
                <span>
                  {{
                    copiedPath === (activeStepDetail?.cache_path || activeStepRecord?.output_cache_path)
                      ? t('taskDetail.copied')
                      : t('taskDetail.copyPath')
                  }}
                </span>
              </button>
            </div>

            <!-- Side-by-Side Subtitle Diff Preview -->
            <div data-testid="step-diff-comparison" class="space-y-2">
              <div
                v-if="diffStats.total > diffStats.shown"
                class="text-xs text-ink-muted"
              >
                {{ t('taskDetail.stepDetail.diffTruncated', { shown: diffStats.shown, total: diffStats.total }) }}
              </div>

              <div
                v-if="diffStats.rows.length === 0"
                class="text-xs text-ink-muted py-2"
              >
                {{ t('taskDetail.stepDetail.noDiffChanges') }}
              </div>

              <div v-else class="max-h-72 overflow-y-auto thin-scroll rounded-[10px] border border-hairline divide-y divide-border-soft">
                <div
                  class="grid text-xs font-medium text-ink-muted bg-surface-muted/70 px-3 py-1.5 sticky top-0"
                  :class="diffStats.hasInput && diffStats.hasOutput ? 'grid-cols-2 gap-2' : 'grid-cols-1'"
                >
                  <div v-if="diffStats.hasInput">{{ t('taskDetail.stepDetail.inputPreview') }}</div>
                  <div v-if="diffStats.hasOutput">{{ t('taskDetail.stepDetail.outputPreview') }}</div>
                </div>

                <div
                  v-for="row in diffStats.rows"
                  :key="row.rowKey"
                  class="grid px-3 py-2 text-[13px] bg-surface"
                  :class="diffStats.hasInput && diffStats.hasOutput ? 'grid-cols-2 gap-2' : 'grid-cols-1'"
                >
                  <div v-if="diffStats.hasInput" class="space-y-0.5 min-w-0">
                    <template v-if="row.inputCue">
                      <div class="text-xs text-ink-muted tabular-nums">
                        #{{ row.inputCue.id }}
                        · {{ formatCueTimestamp(row.inputCue.start_ms) }} → {{ formatCueTimestamp(row.inputCue.end_ms) }}
                      </div>
                      <div class="text-ink break-words">
                        {{ row.inputCue.source_text }}
                      </div>
                      <div v-if="row.inputCue.target_text" class="text-ink-secondary break-words">
                        {{ row.inputCue.target_text }}
                      </div>
                    </template>
                  </div>

                  <div v-if="diffStats.hasOutput" class="space-y-0.5 min-w-0">
                    <template v-if="row.outputCue">
                      <div class="text-xs text-ink-muted tabular-nums">
                        #{{ row.outputCue.id }}
                        · {{ formatCueTimestamp(row.outputCue.start_ms) }} → {{ formatCueTimestamp(row.outputCue.end_ms) }}
                      </div>
                      <div class="text-ink break-words">
                        {{ row.outputCue.source_text }}
                      </div>
                      <div v-if="row.outputCue.target_text" class="text-ink font-medium break-words">
                        {{ row.outputCue.target_text }}
                      </div>
                    </template>
                  </div>
                </div>
              </div>
            </div>
          </template>
        </template>

        <NodeParamsForm
          v-else-if="selectedNode"
          :node="selectedNode"
          :readonly="isRunning"
          :all-models="allModels"
          :prompt-test-id="`node-prompt-${selectedNode.id}`"
        />
      </div>

      <template #footer>
        <div v-if="selectedNode" class="flex items-center justify-between gap-2">
          <span class="text-xs text-ink-muted truncate">{{ t('taskDetail.upstreamCacheReuse') }}</span>
          <button
            type="button"
            data-testid="dock-rerun-step-btn"
            :disabled="isRunning || rerunning || Boolean(snapshotValidationError)"
            class="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg disabled:opacity-40 shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="rerunSelectedStep"
          >
            <RotateCcw class="w-3 h-3" />
            <span>{{ t('taskDetail.rerunFromHere') }}</span>
          </button>
        </div>
      </template>
    </ResizableRightDock>

    <!-- Proofread Overwrite Confirmation Modal -->
    <Transition name="modal">
    <div
      v-if="pendingRerunRequest !== null"
      class="fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-4"
      @click.self="cancelOverwriteRerun"
    >
      <div
        data-testid="proofread-overwrite-modal"
        role="dialog"
        aria-modal="true"
        aria-labelledby="proofread-overwrite-title"
        class="clarity-panel w-full max-w-md p-5 space-y-4"
      >
        <div class="flex items-start gap-3">
          <div class="w-9 h-9 rounded-[10px] bg-amber-500/15 text-amber-600 dark:text-amber-400 flex items-center justify-center shrink-0">
            <AlertTriangle class="w-5 h-5" />
          </div>
          <div class="space-y-1">
            <h3 id="proofread-overwrite-title" class="text-base font-semibold text-ink">
              {{ t('taskDetail.rerunConfirmTitle') }}
            </h3>
            <p class="text-xs text-ink-secondary leading-relaxed">
              {{ t('taskDetail.rerunConfirmMessage') }}
            </p>
          </div>
        </div>

        <div class="flex items-center justify-end gap-2 pt-1">
          <button
            type="button"
            data-testid="rerun-confirm-cancel"
            class="px-3.5 py-2 rounded-[10px] border border-hairline text-xs font-medium text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="cancelOverwriteRerun"
          >
            {{ t('taskDetail.rerunConfirmCancel') }}
          </button>
          <button
            type="button"
            data-testid="rerun-confirm-proceed"
            class="btn-accent px-4 py-2 text-xs font-semibold focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="confirmOverwriteRerun"
          >
            {{ t('taskDetail.rerunConfirmContinue') }}
          </button>
        </div>
      </div>
    </div>
    </Transition>

    <!-- Save Current Flow as Preset Modal -->
    <Transition name="modal">
    <div
      v-if="presetModalOpen"
      class="fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-4"
      @click.self="closePresetModal"
    >
      <div
        data-testid="save-as-preset-modal"
        role="dialog"
        aria-modal="true"
        aria-labelledby="save-preset-title"
        class="clarity-panel w-full max-w-sm p-5 space-y-4"
      >
        <div class="flex items-center justify-between">
          <h3 id="save-preset-title" class="text-sm font-semibold text-ink">{{ t('taskDetail.saveAsPreset') }}</h3>
          <button
            type="button"
            :aria-label="t('common.dismiss')"
            class="p-1 rounded-[8px] text-ink-muted hover:text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="closePresetModal"
          >
            <X class="w-4 h-4" />
          </button>
        </div>

        <label class="block space-y-1.5">
          <span class="text-xs font-medium text-ink-secondary">{{ t('taskDetail.presetNamePrompt') }}</span>
          <input
            v-model="newPresetName"
            data-testid="new-preset-name-input"
            type="text"
            class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          />
        </label>

        <div class="flex items-center justify-end gap-2">
          <button
            type="button"
            class="px-3 py-1.5 rounded-[10px] border border-hairline text-xs font-medium text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="closePresetModal"
          >
            {{ t('common.cancel') }}
          </button>
          <button
            type="button"
            data-testid="confirm-save-preset-btn"
            :disabled="!newPresetName.trim() || savingPreset"
            class="btn-accent px-4 py-1.5 text-xs font-semibold focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="confirmSaveAsPreset"
          >
            {{ t('common.confirm') }}
          </button>
        </div>
      </div>
    </div>
    </Transition>
  </div>
</template>
