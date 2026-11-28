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
  const activeStepDetail = ref<StepDetailView | null>(null);
  const selectedNodeId = ref<string | null>(null);

  // Kept shallow so 10,000+ cue entries never incur Vue deep reactive proxy overhead
  const activeProofreadDoc = shallowRef<ProofreadDocDto | null>(null);
  const loadingTask = ref(false);
  const loadingStep = ref(false);

  let loadSequence = 0;

  function clear(): void {
    loadSequence++;
    activeTaskId.value = null;
    activeTaskDetail.value = null;
    activeStepDetail.value = null;
    selectedNodeId.value = null;
    activeProofreadDoc.value = null;
  }

  async function selectTask(taskId: string | null): Promise<void> {
    const seq = ++loadSequence;
    // Immediately drop previous task's subtitle document before fetching the next one
    activeProofreadDoc.value = null;
    activeStepDetail.value = null;
    selectedNodeId.value = null;

    if (!taskId) {
      activeTaskId.value = null;
      activeTaskDetail.value = null;
      return;
    }

    activeTaskId.value = taskId;
    loadingTask.value = true;
    try {
      const [detail, proofread] = await Promise.all([
        apiClient.getTaskDetail(taskId),
        apiClient.getProofread(taskId),
      ]);
      if (seq !== loadSequence) {
        return;
      }
      activeTaskDetail.value = detail;
      activeProofreadDoc.value = proofread;
    } finally {
      if (seq === loadSequence) {
        loadingTask.value = false;
      }
    }
  }

  async function refreshActiveTask(): Promise<void> {
    const taskId = activeTaskId.value;
    if (!taskId) {
      return;
    }
    const seq = ++loadSequence;
    const [detail, proofread] = await Promise.all([
      apiClient.getTaskDetail(taskId),
      apiClient.getProofread(taskId),
    ]);
    if (seq !== loadSequence) {
      return;
    }
    activeTaskDetail.value = detail;
    activeProofreadDoc.value = proofread;
  }

  async function selectStep(nodeId: string | null): Promise<void> {
    selectedNodeId.value = nodeId;
    if (!nodeId || !activeTaskId.value) {
      activeStepDetail.value = null;
      return;
    }
    const taskId = activeTaskId.value;
    loadingStep.value = true;
    try {
      const detail = await apiClient.getStepDetail(taskId, nodeId);
      if (activeTaskId.value === taskId && selectedNodeId.value === nodeId) {
        activeStepDetail.value = detail;
      }
    } finally {
      loadingStep.value = false;
    }
  }

  async function updateTaskSnapshot(request: UpdateTaskSnapshotRequest): Promise<void> {
    const updatedTask = await apiClient.updateTaskSnapshot(request);
    if (activeTaskDetail.value && activeTaskDetail.value.task.id === updatedTask.id) {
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
    activeProofreadDoc.value = {
      task_id: taskId,
      doc,
      is_manual: isManual,
    };
    if (activeTaskDetail.value && activeTaskDetail.value.task.id === taskId) {
      activeTaskDetail.value = {
        ...activeTaskDetail.value,
        has_manual_proofread_edits: isManual,
      };
    }
  }

  async function pauseActiveTask(): Promise<boolean> {
    if (!activeTaskId.value) {
      return false;
    }
    const cancelled = await apiClient.pauseTask(activeTaskId.value);
    if (cancelled) {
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
    await refreshActiveTask();
    if (selectedNodeId.value) {
      await selectStep(selectedNodeId.value);
    }
  }

  async function handleTaskProgressEvent(ev: TaskProgressEvent): Promise<void> {
    if (activeTaskId.value !== ev.task_id) {
      return;
    }
    if (activeTaskDetail.value) {
      activeTaskDetail.value = {
        ...activeTaskDetail.value,
        task: {
          ...activeTaskDetail.value.task,
          status: ev.status,
        },
      };
    }
    if (ev.awaiting_review || ev.status === 'completed' || ev.status === 'failed') {
      await refreshActiveTask();
    }
  }

  async function handleNodeStatusEvent(ev: NodeStatusEvent): Promise<void> {
    if (activeTaskId.value !== ev.task_id || !activeTaskDetail.value) {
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
    if (activeTaskId.value !== ev.task_id || !activeTaskDetail.value) {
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
