<script setup lang="ts">
import { computed, ref, watch, type Ref } from 'vue';
import { AlertTriangle, ArrowLeft, Pause, Play } from 'lucide-vue-next';
import { CoreClientError } from '@/api/client';
import PipelineStepList from '@/components/PipelineStepList.vue';
import ProofreadTable from '@/components/ProofreadTable.vue';
import StylePreviewPanel from '@/components/StylePreviewPanel.vue';
import { useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useTaskStore } from '@/stores/useTaskStore';
import { formatMediaDuration, statusBadgeClass } from '@/utils/format';

type DetailTab = 'pipeline' | 'proofread' | 'style';

interface PipelineExposedApi {
  hasUnsavedChanges: Ref<boolean> | boolean;
  flushPendingSnapshot: () => Promise<boolean>;
}

const { t } = useI18n();
const appStore = useAppStore();
const taskStore = useTaskStore();

const activeTab = ref<DetailTab>('pipeline');
const togglingExecution = ref(false);
const resumeConfirmOpen = ref(false);
let pipelineExposed: PipelineExposedApi | null = null;

function registerPipelineRef(el: unknown): void {
  if (el && typeof el === 'object' && 'flushPendingSnapshot' in el) {
    pipelineExposed = el as PipelineExposedApi;
  }
}

const task = computed(() => taskStore.activeTaskDetail?.task ?? null);
const proofreadDoc = computed(() => taskStore.activeProofreadDoc);

watch(
  () => appStore.selectedTaskId,
  async (taskId, prevTaskId) => {
    if (taskId !== prevTaskId) {
      activeTab.value = 'pipeline';
      pipelineExposed = null;
    }
    try {
      await taskStore.selectTask(taskId);
    } catch (err) {
      appStore.setError(err);
    }
  },
  { immediate: true },
);

const canResumeTask = computed(() => {
  const st = task.value?.status;
  return st === 'paused' || st === 'failed' || st === 'cancelled' || st === 'pending';
});

async function handlePause(): Promise<void> {
  if (togglingExecution.value) {
    return;
  }
  togglingExecution.value = true;
  try {
    await taskStore.pauseActiveTask();
    await appStore.refreshHistory();
  } catch (err) {
    appStore.setError(err);
  } finally {
    togglingExecution.value = false;
  }
}

async function handleResume(allowOverwrite = false): Promise<void> {
  if (togglingExecution.value) {
    return;
  }
  togglingExecution.value = true;
  appStore.clearError();
  try {
    if (!allowOverwrite && pipelineExposed) {
      const ok = await pipelineExposed.flushPendingSnapshot();
      if (!ok) {
        return;
      }
    }
    try {
      await taskStore.rerunFromStep(null, allowOverwrite);
      resumeConfirmOpen.value = false;
    } catch (err) {
      if (
        !allowOverwrite &&
        err instanceof CoreClientError &&
        err.errorCode === 'proofread_overwrite_requires_confirmation'
      ) {
        resumeConfirmOpen.value = true;
        return;
      }
      throw err;
    }
    await appStore.refreshHistory();
  } catch (err) {
    appStore.setError(err);
  } finally {
    togglingExecution.value = false;
  }
}
</script>

<template>
  <div data-testid="task-detail-view" class="max-w-6xl mx-auto p-6 space-y-5">
    <div v-if="taskStore.loadingTask && !task" class="clarity-card p-8 text-center text-sm text-ink-muted">
      {{ t('common.loading') }}
    </div>

    <div
      v-else-if="!task"
      class="clarity-card p-8 text-center text-sm text-ink-muted"
    >
      {{ t('taskDetail.noTaskSelected') }}
    </div>

    <template v-else>
      <!-- Task Header -->
      <header class="clarity-card p-4 space-y-4">
        <div class="flex flex-wrap items-center justify-between gap-3">
          <div class="flex flex-wrap items-center gap-2.5 min-w-0">
            <button
              v-if="task.batch_id"
              type="button"
              data-testid="back-to-batch-btn"
              class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong"
              @click="appStore.openBatch(task.batch_id)"
            >
              <ArrowLeft class="w-3.5 h-3.5" />
              <span>{{ t('taskDetail.backToBatch') }}</span>
            </button>

            <h1 data-testid="task-detail-title" class="text-lg font-semibold text-ink truncate">
              {{ task.title }}
            </h1>

            <span
              data-testid="task-detail-status"
              class="px-2.5 py-0.5 rounded-full border text-xs font-medium"
              :class="statusBadgeClass(task.status)"
            >
              {{ t(`status.${task.status}`) }}
            </span>
          </div>

          <div class="flex flex-wrap items-center gap-2 shrink-0">
            <span class="px-2.5 py-1 rounded-[8px] bg-surface-muted text-xs font-medium text-ink-secondary tabular-nums">
              {{ (task.source_language || 'auto').toUpperCase() }} → {{ task.target_language }}
            </span>

            <span
              v-if="task.media_probe"
              class="px-2.5 py-1 rounded-[8px] bg-surface-muted text-xs text-ink-muted tabular-nums"
            >
              {{ formatMediaDuration(task.media_probe.duration_ms) }}
            </span>

            <button
              v-if="task.status === 'running'"
              type="button"
              data-testid="task-pause-btn"
              :disabled="togglingExecution"
              class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-[10px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-surface-muted"
              @click="handlePause"
            >
              <Pause class="w-3.5 h-3.5" />
              <span>{{ t('taskDetail.pause') }}</span>
            </button>

            <button
              v-else-if="canResumeTask"
              type="button"
              data-testid="task-resume-btn"
              :disabled="togglingExecution"
              class="btn-accent inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-semibold"
              @click="handleResume(false)"
            >
              <Play class="w-3.5 h-3.5" />
              <span>{{ t('taskDetail.resume') }}</span>
            </button>
          </div>
        </div>

        <!-- Three Native Clarity Workspace Tabs -->
        <div
          role="tablist"
          class="inline-flex p-1 rounded-[12px] bg-surface-muted border border-hairline gap-1"
        >
          <button
            type="button"
            role="tab"
            data-testid="tab-pipeline"
            :aria-selected="activeTab === 'pipeline'"
            class="px-4 py-1.5 rounded-[9px] text-xs font-semibold transition-colors"
            :style="
              activeTab === 'pipeline'
                ? { backgroundColor: 'var(--accent)', color: 'var(--accent-fg)' }
                : undefined
            "
            :class="
              activeTab === 'pipeline'
                ? 'shadow-clarity'
                : 'text-ink-secondary hover:text-ink'
            "
            @click="activeTab = 'pipeline'"
          >
            {{ t('taskDetail.tabs.pipeline') }}
          </button>

          <button
            type="button"
            role="tab"
            data-testid="tab-proofread"
            :aria-selected="activeTab === 'proofread'"
            class="px-4 py-1.5 rounded-[9px] text-xs font-semibold transition-colors"
            :style="
              activeTab === 'proofread'
                ? { backgroundColor: 'var(--accent)', color: 'var(--accent-fg)' }
                : undefined
            "
            :class="
              activeTab === 'proofread'
                ? 'shadow-clarity'
                : 'text-ink-secondary hover:text-ink'
            "
            @click="activeTab = 'proofread'"
          >
            {{ t('taskDetail.tabs.proofread') }}
          </button>

          <button
            type="button"
            role="tab"
            data-testid="tab-style"
            :aria-selected="activeTab === 'style'"
            class="px-4 py-1.5 rounded-[9px] text-xs font-semibold transition-colors"
            :style="
              activeTab === 'style'
                ? { backgroundColor: 'var(--accent)', color: 'var(--accent-fg)' }
                : undefined
            "
            :class="
              activeTab === 'style'
                ? 'shadow-clarity'
                : 'text-ink-secondary hover:text-ink'
            "
            @click="activeTab = 'style'"
          >
            {{ t('taskDetail.tabs.styleExport') }}
          </button>
        </div>
      </header>

      <!-- Tab Content -->
      <KeepAlive :max="3">
        <PipelineStepList
          v-if="activeTab === 'pipeline'"
          :key="`pipeline-${task.id}`"
          :ref="registerPipelineRef"
        />

        <ProofreadTable
          v-else-if="activeTab === 'proofread'"
          :key="`proofread-${task.id}`"
          :cues="proofreadDoc?.doc.cues"
          :task-id="task.id"
          :language="proofreadDoc?.doc.language ?? task.source_language"
          :has-word-timestamps="proofreadDoc?.doc.has_word_timestamps ?? false"
          :is-manual="proofreadDoc?.is_manual ?? false"
          :disabled="task.status === 'running'"
        />

        <StylePreviewPanel
          v-else
          :key="`style-${task.id}`"
          :task="task"
          :cues="proofreadDoc?.doc.cues"
        />
      </KeepAlive>

      <!-- Header Resume Proofread Overwrite Confirmation Modal -->
      <div
        v-if="resumeConfirmOpen"
        class="fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-4"
        @click.self="resumeConfirmOpen = false"
      >
        <div
          data-testid="resume-overwrite-modal"
          role="dialog"
          aria-modal="true"
          class="clarity-panel w-full max-w-md p-5 space-y-4"
        >
          <div class="flex items-start gap-3">
            <div class="w-9 h-9 rounded-[10px] bg-amber-500/15 text-amber-600 dark:text-amber-400 flex items-center justify-center shrink-0">
              <AlertTriangle class="w-5 h-5" />
            </div>
            <div class="space-y-1">
              <h3 class="text-base font-semibold text-ink">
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
              class="px-3.5 py-2 rounded-[10px] border border-hairline text-xs font-medium text-ink-secondary hover:bg-surface-muted"
              @click="resumeConfirmOpen = false"
            >
              {{ t('taskDetail.rerunConfirmCancel') }}
            </button>
            <button
              type="button"
              :disabled="togglingExecution"
              class="btn-accent px-4 py-2 text-xs font-semibold"
              @click="handleResume(true)"
            >
              {{ t('taskDetail.rerunConfirmContinue') }}
            </button>
          </div>
        </div>
      </div>
    </template>
  </div>
</template>
