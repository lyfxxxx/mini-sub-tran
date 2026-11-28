import { ref } from 'vue';
import { defineStore } from 'pinia';
import { apiClient, CoreClientError, type UnsubscribeFn } from '@/api/client';
import type {
  CoreErrorPayload,
  DownloadProgressEvent,
  ExportProgressEvent,
  TaskHistoryItem,
} from '@/bindings';
import { useTaskStore } from '@/stores/useTaskStore';

export type WorkspaceView =
  | 'new-task'
  | 'batch'
  | 'task-detail'
  | 'presets'
  | 'models'
  | 'settings';

export const useAppStore = defineStore('app', () => {
  const activeView = ref<WorkspaceView>('new-task');
  const selectedBatchId = ref<string | null>(null);
  const selectedTaskId = ref<string | null>(null);
  const history = ref<TaskHistoryItem[]>([]);
  const historyLoading = ref(false);
  const lastError = ref<CoreErrorPayload | null>(null);
  const exportJobs = ref<Record<string, ExportProgressEvent>>({});
  const downloadJobs = ref<Record<string, DownloadProgressEvent>>({});

  let unsubscribers: UnsubscribeFn[] = [];
  let listenersReady = false;

  function clearError(): void {
    lastError.value = null;
  }

  function setError(err: unknown): void {
    if (err instanceof CoreClientError) {
      lastError.value = err.payload;
      return;
    }
    lastError.value = {
      error_code: 'other',
      params: { detail: err instanceof Error ? err.message : String(err) },
    };
  }

  function navigateTo(
    view: WorkspaceView,
    options?: { batchId?: string | null; taskId?: string | null },
  ): void {
    activeView.value = view;
    if (options && 'batchId' in options) {
      selectedBatchId.value = options.batchId ?? null;
    }
    if (options && 'taskId' in options) {
      selectedTaskId.value = options.taskId ?? null;
    }
  }

  function openTask(taskId: string): void {
    selectedTaskId.value = taskId;
    activeView.value = 'task-detail';
  }

  function openBatch(batchId: string): void {
    selectedBatchId.value = batchId;
    activeView.value = 'batch';
  }

  async function refreshHistory(): Promise<void> {
    historyLoading.value = true;
    try {
      history.value = await apiClient.listHistory();
    } catch (err) {
      setError(err);
      throw err;
    } finally {
      historyLoading.value = false;
    }
  }

  async function initEventListeners(): Promise<void> {
    if (listenersReady) {
      return;
    }
    listenersReady = true;

    const taskStore = useTaskStore();
    unsubscribers = await Promise.all([
      apiClient.onTaskProgress((ev) => {
        const idx = history.value.findIndex((item) => item.id === ev.task_id);
        if (idx >= 0) {
          history.value[idx] = {
            ...history.value[idx],
            status: ev.status,
            updated_at: new Date().toISOString(),
          };
        } else {
          void refreshHistory();
        }
        void taskStore.handleTaskProgressEvent(ev);
      }),
      apiClient.onNodeStatus((ev) => {
        void taskStore.handleNodeStatusEvent(ev);
      }),
      apiClient.onCostUpdated((ev) => {
        taskStore.handleCostUpdatedEvent(ev);
      }),
      apiClient.onExportProgress((ev) => {
        exportJobs.value = {
          ...exportJobs.value,
          [ev.job_id]: ev,
        };
      }),
      apiClient.onDownloadProgress((ev) => {
        downloadJobs.value = {
          ...downloadJobs.value,
          [ev.asset_id]: ev,
        };
      }),
    ]);
  }

  function disposeEventListeners(): void {
    for (const unsub of unsubscribers) {
      unsub();
    }
    unsubscribers = [];
    listenersReady = false;
  }

  return {
    activeView,
    selectedBatchId,
    selectedTaskId,
    history,
    historyLoading,
    lastError,
    exportJobs,
    downloadJobs,
    clearError,
    setError,
    navigateTo,
    openTask,
    openBatch,
    refreshHistory,
    initEventListeners,
    disposeEventListeners,
  };
});
