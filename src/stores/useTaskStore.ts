import { ref, shallowRef } from 'vue';
import { defineStore } from 'pinia';
import { apiClient, isMockRuntime } from '@/api/client';
import type {
  CoreErrorPayload,
  CostUpdatedEvent,
  DeleteTaskResult,
  NodeStatus,
  NodeStatusEvent,
  ProofreadDocDto,
  StepDetailView,
  SubtitleDocument,
  TaskDetailDto,
  TaskProgressEvent,
  TokenUsage,
  UpdateTaskSnapshotRequest,
} from '@/bindings';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';

export interface LiveNodeState {
  status: NodeStatus;
  progress?: number | null;
  error?: CoreErrorPayload | null;
  completed_batches?: number | null;
  total_batches?: number | null;
  partial_usage?: TokenUsage | null;
  started_at?: string | null;
}

export const useTaskStore = defineStore('task', () => {
  const activeTaskId = ref<string | null>(null);
  const activeTaskDetail = ref<TaskDetailDto | null>(null);
  const selectedNodeId = ref<string | null>(null);
  const liveNodeStates = ref<Record<string, LiveNodeState>>({});

  // Kept shallow so 10,000+ cue entries never incur Vue deep reactive proxy overhead
  const activeStepDetail = shallowRef<StepDetailView | null>(null);
  const activeProofreadDoc = shallowRef<ProofreadDocDto | null>(null);
  const loadingTask = ref(false);
  const loadingStep = ref(false);

  let taskLoadEpoch = 0;
  let stepLoadSeq = 0;
  let liveNodeSeq = 0;
  let liveNodeUpdatedAtSeq: Record<string, number> = {};
  let taskProgressSeq = 0;

  function pruneLiveNodeStatesAfter(thresholdSeq: number): void {
    if (liveNodeSeq <= thresholdSeq) {
      liveNodeStates.value = {};
      liveNodeUpdatedAtSeq = {};
      return;
    }
    const retained: Record<string, LiveNodeState> = {};
    const retainedSeqs: Record<string, number> = {};
    for (const [nodeId, seq] of Object.entries(liveNodeUpdatedAtSeq)) {
      const state = liveNodeStates.value[nodeId];
      if (seq > thresholdSeq && state) {
        retained[nodeId] = state;
        retainedSeqs[nodeId] = seq;
      }
    }
    liveNodeStates.value = retained;
    liveNodeUpdatedAtSeq = retainedSeqs;
  }

  function clear(): void {
    taskLoadEpoch++;
    stepLoadSeq++;
    liveNodeStates.value = {};
    liveNodeUpdatedAtSeq = {};
    activeTaskId.value = null;
    activeTaskDetail.value = null;
    activeStepDetail.value = null;
    selectedNodeId.value = null;
    activeProofreadDoc.value = null;
    loadingTask.value = false;
    loadingStep.value = false;
  }

  async function selectTask(taskId: string | null): Promise<void> {
    const epoch = ++taskLoadEpoch;
    stepLoadSeq++;
    // Immediately drop previous task state before fetching the next one
    liveNodeStates.value = {};
    liveNodeUpdatedAtSeq = {};
    activeProofreadDoc.value = null;
    activeTaskDetail.value = null;
    activeStepDetail.value = null;
    selectedNodeId.value = null;
    loadingStep.value = false;

    if (!taskId) {
      activeTaskId.value = null;
      loadingTask.value = false;
      return;
    }

    activeTaskId.value = taskId;
    loadingTask.value = true;
    try {
      const [detail, proofread] = await Promise.all([
        apiClient.getTaskDetail(taskId),
        apiClient.getProofread(taskId),
      ]);
      if (epoch !== taskLoadEpoch || activeTaskId.value !== taskId) {
        return;
      }
      activeTaskDetail.value = detail;
      activeProofreadDoc.value = proofread;
    } finally {
      if (epoch === taskLoadEpoch) {
        loadingTask.value = false;
      }
    }
  }

  async function refreshActiveTask(): Promise<void> {
    const taskId = activeTaskId.value;
    if (!taskId) {
      return;
    }
    const epoch = ++taskLoadEpoch;
    const refreshStartLiveSeq = liveNodeSeq;
    const [detail, proofread] = await Promise.all([
      apiClient.getTaskDetail(taskId),
      apiClient.getProofread(taskId),
    ]);
    if (epoch !== taskLoadEpoch || activeTaskId.value !== taskId) {
      return;
    }
    activeTaskDetail.value = detail;
    activeProofreadDoc.value = proofread;
    pruneLiveNodeStatesAfter(refreshStartLiveSeq);
  }

  async function selectStep(nodeId: string | null): Promise<void> {
    const seq = ++stepLoadSeq;
    selectedNodeId.value = nodeId;
    if (!nodeId || !activeTaskId.value) {
      activeStepDetail.value = null;
      loadingStep.value = false;
      return;
    }
    const taskId = activeTaskId.value;
    loadingStep.value = true;
    try {
      const detail = await apiClient.getStepDetail(taskId, nodeId);
      if (seq === stepLoadSeq && activeTaskId.value === taskId && selectedNodeId.value === nodeId) {
        activeStepDetail.value = detail;
      }
    } finally {
      if (seq === stepLoadSeq) {
        loadingStep.value = false;
      }
    }
  }

  async function updateTaskSnapshot(request: UpdateTaskSnapshotRequest): Promise<void> {
    const updatedTask = await apiClient.updateTaskSnapshot(request);
    if (
      activeTaskId.value === updatedTask.id &&
      activeTaskDetail.value?.task.id === updatedTask.id
    ) {
      activeTaskDetail.value = {
        ...activeTaskDetail.value,
        task: updatedTask,
      };
    }
  }

  async function saveProofread(doc: SubtitleDocument, isManual = true): Promise<void> {
    const taskId = activeTaskId.value;
    if (!taskId) {
      return;
    }
    await apiClient.saveProofread(taskId, doc, isManual);
    if (activeTaskId.value !== taskId) {
      return;
    }
    activeProofreadDoc.value = {
      task_id: taskId,
      doc,
      is_manual: isManual,
    };
    if (activeTaskDetail.value?.task.id === taskId) {
      activeTaskDetail.value = {
        ...activeTaskDetail.value,
        has_manual_proofread_edits: isManual,
      };
    }
  }

  async function pauseActiveTask(): Promise<boolean> {
    const taskId = activeTaskId.value;
    if (!taskId) {
      return false;
    }
    const cancelled = await apiClient.pauseTask(taskId);
    if (cancelled && activeTaskId.value === taskId && isMockRuntime()) {
      await refreshActiveTask();
    }
    return cancelled;
  }

  async function rerunFromStep(
    stepIndex: number | null,
    allowOverwriteProofread = false,
  ): Promise<void> {
    const taskId = activeTaskId.value;
    if (!taskId) {
      return;
    }
    const startLiveSeq = liveNodeSeq;
    const startProgressSeq = taskProgressSeq;
    await apiClient.rerunFromStep(taskId, stepIndex, allowOverwriteProofread);
    if (activeTaskId.value !== taskId) {
      return;
    }
    if (isMockRuntime()) {
      await refreshActiveTask();
      if (activeTaskId.value === taskId && selectedNodeId.value) {
        await selectStep(selectedNodeId.value);
      }
      return;
    }

    pruneLiveNodeStatesAfter(startLiveSeq);
    if (taskProgressSeq === startProgressSeq && activeTaskDetail.value?.task.id === taskId) {
      const detail = activeTaskDetail.value;
      const startIdx = stepIndex ?? detail.invalidated_from ?? 0;
      const preservedIds = new Set(
        detail.task.workflow_snapshot.nodes.slice(0, startIdx).map((n) => n.id),
      );
      activeTaskDetail.value = {
        ...detail,
        task: {
          ...detail.task,
          status: 'running',
          error_summary: null,
        },
        node_runs: detail.node_runs.filter((r) => preservedIds.has(r.node_id)),
        has_manual_proofread_edits: false,
        invalidated_from: null,
        invalidation_reason: null,
      };
      if (selectedNodeId.value && !preservedIds.has(selectedNodeId.value)) {
        activeStepDetail.value = null;
      }
    }
  }

  async function handleTaskProgressEvent(ev: TaskProgressEvent): Promise<void> {
    if (activeTaskId.value !== ev.task_id || activeTaskDetail.value?.task.id !== ev.task_id) {
      return;
    }
    taskProgressSeq++;
    activeTaskDetail.value = {
      ...activeTaskDetail.value,
      task: {
        ...activeTaskDetail.value.task,
        status: ev.status,
      },
    };
    if (
      ev.awaiting_review ||
      ev.status === 'completed' ||
      ev.status === 'failed' ||
      ev.status === 'cancelled' ||
      ev.status === 'paused'
    ) {
      await refreshActiveTask();
    }
  }

  async function handleNodeStatusEvent(ev: NodeStatusEvent): Promise<void> {
    if (activeTaskId.value !== ev.task_id || activeTaskDetail.value?.task.id !== ev.task_id) {
      return;
    }
    const nextSeq = ++liveNodeSeq;
    liveNodeUpdatedAtSeq[ev.node_id] = nextSeq;
    const prev = liveNodeStates.value[ev.node_id];
    const startedAt =
      ev.record?.started_at ??
      prev?.started_at ??
      (ev.status === 'running' ? new Date().toISOString() : null);
    liveNodeStates.value = {
      ...liveNodeStates.value,
      [ev.node_id]: {
        status: ev.status,
        progress: ev.progress,
        error: ev.error,
        completed_batches:
          ev.completed_batches ?? (ev.status === 'running' ? prev?.completed_batches ?? null : null),
        total_batches:
          ev.total_batches ?? (ev.status === 'running' ? prev?.total_batches ?? null : null),
        partial_usage:
          ev.partial_usage ?? (ev.status === 'running' ? prev?.partial_usage ?? null : null),
        started_at: startedAt,
      },
    };
    if (ev.record) {
      const existing = activeTaskDetail.value.node_runs;
      const idx = existing.findIndex((r) => r.node_id === ev.node_id);
      const nextRuns =
        idx >= 0
          ? existing.map((r, i) => (i === idx ? ev.record! : r))
          : [...existing, ev.record];
      activeTaskDetail.value = {
        ...activeTaskDetail.value,
        node_runs: nextRuns,
      };
    }
    if (selectedNodeId.value === ev.node_id && ev.status !== 'running') {
      await selectStep(ev.node_id);
    }
  }

  function applyTaskDeletionOutcome(result: DeleteTaskResult): DeleteTaskResult {
    const appStore = useAppStore();
    const deletedSet = new Set(result.deleted_ids);

    if (
      (activeTaskId.value && deletedSet.has(activeTaskId.value)) ||
      (appStore.selectedTaskId && deletedSet.has(appStore.selectedTaskId))
    ) {
      clear();
      appStore.navigateTo('new-task', { taskId: null });
    }
    return result;
  }

  async function finalizeTaskDeletion(result: DeleteTaskResult): Promise<DeleteTaskResult> {
    const appStore = useAppStore();
    const configStore = useConfigStore();
    applyTaskDeletionOutcome(result);
    await appStore.refreshHistory();
    if (
      appStore.activeView === 'batch' &&
      appStore.selectedBatchId &&
      !appStore.history.some((item) => item.batch_id === appStore.selectedBatchId)
    ) {
      appStore.navigateTo('new-task', { batchId: null });
    }
    void configStore.refreshCacheStats().catch(() => undefined);
    return result;
  }

  async function deleteTask(taskId: string): Promise<DeleteTaskResult> {
    const result = await apiClient.deleteTask(taskId);
    return finalizeTaskDeletion(result);
  }

  async function deleteTasksBatch(taskIds: string[]): Promise<DeleteTaskResult> {
    const result = await apiClient.deleteTasksBatch(taskIds);
    return finalizeTaskDeletion(result);
  }

  function handleCostUpdatedEvent(ev: CostUpdatedEvent): void {
    if (activeTaskId.value !== ev.task_id || activeTaskDetail.value?.task.id !== ev.task_id) {
      return;
    }
    activeTaskDetail.value = {
      ...activeTaskDetail.value,
      task: {
        ...activeTaskDetail.value.task,
        cost_summary: ev.cost_summary,
      },
    };
  }

  return {
    activeTaskId,
    activeTaskDetail,
    activeStepDetail,
    selectedNodeId,
    liveNodeStates,
    activeProofreadDoc,
    loadingTask,
    loadingStep,
    clear,
    selectTask,
    refreshActiveTask,
    selectStep,
    updateTaskSnapshot,
    saveProofread,
    pauseActiveTask,
    rerunFromStep,
    deleteTask,
    deleteTasksBatch,
    handleTaskProgressEvent,
    handleNodeStatusEvent,
    handleCostUpdatedEvent,
  };
});
