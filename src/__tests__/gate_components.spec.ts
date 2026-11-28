import { beforeEach, describe, expect, it, vi } from 'vitest';
import { flushPromises, mount } from '@vue/test-utils';
import { createPinia, setActivePinia } from 'pinia';
import { apiClient, CoreClientError, resetApiClient, setApiClient } from '@/api/client';
import { createMockApiClient } from '@/mocks/tauriMock';
import { useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import { cloneData } from '@/utils/workflow';
import SidebarNav from '@/components/SidebarNav.vue';
import TargetLanguageSelector from '@/components/TargetLanguageSelector.vue';
import NewTaskView from '@/views/NewTaskView.vue';
import BatchView from '@/views/BatchView.vue';
import ModelsEnginesView from '@/views/ModelsEnginesView.vue';
import SettingsView from '@/views/SettingsView.vue';
import WorkflowPresetsView from '@/views/WorkflowPresetsView.vue';
import App from '@/App.vue';

function parseDisplayedCostRange(text: string): { min: number; max: number } {
  const nums = text.match(/\d+(?:\.\d+)?/g)?.map(Number) ?? [];
  if (nums.length === 0) {
    return { min: 0, max: 0 };
  }
  if (nums.length === 1) {
    return { min: nums[0], max: nums[0] };
  }
  return { min: nums[0], max: nums[1] };
}

describe('Phase 3 Task 3 UI component gates', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    resetApiClient();
    useI18n().setUiLanguage('zh-CN');
    document.documentElement.removeAttribute('data-theme');
    document.documentElement.classList.remove('dark');
    document.documentElement.style.cssText = '';
  });

  it('gate 1: SidebarNav renders nav-config-section strictly before nav-history-section in DOM', async () => {
    const appStore = useAppStore();
    await appStore.refreshHistory();

    const wrapper = mount(SidebarNav);
    const configSection = wrapper.get('[data-testid="nav-config-section"]').element;
    const historySection = wrapper.get('[data-testid="nav-history-section"]').element;

    const relation = configSection.compareDocumentPosition(historySection);
    expect(relation & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

    // Verify required configuration links and history rows exist
    expect(wrapper.find('[data-testid="nav-new-task"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="nav-presets"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="nav-models"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="nav-settings"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="history-task-task-1"]').exists()).toBe(true);
  });

  it('gate 2: NewTaskView disabling proofread_source recalculates estimateTaskCost and lowers displayed total cost', async () => {
    const mock = createMockApiClient();
    const estimateSpy = vi.spyOn(mock, 'estimateTaskCost');
    setApiClient(mock);

    const configStore = useConfigStore();
    await configStore.loadAll();

    const wrapper = mount(NewTaskView);
    await flushPromises();

    // Select a media file via the unified file input
    const fileInput = wrapper.get('[data-testid="media-file-input"]');
    const sampleFile = new File(['mock-video-bytes'], 'demo_lecture.mp4', { type: 'video/mp4' });
    Object.defineProperty(fileInput.element, 'files', {
      value: [sampleFile],
      configurable: true,
    });
    await fileInput.trigger('change');
    await flushPromises();

    const costSummaryEl = wrapper.get('[data-testid="new-task-cost-summary"]');
    const initialRange = parseDisplayedCostRange(
      costSummaryEl.get('[data-testid="cost-total-range"]').text(),
    );
    expect(initialRange.max).toBeGreaterThan(0);
    const callsBefore = estimateSpy.mock.calls.length;

    // Disable "proofread_source" node
    const proofreadToggle = wrapper.get('[data-testid="toggle-node-proofread_source"]');
    await proofreadToggle.setValue(false);
    await flushPromises();

    expect(estimateSpy.mock.calls.length).toBeGreaterThan(callsBefore);
    const updatedRange = parseDisplayedCostRange(
      costSummaryEl.get('[data-testid="cost-total-range"]').text(),
    );
    expect(updatedRange.max).toBeLessThan(initialRange.max);
    expect(updatedRange.min).toBeLessThan(initialRange.min);
  });

  it('gate 3: ModelsEnginesView blocks saving and displays timestamp error for text-only Cloud ASR (SenseVoiceSmall)', async () => {
    const mock = createMockApiClient();
    const saveProviderSpy = vi.spyOn(mock, 'saveProvider');
    setApiClient(mock);

    const configStore = useConfigStore();
    await configStore.loadAll();

    const wrapper = mount(ModelsEnginesView);
    await flushPromises();

    await wrapper.get('[data-testid="models-tab-cloud-asr"]').trigger('click');
    await wrapper.get('[data-testid="asr-provider-name"]').setValue('SiliconFlow SenseVoice');
    await wrapper
      .get('[data-testid="asr-provider-base-url"]')
      .setValue('https://api.siliconflow.cn/v1');
    await wrapper
      .get('[data-testid="asr-provider-model"]')
      .setValue('FunAudioLLM/SenseVoiceSmall');
    await wrapper.get('[data-testid="asr-provider-api-key"]').setValue('sk-sensevoice-test');

    await wrapper.get('[data-testid="test-asr-btn"]').trigger('click');
    await flushPromises();

    const errorBanner = wrapper.get('[data-testid="asr-test-error"]');
    expect(errorBanner.text()).toMatch(/时间戳|timestamp/i);

    const saveBtn = wrapper.get('[data-testid="save-asr-btn"]');
    expect((saveBtn.element as HTMLButtonElement).disabled).toBe(true);
    await saveBtn.trigger('click');
    await flushPromises();
    expect(saveProviderSpy).not.toHaveBeenCalled();
  });

  it('gate 4: BatchView selects 2 ready tasks and submits hard_sub_mp4 batch export via queueExportJobs', async () => {
    const mock = createMockApiClient();
    const queueExportSpy = vi.spyOn(mock, 'queueExportJobs');
    setApiClient(mock);

    const configStore = useConfigStore();
    const appStore = useAppStore();
    await configStore.loadAll();

    const defaultPreset = configStore.workflowPresets[1];
    const created = await apiClient.createTasks(
      [
        {
          source_media_path: '/mock/media/batch_clip_1.mp4',
          media_probe: null,
          selected_audio_track: 0,
          source_language: 'en',
          target_language: 'zh-CN',
          global_context: null,
          workflow_snapshot: {
            preset_id: defaultPreset.id,
            preset_name: defaultPreset.name,
            nodes: cloneData(defaultPreset.nodes),
          },
          style_template_id: 'style-classic',
          title: 'Batch Clip 1',
        },
        {
          source_media_path: '/mock/media/batch_clip_2.mp4',
          media_probe: null,
          selected_audio_track: 0,
          source_language: 'en',
          target_language: 'zh-CN',
          global_context: null,
          workflow_snapshot: {
            preset_id: defaultPreset.id,
            preset_name: defaultPreset.name,
            nodes: cloneData(defaultPreset.nodes),
          },
          style_template_id: 'style-classic',
          title: 'Batch Clip 2',
        },
      ],
      'Lecture Series',
      true,
    );

    await appStore.refreshHistory();
    appStore.openBatch(created.batch_id!);

    const wrapper = mount(BatchView);
    await flushPromises();

    const [t1, t2] = created.task_ids;
    await wrapper.get(`[data-testid="batch-select-${t1}"]`).setValue(true);
    await wrapper.get(`[data-testid="batch-select-${t2}"]`).setValue(true);

    await wrapper.get('[data-testid="batch-export-btn"]').trigger('click');
    const modal = wrapper.get('[data-testid="batch-export-modal"]');
    await modal.get('[data-testid="batch-export-style-select"]').setValue('style-cinema');
    await modal.get('[data-testid="batch-export-target-select"]').setValue('hard_sub_mp4');
    await modal.get('[data-testid="batch-export-submit-btn"]').trigger('click');
    await flushPromises();

    expect(queueExportSpy).toHaveBeenCalledTimes(1);
    const submitted = queueExportSpy.mock.calls[0][0];
    expect(submitted).toHaveLength(2);
    expect(submitted.map((r) => r.task_id)).toEqual([t1, t2]);
    for (const req of submitted) {
      expect(req.target).toEqual({
        kind: 'video_synthesis',
        mode: 'hard_sub_mp4',
        style_template_id: 'style-cinema',
        style_override: null,
      });
    }
  });

  it('gate 5: SettingsView switches UI language live and updates --accent & --accent-fg for #FACC15', async () => {
    const configStore = useConfigStore();
    await configStore.loadAll();

    const wrapper = mount(SettingsView);
    await flushPromises();

    const langSelect = wrapper.get('[data-testid="settings-ui-language"]');
    await langSelect.setValue('en-US');
    await flushPromises();
    expect(useI18n().currentLocale.value).toBe('en-US');
    expect(wrapper.text()).toContain('Settings');

    await langSelect.setValue('ja-JP');
    await flushPromises();
    expect(useI18n().currentLocale.value).toBe('ja-JP');
    expect(wrapper.text()).toContain('設定');

    const hexInput = wrapper.get('[data-testid="accent-custom-hex"]');
    await hexInput.setValue('#FACC15');
    await flushPromises();

    expect(document.documentElement.style.getPropertyValue('--accent')).toBe('#FACC15');
    expect(document.documentElement.style.getPropertyValue('--accent-fg')).toBe('#111827');
  });

  it('gate 6: WorkflowPresetsView protects built-ins and duplicates/adds custom LLM nodes cleanly', async () => {
    const configStore = useConfigStore();
    await configStore.loadAll();

    const wrapper = mount(WorkflowPresetsView);
    await flushPromises();

    // Built-in preset cannot be deleted
    const deleteBtn = wrapper.get('[data-testid="delete-preset-btn"]');
    expect((deleteBtn.element as HTMLButtonElement).disabled).toBe(true);

    // Duplicate into custom preset and add an LLM node + save
    await wrapper.get('[data-testid="duplicate-preset-btn"]').trigger('click');
    await flushPromises();
    expect((wrapper.get('[data-testid="delete-preset-btn"]').element as HTMLButtonElement).disabled).toBe(false);

    const nodesBefore = wrapper.findAll('[data-testid^="preset-node-"]').length;
    await wrapper.get('[data-testid="add-node-btn"]').trigger('click');
    await flushPromises();
    expect(wrapper.findAll('[data-testid^="preset-node-"]').length).toBe(nodesBefore + 1);

    await wrapper.get('[data-testid="save-preset-btn"]').trigger('click');
    await flushPromises();
    expect(configStore.workflowPresets.length).toBe(4);
  });

  it('gate 7: App shell boots stores/listeners, renders global CoreError banner, and switches views cleanly', async () => {
    const wrapper = mount(App);
    await flushPromises();

    const appStore = useAppStore();
    expect(appStore.listenersReady).toBe(true);
    expect(wrapper.find('[data-testid="media-dropzone"]').exists()).toBe(true);

    // Trigger a CoreError and verify translated global banner renders
    appStore.setError(
      new (await import('@/api/client')).CoreClientError({
        error_code: 'ffmpeg_missing',
        params: {},
      }),
    );
    await flushPromises();
    const banner = wrapper.get('[data-testid="global-error-banner"]');
    expect(banner.text()).toMatch(/FFmpeg/i);

    // Navigate to TaskDetail placeholder cleanly
    await wrapper.get('[data-testid="history-task-task-1"]').trigger('click');
    await flushPromises();
    expect(wrapper.get('[data-testid="task-detail-placeholder"]').text()).toContain('TED_Talk_Demo.mp4');

    wrapper.unmount();
    expect(appStore.listenersReady).toBe(false);
  });

  it('regression 1: NewTaskView clearFiles ignores in-flight estimateTaskCost resolution', async () => {
    const base = createMockApiClient();
    let resolvePendingCost!: (summary: Awaited<ReturnType<typeof base.estimateTaskCost>>) => void;
    const pendingCost = new Promise<Awaited<ReturnType<typeof base.estimateTaskCost>>>((res) => {
      resolvePendingCost = res;
    });
    const realEstimate = await base.estimateTaskCost(185_000, {
      preset_id: 'preset-default',
      preset_name: '默认精翻',
      nodes: (await base.listWorkflowPresets())[1].nodes,
    });

    setApiClient({
      ...base,
      estimateTaskCost: () => pendingCost,
    });

    const configStore = useConfigStore();
    await configStore.loadAll();

    const wrapper = mount(NewTaskView);
    await flushPromises();

    const fileInput = wrapper.get('[data-testid="media-file-input"]');
    const sampleFile = new File(['bytes'], 'race_clip.mp4', { type: 'video/mp4' });
    Object.defineProperty(fileInput.element, 'files', {
      value: [sampleFile],
      configurable: true,
    });
    await fileInput.trigger('change');
    await flushPromises();

    // Clear files while estimateTaskCost is still in flight
    await wrapper.get('[data-testid="clear-files-btn"]').trigger('click');
    await flushPromises();

    // Resolving the stale estimate must NOT re-populate cost summary
    resolvePendingCost(realEstimate);
    await flushPromises();

    expect(wrapper.find('[data-testid="cost-total-range"]').exists()).toBe(false);
    expect(wrapper.get('[data-testid="new-task-cost-summary"]').text()).toContain(
      useI18n().t('cost.noData'),
    );
  });

  it('regression 2: TargetLanguageSelector emits empty string on blank custom selection or clear', async () => {
    const wrapper = mount(TargetLanguageSelector, {
      props: {
        modelValue: 'zh-CN',
        selectTestId: 'target-select',
        customInputTestId: 'target-custom',
      },
    });

    await wrapper.get('[data-testid="target-select"]').setValue('__custom__');
    expect(wrapper.emitted('update:modelValue')?.at(-1)).toEqual(['']);

    await wrapper.setProps({ modelValue: '' });
    await wrapper.get('[data-testid="target-custom"]').setValue('Portuguese');
    expect(wrapper.emitted('update:modelValue')?.at(-1)).toEqual(['Portuguese']);

    await wrapper.setProps({ modelValue: 'Portuguese' });
    await wrapper.get('[data-testid="target-custom"]').setValue('');
    expect(wrapper.emitted('update:modelValue')?.at(-1)).toEqual(['']);
  });

  it('regression 3: SettingsView concurrent theme/accent/language updates preserve final draft without watcher clobbering', async () => {
    const base = createMockApiClient();
    const saveReleases: Array<() => void> = [];
    setApiClient({
      ...base,
      saveSettings: async (next) => {
        await new Promise<void>((res) => saveReleases.push(res));
        return base.saveSettings(next);
      },
    });

    const configStore = useConfigStore();
    await configStore.loadAll();

    const wrapper = mount(SettingsView);
    await flushPromises();

    // Fire 3 rapid consecutive updates while first saveSettings is still pending
    await wrapper.get('[data-testid="settings-ui-language"]').setValue('en-US');
    await wrapper.get('[data-testid="theme-mode-dark"]').trigger('click');
    await wrapper.get('[data-testid="accent-custom-hex"]').setValue('#FACC15');

    // Release first pending save, then release coalesced flush save
    await flushPromises();
    saveReleases.shift()?.();
    await flushPromises();
    saveReleases.shift()?.();
    await flushPromises();

    expect(configStore.settings.ui_language).toBe('en-US');
    expect(configStore.settings.theme_mode).toBe('dark');
    expect(configStore.settings.accent_color).toBe('#FACC15');
    expect((wrapper.get('[data-testid="accent-custom-hex"]').element as HTMLInputElement).value).toBe(
      '#FACC15',
    );
    expect(document.documentElement.style.getPropertyValue('--accent')).toBe('#FACC15');
    expect(document.documentElement.style.getPropertyValue('--accent-fg')).toBe('#111827');
  });

  it('regression 4: ModelsEnginesView ignores stale test failure after switching provider and hides default button on unsaved draft', async () => {
    const base = createMockApiClient();
    let rejectStaleTest!: (err: unknown) => void;
    let callIdx = 0;
    setApiClient({
      ...base,
      testProviderConnection: async (req) => {
        callIdx++;
        if (req.kind === 'asr' && callIdx === 1) {
          return new Promise((_, rej) => {
            rejectStaleTest = rej;
          });
        }
        return base.testProviderConnection(req);
      },
    });

    const configStore = useConfigStore();
    await configStore.loadAll();

    const wrapper = mount(ModelsEnginesView);
    await flushPromises();

    // New unsaved LLM provider must NOT display Set Global Default button
    expect(wrapper.find('[data-testid="set-default-llm-btn"]').exists()).toBe(true);
    await wrapper.get('[data-testid="add-llm-provider-btn"]').trigger('click');
    await flushPromises();
    expect(wrapper.find('[data-testid="set-default-llm-btn"]').exists()).toBe(false);

    // Switch to Cloud ASR, trigger slow failing test, then switch to a new provider before it rejects
    await wrapper.get('[data-testid="models-tab-cloud-asr"]').trigger('click');
    await flushPromises();
    await wrapper.get('[data-testid="test-asr-btn"]').trigger('click');
    await wrapper.get('[data-testid="add-asr-provider-btn"]').trigger('click');
    await flushPromises();

    rejectStaleTest(
      new CoreClientError({
        error_code: 'unsupported_asr_no_timestamps',
        params: {},
      }),
    );
    await flushPromises();

    expect(wrapper.find('[data-testid="asr-test-error"]').exists()).toBe(false);
    expect((wrapper.get('[data-testid="save-asr-btn"]').element as HTMLButtonElement).disabled).toBe(
      true, // new blank name disables save due to empty name, not stale test failure
    );
    await wrapper.get('[data-testid="asr-provider-name"]').setValue('Valid New ASR');
    expect((wrapper.get('[data-testid="save-asr-btn"]').element as HTMLButtonElement).disabled).toBe(
      false,
    );
  });
});
