<script setup lang="ts">
import { computed, ref, watch, type Ref } from 'vue';
import {
  AlertTriangle,
  ArrowLeft,
  PanelRightClose,
  PanelRightOpen,
  Pause,
  Play,
} from 'lucide-vue-next';
import { CoreClientError } from '@/api/client';
import PipelineStepList from '@/components/PipelineStepList.vue';
import ProofreadTable from '@/components/ProofreadTable.vue';
import StylePreviewPanel from '@/components/StylePreviewPanel.vue';
import WorkspaceHeader from '@/components/WorkspaceHeader.vue';
import { useI18n } from '@/composables/useI18n';
import { useEscapeToClose } from '@/composables/useEscapeToClose';
import { useAppStore } from '@/stores/useAppStore';
import { useTaskStore } from '@/stores/useTaskStore';
import { formatMediaDuration, statusBadgeClass, truncateMiddleFilename } from '@/utils/format';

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
/** Dock state is per tab; the header toggle is the single entry point for collapse. */
const pipelineDockOpen = ref(true);
const styleDockOpen = ref(true);
let pipelineExposed: PipelineExposedApi | null = null;

const tabs = computed<Array<{ id: DetailTab; label: string }>>(() => [
  { id: 'pipeline', label: t('taskDetail.tabs.pipeline') },
  { id: 'proofread', label: t('taskDetail.tabs.proofread') },
  { id: 'style', label: t('taskDetail.tabs.styleExport') },
]);

function registerPipelineRef(el: unknown): void {
  if (el && typeof el === 'object' && 'flushPendingSnapshot' in el) {
    pipelineExposed = el as PipelineExposedApi;
  }
}

const task = computed(() => taskStore.activeTaskDetail?.task ?? null);
const proofreadDoc = computed(() => taskStore.activeProofreadDoc);

const showDockToggle = computed(() => activeTab.value !== 'proofread');
const activeDockOpen = computed(() =>
  activeTab.value === 'style' ? styleDockOpen.value : pipelineDockOpen.value,
);
const dockToggleLabel = computed(() => {
  const target =
    activeTab.value === 'style' ? t('dock.toggleStyleParams') : t('dock.toggleNodeDetail');
  return `${activeDockOpen.value ? t('dock.collapse') : t('dock.expand')} ${target}`;
});

function toggleActiveDock(): void {
  if (activeTab.value === 'style') {
    styleDockOpen.value = !styleDockOpen.value;
    return;
  }
  pipelineDockOpen.value = !pipelineDockOpen.value;
}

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

const displayTitle = computed(() => truncateMiddleFilename(task.value?.title ?? ''));

useEscapeToClose(
  () => resumeConfirmOpen.value,
  () => {
    resumeConfirmOpen.value = false;
  },
  () => !togglingExecution.value,
);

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
  <div data-testid="task-detail-view" class="flex-1 min-h-0 flex flex-col overflow-hidden">
    <div v-if="taskStore.loadingTask && !task" class="flex-1 min-h-0 fluid-scroll">
      <div class="stage-inner py-5">
        <div class="clarity-card p-8 text-center text-sm text-ink-muted">
          {{ t('common.loading') }}
        </div>
      </div>
    </div>

    <div v-else-if="!task" class="flex-1 min-h-0 fluid-scroll">
      <div class="stage-inner py-5">
        <div class="clarity-card p-8 text-center text-sm text-ink-muted">
          {{ t('taskDetail.noTaskSelected') }}
        </div>
      </div>
    </div>

    <template v-else>
      <WorkspaceHeader
        :centered="false"
        :title="displayTitle"
        :full-title="task.title"
        title-test-id="task-detail-title"
      >
        <template #leading>
          <button
            v-if="task.batch_id"
            type="button"
            data-testid="back-to-batch-btn"
            class="inline-flex items-center gap-1 px-2.5 py-1 rounded-[8px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="appStore.openBatch(task.batch_id)"
          >
            <ArrowLeft class="w-3.5 h-3.5" />
            <span>{{ t('taskDetail.backToBatch') }}</span>
          </button>
        </template>

        <template #meta>
          <span
            data-testid="task-detail-status"
            class="px-2.5 py-0.5 rounded-full border text-xs font-medium shrink-0"
            :class="statusBadgeClass(task.status)"
          >
            {{ t(`status.${task.status}`) }}
          </span>

          <span
            class="hidden xl:inline-flex px-2 py-0.5 rounded-[8px] bg-surface-muted text-xs font-medium text-ink-secondary tabular-nums shrink-0"
          >
            {{ (task.source_language || 'auto').toUpperCase() }} → {{ task.target_language }}
          </span>

          <span
            v-if="task.media_probe"
            class="hidden xl:inline-flex px-2 py-0.5 rounded-[8px] bg-surface-muted text-xs text-ink-muted tabular-nums shrink-0"
          >
            {{ formatMediaDuration(task.media_probe.duration_ms) }}
          </span>
        </template>

        <template #actions>
          <div
            role="tablist"
            class="inline-flex p-1 rounded-[10px] bg-surface-muted border border-hairline gap-0.5 shrink-0"
          >
            <button
              v-for="tab in tabs"
              :key="tab.id"
              type="button"
              role="tab"
              :data-testid="`tab-${tab.id}`"
              :aria-selected="activeTab === tab.id"
              class="px-2.5 xl:px-3 py-1 rounded-[8px] text-[13px] whitespace-nowrap transition-[background-color,color,box-shadow] duration-fast ease-out-expo focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              :class="
                activeTab === tab.id
                  ? 'bg-surface text-ink shadow-tab font-semibold'
                  : 'text-ink-muted hover:text-ink font-medium'
              "
              @click="activeTab = tab.id"
            >
              {{ tab.label }}
            </button>
          </div>

          <button
            v-if="task.status === 'running'"
            type="button"
            data-testid="task-pause-btn"
            :disabled="togglingExecution"
            :aria-label="t('taskDetail.pause')"
            class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-[10px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg disabled:opacity-50 shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="handlePause"
          >
            <Pause class="w-3.5 h-3.5" />
            <span class="hidden xl:inline">{{ t('taskDetail.pause') }}</span>
          </button>

          <button
            v-else-if="canResumeTask"
            type="button"
            data-testid="task-resume-btn"
            :disabled="togglingExecution"
            :aria-label="t('taskDetail.resume')"
            class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-[10px] border border-hairline bg-active-bg text-active-fg text-xs font-semibold hover:brightness-95 disabled:opacity-50 shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="handleResume(false)"
          >
            <Play class="w-3.5 h-3.5" />
            <span class="hidden xl:inline">{{ t('taskDetail.resume') }}</span>
          </button>

          <button
            v-if="showDockToggle"
            type="button"
            data-testid="task-dock-toggle-btn"
            :aria-expanded="activeDockOpen"
            :aria-label="dockToggleLabel"
            :title="dockToggleLabel"
            class="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-[10px] border text-xs font-medium shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            :class="
              activeDockOpen
                ? 'bg-active-bg text-active-fg border-transparent'
                : 'bg-surface text-ink-secondary border-hairline hover:bg-hover-bg'
            "
            @click="toggleActiveDock"
          >
            <PanelRightClose v-if="activeDockOpen" class="w-4 h-4" />
            <PanelRightOpen v-else class="w-4 h-4" />
            <span class="hidden xl:inline">{{ dockToggleLabel }}</span>
          </button>
        </template>
      </WorkspaceHeader>

      <!-- Tab Content -->
      <div class="flex-1 min-h-0 flex flex-col overflow-hidden">
        <KeepAlive :max="3">
          <PipelineStepList
            v-if="activeTab === 'pipeline'"
            :key="`pipeline-${task.id}`"
            :ref="registerPipelineRef"
            v-model:dock-open="pipelineDockOpen"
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
            @next-step="activeTab = 'style'"
          />

          <StylePreviewPanel
            v-else
            :key="`style-${task.id}`"
            :task="task"
            :cues="proofreadDoc?.doc.cues"
            v-model:dock-open="styleDockOpen"
          />
        </KeepAlive>
      </div>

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
          aria-labelledby="resume-overwrite-title"
          class="clarity-panel w-full max-w-md p-5 space-y-4"
        >
          <div class="flex items-start gap-3">
            <div class="w-9 h-9 rounded-[10px] bg-amber-500/15 text-amber-600 dark:text-amber-400 flex items-center justify-center shrink-0">
              <AlertTriangle class="w-5 h-5" />
            </div>
            <div class="space-y-1">
              <h3 id="resume-overwrite-title" class="text-base font-semibold text-ink">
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
              class="px-3.5 py-2 rounded-[10px] border border-hairline text-xs font-medium text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="resumeConfirmOpen = false"
            >
              {{ t('taskDetail.rerunConfirmCancel') }}
            </button>
            <button
              type="button"
              :disabled="togglingExecution"
              class="btn-accent px-4 py-2 text-xs font-semibold focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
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
