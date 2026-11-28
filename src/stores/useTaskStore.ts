import { ref, shallowRef } from 'vue';
import { defineStore } from 'pinia';
import { apiClient } from '@/api/client';
import type {
  CostUpdatedEvent,
  NodeStatusEvent,
  ProofreadDocDto,
  StepDetailView,
  SubtitleDocument,
  TaskDetailDto,
  TaskProgressEvent,
  UpdateTaskSnapshotRequest,
} from '@/bindings';

export const useTaskStore = defineStore('task', () => {
  const activeTaskId = ref<string | null>(null);
  const activeTaskDetail = ref<TaskDetailDto | null>(null);
  const selectedNodeId = ref<string | null>(null);

  // Kept shallow so 10,000+ cue entries never incur Vue deep reactive proxy overhead
  const activeStepDetail = shallowRef<StepDetailView | null>(null);
  const activeProofreadDoc = shallowRef<ProofreadDocDto | null>(null);
  const loadingTask = ref(false);
  const loadingStep = ref(false);

  let taskLoadEpoch = 0;
  let stepLoadSeq = 0;

  function clear(): void {
    taskLoadEpoch++;
    stepLoadSeq++;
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
    const [detail, proofread] = await Promise.all([
      apiClient.getTaskDetail(taskId),
      apiClient.getProofread(taskId),
    ]);
    if (epoch !== taskLoadEpoch || activeTaskId.value !== taskId) {
      return;
    }
    activeTaskDetail.value = detail;
    activeProofreadDoc.value = proofread;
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
    if (cancelled && activeTaskId.value === taskId) {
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
    await apiClient.rerunFromStep(taskId, stepIndex, allowOverwriteProofread);
    if (activeTaskId.value !== taskId) {
      return;
    }
    await refreshActiveTask();
    if (activeTaskId.value === taskId && selectedNodeId.value) {
      await selectStep(selectedNodeId.value);
    }
  }

  async function handleTaskProgressEvent(ev: TaskProgressEvent): Promise<void> {
    if (activeTaskId.value !== ev.task_id || activeTaskDetail.value?.task.id !== ev.task_id) {
      return;
    }
    activeTaskDetail.value = {
      ...activeTaskDetail.value,
      task: {
        ...activeTaskDetail.value.task,
        status: ev.status,
      },
    };
    if (ev.awaiting_review || ev.status === 'completed' || ev.status === 'failed') {
      await refreshActiveTask();
    }
  }

  async function handleNodeStatusEvent(ev: NodeStatusEvent): Promise<void> {
    if (activeTaskId.value !== ev.task_id || activeTaskDetail.value?.task.id !== ev.task_id) {
      return;
    }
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
    handleTaskProgressEvent,
    handleNodeStatusEvent,
    handleCostUpdatedEvent,
  };
});
