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
import { errorDetailText } from '@/utils/redact';

export type AppNoticeTone = 'success' | 'info' | 'warning';

/** Non-blocking advisory surfaced through `ToastBanner` (e.g. GPU -> CPU fallback). */
export interface AppNotice {
  key: string;
  tone: AppNoticeTone;
  params?: Record<string, string | number>;
}

/** Configuration tabs, ordered by dependency: engines -> ASR -> LLM. */
export type ModelsTab = 'engines' | 'asr' | 'llm';

export type WorkspaceView =
  | 'new-task'
  | 'batch'
  | 'task-detail'
  | 'presets'
  | 'models'
  | 'settings';

export const useAppStore = defineStore('app', () => {
  const activeView = ref<WorkspaceView>('new-task');
  const activeModelsTab = ref<ModelsTab>('engines');
  const showOnboardingWizard = ref(false);
  const selectedBatchId = ref<string | null>(null);
  const selectedTaskId = ref<string | null>(null);
  const history = ref<TaskHistoryItem[]>([]);
  const historyLoading = ref(false);
  const lastError = ref<CoreErrorPayload | null>(null);
  const exportJobs = ref<Record<string, ExportProgressEvent>>({});
  const downloadJobs = ref<Record<string, DownloadProgressEvent>>({});
  const notice = ref<AppNotice | null>(null);

  let unsubscribers: UnsubscribeFn[] = [];
  const listenersReady = ref(false);
  let listenerEpoch = 0;
  let historySeq = 0;
  const notifiedFallbacks = new Set<string>();

  function clearError(): void {
    lastError.value = null;
  }

  function setError(err: unknown): void {
    if (err instanceof CoreClientError) {
      lastError.value = err.payload;
      return;
    }
    // Plain JS errors / strings never went through the Rust sanitizer: redact before rendering.
    lastError.value = {
      error_code: 'other',
      params: { detail: errorDetailText(err) },
    };
  }

  function dismissNotice(): void {
    notice.value = null;
  }

  /**
   * Raises the GPU -> CPU fallback toast at most once per `task:node`, so repeated
   * `node_status` events from a rerun do not spam the user.
   */
  function notifyGpuFallback(taskId: string, nodeId: string): void {
    const dedupeKey = `${taskId}:${nodeId}`;
    if (notifiedFallbacks.has(dedupeKey)) {
      return;
    }
    notifiedFallbacks.add(dedupeKey);
    notice.value = { key: 'taskDetail.gpuFallbackToast', tone: 'warning' };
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

  /** Opens "Models & Engines" directly on the requested configuration tab. */
  function openModelsTab(tab: ModelsTab): void {
    activeModelsTab.value = tab;
    activeView.value = 'models';
  }

  function openOnboardingWizard(): void {
    showOnboardingWizard.value = true;
  }

  function closeOnboardingWizard(): void {
    showOnboardingWizard.value = false;
  }

  async function refreshHistory(): Promise<void> {
    const seq = ++historySeq;
    historyLoading.value = true;
    try {
      const items = await apiClient.listHistory();
      if (seq === historySeq) {
        history.value = items;
      }
    } catch (err) {
      if (seq === historySeq) {
        setError(err);
      }
      throw err;
    } finally {
      if (seq === historySeq) {
        historyLoading.value = false;
      }
    }
  }

  async function initEventListeners(): Promise<void> {
    if (listenersReady.value) {
      return;
    }
    const epoch = ++listenerEpoch;
    listenersReady.value = true;

    const taskStore = useTaskStore();
    const results = await Promise.allSettled([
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
        // A new run of the same node may fall back again: allow the toast to fire once more.
        if (ev.status === 'running') {
          notifiedFallbacks.delete(`${ev.task_id}:${ev.node_id}`);
          return;
        }
        if (ev.record?.gpu_fallback_to_cpu) {
          notifyGpuFallback(ev.task_id, ev.node_id);
        }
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

    const resolvedHandles: UnsubscribeFn[] = [];
    let firstError: unknown = null;
    for (const res of results) {
      if (res.status === 'fulfilled') {
        resolvedHandles.push(res.value);
      } else if (firstError === null) {
        firstError = res.reason;
      }
    }

    if (epoch !== listenerEpoch || firstError !== null) {
      for (const unsub of resolvedHandles) {
        unsub();
      }
      if (epoch === listenerEpoch) {
        listenersReady.value = false;
      }
      if (firstError !== null) {
        throw firstError;
      }
      return;
    }

    unsubscribers = resolvedHandles;
  }

  function disposeEventListeners(): void {
    listenerEpoch++;
    for (const unsub of unsubscribers) {
      unsub();
    }
    unsubscribers = [];
    listenersReady.value = false;
  }

  return {
    activeView,
    activeModelsTab,
    showOnboardingWizard,
    openModelsTab,
    openOnboardingWizard,
    closeOnboardingWizard,
    selectedBatchId,
    selectedTaskId,
    history,
    historyLoading,
    listenersReady,
    lastError,
    exportJobs,
    downloadJobs,
    notice,
    clearError,
    setError,
    dismissNotice,
    notifyGpuFallback,
    navigateTo,
    openTask,
    openBatch,
    refreshHistory,
    initEventListeners,
    disposeEventListeners,
  };
});
