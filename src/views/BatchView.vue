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
import ToastBanner from '@/components/ToastBanner.vue';
import WorkspaceHeader from '@/components/WorkspaceHeader.vue';
import { useEscapeToClose } from '@/composables/useEscapeToClose';
import { useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import {
  aggregateBatchStats,
  formatCurrency,
  formatTokenCount,
  statusBadgeClass,
} from '@/utils/format';

type BatchExportTargetOption =
  | 'ass'
  | 'srt'
  | 'soft_sub_mkv'
  | 'soft_sub_mp4'
  | 'hard_sub_mp4';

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

function formatStepProgress(taskId: string): string {
  const dto = detailByTaskId.value[taskId];
  if (!dto) {
    return '—';
  }
  const total = dto.task.workflow_snapshot.nodes.length;
  const done = dto.node_runs.filter(
    (r) => r.status === 'completed' || r.status === 'skipped',
  ).length;
  return `${done}/${total}`;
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
  <div>
    <WorkspaceHeader :title="batchTitle" :subtitle="t('batch.subtitle')">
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
        </button>
      </template>
    </WorkspaceHeader>

    <div class="max-w-7xl mx-auto p-6 space-y-5">
      <!-- Batch cost & token summary -->
      <section
        data-testid="batch-cost-summary"
        class="clarity-card p-4 grid grid-cols-1 sm:grid-cols-3 gap-4"
      >
        <div>
          <div class="text-xs text-ink-muted">{{ t('batch.summaryCost') }}</div>
          <div class="text-base font-semibold tabular-nums text-ink mt-0.5">
            <template v-if="batchStats.totalsByCurrency.length > 0">
              <span v-for="(amt, idx) in batchStats.totalsByCurrency" :key="amt.currency">
                <span v-if="idx > 0"> + </span>
                <template v-if="amt.estimated_max > 0">
                  {{
                    t('cost.estimatedRange', {
                      min: formatCurrency(amt.estimated_min, amt.currency),
                      max: formatCurrency(amt.estimated_max, amt.currency),
                    })
                  }}
                </template>
                <template v-else-if="amt.actual_spent > 0">
                  {{ formatCurrency(amt.actual_spent, amt.currency) }}
                </template>
                <template v-else>—</template>
              </span>
            </template>
            <template v-else>{{ t('cost.localFree') }}</template>
          </div>
        </div>

        <div>
          <div class="text-xs text-ink-muted">{{ t('batch.actualSpent') }}</div>
          <div class="text-base font-semibold tabular-nums text-ink mt-0.5">
            <template v-if="batchStats.totalsByCurrency.length > 0">
              <span v-for="(amt, idx) in batchStats.totalsByCurrency" :key="amt.currency">
                <span v-if="idx > 0"> + </span>
                {{ formatCurrency(amt.actual_spent, amt.currency) }}
              </span>
            </template>
            <template v-else>{{ t('cost.localFree') }}</template>
          </div>
        </div>

        <div>
          <div class="text-xs text-ink-muted">{{ t('batch.totalTokens') }}</div>
          <div class="text-base font-semibold tabular-nums text-ink mt-0.5">
            <template v-if="batchStats.totalPromptTokens + batchStats.totalCompletionTokens > 0">
              {{
                formatTokenCount(
                  batchStats.totalPromptTokens + batchStats.totalCompletionTokens,
                )
              }}
            </template>
            <template v-else-if="batchStats.totalEstimatedTokensMax > 0">
              ~{{ formatTokenCount(batchStats.totalEstimatedTokensMax) }}
            </template>
            <template v-else>0</template>
          </div>
        </div>
      </section>

      <ToastBanner
        data-testid="batch-export-notice"
        :message="exportNotice"
        tone="success"
        @close="exportNotice = null"
      />

      <!-- Selection toolbar -->
      <div class="flex flex-wrap items-center justify-between gap-3">
        <div class="flex items-center gap-2">
          <button
            type="button"
            data-testid="batch-select-all-btn"
            :disabled="readyTaskIds.length === 0"
            class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-[10px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg disabled:opacity-50"
            @click="selectAllReady"
          >
            <CheckSquare class="w-3.5 h-3.5" />
            <span>{{ t('batch.selectAll') }}</span>
          </button>

          <button
            type="button"
            data-testid="batch-clear-selection-btn"
            :disabled="selectedIds.length === 0"
            class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-[10px] border border-hairline bg-surface text-xs font-medium text-ink-secondary hover:bg-hover-bg disabled:opacity-50"
            @click="clearSelection"
          >
            <Square class="w-3.5 h-3.5" />
            <span>{{ t('batch.deselectAll') }}</span>
          </button>
        </div>

        <span class="text-xs font-medium text-ink-secondary tabular-nums">
          {{ t('batch.selectedCount', { count: selectedIds.length }) }}
        </span>
      </div>

      <!-- Task rows -->
      <div v-if="batchHistoryItems.length === 0" class="clarity-card p-8 text-center text-sm text-ink-muted">
        {{ t('batch.noBatchTasks') }}
      </div>

      <div v-else class="clarity-card divide-y divide-border-soft overflow-hidden">
        <div
          v-for="item in batchHistoryItems"
          :key="item.id"
          :data-testid="`batch-row-${item.id}`"
          class="p-3.5 flex flex-wrap items-center justify-between gap-3 hover:bg-hover-bg transition-colors"
        >
          <div class="flex items-center gap-3 min-w-0 flex-1">
            <input
              :data-testid="`batch-select-${item.id}`"
              type="checkbox"
              :checked="isSelected(item.id)"
              :disabled="!isTaskExportReady(item.status)"
              class="w-4 h-4 rounded accent-[var(--accent)]"
              @change="toggleSelection(item.id, ($event.target as HTMLInputElement).checked)"
            />

            <button
              type="button"
              class="min-w-0 flex-1 text-left group"
              @click="appStore.openTask(item.id)"
            >
              <div class="text-sm font-semibold text-ink group-hover:underline truncate">
                {{ item.title }}
              </div>
              <div class="flex flex-wrap items-center gap-2 text-xs text-ink-muted tabular-nums mt-0.5">
                <span>{{ (item.source_language || 'auto').toUpperCase() }} → {{ item.target_language }}</span>
                <span>· {{ t('batch.stepProgress') }}: {{ formatStepProgress(item.id) }}</span>
              </div>
            </button>
          </div>

          <div class="flex items-center gap-2 shrink-0">
            <span
              class="px-2.5 py-0.5 rounded-full border text-xs font-medium"
              :class="statusBadgeClass(item.status)"
            >
              {{ t(`status.${item.status}`) }}
            </span>

            <button
              v-if="item.status === 'running'"
              type="button"
              :data-testid="`batch-pause-${item.id}`"
              class="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-[10px] border border-hairline text-xs font-medium text-ink-secondary hover:bg-hover-bg"
              @click="pauseBatchTask(item.id)"
            >
              <Pause class="w-3.5 h-3.5" />
              <span>{{ t('batch.pauseTask') }}</span>
            </button>

            <button
              v-if="item.status === 'paused' || item.status === 'failed' || item.status === 'cancelled'"
              type="button"
              :data-testid="`batch-retry-${item.id}`"
              class="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-[10px] border border-hairline text-xs font-medium text-ink-secondary hover:bg-hover-bg"
              @click="retryBatchTask(item.id)"
            >
              <RotateCcw class="w-3.5 h-3.5" />
              <span>{{ t('batch.retryTask') }}</span>
            </button>

            <button
              type="button"
              :data-testid="`batch-open-${item.id}`"
              class="inline-flex items-center gap-1 px-3 py-1.5 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong"
              @click="appStore.openTask(item.id)"
            >
              <ExternalLink class="w-3.5 h-3.5" />
              <span>{{ t('batch.openTask') }}</span>
            </button>
          </div>
        </div>
      </div>

      <!-- Batch export modal -->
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
          class="clarity-panel w-full max-w-md p-5 space-y-4"
        >
          <div class="flex items-center justify-between">
            <h2 id="batch-export-title" class="text-base font-semibold text-ink">{{ t('batch.exportModalTitle') }}</h2>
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
                <option
                  v-for="tpl in configStore.styleTemplates"
                  :key="tpl.id"
                  :value="tpl.id"
                >
                  {{ translateBuiltinName(tpl.i18n_key, tpl.name) }}
                </option>
              </select>
            </label>
            <p v-else class="text-xs leading-relaxed text-ink-muted" data-testid="batch-export-style-hint">
              {{ t('batch.styleIgnoredHint') }}
            </p>

            <label class="block space-y-1.5">
              <span class="text-xs font-medium text-ink-secondary">{{ t('batch.exportMode') }}</span>
              <select
                v-model="selectedTarget"
                data-testid="batch-export-target-select"
                class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              >
                <option value="ass">{{ t('batch.exportTargets.ass') }}</option>
                <option value="srt">{{ t('batch.exportTargets.srt') }}</option>
                <option value="soft_sub_mkv">{{ t('batch.exportTargets.soft_sub_mkv') }}</option>
                <option value="soft_sub_mp4">{{ t('batch.exportTargets.soft_sub_mp4') }}</option>
                <option value="hard_sub_mp4">{{ t('batch.exportTargets.hard_sub_mp4') }}</option>
              </select>
            </label>
          </div>

          <div class="flex items-center justify-end gap-2 pt-2">
            <button
              type="button"
              class="px-3.5 py-2 rounded-[10px] border border-hairline text-xs font-medium text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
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
    </div>
  </div>
</template>
