import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils';
import { nextTick } from 'vue';
import { resetApiClient, setApiClient, CoreClientError } from '@/api/client';
import type { TaskDetailDto } from '@/bindings';
import PipelineStepList from '@/components/PipelineStepList.vue';
import { useI18n } from '@/composables/useI18n';
import { createMockApiClient } from '@/mocks/tauriMock';
import { useConfigStore } from '@/stores/useConfigStore';
import { useTaskStore } from '@/stores/useTaskStore';
import { cloneData } from '@/utils/workflow';
import NewTaskView from '@/views/NewTaskView.vue';

const wrappers: VueWrapper[] = [];

function track<T extends VueWrapper>(w: T): T {
  wrappers.push(w);
  return w;
}

describe('Phase 3 UX upgrade gates', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    resetApiClient();
    useI18n().setUiLanguage('zh-CN');
    document.documentElement.removeAttribute('data-theme');
    document.documentElement.classList.remove('dark');
  });

  afterEach(() => {
    while (wrappers.length > 0) {
      wrappers.pop()?.unmount();
    }
    vi.useRealTimers();
  });

  it('NewTaskView shows minimalist empty state first and supports per-file customization + sync/reset + ETA', async () => {
    const mock = createMockApiClient();
    const createSpy = vi.spyOn(mock, 'createTasks');
    setApiClient(mock);

    const configStore = useConfigStore();
    await configStore.loadAll();

    const wrapper = track(mount(NewTaskView));
    await flushPromises();

    // 1. Empty state: dropzone + defaults summary + single primary pick button; config & footer hidden
    expect(wrapper.find('[data-testid="new-task-empty-state"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="new-task-defaults-summary"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="pick-files-btn"]').exists()).toBe(true);
    expect(wrapper.findAll('.btn-accent')).toHaveLength(1);
    expect(wrapper.find('[data-testid="workflow-preset-select"]').exists()).toBe(false);
    expect(wrapper.find('[data-testid="new-task-cost-summary"]').exists()).toBe(false);
    expect(wrapper.find('[data-testid="start-tasks-btn"]').exists()).toBe(false);

    // 2. Drop 2 files: config panel + scope bar + concurrent ETA + start button appear
    const fileInput = wrapper.get('[data-testid="media-file-input"]');
    Object.defineProperty(fileInput.element, 'files', {
      value: [
        new File(['clip-a'], 'episode_01.mp4', { type: 'video/mp4' }),
        new File(['clip-b'], 'episode_02.mp4', { type: 'video/mp4' }),
      ],
      configurable: true,
    });
    await fileInput.trigger('change');
    await flushPromises();

    expect(wrapper.find('[data-testid="new-task-empty-state"]').exists()).toBe(false);
    expect(wrapper.find('[data-testid="batch-config-scope-bar"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="new-task-eta-range"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="start-tasks-btn"]').exists()).toBe(true);
    expect(wrapper.findAll('.btn-accent')).toHaveLength(1);

    // 3. Customize file 1 independently: target language -> en, disable proofread_source
    await wrapper.get('[data-testid="selected-file-1"]').trigger('click');
    await nextTick();
    await wrapper.get('[data-testid="target-language-select"]').setValue('en');
    await wrapper.get('[data-testid="toggle-node-proofread_source"]').setValue(false);
    await flushPromises();

    expect(wrapper.find('[data-testid="file-custom-badge-0"]').exists()).toBe(false);
    expect(wrapper.find('[data-testid="file-custom-badge-1"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="active-file-subtotal"]').exists()).toBe(true);

    // File 0 stays on shared zh-CN target language
    await wrapper.get('[data-testid="scope-all-files-btn"]').trigger('click');
    await nextTick();
    expect(
      (wrapper.get('[data-testid="target-language-select"]').element as HTMLSelectElement).value,
    ).toBe('zh-CN');

    // Submit batch and verify distinct per-file requests reach createTasks
    await wrapper.get('[data-testid="start-tasks-btn"]').trigger('click');
    await flushPromises();

    expect(createSpy).toHaveBeenCalledTimes(1);
    const reqs = createSpy.mock.calls[0][0];
    expect(reqs).toHaveLength(2);
    expect(reqs[0].target_language).toBe('zh-CN');
    expect(
      reqs[0].workflow_snapshot.nodes.find((n) => n.id === 'proofread_source')?.enabled,
    ).toBe(true);
    expect(reqs[1].target_language).toBe('en');
    expect(
      reqs[1].workflow_snapshot.nodes.find((n) => n.id === 'proofread_source')?.enabled,
    ).toBe(false);
  });

  it('NewTaskView reset-file-override and sync-config-to-all behave deterministically', async () => {
    const configStore = useConfigStore();
    await configStore.loadAll();

    const wrapper = track(mount(NewTaskView));
    await flushPromises();

    const fileInput = wrapper.get('[data-testid="media-file-input"]');
    Object.defineProperty(fileInput.element, 'files', {
      value: [
        new File(['a'], 'clip_a.mp4', { type: 'video/mp4' }),
        new File(['b'], 'clip_b.mp4', { type: 'video/mp4' }),
      ],
      configurable: true,
    });
    await fileInput.trigger('change');
    await flushPromises();

    await wrapper.get('[data-testid="selected-file-0"]').trigger('click');
    await wrapper.get('[data-testid="target-language-select"]').setValue('ja');
    await nextTick();
    expect(wrapper.find('[data-testid="file-custom-badge-0"]').exists()).toBe(true);

    await wrapper.get('[data-testid="reset-file-override-btn"]').trigger('click');
    await flushPromises();
    expect(wrapper.find('[data-testid="file-custom-badge-0"]').exists()).toBe(false);

    // Customize file 1, then sync to all files
    await wrapper.get('[data-testid="selected-file-1"]').trigger('click');
    await wrapper.get('[data-testid="target-language-select"]').setValue('ko');
    await nextTick();
    expect(wrapper.find('[data-testid="file-custom-badge-1"]').exists()).toBe(true);

    await wrapper.get('[data-testid="sync-config-to-all-btn"]').trigger('click');
    await flushPromises();
    expect(wrapper.find('[data-testid="file-custom-badge-0"]').exists()).toBe(false);
    expect(wrapper.find('[data-testid="file-custom-badge-1"]').exists()).toBe(false);
    expect(
      (wrapper.get('[data-testid="target-language-select"]').element as HTMLSelectElement).value,
    ).toBe('ko');
  });

  it('PipelineStepList distinguishes advisory global drift from hard config invalidation with cache tags', async () => {
    const base = createMockApiClient();
    const completedDetail = await base.getTaskDetail('task-1');

    const advisoryDetail: TaskDetailDto = {
      ...cloneData(completedDetail),
      invalidated_from: 1,
      invalidation_reason: 'global_asr_changed',
    };
    const configInvalidDetail: TaskDetailDto = {
      ...cloneData(completedDetail),
      invalidated_from: 3,
      invalidation_reason: 'node_config_changed',
    };

    let mode: 'advisory' | 'config' = 'advisory';
    setApiClient({
      ...base,
      getTaskDetail: async () => cloneData(mode === 'advisory' ? advisoryDetail : configInvalidDetail),
    });

    const configStore = useConfigStore();
    const taskStore = useTaskStore();
    await configStore.loadAll();
    await taskStore.selectTask('task-1');

    const wrapper = track(mount(PipelineStepList));
    await flushPromises();

    // 1. Advisory drift: completed nodes stay completed (green), banner offers optional rerun
    expect(wrapper.find('[data-testid="invalidation-reason-banner"]').exists()).toBe(true);
    expect(wrapper.get('[data-testid="step-status-asr"]').text()).toBe(useI18n().t('status.completed'));
    expect(wrapper.find('[data-testid="step-cache-tag-extract_audio"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="step-rerun-tag-asr"]').exists()).toBe(false);

    // 2. Hard config change at index 3: upstream cached, index >= 3 marked invalidated + willRerun
    mode = 'config';
    await taskStore.refreshActiveTask();
    await flushPromises();

    expect(wrapper.get('[data-testid="step-status-asr"]').text()).toBe(useI18n().t('status.completed'));
    expect(wrapper.get('[data-testid="step-status-translate"]').text()).toBe(
      useI18n().t('status.invalidated'),
    );
    expect(wrapper.find('[data-testid="step-cache-tag-smart_split"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="step-rerun-tag-translate"]').exists()).toBe(true);
  });

  it('PipelineStepList degrades gracefully when the topology shrank below invalidated_from', async () => {
    const base = createMockApiClient();
    const completedDetail = await base.getTaskDetail('task-1');
    const nodesLen = completedDetail.task.workflow_snapshot.nodes.length;
    const shrunkDetail: TaskDetailDto = {
      ...cloneData(completedDetail),
      invalidated_from: nodesLen,
      invalidation_reason: 'topology_changed',
    };

    const rerunSpy = vi
      .spyOn(base, 'rerunFromStep')
      .mockRejectedValueOnce(
        new CoreClientError({
          error_code: 'proofread_overwrite_requires_confirmation',
          params: {},
        }),
      )
      .mockResolvedValue(null);
    setApiClient({ ...base, getTaskDetail: async () => cloneData(shrunkDetail) });

    const configStore = useConfigStore();
    const taskStore = useTaskStore();
    await configStore.loadAll();
    // `loadAll` re-applies the persisted `ui_language: 'system'` preference (jsdom = en-US).
    useI18n().setUiLanguage('zh-CN');
    await taskStore.selectTask('task-1');

    const wrapper = track(mount(PipelineStepList));
    await flushPromises();

    // (a) The banner must never render empty quotes: the last known step is the fallback label.
    const bannerText = wrapper.get('[data-testid="invalidation-reason-banner"]').text();
    expect(bannerText).not.toContain('「」');
    const quoted = bannerText.match(/「([^」]*)」/);
    expect(quoted?.[1]?.trim().length ?? 0).toBeGreaterThan(0);

    // (b) A shrunken index no longer maps to a step, so the CTA sends a null step index.
    await wrapper.get('[data-testid="invalidation-rerun-btn"]').trigger('click');
    await flushPromises();
    expect(rerunSpy).toHaveBeenCalledWith('task-1', null, false);

    // (c) Confirming the proofread overwrite replays the same null index with the flag.
    expect(wrapper.find('[data-testid="proofread-overwrite-modal"]').exists()).toBe(true);
    await wrapper.get('[data-testid="rerun-confirm-proceed"]').trigger('click');
    await flushPromises();
    expect(rerunSpy).toHaveBeenLastCalledWith('task-1', null, true);
  });

  it('PipelineStepList renders dual bars (Token Context Meter + Stage Duration Bar) and live running telemetry', async () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date('2026-06-01T12:00:00Z'));

    const configStore = useConfigStore();
    const taskStore = useTaskStore();
    await configStore.loadAll();
    await taskStore.selectTask('task-1');

    const wrapper = track(mount(PipelineStepList));
    await flushPromises();

    // Both Token Context Meter (4 segments) and Stage Duration Bar exist cleanly
    expect(wrapper.findAll('[data-testid^="meter-seg-"]')).toHaveLength(4);
    expect(wrapper.find('[data-testid="stage-duration-bar"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="stage-duration-total"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="duration-seg-extract_audio"]').exists()).toBe(true);

    // Simulate live running LLM batch telemetry started 10s ago
    taskStore.activeTaskDetail = {
      ...taskStore.activeTaskDetail!,
      task: { ...taskStore.activeTaskDetail!.task, status: 'running' },
    };
    await taskStore.handleNodeStatusEvent({
      task_id: 'task-1',
      node_id: 'translate',
      step_index: 3,
      status: 'running',
      progress: 0.4,
      completed_batches: 4,
      total_batches: 10,
      partial_usage: {
        prompt_tokens: 1200,
        completion_tokens: 400,
        cached_tokens: 200,
        reasoning_tokens: null,
      },
      record: {
        task_id: 'task-1',
        node_id: 'translate',
        node_name: 'Translate',
        node_kind: 'llm_transform',
        status: 'running',
        model_used: 'gpt-4o-mini',
        backend_used: null,
        config_hash: null,
        duration_ms: 0,
        batches: 4,
        retries: 0,
        usage: null,
        cost_summary: null,
        input_cache_path: null,
        output_cache_path: null,
        log_summary: null,
        sanitized_error: null,
        gpu_fallback_to_cpu: false,
        asr_trace: null,
        started_at: '2026-06-01T11:59:50Z',
        updated_at: '2026-06-01T12:00:00Z',
      },
      error: null,
    });
    await nextTick();

    expect(wrapper.get('[data-testid="step-elapsed-translate"]').text()).toContain('00:10');
    expect(wrapper.get('[data-testid="step-eta-translate"]').text()).toContain('00:15');
    expect(wrapper.get('[data-testid="step-batches-translate"]').text()).toContain('4/10');
    expect(wrapper.get('[data-testid="step-partial-tokens-translate"]').text()).toContain('1,600 tok');

    // Advancing 2s updates elapsed timer live
    vi.advanceTimersByTime(2000);
    await nextTick();
    expect(wrapper.get('[data-testid="step-elapsed-translate"]').text()).toContain('00:12');
  });
});
