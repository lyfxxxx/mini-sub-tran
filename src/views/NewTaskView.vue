<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { open as openFileDialog } from '@tauri-apps/plugin-dialog';
import {
  AlertCircle,
  ArrowRight,
  CheckCircle2,
  ChevronRight,
  Film,
  FolderOpen,
  Loader2,
  Play,
  RefreshCw,
  Sparkles,
  Trash2,
  Upload,
  X,
} from 'lucide-vue-next';
import { apiClient, CoreClientError, isMockRuntime } from '@/api/client';
import type {
  CreateTaskRequest,
  MediaProbe,
  PipelineNode,
  StepCostSummary,
  TaskCostSummary,
  WorkflowSnapshot,
} from '@/bindings';
import NumericTick from '@/components/NumericTick.vue';
import TargetLanguageSelector from '@/components/TargetLanguageSelector.vue';
import WorkspaceHeader from '@/components/WorkspaceHeader.vue';
import { SUPPORTED_MAJOR_LANGUAGES, useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import {
  fileBasename,
  formatCurrency,
  formatMediaDuration,
  formatTokenCount,
  sumEstimatedTokens,
} from '@/utils/format';
import { probeFilesIsolated } from '@/utils/mediaProbe';
import {
  READINESS_STATUS_TONE,
  resolvePreviewAsrRoute,
  type ReadinessItem,
  type ReadinessStatus,
} from '@/utils/readiness';
import { cloneData } from '@/utils/workflow';

interface SelectedMediaItem {
  path: string;
  title: string;
  probe: MediaProbe;
  selectedAudioTrack: number;
}

const { t, translateBuiltinName } = useI18n();
const appStore = useAppStore();
const configStore = useConfigStore();

const readiness = computed(() => configStore.readiness);
const readinessItems = computed<ReadinessItem[]>(() => [
  readiness.value.engines,
  readiness.value.asr,
  readiness.value.llm,
]);
const readinessTesting = ref(false);

const readinessDimensionKeys: Record<string, string> = {
  engines: 'readiness.dimensions.engines',
  asr: 'readiness.dimensions.asr',
  llm: 'readiness.dimensions.llm',
};

function readinessDotClass(status: ReadinessStatus): string {
  switch (status) {
    case 'ready':
      return 'bg-emerald-500';
    case 'checking':
      return 'bg-sky-500 animate-status-pulse';
    case 'failed':
      return 'bg-rose-500';
    case 'optional':
      return 'bg-ink-muted';
    default:
      return 'bg-amber-500';
  }
}

const fileInputRef = ref<HTMLInputElement | null>(null);
const dragOver = ref(false);
const probingCount = ref(0);
const probing = computed(() => probingCount.value > 0);
const submitting = ref(false);

const selectedFiles = ref<SelectedMediaItem[]>([]);
const sourceLanguage = ref<string>('auto');
const targetLanguage = ref<string>(configStore.settings.default_target_language || 'zh-CN');
const targetLanguageTouched = ref(false);
const batchName = ref<string>('');
const globalContext = ref<string>('');

const selectedPresetId = ref<string>('preset-default');
const editableNodes = ref<PipelineNode[]>([]);
const costSummary = ref<TaskCostSummary | null>(null);
const cachedEnabledStepCostById = ref<Record<string, StepCostSummary>>({});

let estimateSeq = 0;
let filesEpoch = 0;
let dragDropEpoch = 0;
let isUnmounted = false;
let unlistenDragDrop: (() => void) | null = null;

onMounted(async () => {
  if (isMockRuntime()) {
    return;
  }
  const epoch = ++dragDropEpoch;
  try {
    const unlisten = await getCurrentWebview().onDragDropEvent((event) => {
      if (isUnmounted) {
        return;
      }
      const payload = event.payload;
      if (payload.type === 'enter' || payload.type === 'over') {
        dragOver.value = true;
      } else if (payload.type === 'leave') {
        dragOver.value = false;
      } else if (payload.type === 'drop') {
        dragOver.value = false;
        void addMediaPaths(payload.paths);
      }
    });
    if (isUnmounted || epoch !== dragDropEpoch) {
      unlisten();
      return;
    }
    unlistenDragDrop = unlisten;
  } catch (err) {
    if (!isUnmounted && epoch === dragDropEpoch) {
      appStore.setError(err);
    }
  }
});

onUnmounted(() => {
  isUnmounted = true;
  dragDropEpoch++;
  if (unlistenDragDrop) {
    unlistenDragDrop();
    unlistenDragDrop = null;
  }
});

const selectedPreset = computed(
  () =>
    configStore.workflowPresets.find((p) => p.id === selectedPresetId.value) ??
    configStore.workflowPresets[0] ??
    null,
);

function syncNodesFromPreset(presetId?: string): void {
  const presets = configStore.workflowPresets;
  if (!presets.length) {
    return;
  }
  const target =
    (presetId ? presets.find((p) => p.id === presetId) : undefined) ??
    presets.find((p) => p.id === 'preset-default') ??
    presets[0];
  selectedPresetId.value = target.id;
  editableNodes.value = cloneData(target.nodes);
}

watch(
  () => configStore.workflowPresets,
  (presets) => {
    if (presets.length > 0 && editableNodes.value.length === 0) {
      syncNodesFromPreset(selectedPresetId.value);
    }
  },
  { immediate: true },
);

watch(
  () => configStore.settings.default_target_language,
  (nextDefault) => {
    if (!targetLanguageTouched.value && nextDefault?.trim()) {
      targetLanguage.value = nextDefault.trim();
    }
  },
);

function onTargetLanguageUpdate(next: string): void {
  targetLanguageTouched.value = true;
  targetLanguage.value = next;
}

function onPresetChange(event: Event): void {
  const id = (event.target as HTMLSelectElement).value;
  syncNodesFromPreset(id);
}

async function addMediaPaths(rawPaths: string[]): Promise<void> {
  const existing = new Set(selectedFiles.value.map((f) => f.path));
  const uniqueNew = rawPaths
    .map((p) => p.trim())
    .filter((p) => p.length > 0 && !existing.has(p));
  if (uniqueNew.length === 0) {
    return;
  }

  const epoch = filesEpoch;
  probingCount.value++;
  try {
    // Batch probing first; on failure the helper isolates offenders per file so a single
    // unreadable media never blocks the rest of the drop.
    const { probes, failed } = await probeFilesIsolated(
      (paths) => apiClient.probeFiles(paths),
      uniqueNew,
    );
    if (epoch !== filesEpoch) {
      return;
    }
    const currentExisting = new Set(selectedFiles.value.map((f) => f.path));
    for (const probe of probes) {
      if (currentExisting.has(probe.path)) {
        continue;
      }
      currentExisting.add(probe.path);
      selectedFiles.value.push({
        path: probe.path,
        title: fileBasename(probe.path),
        probe,
        selectedAudioTrack: probe.audio_tracks[0]?.index ?? 0,
      });
    }

    if (failed.length === 0) {
      return;
    }
    if (probes.length === 0) {
      // Nothing was added: surface the original error (keeps `ffmpeg_missing` / no-audio
      // copy and the "Models & Engines" shortcut instead of a generic wrapper message).
      appStore.setError(failed[0].error);
      return;
    }
    // Partial success: name the skipped files, keep the rest of the drop queued.
    appStore.setError(
      new CoreClientError({
        error_code: 'partial_probe_failed',
        params: { detail: failed.map((item) => fileBasename(item.path)).join(', ') },
      }),
    );
  } catch (err) {
    if (epoch === filesEpoch) {
      appStore.setError(err);
    }
  } finally {
    probingCount.value = Math.max(0, probingCount.value - 1);
  }
}

async function onBrowseClick(): Promise<void> {
  if (!isMockRuntime()) {
    try {
      const picked = await openFileDialog({
        multiple: true,
        filters: [
          {
            name: 'Media',
            extensions: [
              'mp4',
              'mkv',
              'mov',
              'webm',
              'avi',
              'flv',
              'mp3',
              'wav',
              'm4a',
              'flac',
              'aac',
            ],
          },
        ],
      });
      if (Array.isArray(picked) && picked.length > 0) {
        await addMediaPaths(picked);
      } else if (typeof picked === 'string' && picked) {
        await addMediaPaths([picked]);
      }
      return;
    } catch (err) {
      appStore.setError(err);
      return;
    }
  }
  fileInputRef.value?.click();
}

async function onFileInputChange(event: Event): Promise<void> {
  const input = event.target as HTMLInputElement;
  const files = input.files ? Array.from(input.files) : [];
  if (files.length > 0) {
    const paths = files.map((f) => (f as File & { path?: string }).path || f.name);
    await addMediaPaths(paths);
  }
  input.value = '';
}

async function onDrop(event: DragEvent): Promise<void> {
  dragOver.value = false;
  const files = event.dataTransfer?.files ? Array.from(event.dataTransfer.files) : [];
  if (files.length === 0) {
    return;
  }
  const paths = files.map((f) => (f as File & { path?: string }).path || f.name);
  await addMediaPaths(paths);
}

function removeFile(index: number): void {
  selectedFiles.value.splice(index, 1);
}

function clearFiles(): void {
  filesEpoch++;
  estimateSeq++;
  selectedFiles.value = [];
  costSummary.value = null;
  cachedEnabledStepCostById.value = {};
}

async function refreshCostEstimate(): Promise<void> {
  const seq = ++estimateSeq;
  if (selectedFiles.value.length === 0 || editableNodes.value.length === 0) {
    costSummary.value = null;
    return;
  }
  const totalDurationMs = selectedFiles.value.reduce(
    (sum, item) => sum + item.probe.duration_ms,
    0,
  );
  const snapshot: WorkflowSnapshot = {
    preset_id: selectedPreset.value?.id ?? null,
    preset_name: selectedPreset.value?.name ?? null,
    nodes: cloneData(editableNodes.value),
  };
  try {
    const nextSummary = await apiClient.estimateTaskCost(
      totalDurationMs,
      snapshot,
      sourceLanguage.value === 'auto' ? null : sourceLanguage.value,
    );
    if (seq === estimateSeq) {
      costSummary.value = nextSummary;
    }
  } catch (err) {
    if (seq === estimateSeq) {
      appStore.setError(err);
    }
  }
}

// Any change to the media list, the active workflow preset, or provider/pricing config
// invalidates the remembered "would have cost" figures for disabled nodes. Without this a
// closed node would keep advertising a saving computed from an older file list, template or
// price table. Node enable/disable toggles are deliberately NOT part of this signature so the
// fresh figure survives long enough to be shown right after a node is switched off.
watch(
  [
    () => selectedFiles.value.map((f) => `${f.path}:${f.probe.duration_ms}`).join('|'),
    () => selectedPresetId.value,
    () => configStore.settings,
    () => configStore.llmProviders,
    () => configStore.asrProviders,
  ],
  () => {
    if (Object.keys(cachedEnabledStepCostById.value).length > 0) {
      cachedEnabledStepCostById.value = {};
    }
  },
  { deep: true },
);

watch(
  [
    () => selectedFiles.value.map((f) => `${f.path}:${f.probe.duration_ms}`).join('|'),
    editableNodes,
    () => configStore.settings,
    () => configStore.llmProviders,
    () => configStore.asrProviders,
    // The source language scopes the ASR estimate (explicit language may hit a paid route).
    sourceLanguage,
  ],
  () => {
    void refreshCostEstimate();
  },
  { deep: true, immediate: true },
);

// Remember the latest resolved estimate for each enabled node so a disabled LLM row can
// keep showing the cost it used to contribute ("已跳过（省 …）").
watch(
  costSummary,
  (summary) => {
    if (!summary || summary.steps.length === 0) {
      return;
    }
    const next = { ...cachedEnabledStepCostById.value };
    let changed = false;
    for (const step of summary.steps) {
      // Only enabled nodes contribute a real figure; a disabled node can come back as an
      // unconfigured placeholder row and must not overwrite its last enabled estimate.
      const node = editableNodes.value.find((entry) => entry.id === step.node_id);
      if (!node || !node.enabled) {
        continue;
      }
      const previous = next[step.node_id];
      if (
        !previous ||
        previous.price_state.kind !== step.price_state.kind ||
        previous.estimated_tokens_min !== step.estimated_tokens_min ||
        previous.estimated_tokens_max !== step.estimated_tokens_max ||
        previous.actual_cost !== step.actual_cost
      ) {
        next[step.node_id] = step;
        changed = true;
      }
    }
    if (changed) {
      cachedEnabledStepCostById.value = next;
    }
  },
  { deep: true },
);

const canStart = computed(
  () =>
    selectedFiles.value.length > 0 &&
    targetLanguage.value.trim().length > 0 &&
    editableNodes.value.length > 0 &&
    !probing.value &&
    !submitting.value,
);

const enabledStepCount = computed(
  () => editableNodes.value.filter((node) => node.enabled).length,
);

const scopeText = computed(() =>
  selectedFiles.value.length > 1
    ? t('newTask.scopeBatch', { count: selectedFiles.value.length })
    : t('newTask.scopeSingle'),
);

const startLabel = computed(() =>
  selectedFiles.value.length > 1
    ? t('newTask.startBatchWithCount', { count: selectedFiles.value.length })
    : t('newTask.startSingle'),
);

const isLocalAsr = computed(() => configStore.settings.active_asr_mode === 'local');

const glossaryFilled = computed(() => globalContext.value.trim().length > 0);

const actualTotalTokens = computed(() => {
  if (!costSummary.value) {
    return 0;
  }
  return (
    costSummary.value.total_usage.prompt_tokens + costSummary.value.total_usage.completion_tokens
  );
});

const estimatedTokenRange = computed(() =>
  costSummary.value ? sumEstimatedTokens(costSummary.value) : null,
);

/**
 * Single-string rendering of the sticky-bar total so `NumericTick` can keep the
 * one-text-node contract while `gate 2` still parses the amount with a regex.
 */
const costTotalRangeText = computed(() => {
  const summary = costSummary.value;
  if (!summary) {
    return t('cost.noData');
  }
  if (summary.totals_by_currency.length > 0) {
    return summary.totals_by_currency
      .map((amt) => {
        if (summary.stage === 'final' || amt.actual_spent > 0) {
          const actual = formatCurrency(amt.actual_spent, amt.currency);
          if (amt.estimated_max > 0) {
            return `${actual} + ${t('cost.estimatedRange', {
              min: formatCurrency(amt.estimated_min, amt.currency),
              max: formatCurrency(amt.estimated_max, amt.currency),
            })}`;
          }
          return actual;
        }
        return t('cost.estimatedRange', {
          min: formatCurrency(amt.estimated_min, amt.currency),
          max: formatCurrency(amt.estimated_max, amt.currency),
        });
      })
      .join(' + ');
  }
  if (summary.has_unconfigured_pricing) {
    return t('cost.unconfigured');
  }
  return t('cost.localFree');
});

const costTotalTokensText = computed(() => {
  if (actualTotalTokens.value > 0) {
    return `${formatTokenCount(actualTotalTokens.value)} tokens`;
  }
  const range = estimatedTokenRange.value;
  if (range) {
    return t('cost.tokenRange', {
      min: formatTokenCount(range.min),
      max: formatTokenCount(range.max),
    });
  }
  return '';
});

function isConfigurableNode(node: PipelineNode): boolean {
  return node.kind === 'smart_split' || node.kind === 'llm_transform';
}

function nodeSubtitle(node: PipelineNode): string {
  if (node.llm_config) {
    return t(`presets.strategies.${node.llm_config.strategy}`);
  }
  if (node.kind === 'asr') {
    // Mirrors the resolver: node override > language route (explicit source language) > fallback.
    const preview = asrRoutePreview.value;
    const engine = preview.engineLabel || t('newTask.asrRouteUnset');
    const lane =
      preview.decision === 'nodeOverride'
        ? t('newTask.asrRouteNodeOverride')
        : preview.decision === 'languageRoute'
          ? t('newTask.asrRouteLanguage', { lang: preview.langParam ?? 'auto' })
          : preview.decision === 'degradedFallback'
            ? t('newTask.asrRouteDegraded')
            : preview.decision === 'mixedFallback'
              ? t('newTask.asrRouteProbePending')
              : t('newTask.asrRouteFallback');
    return `${lane} · ${engine}`;
  }
  if (node.kind === 'extract_audio') {
    return selectedFiles.value[0]?.probe.format_name ?? '';
  }
  return '';
}

/** Routing preview shown under the ASR step (does not run anything). */
const asrRoutePreview = computed(() => {
  const asrNode = editableNodes.value.find((node) => node.kind === 'asr');
  const overrideRef = asrNode?.asr_config?.local_model_override
    ? `local:${asrNode.asr_config.local_model_override}`
    : asrNode?.asr_config?.cloud_provider_id_override
      ? `cloud:${asrNode.asr_config.cloud_provider_id_override}`
      : null;
  return resolvePreviewAsrRoute(
    configStore.settings,
    { llm_providers: configStore.llmProviders, asr_providers: configStore.asrProviders },
    configStore.engineStatus,
    sourceLanguage.value === 'auto' ? null : sourceLanguage.value,
    overrideRef,
  );
});

function formatStepCost(step: StepCostSummary): string {
  const state = step.price_state;
  if (state.kind === 'local_free') {
    return t('cost.localFree');
  }
  if (state.kind === 'unconfigured') {
    return t('cost.unconfigured');
  }
  const currency = step.currency ?? 'usd';
  if (state.kind === 'estimated_range') {
    return t('cost.estimatedRange', {
      min: formatCurrency(state.min, currency),
      max: formatCurrency(state.max, currency),
    });
  }
  return t('cost.actual', { amount: formatCurrency(step.actual_cost ?? 0, currency) });
}

function skippedAmount(step: StepCostSummary | undefined): string {
  if (!step) {
    return '—';
  }
  const state = step.price_state;
  const currency = step.currency ?? 'usd';
  if (state.kind === 'estimated_range') {
    return `${formatCurrency(state.min, currency)}+`;
  }
  if (state.kind === 'actual') {
    return formatCurrency(step.actual_cost ?? 0, currency);
  }
  if (state.kind === 'local_free') {
    return t('cost.localFree');
  }
  return t('cost.unconfigured');
}

function nodeCostText(node: PipelineNode): string {
  if (!node.enabled) {
    if (!isConfigurableNode(node)) {
      return t('newTask.requiredStep');
    }
    const cached = cachedEnabledStepCostById.value[node.id];
    return cached ? formatStepCost(cached) : '—';
  }
  const step = costSummary.value?.steps.find((entry) => entry.node_id === node.id);
  return step ? formatStepCost(step) : '—';
}

function nodeSkippedText(node: PipelineNode): string {
  const cached = cachedEnabledStepCostById.value[node.id];
  if (!cached) {
    // After an invalidation we genuinely do not know the saving; showing "saves —" would be
    // worse than showing nothing.
    return '';
  }
  return t('newTask.skipped', { amount: skippedAmount(cached) });
}

function audioTrackLabel(item: SelectedMediaItem): string {
  const track = item.probe.audio_tracks[0];
  if (!track) {
    return '—';
  }
  const suffix = track.title ? `(${track.title})` : track.codec_name;
  return `#${track.index + 1} ${track.language || ''} ${suffix}`.trim();
}

/** Re-detects local engines and re-probes every configured cloud provider. */
async function recheckAll(): Promise<void> {
  readinessTesting.value = true;
  try {
    await Promise.all([
      configStore.refreshEngineStatus(),
      configStore.loadProviders(),
      configStore.loadSettings(),
    ]);
    await configStore.verifyAllConfiguredCloud();
  } finally {
    readinessTesting.value = false;
  }
}

async function startTasks(): Promise<void> {
  if (!canStart.value) {
    return;
  }
  submitting.value = true;
  appStore.clearError();
  try {
    const snapshot: WorkflowSnapshot = {
      preset_id: selectedPreset.value?.id ?? null,
      preset_name: selectedPreset.value?.name ?? null,
      nodes: cloneData(editableNodes.value),
    };
    const defaultStyleId = configStore.styleTemplates[0]?.id ?? 'style-classic';
    const requests: CreateTaskRequest[] = selectedFiles.value.map((item) => ({
      source_media_path: item.path,
      media_probe: cloneData(item.probe),
      selected_audio_track: item.selectedAudioTrack,
      source_language: sourceLanguage.value === 'auto' ? null : sourceLanguage.value,
      target_language: targetLanguage.value.trim(),
      global_context: globalContext.value.trim() || null,
      workflow_snapshot: cloneData(snapshot),
      style_template_id: defaultStyleId,
      title: item.title,
    }));

    const effectiveBatchName =
      requests.length >= 2 ? batchName.value.trim() || null : null;
    const response = await apiClient.createTasks(requests, effectiveBatchName, true);
    await appStore.refreshHistory();

    if (requests.length >= 2 && response.batch_id) {
      appStore.openBatch(response.batch_id);
    } else if (response.task_ids[0]) {
      appStore.openTask(response.task_ids[0]);
    }
    selectedFiles.value = [];
    batchName.value = '';
  } catch (err) {
    appStore.setError(err);
  } finally {
    submitting.value = false;
  }
}
</script>

<template>
  <div class="flex-1 min-h-0 flex flex-col overflow-hidden">
    <!-- Configuration gate: takes over the whole screen until every dimension is satisfied -->
    <template v-if="!configStore.readiness.allReady">
      <WorkspaceHeader
        :centered="true"
        :title="t('readiness.gateTitle')"
        :subtitle="t('readiness.gateSubtitle')"
      />

      <div class="fluid-scroll flex-1 min-h-0 bg-app">
        <div class="stage-inner py-6">
          <section
            data-testid="new-task-readiness-gate"
            class="clarity-card max-w-2xl mx-auto p-6 space-y-5"
          >
            <div class="space-y-1">
              <h2 class="text-sm font-semibold text-ink">{{ t('readiness.gateHeading') }}</h2>
              <p class="text-xs text-ink-secondary leading-relaxed">
                {{ t('readiness.gateBody') }}
              </p>
            </div>

            <ul class="space-y-2">
              <li
                v-for="item in readinessItems"
                :key="item.dimension"
                :data-testid="`readiness-gate-${item.dimension}`"
                class="rounded-[10px] border border-hairline bg-surface-muted px-3.5 py-3 flex flex-wrap items-center justify-between gap-3"
              >
                <div class="min-w-0 flex items-center gap-2">
                  <span
                    class="w-1.5 h-1.5 rounded-full shrink-0"
                    :class="readinessDotClass(item.status)"
                    aria-hidden="true"
                  />
                  <div class="min-w-0">
                    <p class="text-xs font-semibold text-ink truncate">
                      {{ t(readinessDimensionKeys[item.dimension]) }}
                    </p>
                    <p
                      :data-testid="`readiness-gate-${item.dimension}-summary`"
                      class="text-xs text-ink-muted truncate mt-0.5"
                    >
                      {{ t(`readiness.reasons.${item.reason}`, item.params ?? {}) }}
                    </p>
                  </div>
                </div>

                <div class="flex items-center gap-2 shrink-0">
                  <span
                    class="inline-flex items-center gap-1.5 px-2 py-0.5 rounded-full text-xs font-medium border"
                    :class="READINESS_STATUS_TONE[item.status]"
                  >
                    <Loader2 v-if="item.status === 'checking'" class="w-3 h-3 animate-spin" />
                    <CheckCircle2 v-else-if="item.status === 'ready'" class="w-3 h-3" />
                    <AlertCircle v-else class="w-3 h-3" />
                    <span>{{ t(`readiness.status.${item.status}`) }}</span>
                  </span>
                  <button
                    type="button"
                    :data-testid="`readiness-goto-${item.dimension}`"
                    class="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-[8px] border border-hairline text-xs font-medium text-ink-secondary hover:text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                    @click="appStore.openModelsTab(item.targetTab)"
                  >
                    <span>{{ t('readiness.gateAction') }}</span>
                    <ArrowRight class="w-3 h-3" />
                  </button>
                </div>
              </li>
            </ul>

            <div class="flex items-center justify-end">
              <button
                type="button"
                data-testid="readiness-recheck-btn"
                :disabled="readinessTesting"
                class="btn-accent inline-flex items-center gap-1.5 h-[38px] px-4 text-sm font-semibold shadow-clarity focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click="recheckAll"
              >
                <RefreshCw class="w-3.5 h-3.5" :class="readinessTesting ? 'animate-spin' : ''" />
                <span>{{ t('readiness.recheckAll') }}</span>
              </button>
            </div>
          </section>
        </div>
      </div>
    </template>

    <template v-else>
    <WorkspaceHeader :centered="true" :title="t('newTask.title')" :subtitle="t('newTask.subtitle')">
      <template #actions>
        <input
          ref="fileInputRef"
          data-testid="media-file-input"
          type="file"
          multiple
          accept="video/*,audio/*,.mp4,.mkv,.mov,.webm,.avi,.mp3,.wav,.m4a,.flac,.aac"
          class="sr-only"
          @change="onFileInputChange"
        />
        <button
          type="button"
          data-testid="browse-files-btn"
          class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-[10px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="onBrowseClick"
        >
          <FolderOpen class="w-3.5 h-3.5" />
          <span class="whitespace-nowrap">{{ t('newTask.browseFiles') }}</span>
        </button>
        <button
          v-if="selectedFiles.length > 0"
          type="button"
          data-testid="clear-files-btn"
          class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-[10px] text-xs font-medium text-ink-secondary hover:text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="clearFiles"
        >
          <Trash2 class="w-3.5 h-3.5" />
          <span class="whitespace-nowrap">{{ t('newTask.clearFiles') }}</span>
        </button>
      </template>
    </WorkspaceHeader>

    <div class="fluid-scroll flex-1 min-h-0 bg-app">
      <div class="stage-inner py-5 space-y-5">
        <!-- Card 1: media files (persistent outer dropzone) -->
        <section
          data-testid="media-dropzone"
          class="rounded-card transition-[transform,border-color] duration-fast ease-spring-snappy"
          :class="dragOver ? 'border-accent ring-2 ring-accent scale-[0.992]' : ''"
          @dragenter.prevent="dragOver = true"
          @dragover.prevent="dragOver = true"
          @dragleave.prevent="dragOver = false"
          @drop.prevent="onDrop"
        >
          <!-- Empty state -->
          <div
            v-if="selectedFiles.length === 0"
            class="clarity-card p-6 border-2 border-dashed transition-colors"
            :class="dragOver ? 'border-accent bg-accent-soft/40' : 'border-hairline-strong'"
          >
            <div class="flex flex-col items-center text-center gap-3 py-2">
              <div class="w-11 h-11 rounded-[12px] bg-accent-soft flex items-center justify-center text-ink">
                <Upload class="w-5 h-5" />
              </div>
              <div class="space-y-1">
                <p class="text-sm font-medium text-ink">{{ t('newTask.dropzoneTitle') }}</p>
                <p class="text-xs text-ink-muted">{{ t('newTask.dropzoneHint') }}</p>
              </div>
              <button
                type="button"
                class="inline-flex items-center gap-2 px-4 py-2 rounded-[10px] border border-hairline bg-surface-muted text-sm font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click="onBrowseClick"
              >
                <FolderOpen class="w-4 h-4" />
                <span>{{ t('newTask.browseFiles') }}</span>
              </button>
              <p v-if="probing" class="text-xs text-ink-secondary">{{ t('newTask.probingFiles') }}</p>
            </div>
          </div>

          <!-- Populated table -->
          <div v-else class="clarity-card overflow-hidden">
            <div class="px-5 py-3.5 border-b border-border-soft flex flex-wrap items-center justify-between gap-3">
              <div class="flex items-center gap-2 min-w-0">
                <span class="text-sm font-semibold text-ink truncate">
                  {{ t('newTask.fileCount', { count: selectedFiles.length }) }}
                </span>
                <span class="text-xs text-emerald-600 dark:text-emerald-400 shrink-0">
                  {{ t('newTask.probeSuccess') }}
                </span>
                <span
                  v-if="selectedFiles.length >= 2"
                  class="text-xs font-medium px-2 py-0.5 rounded-full bg-sky-500/15 text-sky-700 dark:text-sky-300 shrink-0"
                >
                  {{ t('newTask.batchQueueBadge') }}
                </span>
              </div>

              <label v-if="selectedFiles.length >= 2" class="flex items-center gap-2 min-w-0 shrink-0">
                <span class="text-xs font-medium text-ink-secondary whitespace-nowrap">
                  {{ t('newTask.batchName') }}
                </span>
                <input
                  v-model="batchName"
                  data-testid="batch-name-input"
                  type="text"
                  :placeholder="t('newTask.batchNamePlaceholder')"
                  class="w-44 sm:w-56 max-w-full rounded-[10px] border border-hairline bg-input-bg px-2.5 py-1.5 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                />
              </label>
            </div>

            <table class="clarity-table table-fixed">
              <thead>
                <tr>
                  <th class="w-10">#</th>
                  <th>
                    <span class="sr-only">{{ t('newTask.fileCount', { count: selectedFiles.length }) }}</span>
                  </th>
                  <th class="w-[110px]">{{ t('newTask.duration') }}</th>
                  <th class="w-[150px]">{{ t('newTask.audioTrack') }}</th>
                  <th class="w-12">
                    <span class="sr-only">{{ t('common.remove') }}</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                <tr v-for="(item, idx) in selectedFiles" :key="item.path" :data-testid="`selected-file-${idx}`">
                  <td class="text-xs text-ink-muted tabular-nums">{{ idx + 1 }}</td>
                  <td class="min-w-0">
                    <div class="flex items-center gap-2 min-w-0">
                      <Film class="w-4 h-4 text-ink-secondary shrink-0" />
                      <div class="min-w-0">
                        <div class="truncate text-sm font-medium text-ink">{{ item.title }}</div>
                      </div>
                    </div>
                  </td>
                  <td class="text-xs text-ink-muted tabular-nums whitespace-nowrap">
                    {{ formatMediaDuration(item.probe.duration_ms) }}
                    <template v-if="item.probe.width > 0"> · {{ item.probe.width }}×{{ item.probe.height }}</template>
                    <template v-else> · {{ item.probe.format_name }}</template>
                  </td>
                  <td class="min-w-0">
                    <select
                      v-if="item.probe.audio_tracks.length > 1"
                      v-model.number="item.selectedAudioTrack"
                      class="w-full max-w-[150px] rounded-[8px] border border-hairline bg-input-bg px-2 py-1 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                    >
                      <option v-for="track in item.probe.audio_tracks" :key="track.index" :value="track.index">
                        #{{ track.index + 1 }} {{ track.language || '' }}
                        {{ track.title ? `(${track.title})` : track.codec_name }}
                      </option>
                    </select>
                    <span v-else class="block truncate text-xs text-ink-secondary">
                      {{ audioTrackLabel(item) }}
                    </span>
                  </td>
                  <td class="text-right">
                    <button
                      type="button"
                      :data-testid="`remove-selected-file-${idx}`"
                      :aria-label="t('common.remove')"
                      :title="t('common.remove')"
                      class="p-1.5 rounded-[8px] text-ink-muted hover:text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                      @click="removeFile(idx)"
                    >
                      <X class="w-3.5 h-3.5" />
                    </button>
                  </td>
                </tr>
              </tbody>
            </table>
          </div>
        </section>

        <!-- Card 2: task parameters -->
        <section class="clarity-card overflow-hidden">
          <div class="px-5 py-3.5 border-b border-border-soft flex items-center justify-between gap-3">
            <h2 class="text-sm font-semibold text-ink">{{ t('taskDetail.taskParameters') }}</h2>
          </div>

          <div class="p-5 grid grid-cols-12 gap-4">
            <div class="col-span-12 md:col-span-4">
              <div class="h-5 flex items-center justify-between mb-1.5">
                <label for="new-task-source-language" class="text-xs font-medium text-ink-secondary">
                  {{ t('newTask.sourceLanguage') }}
                </label>
              </div>
              <select
                id="new-task-source-language"
                v-model="sourceLanguage"
                data-testid="source-language-select"
                class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              >
                <option value="auto">{{ t('languages.auto') }}</option>
                <option v-for="lang in SUPPORTED_MAJOR_LANGUAGES" :key="lang" :value="lang">
                  {{ t(`languages.${lang}`) }}
                </option>
              </select>
            </div>

            <div class="col-span-12 md:col-span-4 min-w-0">
              <div class="h-5 flex items-center justify-between mb-1.5">
                <span class="text-xs font-medium text-ink-secondary">{{ t('newTask.targetLanguage') }}</span>
              </div>
              <TargetLanguageSelector
                :model-value="targetLanguage"
                select-test-id="target-language-select"
                custom-input-test-id="custom-target-language-input"
                @update:model-value="onTargetLanguageUpdate"
              />
            </div>

            <div class="col-span-12 md:col-span-4 min-w-0">
              <div class="h-5 flex items-center justify-between mb-1.5">
                <label for="new-task-workflow-preset" class="text-xs font-medium text-ink-secondary">
                  {{ t('newTask.workflowPreset') }}
                </label>
                <button
                  type="button"
                  class="text-xs font-medium text-accent-text hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] rounded"
                  @click="appStore.navigateTo('presets')"
                >
                  {{ t('newTask.editNodes') }} →
                </button>
              </div>
              <select
                id="new-task-workflow-preset"
                :value="selectedPresetId"
                data-testid="workflow-preset-select"
                class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @change="onPresetChange"
              >
                <option v-for="preset in configStore.workflowPresets" :key="preset.id" :value="preset.id">
                  {{ translateBuiltinName(preset.i18n_key, preset.name) }}
                </option>
              </select>
            </div>
          </div>

          <details class="clarity-details border-t border-border-soft">
            <summary class="px-5 py-3 flex items-center justify-between text-[13px] font-medium text-ink-secondary">
              <span class="flex items-center gap-2">
                <ChevronRight class="w-4 h-4 chev text-ink-muted" />
                <span>{{ t('newTask.globalContext') }}</span>
              </span>
              <span
                class="text-xs font-medium px-2 py-0.5 rounded-full"
                :class="
                  glossaryFilled
                    ? 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300'
                    : 'bg-surface-muted text-ink-muted'
                "
              >
                {{ glossaryFilled ? t('newTask.glossaryFilled') : t('newTask.glossaryEmpty') }}
              </span>
            </summary>
            <div class="px-5 pb-4 pt-1">
              <textarea
                v-model="globalContext"
                data-testid="global-context-input"
                rows="3"
                :placeholder="t('newTask.globalContextPlaceholder')"
                class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              />
            </div>
          </details>
        </section>

        <!-- Card 3: pipeline preview -->
        <section class="clarity-card overflow-hidden">
          <div class="px-5 py-3.5 border-b border-border-soft flex flex-wrap items-center justify-between gap-3">
            <div class="flex items-center gap-2.5 min-w-0">
              <Sparkles class="w-4 h-4 text-ink-secondary shrink-0" />
              <h2 class="text-sm font-semibold text-ink truncate">{{ t('newTask.pipelinePreview') }}</h2>
              <span class="text-xs font-medium px-2 py-0.5 rounded-full bg-surface-muted text-ink-secondary tabular-nums shrink-0">
                {{ t('newTask.enabledSteps', { enabled: enabledStepCount, total: editableNodes.length }) }}
              </span>
            </div>
            <span class="text-xs font-medium px-2 py-0.5 rounded-full bg-accent-soft text-accent-text tabular-nums shrink-0">
              {{ scopeText }}
            </span>
          </div>

          <div class="divide-y divide-border-soft">
            <div
              v-for="(node, idx) in editableNodes"
              :key="node.id"
              :data-testid="`preview-node-${node.id}`"
              class="px-5 py-3 flex items-center justify-between gap-3"
            >
              <div class="flex items-center gap-2.5 min-w-0">
                <span
                  class="w-2 h-2 rounded-full shrink-0"
                  :class="node.enabled ? 'bg-emerald-500' : 'bg-ink-muted/50'"
                  aria-hidden="true"
                />
                <span class="text-xs text-ink-muted tabular-nums w-5 shrink-0">{{ idx + 1 }}.</span>
                <div class="min-w-0">
                  <div class="flex items-center gap-2 min-w-0">
                    <span
                      class="text-[13px] font-medium truncate"
                      :class="node.enabled ? 'text-ink' : 'text-ink-muted line-through'"
                    >
                      {{ translateBuiltinName(node.i18n_key, node.name) }}
                    </span>
                    <span
                      v-if="node.llm_config?.strategy === 'two_pass_reflection'"
                      class="text-xs px-2 py-0.5 rounded-full bg-accent-soft text-accent-text font-medium shrink-0"
                    >
                      2-Pass
                    </span>
                  </div>
                  <div v-if="nodeSubtitle(node)" class="text-xs text-ink-muted truncate mt-0.5">
                    {{ nodeSubtitle(node) }}
                  </div>
                </div>
              </div>

              <div class="flex items-center gap-3 shrink-0">
                <div class="text-right min-w-0">
                  <span
                    :data-testid="`cost-step-${node.id}`"
                    class="block text-xs font-medium tabular-nums truncate"
                    :class="
                      !node.enabled
                        ? 'text-ink-muted'
                        : costSummary
                          ? 'text-ink'
                          : 'text-ink-muted'
                    "
                  >
                    {{ nodeCostText(node) }}
                  </span>
                  <span
                    v-if="!node.enabled && isConfigurableNode(node) && nodeSkippedText(node)"
                    class="block text-xs text-emerald-600 dark:text-emerald-400 text-right"
                    :title="t('newTask.skippedSavedHint')"
                  >
                    {{ nodeSkippedText(node) }}
                  </span>
                </div>

                <label
                  v-if="isConfigurableNode(node)"
                  class="clarity-switch"
                  :title="t('newTask.toggleNode')"
                >
                  <input
                    v-model="node.enabled"
                    :data-testid="`toggle-node-${node.id}`"
                    type="checkbox"
                    :aria-label="t('newTask.toggleNode')"
                  />
                  <span class="clarity-switch-track" aria-hidden="true" />
                </label>
                <span
                  v-else
                  class="text-xs font-medium px-2 py-0.5 rounded-full bg-surface-muted text-ink-muted whitespace-nowrap"
                >
                  {{ t('newTask.requiredStep') }}
                </span>
              </div>
            </div>
          </div>
        </section>
      </div>
    </div>

    <!-- Sticky checkout bar -->
    <footer class="h-16 shrink-0 border-t border-hairline bg-elevated">
      <div class="stage-inner h-full flex items-center justify-between gap-4">
        <div data-testid="new-task-cost-summary" class="min-w-0">
          <div class="flex items-center gap-2.5 min-w-0">
            <NumericTick
              v-if="costSummary"
              data-testid="cost-total-range"
              :value="costTotalRangeText"
              class="text-[17px] font-semibold tabular-nums text-ink truncate block"
            />
            <span v-else class="text-sm text-ink-muted truncate">{{ t('cost.noData') }}</span>

            <span
              class="text-xs font-medium px-2 py-0.5 rounded-full shrink-0"
              :class="
                isLocalAsr
                  ? 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300'
                  : 'bg-sky-500/15 text-sky-700 dark:text-sky-300'
              "
            >
              {{ isLocalAsr ? t('newTask.asrLocalFree') : t('newTask.asrCloudPaid') }}
            </span>
          </div>

          <div
            v-if="costSummary && (actualTotalTokens > 0 || (estimatedTokenRange?.max ?? 0) > 0)"
            class="text-xs text-ink-muted tabular-nums mt-0.5 truncate block"
            data-testid="cost-total-tokens"
          >
            <NumericTick :value="costTotalTokensText" />
          </div>
        </div>

        <button
          type="button"
          data-testid="start-tasks-btn"
          :disabled="!canStart"
          class="btn-accent inline-flex items-center justify-center gap-2 h-[38px] px-5 text-sm font-semibold shadow-clarity shrink-0"
          @click="startTasks"
        >
          <Play class="w-4 h-4 shrink-0" />
          <span>{{ startLabel }}</span>
        </button>
      </div>
    </footer>
    </template>
  </div>
</template>
