import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { isProxy, isReactive } from 'vue';
import { CoreClientError, apiClient, resetApiClient, setApiClient } from '@/api/client';
import { createMockApiClient } from '@/mocks/tauriMock';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import { useTaskStore } from '@/stores/useTaskStore';

function createDeferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

describe('Pinia stores & offline Tauri mock adapter', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    resetApiClient();
    document.documentElement.removeAttribute('data-theme');
    document.documentElement.classList.remove('dark');
    document.documentElement.style.cssText = '';
  });

  it('switches active task without retaining previous task cues in store (shallowRef)', async () => {
    const store = useTaskStore();
    await store.selectTask('task-1');
    expect(store.activeProofreadDoc?.task_id).toBe('task-1');
    const firstCuesRef = store.activeProofreadDoc?.doc.cues;
    expect(firstCuesRef?.length).toBeGreaterThan(0);
    expect(isReactive(store.activeProofreadDoc)).toBe(false);
    expect(isProxy(store.activeProofreadDoc?.doc.cues)).toBe(false);

    await store.selectTask('task-2');
    expect(store.activeProofreadDoc?.task_id).toBe('task-2');
    expect(store.activeProofreadDoc?.doc.cues).not.toBe(firstCuesRef);
    expect(isReactive(store.activeProofreadDoc)).toBe(false);
    expect(isProxy(store.activeProofreadDoc?.doc.cues)).toBe(false);

    store.clear();
    expect(store.activeProofreadDoc).toBeNull();
    expect(store.activeTaskDetail).toBeNull();
  });

  it('recomputes pre-run cost dynamically when nodes are toggled or strategy changes', async () => {
    const presets = await apiClient.listWorkflowPresets();
    const defaultPreset = presets.find((p) => p.id === 'preset-default');
    expect(defaultPreset).toBeDefined();

    const fullCost = await apiClient.estimateTaskCost(300_000, {
      preset_id: defaultPreset!.id,
      preset_name: defaultPreset!.name,
      nodes: structuredClone(defaultPreset!.nodes),
    });

    const reducedNodes = structuredClone(defaultPreset!.nodes).map((n) =>
      n.id === 'proofread_source' ? { ...n, enabled: false } : n,
    );
    const reducedCost = await apiClient.estimateTaskCost(300_000, {
      preset_id: defaultPreset!.id,
      preset_name: defaultPreset!.name,
      nodes: reducedNodes,
    });

    expect(reducedCost.totals_by_currency[0].estimated_max).toBeLessThan(
      fullCost.totals_by_currency[0].estimated_max,
    );
  });

  it('enforces proofread overwrite guard on rerunFromStep and cascades cleanly when confirmed', async () => {
    const taskStore = useTaskStore();
    await taskStore.selectTask('task-1');
    const originalDoc = structuredClone(taskStore.activeProofreadDoc!.doc);
    originalDoc.cues[0].target_text = '手工修改后的精准译文';

    await taskStore.saveProofread(originalDoc, true);
    expect(taskStore.activeProofreadDoc?.is_manual).toBe(true);
    expect(taskStore.activeTaskDetail?.has_manual_proofread_edits).toBe(true);

    // Must block rerun without explicit confirmation
    await expect(taskStore.rerunFromStep(3, false)).rejects.toMatchObject({
      errorCode: 'proofread_overwrite_requires_confirmation',
    });
    expect(taskStore.activeProofreadDoc?.doc.cues[0].target_text).toBe('手工修改后的精准译文');

    // Confirming overwrite clears dirty flag and cascades rerun cleanly
    await taskStore.rerunFromStep(3, true);
    expect(taskStore.activeTaskDetail?.has_manual_proofread_edits).toBe(false);
    expect(taskStore.activeProofreadDoc?.is_manual).toBe(false);

    const stepDetail = await apiClient.getStepDetail('task-1', 'translate');
    expect(stepDetail.input_doc).not.toBeNull();
    expect(stepDetail.output_doc).not.toBeNull();
    expect(stepDetail.record?.usage?.cached_tokens).toBeGreaterThan(0);
    expect(stepDetail.record?.cost_summary?.cache_hit_rate).toBeGreaterThan(0);
  });

  it('rejects text-only ASR endpoints with unsupported_asr_no_timestamps', async () => {
    await expect(
      apiClient.testProviderConnection({
        kind: 'asr',
        provider_id: null,
        base_url: 'https://api.example.com/v1',
        model: 'FunAudioLLM/SenseVoiceSmall',
        api_key: 'sk-test-123',
        supports_thinking: null,
      }),
    ).rejects.toSatisfy(
      (err: unknown) =>
        err instanceof CoreClientError &&
        err.errorCode === 'unsupported_asr_no_timestamps',
    );

    const ok = await apiClient.testProviderConnection({
      kind: 'asr',
      provider_id: null,
      base_url: 'https://api.groq.com/openai/v1',
      model: 'whisper-large-v3-turbo',
      api_key: 'gsk-test-123',
      supports_thinking: null,
    });
    expect(ok.ok).toBe(true);
    expect(ok.timestamp_granularity).toBe('word');
  });

  it('useConfigStore and useAppStore coordinate settings, theme, locale, and history', async () => {
    const configStore = useConfigStore();
    const appStore = useAppStore();

    await configStore.loadAll();
    await appStore.refreshHistory();

    expect(configStore.workflowPresets).toHaveLength(3);
    expect(configStore.styleTemplates).toHaveLength(7);
    expect(appStore.history.length).toBeGreaterThanOrEqual(2);

    await configStore.saveSettings({
      ...configStore.settings,
      ui_language: 'ja-JP',
      theme_mode: 'dark',
      accent_color: '#FACC15',
    });

    expect(document.documentElement.getAttribute('data-theme')).toBe('dark');
    expect(document.documentElement.style.getPropertyValue('--accent-fg')).toBe('#111827');

    appStore.openTask('task-1');
    expect(appStore.activeView).toBe('task-detail');
    expect(appStore.selectedTaskId).toBe('task-1');
  });

  it('cleans up async event listeners when disposed mid-flight or on registration failure', async () => {
    const base = createMockApiClient();
    const unsubSpies = Array.from({ length: 5 }, () => vi.fn());
    const deferreds = Array.from({ length: 5 }, () => createDeferred<() => void>());

    setApiClient({
      ...base,
      onTaskProgress: () => deferreds[0].promise,
      onNodeStatus: () => deferreds[1].promise,
      onCostUpdated: () => deferreds[2].promise,
      onExportProgress: () => deferreds[3].promise,
      onDownloadProgress: () => deferreds[4].promise,
    });

    const appStore = useAppStore();
    const initPromise = appStore.initEventListeners();
    expect(appStore.listenersReady).toBe(true);

    // Dispose before listener registration resolves
    appStore.disposeEventListeners();
    expect(appStore.listenersReady).toBe(false);

    deferreds.forEach((d, idx) => d.resolve(unsubSpies[idx]));
    await initPromise;

    for (const spy of unsubSpies) {
      expect(spy).toHaveBeenCalledTimes(1);
    }
    expect(appStore.listenersReady).toBe(false);

    // Partial rejection resets listenersReady so retry succeeds cleanly
    const retryUnsub = vi.fn();
    setApiClient({
      ...base,
      onTaskProgress: async () => retryUnsub,
      onNodeStatus: async () => {
        throw new Error('ipc failure');
      },
    });
    await expect(appStore.initEventListeners()).rejects.toThrow('ipc failure');
    expect(retryUnsub).toHaveBeenCalledTimes(1);
    expect(appStore.listenersReady).toBe(false);

    setApiClient(base);
    await appStore.initEventListeners();
    expect(appStore.listenersReady).toBe(true);
    appStore.disposeEventListeners();
  });

  it('keeps latest-wins order on concurrent refreshHistory calls', async () => {
    const base = createMockApiClient();
    const first = createDeferred<Awaited<ReturnType<typeof base.listHistory>>>();
    const second = createDeferred<Awaited<ReturnType<typeof base.listHistory>>>();
    let callCount = 0;

    setApiClient({
      ...base,
      listHistory: () => {
        callCount++;
        return callCount === 1 ? first.promise : second.promise;
      },
    });

    const appStore = useAppStore();
    const p1 = appStore.refreshHistory();
    const p2 = appStore.refreshHistory();

    const newerItem = {
      id: 'task-new',
      batch_id: null,
      batch_name: null,
      title: 'Newer.mp4',
      source_media_path: '/mock/media/Newer.mp4',
      source_language: 'en',
      target_language: 'zh-CN',
      status: 'completed' as const,
      created_at: '2026-11-28T10:00:00Z',
      updated_at: '2026-11-28T10:00:00Z',
    };
    second.resolve([newerItem]);
    await p2;

    first.resolve([]);
    await p1;

    expect(appStore.history).toEqual([newerItem]);
  });

  it('clears activeTaskDetail synchronously, keeps activeStepDetail shallow, and guards stale saveProofread', async () => {
    const base = createMockApiClient();
    const slowSave = createDeferred<null>();
    setApiClient({
      ...base,
      saveProofread: async (taskId, doc, isManual) => {
        if (taskId === 'task-1') {
          await slowSave.promise;
        }
        return base.saveProofread(taskId, doc, isManual);
      },
    });

    const taskStore = useTaskStore();
    await taskStore.selectTask('task-1');
    await taskStore.selectStep('translate');

    expect(taskStore.activeStepDetail?.node_id).toBe('translate');
    expect(isReactive(taskStore.activeStepDetail)).toBe(false);
    expect(isProxy(taskStore.activeStepDetail?.input_doc?.cues)).toBe(false);
    expect(isProxy(taskStore.activeStepDetail?.output_doc?.cues)).toBe(false);

    const doc1 = structuredClone(taskStore.activeProofreadDoc!.doc);
    doc1.cues[0].target_text = 'Delayed edit on task-1';
    const savePromise = taskStore.saveProofread(doc1, true);

    const switchPromise = taskStore.selectTask('task-2');
    // Immediately cleared before async resolution
    expect(taskStore.activeTaskDetail).toBeNull();
    expect(taskStore.activeStepDetail).toBeNull();
    expect(taskStore.activeProofreadDoc).toBeNull();

    await switchPromise;
    expect(taskStore.activeTaskDetail?.task.id).toBe('task-2');
    expect(taskStore.activeProofreadDoc?.task_id).toBe('task-2');
    expect(taskStore.activeTaskDetail?.has_manual_proofread_edits).toBe(false);

    // Resolving task-1's save must not overwrite task-2's store state
    slowSave.resolve(null);
    await savePromise;
    expect(taskStore.activeTaskDetail?.task.id).toBe('task-2');
    expect(taskStore.activeProofreadDoc?.task_id).toBe('task-2');
    expect(taskStore.activeTaskDetail?.has_manual_proofread_edits).toBe(false);
  });

  it('computes invalidatedFrom on snapshot edits, clears disabled caches on rerun, and respects mid-step pause', async () => {
    const detailBefore = await apiClient.getTaskDetail('task-1');
    const upstreamUpdatedAt = detailBefore.node_runs[0].updated_at;

    const updatedSnapshot = structuredClone(detailBefore.task.workflow_snapshot);
    updatedSnapshot.nodes[4].llm_config!.prompt_template = 'Refined translation prompt';

    await apiClient.updateTaskSnapshot({
      task_id: 'task-1',
      workflow_snapshot: updatedSnapshot,
      source_language: null,
      target_language: null,
      global_context: null,
      selected_audio_track: null,
      style_template_id: null,
    });

    const invalidatedDetail = await apiClient.getTaskDetail('task-1');
    expect(invalidatedDetail.invalidated_from).toBe(4);

    // Passing stepIndex = null uses invalidated_from (4), preserving upstream runs (0..3)
    await apiClient.rerunFromStep('task-1', null, true);
    const afterRerun = await apiClient.getTaskDetail('task-1');
    expect(afterRerun.invalidated_from).toBeNull();
    expect(afterRerun.node_runs[0].updated_at).toBe(upstreamUpdatedAt);
    expect(afterRerun.node_runs[4].status).toBe('completed');

    // Disabling all LLM steps clears downstream caches and recomputes final cost
    const disabledSnapshot = structuredClone(afterRerun.task.workflow_snapshot);
    for (let i = 2; i < disabledSnapshot.nodes.length; i++) {
      disabledSnapshot.nodes[i].enabled = false;
    }
    await apiClient.updateTaskSnapshot({
      task_id: 'task-1',
      workflow_snapshot: disabledSnapshot,
      source_language: null,
      target_language: null,
      global_context: null,
      selected_audio_track: null,
      style_template_id: null,
    });
    expect((await apiClient.getTaskDetail('task-1')).invalidated_from).toBe(2);

    await apiClient.rerunFromStep('task-1', null, true);
    const afterDisableRerun = await apiClient.getTaskDetail('task-1');
    expect(afterDisableRerun.node_runs[4].status).toBe('skipped');
    expect(afterDisableRerun.task.cost_summary?.totals_by_currency).toEqual([]);
    const clearedStep = await apiClient.getStepDetail('task-1', 'translate');
    expect(clearedStep.input_doc).toBeNull();
    expect(clearedStep.output_doc).toBeNull();

    // Zero-duration media yields 0 estimated tokens
    const zeroCost = await apiClient.estimateTaskCost(0, afterRerun.task.workflow_snapshot);
    expect(zeroCost.steps.every((s) => (s.estimated_tokens_max ?? 0) === 0)).toBe(true);

    // Mid-flight pauseTask prevents transitioning to awaiting_review
    const slowMock = createMockApiClient({ stepDelayMs: 25 });
    const presets = await slowMock.listWorkflowPresets();
    const runPromise = slowMock.createTasks(
      [
        {
          source_media_path: '/mock/media/pause_test.mp4',
          media_probe: null,
          selected_audio_track: 0,
          source_language: 'en',
          target_language: 'zh-CN',
          global_context: null,
          workflow_snapshot: {
            preset_id: presets[1].id,
            preset_name: presets[1].name,
            nodes: structuredClone(presets[1].nodes),
          },
          style_template_id: null,
          title: 'Pause Test',
        },
      ],
      null,
      true,
    );
    await new Promise((r) => setTimeout(r, 10));
    const paused = await slowMock.pauseTask('task-3');
    expect(paused).toBe(true);
    await runPromise;
    const pausedDetail = await slowMock.getTaskDetail('task-3');
    expect(pausedDetail.task.status).toBe('cancelled');
  });

  it('updates liveNodeStates on record-less NodeStatusEvent and refreshes on cancelled/paused TaskProgressEvent', async () => {
    const base = createMockApiClient();
    const getDetailSpy = vi.spyOn(base, 'getTaskDetail');
    setApiClient(base);

    const taskStore = useTaskStore();
    await taskStore.selectTask('task-1');
    const callsAfterSelect = getDetailSpy.mock.calls.length;

    await taskStore.handleNodeStatusEvent({
      task_id: 'task-1',
      node_id: 'asr',
      step_index: 1,
      status: 'running',
      progress: 0.42,
      completed_batches: null,
      total_batches: null,
      partial_usage: null,
      record: null,
      error: null,
    });
    expect(taskStore.liveNodeStates.asr).toMatchObject({
      status: 'running',
      progress: 0.42,
      error: null,
    });

    await taskStore.handleNodeStatusEvent({
      task_id: 'task-1',
      node_id: 'asr',
      step_index: 1,
      status: 'failed',
      progress: null,
      completed_batches: null,
      total_batches: null,
      partial_usage: null,
      record: null,
      error: { error_code: 'ffmpeg_failed', params: { detail: 'codec failure' } },
    });
    expect(taskStore.liveNodeStates.asr).toMatchObject({
      status: 'failed',
      progress: null,
      error: { error_code: 'ffmpeg_failed', params: { detail: 'codec failure' } },
    });

    await taskStore.handleTaskProgressEvent({
      task_id: 'task-1',
      status: 'cancelled',
      awaiting_review: false,
    });
    expect(getDetailSpy.mock.calls.length).toBe(callsAfterSelect + 1);
    expect(taskStore.liveNodeStates).toEqual({});

    await taskStore.handleNodeStatusEvent({
      task_id: 'task-1',
      node_id: 'translate',
      step_index: 4,
      status: 'running',
      progress: 0.25,
      completed_batches: null,
      total_batches: null,
      partial_usage: null,
      record: null,
      error: null,
    });
    expect(taskStore.liveNodeStates.translate?.status).toBe('running');

    await taskStore.handleTaskProgressEvent({
      task_id: 'task-1',
      status: 'paused',
      awaiting_review: false,
    });
    expect(getDetailSpy.mock.calls.length).toBe(callsAfterSelect + 2);
    expect(taskStore.liveNodeStates).toEqual({});
  });

  it('avoids Tokio refresh race on desktop rerunFromStep and pauseActiveTask', async () => {
    const base = createMockApiClient();
    const rerunMock = vi.fn(async () => null);
    const pauseMock = vi.fn(async () => true);
    const getDetailSpy = vi.fn((id: string) => base.getTaskDetail(id));
    setApiClient({
      ...base,
      getTaskDetail: getDetailSpy,
      rerunFromStep: rerunMock,
      pauseTask: pauseMock,
    });

    const taskStore = useTaskStore();
    await taskStore.selectTask('task-1');
    const callsAfterSelect = getDetailSpy.mock.calls.length;

    await taskStore.handleNodeStatusEvent({
      task_id: 'task-1',
      node_id: 'translate',
      step_index: 4,
      status: 'failed',
      progress: null,
      completed_batches: null,
      total_batches: null,
      partial_usage: null,
      record: null,
      error: { error_code: 'other', params: { detail: 'old error' } },
    });

    const win = window as unknown as Record<string, unknown>;
    win.__TAURI_INTERNALS__ = {};
    try {
      await taskStore.rerunFromStep(3, true);
      expect(rerunMock).toHaveBeenCalledWith('task-1', 3, true);
      // Must NOT race getTaskDetail against async Tokio background submission
      expect(getDetailSpy.mock.calls.length).toBe(callsAfterSelect);
      expect(taskStore.liveNodeStates).toEqual({});
      expect(taskStore.activeTaskDetail?.task.status).toBe('running');
      expect(taskStore.activeTaskDetail?.node_runs.map((r) => r.node_id)).toEqual([
        'extract_audio',
        'asr',
        'smart_split',
      ]);

      const paused = await taskStore.pauseActiveTask();
      expect(paused).toBe(true);
      expect(pauseMock).toHaveBeenCalledWith('task-1');
      expect(getDetailSpy.mock.calls.length).toBe(callsAfterSelect);
    } finally {
      delete win.__TAURI_INTERNALS__;
    }
  });
});

describe('Review P2: GPU fallback toast dedupe lifecycle', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    resetApiClient();
  });

  it('dedupes repeated fallbacks but re-arms after a new running event', async () => {
    const mock = createMockApiClient();
    let nodeHandler: ((ev: unknown) => void) | null = null;
    vi.spyOn(mock, 'onNodeStatus').mockImplementation(async (handler) => {
      nodeHandler = handler as unknown as (ev: unknown) => void;
      return () => {};
    });
    setApiClient(mock);

    const appStore = useAppStore();
    await appStore.initEventListeners();
    expect(nodeHandler).not.toBeNull();

    const emit = (status: string, fallback: boolean) =>
      nodeHandler!({
        task_id: 'task-1',
        node_id: 'asr',
        step_index: 1,
        status,
        progress: 1,
        record: fallback ? { gpu_fallback_to_cpu: true } : null,
        error: null,
      });

    emit('completed', true);
    expect(appStore.notice).not.toBeNull();
    expect(appStore.notice!.key).toBe('taskDetail.gpuFallbackToast');

    // Same node completing twice with the flag must not re-toast.
    appStore.dismissNotice();
    emit('completed', true);
    expect(appStore.notice).toBeNull();

    // A fresh run of the same node clears the dedupe key, so the next fallback notifies again.
    emit('running', false);
    emit('completed', true);
    expect(appStore.notice).not.toBeNull();

    appStore.disposeEventListeners();
  });
});
