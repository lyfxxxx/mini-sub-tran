<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import {
  CheckSquare,
  Download,
  ExternalLink,
  Pause,
  RotateCcw,
  Square,
  X,
} from 'lucide-vue-next';
import { apiClient } from '@/api/client';
import type {
  ExportTargetKind,
  QueueExportJobRequest,
  TaskDetailDto,
  TaskHistoryItem,
  TaskStatus,
} from '@/bindings';
import NumericTick from '@/components/NumericTick.vue';
import ToastBanner from '@/components/ToastBanner.vue';
import WorkspaceHeader from '@/components/WorkspaceHeader.vue';
import { useEscapeToClose } from '@/composables/useEscapeToClose';
import { useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import {
  aggregateBatchStats,
  formatCurrency,
  formatMediaDuration,
  formatTokenCount,
  statusBadgeClass,
} from '@/utils/format';

type BatchExportTargetOption =
  | 'ass'
  | 'srt'
  | 'soft_sub_mkv'
  | 'soft_sub_mp4'
  | 'hard_sub_mp4';

const BATCH_EXPORT_FORMATS: readonly BatchExportTargetOption[] = [
  'ass',
  'srt',
  'soft_sub_mkv',
  'soft_sub_mp4',
  'hard_sub_mp4',
];

const { t, translateBuiltinName } = useI18n();
const appStore = useAppStore();
const configStore = useConfigStore();

const detailByTaskId = ref<Record<string, TaskDetailDto>>({});
const selectedIds = ref<string[]>([]);
const exportModalOpen = ref(false);
const selectedStyleId = ref<string>('style-classic');
const selectedTarget = ref<BatchExportTargetOption>('hard_sub_mp4');
const exporting = ref(false);
const exportNotice = ref<string | null>(null);

let detailSeq = 0;

function closeExportModal(): void {
  if (!exporting.value) {
    exportModalOpen.value = false;
  }
}

useEscapeToClose(
  () => exportModalOpen.value,
  closeExportModal,
  () => !exporting.value,
);

const batchHistoryItems = computed<TaskHistoryItem[]>(() => {
  const batchId = appStore.selectedBatchId;
  if (!batchId) {
    return [];
  }
  return appStore.history.filter((item) => item.batch_id === batchId);
});

const batchTitle = computed(() => {
  const named = batchHistoryItems.value.find((i) => i.batch_name)?.batch_name;
  return named || t('batch.title');
});

async function loadBatchDetails(): Promise<void> {
  const items = batchHistoryItems.value;
  if (items.length === 0) {
    detailByTaskId.value = {};
    return;
  }
  const seq = ++detailSeq;
  try {
    const fetched = await Promise.all(items.map((item) => apiClient.getTaskDetail(item.id)));
    if (seq !== detailSeq) {
      return;
    }
    const next: Record<string, TaskDetailDto> = {};
    for (const dto of fetched) {
      next[dto.task.id] = dto;
    }
    detailByTaskId.value = next;
  } catch (err) {
    if (seq === detailSeq) {
      appStore.setError(err);
    }
  }
}

watch(
  () => appStore.selectedBatchId,
  () => {
    selectedIds.value = [];
    exportNotice.value = null;
  },
);

watch(
  [
    () => appStore.selectedBatchId,
    () =>
      batchHistoryItems.value
        .map((i) => `${i.id}:${i.status}:${i.updated_at}`)
        .join('|'),
  ],
  () => {
    void loadBatchDetails();
  },
  { immediate: true },
);

watch(
  () => configStore.styleTemplates,
  (templates) => {
    if (templates.length > 0 && !templates.some((tpl) => tpl.id === selectedStyleId.value)) {
      selectedStyleId.value = templates[0].id;
    }
  },
  { immediate: true },
);

const batchTasks = computed(() =>
  batchHistoryItems.value
    .map((item) => detailByTaskId.value[item.id]?.task)
    .filter((t): t is NonNullable<typeof t> => Boolean(t)),
);

const batchStats = computed(() =>
  aggregateBatchStats(batchTasks.value, configStore.settings.usd_to_cny_rate),
);

/** Flattened KPI strings keep `NumericTick` on a single text node. */
const batchCostText = computed(() => {
  const stats = batchStats.value;
  if (stats.totalsByCurrency.length === 0) {
    return t('cost.localFree');
  }
  return stats.totalsByCurrency
    .map((amt) => {
      if (amt.estimated_max > 0) {
        return t('cost.estimatedRange', {
          min: formatCurrency(amt.estimated_min, amt.currency),
          max: formatCurrency(amt.estimated_max, amt.currency),
        });
      }
      if (amt.actual_spent > 0) {
        return formatCurrency(amt.actual_spent, amt.currency);
      }
      return '\u2014';
    })
    .join(' + ');
});

const batchActualSpentText = computed(() => {
  const stats = batchStats.value;
  if (stats.totalsByCurrency.length === 0) {
    return t('cost.localFree');
  }
  return stats.totalsByCurrency
    .map((amt) => formatCurrency(amt.actual_spent, amt.currency))
    .join(' + ');
});

const batchTokensText = computed(() => {
  const stats = batchStats.value;
  const actual = stats.totalPromptTokens + stats.totalCompletionTokens;
  if (actual > 0) {
    return formatTokenCount(actual);
  }
  if (stats.totalEstimatedTokensMax > 0) {
    return `~${formatTokenCount(stats.totalEstimatedTokensMax)}`;
  }
  return '0';
});

function isTaskExportReady(status: TaskStatus): boolean {
  return status === 'awaiting_review' || status === 'completed';
}

const readyTaskIds = computed(() =>
  batchHistoryItems.value.filter((i) => isTaskExportReady(i.status)).map((i) => i.id),
);

function isSelected(taskId: string): boolean {
  return selectedIds.value.includes(taskId);
}

function toggleSelection(taskId: string, checked: boolean): void {
  if (checked) {
    if (!selectedIds.value.includes(taskId)) {
      selectedIds.value = [...selectedIds.value, taskId];
    }
  } else {
    selectedIds.value = selectedIds.value.filter((id) => id !== taskId);
  }
}

function selectAllReady(): void {
  selectedIds.value = [...readyTaskIds.value];
}

function clearSelection(): void {
  selectedIds.value = [];
}

interface StepProgress {
  available: boolean;
  done: number;
  total: number;
  percent: number;
}

function stepProgressState(taskId: string): StepProgress {
  const dto = detailByTaskId.value[taskId];
  if (!dto) {
    return { available: false, done: 0, total: 0, percent: 0 };
  }
  const total = dto.task.workflow_snapshot.nodes.length;
  const done = dto.node_runs.filter(
    (r) => r.status === 'completed' || r.status === 'skipped',
  ).length;
  return {
    available: true,
    done,
    total,
    percent: total > 0 ? Math.round((done / total) * 100) : 0,
  };
}

function formatStepProgress(taskId: string): string {
  const state = stepProgressState(taskId);
  return state.available ? `${state.done}/${state.total}` : '—';
}

function taskSpecs(taskId: string): string {
  const probe = detailByTaskId.value[taskId]?.task.media_probe;
  if (!probe) {
    return t('batch.stepProgress');
  }
  const duration = formatMediaDuration(probe.duration_ms);
  if (probe.width > 0) {
    return `${duration} · ${probe.width}×${probe.height}`;
  }
  return `${duration} · ${probe.format_name}`;
}

function languagePair(item: TaskHistoryItem): string {
  return `${(item.source_language || 'auto').toUpperCase()} → ${item.target_language}`;
}

async function pauseBatchTask(taskId: string): Promise<void> {
  try {
    await apiClient.pauseTask(taskId);
    await appStore.refreshHistory();
    await loadBatchDetails();
  } catch (err) {
    appStore.setError(err);
  }
}

async function retryBatchTask(taskId: string): Promise<void> {
  appStore.clearError();
  try {
    await apiClient.rerunFromStep(taskId, null, false);
    await appStore.refreshHistory();
    await loadBatchDetails();
  } catch (err) {
    appStore.setError(err);
  }
}

const styleApplies = computed(
  () => selectedTarget.value !== 'srt' && selectedTarget.value !== 'soft_sub_mp4',
);

function buildExportTarget(): ExportTargetKind {
  if (selectedTarget.value === 'ass' || selectedTarget.value === 'srt') {
    return {
      kind: 'subtitle_file',
      format: selectedTarget.value,
      style_template_id: selectedStyleId.value || null,
      style_override: null,
    };
  }
  return {
    kind: 'video_synthesis',
    mode: selectedTarget.value,
    style_template_id: selectedStyleId.value || null,
    style_override: null,
  };
}

async function submitBatchExport(): Promise<void> {
  if (selectedIds.value.length === 0 || exporting.value) {
    return;
  }
  exporting.value = true;
  appStore.clearError();
  try {
    const target = buildExportTarget();
    const requests: QueueExportJobRequest[] = selectedIds.value.map((taskId) => ({
      task_id: taskId,
      output_path: null,
      target,
    }));
    const jobIds = await apiClient.queueExportJobs(requests);
    exportModalOpen.value = false;
    exportNotice.value = t('batch.exportQueued', { count: jobIds.length });
    await appStore.refreshHistory();
    await loadBatchDetails();
  } catch (err) {
    appStore.setError(err);
  } finally {
    exporting.value = false;
  }
}
</script>

<template>
  <div class="flex-1 min-h-0 flex flex-col overflow-hidden">
    <WorkspaceHeader :centered="true" :title="batchTitle" :subtitle="t('batch.subtitle')">
      <template #actions>
        <button
          type="button"
          data-testid="batch-export-btn"
          :disabled="selectedIds.length === 0"
          class="btn-accent inline-flex items-center gap-2 px-3.5 py-1.5 text-xs font-semibold shadow-clarity"
          @click="exportModalOpen = true"
        >
          <Download class="w-4 h-4" />
          <span>{{ t('batch.batchExportAction') }}</span>
          <Transition name="badge-pop">
            <span
              v-if="selectedIds.length > 0"
              data-testid="batch-export-count"
              class="inline-flex items-center justify-center min-w-[18px] h-[18px] px-1 rounded-full bg-accent-fg/20 text-accent-fg text-xs font-semibold tabular-nums"
            >
              {{ selectedIds.length }}
            </span>
          </Transition>
        </button>
      </template>
    </WorkspaceHeader>

    <div class="fluid-scroll flex-1 min-h-0 bg-app">
      <div class="stage-inner py-5 space-y-5">
        <!-- Batch cost & token summary -->
        <section
          data-testid="batch-cost-summary"
          class="clarity-card grid grid-cols-1 sm:grid-cols-3"
        >
          <div class="px-5 py-4 min-w-0 sm:border-r sm:border-border-soft">
            <div class="text-xs text-ink-muted">{{ t('batch.summaryCost') }}</div>
            <NumericTick
              data-testid="batch-cost-total"
              :value="batchCostText"
              class="block text-xl font-semibold tabular-nums text-ink mt-1 truncate"
            />
          </div>

          <div class="px-5 py-4 min-w-0 sm:border-r sm:border-border-soft">
            <div class="text-xs text-ink-muted">{{ t('batch.actualSpent') }}</div>
            <NumericTick
              data-testid="batch-actual-spent"
              :value="batchActualSpentText"
              class="block text-xl font-semibold tabular-nums text-emerald-600 dark:text-emerald-400 mt-1 truncate"
            />
          </div>

          <div class="px-5 py-4 min-w-0">
            <div class="text-xs text-ink-muted">{{ t('batch.totalTokens') }}</div>
            <NumericTick
              data-testid="batch-total-tokens"
              :value="batchTokensText"
              class="block text-xl font-semibold tabular-nums text-ink mt-1 truncate"
            />
          </div>
        </section>

        <ToastBanner
          data-testid="batch-export-notice"
          :message="exportNotice"
          tone="success"
          @close="exportNotice = null"
        />

        <!-- Structured batch task table -->
        <section class="clarity-card overflow-hidden">
          <div class="px-5 py-3 border-b border-border-soft flex flex-wrap items-center justify-between gap-3">
            <span class="text-[13px] font-semibold tabular-nums text-ink truncate">
              {{ t('batch.selectedCount', { count: selectedIds.length }) }}
            </span>
            <div class="flex items-center gap-2 shrink-0">
              <button
                type="button"
                data-testid="batch-select-all-btn"
                :disabled="readyTaskIds.length === 0"
                class="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg disabled:opacity-50"
                @click="selectAllReady"
              >
                <CheckSquare class="w-3.5 h-3.5" />
                <span>{{ t('batch.selectAll') }}</span>
              </button>

              <button
                type="button"
                data-testid="batch-clear-selection-btn"
                :disabled="selectedIds.length === 0"
                class="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-[8px] text-xs font-medium text-ink-secondary hover:text-ink hover:bg-hover-bg disabled:opacity-50"
                @click="clearSelection"
              >
                <Square class="w-3.5 h-3.5" />
                <span>{{ t('batch.deselectAll') }}</span>
              </button>
            </div>
          </div>

          <div v-if="batchHistoryItems.length === 0" class="px-5 py-10 text-center text-sm text-ink-muted">
            {{ t('batch.noBatchTasks') }}
          </div>

          <div v-else class="overflow-x-auto">
            <table class="clarity-table table-fixed">
              <thead>
                <tr>
                  <th class="w-12">
                    <span class="sr-only">{{ t('batch.selectAll') }}</span>
                  </th>
                  <th>{{ t('newTask.fileCount', { count: batchHistoryItems.length }) }}</th>
                  <th class="w-[110px]">{{ t('newTask.targetLanguage') }}</th>
                  <th class="w-[170px]">{{ t('batch.stepProgress') }}</th>
                  <th class="w-[96px]" aria-hidden="true"></th>
                  <th class="w-[108px] text-right">{{ t('batch.openTask') }}</th>
                </tr>
              </thead>
              <tbody>
                <tr
                  v-for="item in batchHistoryItems"
                  :key="item.id"
                  :data-testid="`batch-row-${item.id}`"
                  class="transition-[background-color] duration-fast ease-out-expo"
                  :class="isSelected(item.id) ? 'bg-active-bg/50' : ''"
                >>
                  <td>
                    <input
                      :data-testid="`batch-select-${item.id}`"
                      type="checkbox"
                      :checked="isSelected(item.id)"
                      :disabled="!isTaskExportReady(item.status)"
                      class="w-4 h-4 rounded accent-[var(--accent)]"
                      :aria-label="item.title"
                      @change="toggleSelection(item.id, ($event.target as HTMLInputElement).checked)"
                    />
                  </td>

                  <td class="min-w-0">
                    <button
                      type="button"
                      class="flex flex-col min-w-0 w-full text-left group"
                      @click="appStore.openTask(item.id)"
                    >
                      <span class="text-sm font-semibold text-ink group-hover:underline truncate">
                        {{ item.title }}
                      </span>
                      <span class="text-xs text-ink-muted tabular-nums truncate mt-0.5">
                        {{ taskSpecs(item.id) }}
                      </span>
                    </button>
                  </td>

                  <td class="text-xs text-ink-secondary tabular-nums whitespace-nowrap">
                    {{ languagePair(item) }}
                  </td>

                  <td>
                    <div class="flex items-center gap-2 min-w-0">
                      <span class="text-xs tabular-nums text-ink-secondary w-9 shrink-0">
                        {{ formatStepProgress(item.id) }}
                      </span>
                      <div class="h-1.5 flex-1 min-w-0 rounded-full bg-surface-muted overflow-hidden">
                        <div
                          class="h-full w-full rounded-full bg-accent progress-track-scale"
                          :class="stepProgressState(item.id).percent < 100 ? 'progress-shimmer' : ''"
                          :style="{ transform: `scaleX(${stepProgressState(item.id).percent / 100})` }"
                        />
                      </div>
                    </div>
                  </td>

                  <td>
                    <span
                      class="inline-flex px-2 py-0.5 rounded-full border text-xs font-medium whitespace-nowrap"
                      :class="statusBadgeClass(item.status)"
                    >
                      {{ t(`status.${item.status}`) }}
                    </span>
                  </td>

                  <td class="text-right">
                    <div class="inline-flex items-center justify-end gap-1">
                      <button
                        v-if="item.status === 'running'"
                        type="button"
                        :data-testid="`batch-pause-${item.id}`"
                        :aria-label="t('batch.pauseTask')"
                        :title="t('batch.pauseTask')"
                        class="p-1.5 rounded-[8px] border border-hairline text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                        @click="pauseBatchTask(item.id)"
                      >
                        <Pause class="w-3.5 h-3.5" />
                      </button>

                      <button
                        v-if="item.status === 'paused' || item.status === 'failed' || item.status === 'cancelled'"
                        type="button"
                        :data-testid="`batch-retry-${item.id}`"
                        :aria-label="t('batch.retryTask')"
                        :title="t('batch.retryTask')"
                        class="p-1.5 rounded-[8px] border border-hairline text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                        @click="retryBatchTask(item.id)"
                      >
                        <RotateCcw class="w-3.5 h-3.5" />
                      </button>

                      <button
                        type="button"
                        :data-testid="`batch-open-${item.id}`"
                        :aria-label="t('batch.openTask')"
                        :title="t('batch.openTask')"
                        class="p-1.5 rounded-[8px] border border-hairline bg-surface-muted text-ink hover:border-hairline-strong focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                        @click="appStore.openTask(item.id)"
                      >
                        <ExternalLink class="w-3.5 h-3.5" />
                      </button>
                    </div>
                  </td>
                </tr>
              </tbody>
            </table>
          </div>
        </section>
      </div>
    </div>

    <!-- Batch export modal -->
    <Transition name="modal">
    <div
      v-if="exportModalOpen"
      class="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4"
      @click.self="closeExportModal"
    >
      <div
        data-testid="batch-export-modal"
        role="dialog"
        aria-modal="true"
        aria-labelledby="batch-export-title"
        class="clarity-panel w-full max-w-lg p-5 space-y-4"
      >
        <div class="flex items-center justify-between">
          <h2 id="batch-export-title" class="text-base font-semibold text-ink">
            {{ t('batch.exportModalTitle') }}
          </h2>
          <button
            type="button"
            :aria-label="t('common.dismiss')"
            class="p-1 rounded-[8px] text-ink-muted hover:text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="closeExportModal"
          >
            <X class="w-4 h-4" />
          </button>
        </div>

        <div class="space-y-3">
          <label v-if="styleApplies" class="block space-y-1.5">
            <span class="text-xs font-medium text-ink-secondary">{{ t('batch.styleTemplate') }}</span>
            <select
              v-model="selectedStyleId"
              data-testid="batch-export-style-select"
              class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            >
              <option v-for="tpl in configStore.styleTemplates" :key="tpl.id" :value="tpl.id">
                {{ translateBuiltinName(tpl.i18n_key, tpl.name) }}
              </option>
            </select>
          </label>
          <p v-else class="text-xs leading-relaxed text-ink-muted" data-testid="batch-export-style-hint">
            {{ t('batch.styleIgnoredHint') }}
          </p>

          <div class="space-y-1.5">
            <span class="text-xs font-medium text-ink-secondary">{{ t('batch.exportMode') }}</span>
            <div
              role="radiogroup"
              :aria-label="t('batch.exportMode')"
              class="grid grid-cols-1 sm:grid-cols-2 gap-2"
            >
              <button
                v-for="format in BATCH_EXPORT_FORMATS"
                :key="format"
                type="button"
                role="radio"
                :aria-checked="selectedTarget === format"
                :data-testid="`batch-export-format-${format}`"
                class="min-w-0 rounded-[10px] border px-3 py-2 text-left text-xs font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                :class="
                  selectedTarget === format
                    ? 'border-accent bg-active-bg text-active-fg'
                    : 'border-hairline bg-surface text-ink hover:bg-hover-bg'
                "
                @click="selectedTarget = format"
              >
                <span class="block truncate">{{ t(`batch.exportTargets.${format}`) }}</span>
              </button>
            </div>
          </div>
        </div>

        <div class="flex items-center justify-end gap-2 pt-2">
          <button
            type="button"
            class="px-3.5 py-2 rounded-[10px] text-xs font-medium text-ink-secondary hover:text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="closeExportModal"
          >
            {{ t('common.cancel') }}
          </button>
          <button
            type="button"
            data-testid="batch-export-submit-btn"
            :disabled="exporting || selectedIds.length === 0"
            class="btn-accent px-4 py-2 text-xs font-semibold"
            @click="submitBatchExport"
          >
            {{ t('batch.submitExport') }}
          </button>
        </div>
      </div>
    </div>
    </Transition>
  </div>
</template>
