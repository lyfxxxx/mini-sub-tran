import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { nextTick, reactive } from 'vue';
import { flushPromises, mount } from '@vue/test-utils';
import { createPinia, setActivePinia } from 'pinia';
import { apiClient, CoreClientError, resetApiClient, setApiClient } from '@/api/client';
import { createMockApiClient } from '@/mocks/tauriMock';
import { useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import { useTaskStore } from '@/stores/useTaskStore';
import type { TaskDetailDto } from '@/bindings';
import { cloneData } from '@/utils/workflow';

const webviewMockState = vi.hoisted(() => ({
  onDragDropEvent: vi.fn(),
}));

vi.mock('@tauri-apps/api/webview', () => ({
  getCurrentWebview: () => ({
    onDragDropEvent: webviewMockState.onDragDropEvent,
  }),
}));
import SidebarNav from '@/components/SidebarNav.vue';
import CostSummaryPopover from '@/components/CostSummaryPopover.vue';
import ToastBanner from '@/components/ToastBanner.vue';
import WorkspaceHeader from '@/components/WorkspaceHeader.vue';
import ResizableRightDock from '@/components/ResizableRightDock.vue';
import TargetLanguageSelector from '@/components/TargetLanguageSelector.vue';
import PipelineStepList from '@/components/PipelineStepList.vue';
import ProofreadTable from '@/components/ProofreadTable.vue';
import StylePreviewPanel from '@/components/StylePreviewPanel.vue';
import BaseEnginesModule from '@/components/config-modules/BaseEnginesModule.vue';
import LlmConfigModule from '@/components/config-modules/LlmConfigModule.vue';
import NodeParamsForm from '@/components/NodeParamsForm.vue';
import AsrConfigModule from '@/components/config-modules/AsrConfigModule.vue';
import NewTaskView from '@/views/NewTaskView.vue';
import BatchView from '@/views/BatchView.vue';
import ModelsEnginesView from '@/views/ModelsEnginesView.vue';
import SettingsView from '@/views/SettingsView.vue';
import WorkflowPresetsView from '@/views/WorkflowPresetsView.vue';
import TaskDetailView from '@/views/TaskDetailView.vue';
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

  it('gate 3: CloudAsrEditorModal blocks saving and shows the timestamp error for text-only ASR', async () => {
    const mock = createMockApiClient();
    const saveProviderSpy = vi.spyOn(mock, 'saveProvider');
    setApiClient(mock);

    const configStore = useConfigStore();
    await configStore.loadAll();

    const wrapper = mount(ModelsEnginesView);
    await flushPromises();

    await wrapper.get('[data-testid="models-tab-asr"]').trigger('click');
    await flushPromises();
    await wrapper.get('[data-testid="open-add-cloud-asr-btn"]').trigger('click');
    await flushPromises();

    const modal = wrapper.get('[data-testid="cloud-asr-editor-modal"]');
    expect(modal.attributes('role')).toBe('dialog');
    expect(modal.attributes('aria-modal')).toBe('true');
    expect(modal.attributes('aria-labelledby')).toBeTruthy();

    await wrapper.get('[data-testid="cloud-asr-name"]').setValue('SiliconFlow SenseVoice');
    await wrapper
      .get('[data-testid="cloud-asr-base-url"]')
      .setValue('https://api.siliconflow.cn/v1');
    await wrapper
      .get('[data-testid="cloud-asr-model"]')
      .setValue('FunAudioLLM/SenseVoiceSmall');
    await wrapper.get('[data-testid="cloud-asr-api-key"]').setValue('sk-sensevoice-test');

    await wrapper.get('[data-testid="cloud-asr-test-btn"]').trigger('click');
    await flushPromises();

    expect(wrapper.get('[data-testid="cloud-asr-error"]').text()).toMatch(/时间戳|timestamp/i);
    const saveBtn = wrapper.get('[data-testid="cloud-asr-save-btn"]');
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
    await modal.get('[data-testid="batch-export-format-hard_sub_mp4"]').trigger('click');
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

    // Navigate to TaskDetailView cleanly
    await wrapper.get('[data-testid="history-task-task-1"]').trigger('click');
    await flushPromises();
    expect(wrapper.get('[data-testid="task-detail-view"]').text()).toContain('TED_Talk_Demo.mp4');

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

    expect(wrapper.find('[data-testid="new-task-empty-state"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="new-task-cost-summary"]').exists()).toBe(false);
    expect(wrapper.find('[data-testid="cost-total-range"]').exists()).toBe(false);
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

  it('regression 4: reopening the cloud editor for another provider clears a stale probe error', async () => {
    setApiClient(createMockApiClient());
    const configStore = useConfigStore();
    await configStore.loadAll();

    const wrapper = mount(ModelsEnginesView);
    await flushPromises();
    await wrapper.get('[data-testid="models-tab-asr"]').trigger('click');
    await flushPromises();

    // First provider: a text-only endpoint fails the timestamp probe.
    await wrapper.get('[data-testid="open-add-cloud-asr-btn"]').trigger('click');
    await flushPromises();
    await wrapper.get('[data-testid="cloud-asr-name"]').setValue('SenseVoice');
    await wrapper.get('[data-testid="cloud-asr-model"]').setValue('FunAudioLLM/SenseVoiceSmall');
    await wrapper.get('[data-testid="cloud-asr-api-key"]').setValue('sk-stale');
    await wrapper.get('[data-testid="cloud-asr-test-btn"]').trigger('click');
    await flushPromises();
    expect(wrapper.find('[data-testid="cloud-asr-error"]').exists()).toBe(true);

    // Closing and reopening for a fresh provider must not resurrect the previous error.
    await wrapper.get('[data-testid="cloud-asr-editor-close"]').trigger('click');
    await flushPromises();
    await wrapper.get('[data-testid="open-add-cloud-asr-btn"]').trigger('click');
    await flushPromises();
    expect(wrapper.find('[data-testid="cloud-asr-error"]').exists()).toBe(false);
    // A blank draft cannot be saved until the required fields exist.
    expect(
      (wrapper.get('[data-testid="cloud-asr-save-btn"]').element as HTMLButtonElement).disabled,
    ).toBe(true);
    await wrapper.get('[data-testid="cloud-asr-name"]').setValue('Valid New ASR');
    await wrapper.get('[data-testid="cloud-asr-api-key"]').setValue('sk-valid');
    await flushPromises();
    expect(
      (wrapper.get('[data-testid="cloud-asr-save-btn"]').element as HTMLButtonElement).disabled,
    ).toBe(false);
    wrapper.unmount();
  });
  it('g3_3_proofread_virtual_scroll_bounds_dom_for_10k_cues', async () => {
    const cues = Array.from({ length: 10_000 }, (_, i) => ({
      id: i + 1,
      start_ms: i * 1000,
      end_ms: i * 1000 + 800,
      source_text: `Source line ${i + 1}`,
      target_text: `第 ${i + 1} 句译文`,
      words: null,
    }));

    const wrapper = mount(ProofreadTable, { props: { cues } });
    await flushPromises();
    await nextTick();

    const cueRows = wrapper.findAll('[data-testid="cue-row"]');
    expect(cueRows.length).toBeGreaterThan(0);
    expect(cueRows.length).toBeLessThan(80);
  });

  it('gate 9: ProofreadTable supports search, inline edits, timestamp validation, merge next, delete, and manual save', async () => {
    const mock = createMockApiClient();
    const saveSpy = vi.spyOn(mock, 'saveProofread');
    setApiClient(mock);

    const taskStore = useTaskStore();
    await taskStore.selectTask('task-1');

    const wrapper = mount(ProofreadTable, {
      props: {
        cues: taskStore.activeProofreadDoc!.doc.cues,
        taskId: 'task-1',
        language: taskStore.activeProofreadDoc!.doc.language,
        hasWordTimestamps: taskStore.activeProofreadDoc!.doc.has_word_timestamps,
        isManual: taskStore.activeProofreadDoc!.is_manual,
      },
    });
    await flushPromises();

    // Edit cue 1 target text
    const targetInput = wrapper.get('[data-testid="cue-target-1"]');
    await targetInput.setValue('校对修改第一句');
    expect(wrapper.find('[data-testid="proofread-manual-badge"]').exists()).toBe(true);

    // Invalid timestamp (end <= start) shows error, lifts row z-20, and disables save
    await wrapper.get('[data-testid="cue-end-1"]').setValue('00:00.500');
    await nextTick();
    expect(wrapper.find('[data-testid="cue-time-error-1"]').exists()).toBe(true);
    expect(wrapper.get('[data-testid="cue-row"][data-cue-id="1"]').classes()).toContain('z-20');
    expect(wrapper.get('[data-testid="cue-source-1"]').classes()).toContain('block');
    expect(wrapper.get('[data-testid="cue-target-1"]').classes()).toContain('block');
    expect((wrapper.get('[data-testid="save-proofread-btn"]').element as HTMLButtonElement).disabled).toBe(true);

    // Fix timestamp (end > start)
    await wrapper.get('[data-testid="cue-end-1"]').setValue('00:03.900');
    await nextTick();
    expect(wrapper.find('[data-testid="cue-time-error-1"]').exists()).toBe(false);

    // Search filter narrows rendered cues while preserving cue IDs
    await wrapper.get('[data-testid="proofread-search"]').setValue('校对修改第一句');
    await nextTick();
    expect(wrapper.findAll('[data-testid="cue-row"]')).toHaveLength(1);
    await wrapper.get('[data-testid="proofread-search"]').setValue('');
    await nextTick();

    // Even if cue 1 has an invalid time draft/error, Merge Next clears cur's stale draft/error and adopts cue 2's end_ms
    await wrapper.get('[data-testid="cue-end-1"]').setValue('00:00.500');
    await nextTick();
    expect(wrapper.find('[data-testid="cue-time-error-1"]').exists()).toBe(true);

    // Merge cue 1 with cue 2 (4 -> 3 cues) and delete cue 4 (3 -> 2 cues)
    await wrapper.get('[data-testid="cue-merge-1"]').trigger('click');
    await nextTick();
    expect(wrapper.find('[data-testid="cue-time-error-1"]').exists()).toBe(false);
    expect((wrapper.get('[data-testid="cue-end-1"]').element as HTMLInputElement).value).toBe('00:07.600');
    expect(wrapper.findAll('[data-testid="cue-row"]')).toHaveLength(3);

    await wrapper.get('[data-testid="cue-delete-4"]').trigger('click');
    await nextTick();
    expect(wrapper.findAll('[data-testid="cue-row"]')).toHaveLength(2);

    // Save proofread
    await wrapper.get('[data-testid="save-proofread-btn"]').trigger('click');
    await flushPromises();

    expect(saveSpy).toHaveBeenCalledTimes(1);
    expect(saveSpy.mock.calls[0][0]).toBe('task-1');
    expect(saveSpy.mock.calls[0][1].cues).toHaveLength(2);
    expect(saveSpy.mock.calls[0][1].cues[0].target_text).toContain('校对修改第一句');
    expect(saveSpy.mock.calls[0][1].cues[0].end_ms).toBe(7600);
    expect(saveSpy.mock.calls[0][2]).toBe(true);
  });

  it('gate 10: PipelineStepList inspects read-only step details and guards manual proofread edits before rerun', async () => {
    const mock = createMockApiClient();
    const rerunSpy = vi.spyOn(mock, 'rerunFromStep');
    setApiClient(mock);

    const configStore = useConfigStore();
    const taskStore = useTaskStore();
    await configStore.loadAll();
    await taskStore.selectTask('task-1');

    const wrapper = mount(PipelineStepList);
    await flushPromises();

    // Top cost header shows stage, tokens, and non-fake cache hit rate
    const costHeader = wrapper.get('[data-testid="task-cost-header"]');
    expect(costHeader.text()).toContain('%');

    // Click executed LLM step "translate" to load StepDetailView
    await wrapper.get('[data-testid="inspect-step-translate"]').trigger('click');
    await flushPromises();

    const detailPanel = wrapper.get('[data-testid="step-detail-panel"]');
    expect(detailPanel.text()).toContain('gpt-4o-mini');
    expect(detailPanel.text()).toContain('openai_compatible');
    expect(detailPanel.get('[data-testid="step-diff-comparison"]').text()).toContain('Welcom');
    expect(detailPanel.get('[data-testid="step-diff-comparison"]').text()).toContain('欢迎各位');

    // Save manual proofread edits
    const editedDoc = cloneData(taskStore.activeProofreadDoc!.doc);
    editedDoc.cues[0].target_text = '保留我的手工修改';
    await taskStore.saveProofread(editedDoc, true);
    await flushPromises();

    // Rerun step index 4 (translate) without confirmation -> opens modal
    await wrapper.get('[data-testid="rerun-step-4"]').trigger('click');
    await flushPromises();

    expect(rerunSpy).toHaveBeenCalledWith('task-1', 4, false);
    expect(wrapper.find('[data-testid="proofread-overwrite-modal"]').exists()).toBe(true);

    // Cancel preserves manual proofread edits
    await wrapper.get('[data-testid="rerun-confirm-cancel"]').trigger('click');
    await flushPromises();
    expect(wrapper.find('[data-testid="proofread-overwrite-modal"]').exists()).toBe(false);
    expect(taskStore.activeProofreadDoc?.is_manual).toBe(true);
    expect(taskStore.activeProofreadDoc?.doc.cues[0].target_text).toBe('保留我的手工修改');

    // Proceed overwrites and cascades rerun
    await wrapper.get('[data-testid="rerun-step-4"]').trigger('click');
    await flushPromises();
    await wrapper.get('[data-testid="rerun-confirm-proceed"]').trigger('click');
    await flushPromises();

    expect(rerunSpy).toHaveBeenLastCalledWith('task-1', 4, true);
    expect(taskStore.activeProofreadDoc?.is_manual).toBe(false);
    expect(taskStore.activeProofreadDoc?.doc.cues[0].target_text).not.toBe('保留我的手工修改');
  });

  it('gate 11: StylePreviewPanel updates live CSS fontSize, switches frames, renders libass preview, and exports with active style', async () => {
    const mock = createMockApiClient();
    const extractSpy = vi.spyOn(mock, 'extractPreviewFrame');
    const preciseSpy = vi.spyOn(mock, 'renderPrecisePreview');
    const exportSubSpy = vi.spyOn(mock, 'exportSubtitles');
    const queueExportSpy = vi.spyOn(mock, 'queueExportJobs');
    setApiClient(mock);

    const configStore = useConfigStore();
    const taskStore = useTaskStore();
    await configStore.loadAll();
    await taskStore.selectTask('task-1');

    const wrapper = mount(StylePreviewPanel);
    await flushPromises();

    expect(extractSpy).toHaveBeenCalled();
    expect(wrapper.find('[data-testid="preview-frame-img"]').exists()).toBe(true);

    const initialFontPx = Number.parseFloat(
      (wrapper.get('[data-testid="preview-primary-line"]').element as HTMLElement).style.fontSize,
    );
    await wrapper.get('[data-testid="style-primary-font-size"]').setValue('76');
    await nextTick();
    const enlargedFontPx = Number.parseFloat(
      (wrapper.get('[data-testid="preview-primary-line"]').element as HTMLElement).style.fontSize,
    );
    expect(enlargedFontPx).toBeGreaterThan(initialFontPx);

    // Switch preview cue -> re-extracts frame at cue 2 midpoint
    await wrapper.get('[data-testid="preview-cue-picker"]').trigger('click');
    await nextTick();
    await wrapper.get('[data-testid="preview-cue-option-2"]').trigger('click');
    await flushPromises();
    expect(extractSpy).toHaveBeenLastCalledWith('task-1', 5900);

    // Trigger precise libass preview with active edited style
    await wrapper.get('[data-testid="precise-preview-btn"]').trigger('click');
    await flushPromises();
    expect(preciseSpy).toHaveBeenCalledWith(
      'task-1',
      2,
      5900,
      expect.objectContaining({
        primary: expect.objectContaining({ font_size: 76 }),
      }),
    );

    // Editing slider again restores live CSS overlay
    await wrapper.get('[data-testid="style-primary-font-size"]').setValue('78');
    await nextTick();
    expect(wrapper.find('[data-testid="preview-subtitle-overlay"]').exists()).toBe(true);

    // Export .ass & queue hard_sub_mp4 with active edited style via the peer format cards
    await wrapper.get('[data-testid="export-format-ass"]').trigger('click');
    await wrapper.get('[data-testid="export-submit-btn"]').trigger('click');
    await flushPromises();
    expect(exportSubSpy).toHaveBeenCalledWith(
      'task-1',
      'ass',
      null,
      expect.objectContaining({
        primary: expect.objectContaining({ font_size: 78 }),
      }),
    );

    await wrapper.get('[data-testid="export-format-hard-mp4"]').trigger('click');
    await wrapper.get('[data-testid="export-submit-btn"]').trigger('click');
    await flushPromises();
    expect(queueExportSpy).toHaveBeenCalledWith([
      {
        task_id: 'task-1',
        output_path: null,
        target: {
          kind: 'video_synthesis',
          mode: 'hard_sub_mp4',
          style_template_id: expect.any(String),
          style_override: expect.objectContaining({
            primary: expect.objectContaining({ font_size: 78 }),
          }),
        },
      },
    ]);
  });

  it('gate 12: TaskDetailView switches between Pipeline/Proofread/Style tabs and navigates back to BatchView', async () => {
    const configStore = useConfigStore();
    const appStore = useAppStore();
    await configStore.loadAll();

    const preset = configStore.workflowPresets[1];
    const created = await apiClient.createTasks(
      [
        {
          source_media_path: '/mock/media/part1.mp4',
          media_probe: null,
          selected_audio_track: 0,
          source_language: 'en',
          target_language: 'zh-CN',
          global_context: null,
          workflow_snapshot: {
            preset_id: preset.id,
            preset_name: preset.name,
            nodes: cloneData(preset.nodes),
          },
          style_template_id: 'style-classic',
          title: 'Part 1',
        },
        {
          source_media_path: '/mock/media/part2.mp4',
          media_probe: null,
          selected_audio_track: 0,
          source_language: 'en',
          target_language: 'zh-CN',
          global_context: null,
          workflow_snapshot: {
            preset_id: preset.id,
            preset_name: preset.name,
            nodes: cloneData(preset.nodes),
          },
          style_template_id: 'style-classic',
          title: 'Part 2',
        },
      ],
      'Mini Series',
      true,
    );

    await appStore.refreshHistory();
    appStore.openTask(created.task_ids[0]);

    const wrapper = mount(TaskDetailView);
    await flushPromises();

    expect(wrapper.get('[data-testid="task-detail-title"]').text()).toContain('Part 1');
    expect(wrapper.find('[data-testid="task-cost-header"]').exists()).toBe(true);

    await wrapper.get('[data-testid="tab-proofread"]').trigger('click');
    await flushPromises();
    expect(wrapper.find('[data-testid="proofread-search"]').exists()).toBe(true);

    await wrapper.get('[data-testid="tab-style"]').trigger('click');
    await flushPromises();
    expect(wrapper.find('[data-testid="style-preview-stage"]').exists()).toBe(true);

    await wrapper.get('[data-testid="back-to-batch-btn"]').trigger('click');
    expect(appStore.activeView).toBe('batch');
    expect(appStore.selectedBatchId).toBe(created.batch_id);
  });

  it('gate 13: PipelineStepList auto-saves edited snapshot before rerun and saves flow as custom preset', async () => {
    const mock = createMockApiClient();
    const updateSnapshotSpy = vi.spyOn(mock, 'updateTaskSnapshot');
    const savePresetSpy = vi.spyOn(mock, 'saveWorkflowPreset');
    setApiClient(mock);

    const configStore = useConfigStore();
    const taskStore = useTaskStore();
    await configStore.loadAll();
    await taskStore.selectTask('task-1');

    const wrapper = mount(PipelineStepList);
    await flushPromises();

    // Toggle proofread_source off without manually clicking Save Changes first
    await wrapper.get('[data-testid="step-toggle-proofread_source"]').setValue(false);
    await nextTick();

    // Rerun from step 3 -> automatically persists edited snapshot first
    await wrapper.get('[data-testid="rerun-step-3"]').trigger('click');
    await flushPromises();

    expect(updateSnapshotSpy).toHaveBeenCalledTimes(1);
    expect(
      taskStore.activeTaskDetail?.task.workflow_snapshot.nodes.find(
        (n) => n.id === 'proofread_source',
      )?.enabled,
    ).toBe(false);

    // Save current flow as a new non-builtin workflow preset
    await wrapper.get('[data-testid="save-as-preset-btn"]').trigger('click');
    await wrapper.get('[data-testid="new-preset-name-input"]').setValue('Custom Task Flow');
    await wrapper.get('[data-testid="confirm-save-preset-btn"]').trigger('click');
    await flushPromises();

    expect(savePresetSpy).toHaveBeenCalledWith(
      expect.objectContaining({
        name: 'Custom Task Flow',
        is_builtin: false,
      }),
    );
    expect(configStore.workflowPresets.some((p) => p.name === 'Custom Task Flow')).toBe(true);
  });

  it('regression 5: PipelineStepList clears global_context with empty string, preserves save toast, and guards stale step detail & smart_split diff', async () => {
    const base = createMockApiClient();
    const origUpdateSnapshot = base.updateTaskSnapshot.bind(base);
    const updateSpy = vi.fn();
    const detail = await base.getTaskDetail('task-1');
    detail.task.global_context = 'Initial glossary';
    setApiClient({
      ...base,
      getTaskDetail: async (id) => (id === 'task-1' ? cloneData(detail) : base.getTaskDetail(id)),
      updateTaskSnapshot: async (req) => {
        updateSpy(req);
        const res = await origUpdateSnapshot(req);
        detail.task = cloneData(res);
        return res;
      },
      getStepDetail: async (taskId, nodeId) => {
        if (nodeId === 'asr') {
          throw new CoreClientError({ error_code: 'storage', params: { detail: 'step load failed' } });
        }
        if (nodeId === 'smart_split') {
          return {
            node_id: 'smart_split',
            status: 'completed',
            record: detail.node_runs[2],
            input_doc: {
              language: 'en',
              has_word_timestamps: true,
              cues: [
                { id: 1, start_ms: 0, end_ms: 2000, source_text: 'Long one', target_text: null, words: null },
              ],
            },
            output_doc: {
              language: 'en',
              has_word_timestamps: true,
              cues: [
                { id: 1, start_ms: 0, end_ms: 900, source_text: 'Split A', target_text: null, words: null },
                { id: 2, start_ms: 900, end_ms: 1500, source_text: 'Split B', target_text: null, words: null },
                { id: 3, start_ms: 1500, end_ms: 2000, source_text: 'Split C', target_text: null, words: null },
              ],
            },
            cache_path: '/mock/cache/smart_split.json',
          };
        }
        return base.getStepDetail(taskId, nodeId);
      },
    });

    const configStore = useConfigStore();
    const taskStore = useTaskStore();
    await configStore.loadAll();
    await taskStore.selectTask('task-1');

    const wrapper = mount(PipelineStepList);
    await flushPromises();

    // Clearing global_context must send "" (not null) and keep snapshotSavedToast visible after refresh
    await wrapper.get('[data-testid="task-global-context"]').setValue('');
    await wrapper.get('[data-testid="save-snapshot-btn"]').trigger('click');
    await flushPromises();

    expect(updateSpy).toHaveBeenCalledWith(
      expect.objectContaining({
        global_context: '',
      }),
    );
    expect(taskStore.activeTaskDetail?.task.global_context).toBeNull();
    expect(wrapper.text()).toContain(useI18n().t('taskDetail.snapshotSaved'));

    // Inspect smart_split: all 3 output cues must render even when input had only 1 cue
    await wrapper.get('[data-testid="inspect-step-smart_split"]').trigger('click');
    await flushPromises();
    const diffText = wrapper.get('[data-testid="step-diff-comparison"]').text();
    expect(diffText).toContain('Split A');
    expect(diffText).toContain('Split B');
    expect(diffText).toContain('Split C');

    // Selecting failing step 'asr' must NOT show smart_split's stale details
    await wrapper.get('[data-testid="inspect-step-asr"]').trigger('click');
    await flushPromises();
    expect(wrapper.find('[data-testid="step-diff-comparison"]').exists()).toBe(false);
    expect(wrapper.get('[data-testid="step-detail-panel"]').text()).toContain(
      useI18n().t('taskDetail.stepDetail.empty'),
    );
  });

  it('regression 6: TaskDetailView keeps ProofreadTable saved badge, preserves unsaved edits across tabs via KeepAlive, and flushes snapshot on header Resume', async () => {
    const base = createMockApiClient();
    const preset = (await base.listWorkflowPresets())[1];
    const created = await base.createTasks(
      [
        {
          source_media_path: '/mock/media/resume_clip.mp4',
          media_probe: null,
          selected_audio_track: 0,
          source_language: 'en',
          target_language: 'zh-CN',
          global_context: null,
          workflow_snapshot: {
            preset_id: preset.id,
            preset_name: preset.name,
            nodes: cloneData(preset.nodes),
          },
          style_template_id: 'style-classic',
          title: 'Resume Clip',
        },
      ],
      null,
      true,
    );
    const taskId = created.task_ids[0];
    const seededDetail = await base.getTaskDetail(taskId);
    seededDetail.task.status = 'paused';

    const origUpdateSnapshot = base.updateTaskSnapshot.bind(base);
    const origRerun = base.rerunFromStep.bind(base);
    const updateSpy = vi.fn();
    const rerunSpy = vi.fn();
    setApiClient({
      ...base,
      getTaskDetail: async (id) => (id === taskId ? cloneData(seededDetail) : base.getTaskDetail(id)),
      updateTaskSnapshot: async (req) => {
        updateSpy(req);
        const updated = await origUpdateSnapshot(req);
        seededDetail.task = cloneData(updated);
        return updated;
      },
      rerunFromStep: async (tid, stepIdx, allowOverwrite) => {
        rerunSpy(tid, stepIdx, allowOverwrite);
        const res = await origRerun(tid, stepIdx, allowOverwrite);
        const refreshed = await base.getTaskDetail(tid);
        seededDetail.task = refreshed.task;
        seededDetail.node_runs = refreshed.node_runs;
        seededDetail.invalidated_from = refreshed.invalidated_from;
        return res;
      },
    });

    const configStore = useConfigStore();
    const appStore = useAppStore();
    await configStore.loadAll();
    await appStore.refreshHistory();
    appStore.openTask(taskId);

    const wrapper = mount(TaskDetailView);
    await flushPromises();

    // Edit Pipeline node toggle without saving yet
    await wrapper.get('[data-testid="step-toggle-proofread_source"]').setValue(false);
    await nextTick();

    // Switch to Proofread, make edit, switch to Style & change slider, then switch back
    await wrapper.get('[data-testid="tab-proofread"]').trigger('click');
    await flushPromises();
    await wrapper.get('[data-testid="cue-target-1"]').setValue('保留未保存校对文字');

    await wrapper.get('[data-testid="tab-style"]').trigger('click');
    await flushPromises();
    await wrapper.get('[data-testid="style-primary-font-size"]').setValue('74');

    // Back to Proofread: unsaved edit is still preserved by KeepAlive, and saving keeps savedNotice visible!
    await wrapper.get('[data-testid="tab-proofread"]').trigger('click');
    await nextTick();
    expect((wrapper.get('[data-testid="cue-target-1"]').element as HTMLTextAreaElement).value).toBe(
      '保留未保存校对文字',
    );
    await wrapper.get('[data-testid="save-proofread-btn"]').trigger('click');
    await flushPromises();
    expect(wrapper.find('[data-testid="proofread-saved-badge"]').exists()).toBe(true);

    // Back to Style: slider value 74 is preserved by KeepAlive
    await wrapper.get('[data-testid="tab-style"]').trigger('click');
    await nextTick();
    expect(
      (wrapper.get('[data-testid="style-primary-font-size"]').element as HTMLInputElement).value,
    ).toBe('74');

    // Click Header Resume while on Style tab -> flushes pending Pipeline snapshot changes first!
    await wrapper.get('[data-testid="task-resume-btn"]').trigger('click');
    await flushPromises();
    expect(updateSpy).toHaveBeenCalledTimes(1);
    expect(rerunSpy).toHaveBeenCalledWith(taskId, null, false);
    expect(wrapper.find('[data-testid="resume-overwrite-modal"]').exists()).toBe(true);
  });

  it('regression 7: PipelineStepList renders pending (not invalidated) for a brand-new pending task with empty node_runs and invalidated_from = 0', async () => {
    const base = createMockApiClient();
    const preset = (await base.listWorkflowPresets())[1];
    const pendingTask = await base.getTaskDetail('task-1');
    const customPending: TaskDetailDto = {
      task: {
        ...pendingTask.task,
        id: 'task-pending',
        status: 'pending',
        workflow_snapshot: {
          preset_id: preset.id,
          preset_name: preset.name,
          nodes: cloneData(preset.nodes),
        },
      },
      node_runs: [],
      has_manual_proofread_edits: false,
      invalidated_from: 0,
      invalidation_reason: null,
    };

    setApiClient({
      ...base,
      getTaskDetail: async (id) =>
        id === 'task-pending' ? cloneData(customPending) : base.getTaskDetail(id),
      getProofread: async (id) => ({
        task_id: id,
        doc: { cues: [], language: null, has_word_timestamps: false },
        is_manual: false,
      }),
    });

    const configStore = useConfigStore();
    const taskStore = useTaskStore();
    await configStore.loadAll();
    await taskStore.selectTask('task-pending');

    const wrapper = mount(PipelineStepList);
    await flushPromises();

    const pendingLabel = useI18n().t('status.pending');
    const staleLabel = useI18n().t('status.invalidated');
    expect(wrapper.get('[data-testid="step-status-extract_audio"]').text()).toBe(pendingLabel);
    expect(wrapper.get('[data-testid="step-status-asr"]').text()).toBe(pendingLabel);
    expect(wrapper.get('[data-testid="step-status-translate"]').text()).toBe(pendingLabel);
    expect(wrapper.text()).not.toContain(staleLabel);
  });

  it('regression 8: StylePreviewPanel drops stale renderPrecisePreview result after slider edit and resets state on task switch', async () => {
    const base = createMockApiClient();
    let resolvePrecise!: (url: string) => void;
    const stalePrecisePromise = new Promise<string>((res) => {
      resolvePrecise = res;
    });

    setApiClient({
      ...base,
      renderPrecisePreview: () => stalePrecisePromise,
    });

    const configStore = useConfigStore();
    const taskStore = useTaskStore();
    await configStore.loadAll();
    await taskStore.selectTask('task-1');

    const wrapper = mount(StylePreviewPanel);
    await flushPromises();

    // Export once so exportedNotice appears on task-1
    await wrapper.get('[data-testid="export-format-ass"]').trigger('click');
    await wrapper.get('[data-testid="export-submit-btn"]').trigger('click');
    await flushPromises();
    expect(wrapper.find('[data-testid="export-notice"]').exists()).toBe(true);

    // Start precise preview, then edit font size while renderPrecisePreview is in flight
    await wrapper.get('[data-testid="precise-preview-btn"]').trigger('click');
    await nextTick();
    await wrapper.get('[data-testid="style-primary-font-size"]').setValue('82');
    await nextTick();

    // Resolving stale renderPrecisePreview must NOT hide the live CSS overlay!
    resolvePrecise('data:image/svg+xml;charset=utf-8,stale-rendered-frame');
    await flushPromises();
    expect(wrapper.find('[data-testid="preview-subtitle-overlay"]').exists()).toBe(true);
    expect(wrapper.get('[data-testid="preview-frame-img"]').attributes('src')).not.toContain(
      'stale-rendered-frame',
    );

    // Switching to task-2 clears task-1's export notice and loads task-2 frame
    await taskStore.selectTask('task-2');
    await flushPromises();
    expect(wrapper.find('[data-testid="export-notice"]').exists()).toBe(false);
    expect(wrapper.get('[data-testid="preview-primary-line"]').text()).toContain('大家好');
    expect(wrapper.get('[data-testid="style-alignment"]').findAll('option')).toHaveLength(9);
  });

  it('regression 9: PipelineStepList renders live running progress and error from record-less NodeStatusEvent', async () => {
    const configStore = useConfigStore();
    const taskStore = useTaskStore();
    await configStore.loadAll();
    await taskStore.selectTask('task-1');

    const wrapper = mount(PipelineStepList);
    await flushPromises();

    await taskStore.handleNodeStatusEvent({
      task_id: 'task-1',
      node_id: 'asr',
      step_index: 1,
      status: 'running',
      progress: 0.45,
      completed_batches: null,
      total_batches: null,
      partial_usage: null,
      record: null,
      error: null,
    });
    await nextTick();

    const asrStatus = wrapper.get('[data-testid="step-status-asr"]');
    expect(asrStatus.text()).toContain(useI18n().t('status.running'));
    expect(asrStatus.text()).toContain('45%');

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
      error: { error_code: 'ffmpeg_failed', params: { detail: 'stream decode error' } },
    });
    await nextTick();

    expect(asrStatus.text()).toContain(useI18n().t('status.failed'));
    expect(wrapper.get('[data-testid="step-live-error-asr"]').text()).toContain(
      'stream decode error',
    );
  });

  it('regression 10: TaskDetailView KeepAlive max=3 prunes old task tabs when switching across tasks', async () => {
    const configStore = useConfigStore();
    const appStore = useAppStore();
    await configStore.loadAll();
    await appStore.refreshHistory();

    appStore.openTask('task-1');
    const wrapper = mount(TaskDetailView);
    await flushPromises();

    // Visit proofread & style on task-1 with an unsaved edit in proofread
    await wrapper.get('[data-testid="tab-proofread"]').trigger('click');
    await flushPromises();
    await wrapper.get('[data-testid="cue-target-1"]').setValue('task-1 unsaved draft');

    await wrapper.get('[data-testid="tab-style"]').trigger('click');
    await flushPromises();

    // Visit all 3 tabs of task-2 so KeepAlive :max="3" evicts task-1 cached tabs
    appStore.openTask('task-2');
    await flushPromises();
    await wrapper.get('[data-testid="tab-proofread"]').trigger('click');
    await flushPromises();
    await wrapper.get('[data-testid="tab-style"]').trigger('click');
    await flushPromises();

    // Switch back to task-1 and verify proofread tab re-mounted cleanly without stale unsaved draft
    appStore.openTask('task-1');
    await flushPromises();
    await wrapper.get('[data-testid="tab-proofread"]').trigger('click');
    await flushPromises();
    expect((wrapper.get('[data-testid="cue-target-1"]').element as HTMLTextAreaElement).value).not.toBe(
      'task-1 unsaved draft',
    );
  });

  it('regression 11: BatchView retryBatchTask surfaces proofread overwrite error instead of silently overwriting', async () => {
    const base = createMockApiClient();
    const configStore = useConfigStore();
    const appStore = useAppStore();

    const presets = await base.listWorkflowPresets();
    const created = await base.createTasks(
      [
        {
          source_media_path: '/mock/media/batch_retry_1.mp4',
          media_probe: null,
          selected_audio_track: 0,
          source_language: 'en',
          target_language: 'zh-CN',
          global_context: null,
          workflow_snapshot: {
            preset_id: presets[1].id,
            preset_name: presets[1].name,
            nodes: cloneData(presets[1].nodes),
          },
          style_template_id: 'style-classic',
          title: 'Batch Retry 1',
        },
        {
          source_media_path: '/mock/media/batch_retry_2.mp4',
          media_probe: null,
          selected_audio_track: 0,
          source_language: 'en',
          target_language: 'zh-CN',
          global_context: null,
          workflow_snapshot: {
            preset_id: presets[1].id,
            preset_name: presets[1].name,
            nodes: cloneData(presets[1].nodes),
          },
          style_template_id: 'style-classic',
          title: 'Batch Retry 2',
        },
      ],
      'Retry Batch',
      true,
    );

    const t1 = created.task_ids[0];
    const proof = await base.getProofread(t1);
    await base.saveProofread(t1, proof.doc, true);
    const failedDetail = await base.getTaskDetail(t1);
    failedDetail.task.status = 'failed';

    const rerunSpy = vi.fn(base.rerunFromStep.bind(base));
    setApiClient({
      ...base,
      listHistory: async () => {
        const list = await base.listHistory();
        return list.map((item) => (item.id === t1 ? { ...item, status: 'failed' } : item));
      },
      getTaskDetail: async (id) =>
        id === t1 ? cloneData(failedDetail) : base.getTaskDetail(id),
      rerunFromStep: rerunSpy,
    });

    await configStore.loadAll();
    await appStore.refreshHistory();
    appStore.openBatch(created.batch_id!);

    const wrapper = mount(BatchView);
    await flushPromises();

    await wrapper.get(`[data-testid="batch-retry-${t1}"]`).trigger('click');
    await flushPromises();

    expect(rerunSpy).toHaveBeenCalledTimes(1);
    expect(rerunSpy).toHaveBeenCalledWith(t1, null, false);
    expect(appStore.lastError?.error_code).toBe('proofread_overwrite_requires_confirmation');
  });

  it('regression 12: NewTaskView handles native Tauri onDragDropEvent and unmounts mid-flight safely', async () => {
    const mock = createMockApiClient();
    const probeSpy = vi.spyOn(mock, 'probeFiles');
    setApiClient(mock);

    const configStore = useConfigStore();
    await configStore.loadAll();

    const win = window as unknown as Record<string, unknown>;
    win.__TAURI_INTERNALS__ = {};
    try {
      let registeredHandler: ((ev: { payload: unknown }) => void) | null = null;
      const unlistenSpy = vi.fn();
      webviewMockState.onDragDropEvent.mockReset();
      webviewMockState.onDragDropEvent.mockImplementationOnce(async (cb) => {
        registeredHandler = cb;
        return unlistenSpy;
      });

      const wrapper = mount(NewTaskView);
      await flushPromises();

      expect(webviewMockState.onDragDropEvent).toHaveBeenCalledTimes(1);
      expect(registeredHandler).not.toBeNull();

      registeredHandler!({ payload: { type: 'enter', paths: ['C:\\media\\clip.mp4'], position: { x: 0, y: 0 } } });
      await nextTick();
      expect(wrapper.get('[data-testid="media-dropzone"]').classes()).toContain('border-accent');

      registeredHandler!({ payload: { type: 'leave' } });
      await nextTick();
      expect(wrapper.get('[data-testid="media-dropzone"]').classes()).not.toContain('border-accent');

      registeredHandler!({
        payload: { type: 'drop', paths: ['C:\\media\\native_drop.mp4'], position: { x: 0, y: 0 } },
      });
      await flushPromises();
      expect(probeSpy).toHaveBeenCalledWith(['C:\\media\\native_drop.mp4']);
      expect(wrapper.get('[data-testid="selected-file-0"]').text()).toContain('native_drop.mp4');

      wrapper.unmount();
      expect(unlistenSpy).toHaveBeenCalledTimes(1);

      // Unmount before onDragDropEvent resolves -> resolves into immediate unlisten
      let resolvePendingUnlisten!: (fn: () => void) => void;
      const lateUnlistenSpy = vi.fn();
      webviewMockState.onDragDropEvent.mockImplementationOnce(
        () =>
          new Promise((res) => {
            resolvePendingUnlisten = res;
          }),
      );
      const wrapper2 = mount(NewTaskView);
      wrapper2.unmount();
      resolvePendingUnlisten(lateUnlistenSpy);
      await flushPromises();
      expect(lateUnlistenSpy).toHaveBeenCalledTimes(1);
    } finally {
      delete win.__TAURI_INTERNALS__;
    }
  });
});

describe('UI redesign Task 3: shared primitives, sidebar & i18n lang sync', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    resetApiClient();
    useI18n().setUiLanguage('zh-CN');
    document.documentElement.removeAttribute('data-theme');
    document.documentElement.classList.remove('dark');
    document.documentElement.style.cssText = '';
  });

  it('SidebarNav uses semantic active tokens without inline var(--accent) or static statusReady pill', async () => {
    const appStore = useAppStore();
    await appStore.refreshHistory();
    appStore.navigateTo('presets');

    const wrapper = mount(SidebarNav);
    const presetsBtn = wrapper.get('[data-testid="nav-presets"]');
    expect(presetsBtn.attributes('style') ?? '').not.toContain('var(--accent)');
    expect(presetsBtn.classes()).toContain('bg-active-bg');
    expect(presetsBtn.classes()).toContain('text-active-fg');

    expect(wrapper.text()).not.toContain(useI18n().t('app.statusReady'));

    const configEl = wrapper.get('[data-testid="nav-config-section"]').element;
    const historyEl = wrapper.get('[data-testid="nav-history-section"]').element;
    expect(configEl.compareDocumentPosition(historyEl) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it('ToastBanner auto-emits close after 2500ms and supports manual dismiss', async () => {
    vi.useFakeTimers();
    try {
      const wrapper = mount(ToastBanner, {
        props: {
          message: 'Saved',
        },
      });
      expect(wrapper.text()).toContain('Saved');

      vi.advanceTimersByTime(2499);
      expect(wrapper.emitted('close')).toBeUndefined();

      vi.advanceTimersByTime(1);
      expect(wrapper.emitted('close')).toHaveLength(1);

      const dismissBtn = wrapper.get('button[aria-label]');
      await dismissBtn.trigger('click');
      expect(wrapper.emitted('close')).toHaveLength(2);
    } finally {
      vi.useRealTimers();
    }
  });

  it('WorkspaceHeader renders title, optional subtitle, meta slot, and actions slot', () => {
    const wrapper = mount(WorkspaceHeader, {
      props: {
        title: 'Models & Engines',
        subtitle: 'Configure LLM and ASR providers',
      },
      slots: {
        meta: '<span data-testid="header-meta">2 active</span>',
        actions: '<button data-testid="header-action">Save</button>',
      },
    });
    expect(wrapper.text()).toContain('Models & Engines');
    expect(wrapper.text()).toContain('Configure LLM and ASR providers');
    expect(wrapper.find('[data-testid="header-meta"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="header-action"]').exists()).toBe(true);
  });

  it('useI18n().setUiLanguage syncs document.documentElement.lang accurately', () => {
    const i18n = useI18n();
    i18n.setUiLanguage('ja-JP');
    expect(document.documentElement.lang).toBe('ja');

    i18n.setUiLanguage('en-US');
    expect(document.documentElement.lang).toBe('en');

    i18n.setUiLanguage('zh-TW');
    expect(document.documentElement.lang).toBe('zh-TW');

    i18n.setUiLanguage('zh-CN');
    expect(document.documentElement.lang).toBe('zh-CN');
  });
});

describe('UI redesign Task 4: TargetLanguageSelector, NewTaskView, BatchView & SettingsView', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    resetApiClient();
    useI18n().setUiLanguage('zh-CN');
    document.documentElement.removeAttribute('data-theme');
    document.documentElement.classList.remove('dark');
    document.documentElement.style.cssText = '';
  });

  it('TargetLanguageSelector hides custom input for preset languages and shows it immediately when __custom__ is chosen', async () => {
    const wrapper = mount(TargetLanguageSelector, {
      props: {
        modelValue: 'zh-CN',
        selectTestId: 'target-select',
        customInputTestId: 'target-custom',
      },
    });

    expect(wrapper.find('[data-testid="target-custom"]').exists()).toBe(false);

    await wrapper.get('[data-testid="target-select"]').setValue('__custom__');
    expect(wrapper.find('[data-testid="target-custom"]').exists()).toBe(true);
    expect(wrapper.emitted('update:modelValue')?.at(-1)).toEqual(['']);
  });

  it('SettingsView standalone renders WorkspaceHeader, tracks unsaved changes on default_export_format, and uses floating segmented theme buttons', async () => {
    const configStore = useConfigStore();
    await configStore.loadAll();

    const wrapper = mount(SettingsView);
    await flushPromises();

    expect(wrapper.findComponent(WorkspaceHeader).exists()).toBe(true);
    expect(wrapper.find('[data-testid="settings-unsaved-hint"]').exists()).toBe(false);

    const systemBtn = wrapper.get('[data-testid="theme-mode-system"]');
    expect(systemBtn.attributes('style') ?? '').not.toContain('var(--accent)');
    expect(systemBtn.classes()).toContain('bg-surface');
    expect(systemBtn.classes()).toContain('shadow-tab');

    const exportFormatSrt = wrapper.get('[data-testid="settings-default-export-format-srt"]');
    expect(exportFormatSrt.attributes('aria-checked')).toBe('false');
    await exportFormatSrt.trigger('click');
    await nextTick();

    expect(
      wrapper.get('[data-testid="settings-default-export-format-srt"]').attributes('aria-checked'),
    ).toBe('true');

    const unsavedHint = wrapper.get('[data-testid="settings-unsaved-hint"]');
    expect(unsavedHint.text()).toContain(useI18n().t('settings.unsavedChanges'));

    const saveBtn = wrapper.get('[data-testid="save-settings-btn"]');
    expect(saveBtn.classes()).toContain('btn-accent');
    await saveBtn.trigger('click');
    await flushPromises();

    expect(wrapper.find('[data-testid="settings-unsaved-hint"]').exists()).toBe(false);
    expect(wrapper.findComponent(ToastBanner).exists()).toBe(true);

    // Changing default_target_language also surfaces settings-unsaved-hint
    await wrapper.get('[data-testid="settings-target-language"]').setValue('en');
    await nextTick();
    expect(wrapper.get('[data-testid="settings-unsaved-hint"]').text()).toContain(
      useI18n().t('settings.unsavedChanges'),
    );
    await saveBtn.trigger('click');
    await flushPromises();
    expect(configStore.settings.default_target_language).toBe('en');
    expect(wrapper.find('[data-testid="settings-unsaved-hint"]').exists()).toBe(false);
  });

  it('NewTaskView and BatchView render WorkspaceHeader and BatchView uses ToastBanner for export notice', async () => {
    const mock = createMockApiClient();
    setApiClient(mock);

    const configStore = useConfigStore();
    const appStore = useAppStore();
    await configStore.loadAll();

    const newTaskWrapper = mount(NewTaskView);
    await flushPromises();
    expect(newTaskWrapper.findComponent(WorkspaceHeader).exists()).toBe(true);

    const defaultPreset = configStore.workflowPresets[1];
    const created = await apiClient.createTasks(
      [
        {
          source_media_path: '/mock/media/t4_clip.mp4',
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
          title: 'T4 Clip',
        },
      ],
      'T4 Batch',
      true,
    );
    await appStore.refreshHistory();
    appStore.openBatch(created.batch_id!);

    const batchWrapper = mount(BatchView);
    await flushPromises();

    const header = batchWrapper.findComponent(WorkspaceHeader);
    expect(header.exists()).toBe(true);
    expect(header.find('[data-testid="batch-export-btn"]').exists()).toBe(true);

    const taskId = created.task_ids[0];
    await batchWrapper.get(`[data-testid="batch-select-${taskId}"]`).setValue(true);
    await batchWrapper.get('[data-testid="batch-export-btn"]').trigger('click');
    await batchWrapper.get('[data-testid="batch-export-submit-btn"]').trigger('click');
    await flushPromises();

    const toast = batchWrapper.findComponent(ToastBanner);
    expect(toast.exists()).toBe(true);
    // The banner (not the <Transition> root) owns the hook so it disappears with the toast.
    expect(toast.find('[data-testid="batch-export-notice"]').exists()).toBe(true);
  });
});

describe('UI redesign Task 5: TaskDetailView, PipelineStepList, ProofreadTable & StylePreviewPanel', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    resetApiClient();
    useI18n().setUiLanguage('zh-CN');
    document.documentElement.removeAttribute('data-theme');
    document.documentElement.classList.remove('dark');
    document.documentElement.style.cssText = '';
  });

  it('TaskDetailView uses WorkspaceHeader, floating shadow-tab styling without var(--accent), and handles next-step from ProofreadTable', async () => {
    const configStore = useConfigStore();
    const appStore = useAppStore();
    await configStore.loadAll();
    await appStore.refreshHistory();
    appStore.openTask('task-1');

    const wrapper = mount(TaskDetailView);
    await flushPromises();

    expect(wrapper.findComponent(WorkspaceHeader).exists()).toBe(true);
    expect(wrapper.get('[data-testid="task-detail-title"]').text()).toBe('TED_Talk_Demo.mp4');

    const tabs = wrapper.findAll('[role="tab"]');
    expect(tabs).toHaveLength(3);

    const pipelineTab = wrapper.get('[data-testid="tab-pipeline"]');
    const proofreadTab = wrapper.get('[data-testid="tab-proofread"]');
    const styleTab = wrapper.get('[data-testid="tab-style"]');

    expect(pipelineTab.attributes('style') ?? '').not.toContain('var(--accent)');
    expect(pipelineTab.classes()).toContain('bg-surface');
    expect(pipelineTab.classes()).toContain('shadow-tab');
    expect(pipelineTab.classes()).toContain('text-ink');
    expect(proofreadTab.classes()).toContain('text-ink-muted');
    expect(proofreadTab.classes()).not.toContain('shadow-tab');

    await proofreadTab.trigger('click');
    await flushPromises();
    expect(proofreadTab.attributes('style') ?? '').not.toContain('var(--accent)');
    expect(proofreadTab.classes()).toContain('bg-surface');
    expect(proofreadTab.classes()).toContain('shadow-tab');

    await wrapper.get('[data-testid="proofread-next-style-btn"]').trigger('click');
    await flushPromises();
    expect(styleTab.attributes('aria-selected')).toBe('true');
    expect(styleTab.classes()).toContain('shadow-tab');
    expect(wrapper.find('[data-testid="style-preview-stage"]').exists()).toBe(true);
  });

  it('PipelineStepList renders single expandable task-cost-header without duplicate CostSummaryPopover or raw node.kind pills', async () => {
    const configStore = useConfigStore();
    const taskStore = useTaskStore();
    await configStore.loadAll();
    await taskStore.selectTask('task-1');

    const wrapper = mount(PipelineStepList);
    await flushPromises();

    const costHeaders = wrapper.findAll('[data-testid="task-cost-header"]');
    expect(costHeaders).toHaveLength(1);
    expect(wrapper.findComponent(CostSummaryPopover).exists()).toBe(false);

    const costHeader = costHeaders[0];
    expect(costHeader.find('[data-testid="task-cache-hit-rate"]').exists()).toBe(true);
    const toggleBtn = costHeader.get('[data-testid="cost-breakdown-toggle"]');
    const breakdown = costHeader.get('.accordion-content');
    // Collapsed: grid rows 0fr + inert, so nothing is reachable or announced.
    expect(breakdown.attributes('data-open')).toBe('false');
    expect(breakdown.attributes('inert')).toBeDefined();

    await toggleBtn.trigger('click');
    await nextTick();
    expect(costHeader.get('.accordion-content').attributes('data-open')).toBe('true');
    expect(costHeader.get('.accordion-content').attributes('inert')).toBeUndefined();
    expect(costHeader.find('[data-testid="cost-step-translate"]').exists()).toBe(true);

    const text = wrapper.text();
    expect(text).not.toContain('extract_audio');
    expect(text).not.toContain('llm_transform');
    expect(text).not.toContain('smart_split');

    await wrapper.get('[data-testid="task-global-context"]').setValue('Updated glossary');
    await wrapper.get('[data-testid="save-snapshot-btn"]').trigger('click');
    await flushPromises();
    const toast = wrapper.findComponent(ToastBanner);
    expect(toast.exists()).toBe(true);
    expect(toast.text()).toContain(useI18n().t('taskDetail.snapshotSaved'));
  });

  it('ProofreadTable exposes proofread-next-style-btn emitting next-step, avoids fixed h-[600px], and bounds 10k cue DOM rows', async () => {
    const cues = Array.from({ length: 10_000 }, (_, i) => ({
      id: i + 1,
      start_ms: i * 1000,
      end_ms: i * 1000 + 800,
      source_text: `Source ${i + 1}`,
      target_text: `译文 ${i + 1}`,
      words: null,
    }));

    const wrapper = mount(ProofreadTable, { props: { cues } });
    await flushPromises();
    await nextTick();

    const rows = wrapper.findAll('[data-testid="cue-row"]');
    expect(rows.length).toBeGreaterThan(0);
    expect(rows.length).toBeLessThan(80);

    const scrollContainer = wrapper.get('[data-testid="proofread-scroll-container"]');
    expect(scrollContainer.classes()).not.toContain('h-[600px]');
    expect(scrollContainer.classes()).toContain('flex-1');

    const nextBtn = wrapper.get('[data-testid="proofread-next-style-btn"]');
    await nextBtn.trigger('click');
    expect(wrapper.emitted('next-step')).toHaveLength(1);
  });

  it('StylePreviewPanel clamps previewScale in jsdom 0-width / null media_probe, removes duplicate template pills, and groups export controls', async () => {
    const configStore = useConfigStore();
    const taskStore = useTaskStore();
    await configStore.loadAll();
    await taskStore.selectTask('task-1');

    const wrapper = mount(StylePreviewPanel);
    await flushPromises();

    // jsdom reports width = 0; fontSize must remain finite and > 8px
    const primaryLine = wrapper.get('[data-testid="preview-primary-line"]').element as HTMLElement;
    const fontPx = Number.parseFloat(primaryLine.style.fontSize);
    expect(Number.isFinite(fontPx)).toBe(true);
    expect(fontPx).toBeGreaterThan(8);

    // No duplicate pill buttons; keep the template select and all 5 peer format cards
    expect(wrapper.findAll('[data-testid^="style-template-pill-"]')).toHaveLength(0);
    expect(wrapper.find('[data-testid="style-template-select"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="export-format-srt"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="export-format-ass"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="export-format-soft-mkv"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="export-format-soft-mp4"]').exists()).toBe(true);

    const hardCard = wrapper.get('[data-testid="export-format-hard-mp4"]');
    expect(hardCard.attributes('role')).toBe('radio');
    const submitBtn = wrapper.get('[data-testid="export-submit-btn"]');
    expect(submitBtn.classes()).toContain('btn-accent');
    expect(wrapper.get('[data-testid="precise-preview-btn"]').classes()).not.toContain('btn-accent');

    // Also verify null media_probe and narrow ResizeObserver width clamp (>= 0.25)
    const origResizeObserver = globalThis.ResizeObserver;
    const resizeState: {
      cb: ((entries: Array<{ contentRect: { width: number; height: number } }>) => void) | null;
    } = { cb: null };
    globalThis.ResizeObserver = class {
      constructor(cb: (entries: Array<{ contentRect: { width: number; height: number } }>) => void) {
        resizeState.cb = cb;
      }
      observe() {}
      disconnect() {}
      unobserve() {}
    } as unknown as typeof ResizeObserver;

    try {
      const taskNoProbe = cloneData(taskStore.activeTaskDetail!.task);
      taskNoProbe.media_probe = null;
      const wrapper2 = mount(StylePreviewPanel, {
        props: {
          task: taskNoProbe,
          cues: taskStore.activeProofreadDoc!.doc.cues,
        },
      });
      await flushPromises();

      expect(resizeState.cb).not.toBeNull();
      // Trigger tiny width (100px / 1920px < 0.25) -> clamped to 0.25 -> 52 * 0.25 = 13px > 8px
      resizeState.cb!([{ contentRect: { width: 100, height: 56 } }]);
      await nextTick();
      const clampedPx = Number.parseFloat(
        (wrapper2.get('[data-testid="preview-primary-line"]').element as HTMLElement).style.fontSize,
      );
      expect(Number.isFinite(clampedPx)).toBe(true);
      expect(clampedPx).toBeGreaterThanOrEqual(13);

      // Trigger width = 0 -> falls back safely to 0.48 -> > 20px
      resizeState.cb!([{ contentRect: { width: 0, height: 0 } }]);
      await nextTick();
      const zeroFallbackPx = Number.parseFloat(
        (wrapper2.get('[data-testid="preview-primary-line"]').element as HTMLElement).style.fontSize,
      );
      expect(Number.isFinite(zeroFallbackPx)).toBe(true);
      expect(zeroFallbackPx).toBeGreaterThan(20);
    } finally {
      globalThis.ResizeObserver = origResizeObserver;
    }
  });
});

describe('UI redesign Task 6: WorkflowPresetsView, ModelsEnginesView & CostSummaryPopover', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    resetApiClient();
    useI18n().setUiLanguage('zh-CN');
    document.documentElement.removeAttribute('data-theme');
    document.documentElement.classList.remove('dark');
    document.documentElement.style.cssText = '';
  });

  it('AsrConfigModule shows empty pool guidance and opens the cloud editor from Add', async () => {
    const base = createMockApiClient();
    const saveSettingsSpy = vi.spyOn(base, 'saveSettings');
    setApiClient({
      ...base,
      listProviders: async () => {
        const providers = await base.listProviders();
        return { ...providers, asr_providers: [] };
      },
    });

    const configStore = useConfigStore();
    await configStore.loadAll();
    await configStore.patchSettings({ configured_local_models: [] });
    saveSettingsSpy.mockClear();

    const wrapper = mount(ModelsEnginesView);
    await flushPromises();
    await wrapper.get('[data-testid="models-tab-asr"]').trigger('click');
    await flushPromises();

    expect(wrapper.find('[data-testid="configured-models-empty"]').exists()).toBe(true);
    // Loading the card must never write settings on its own.
    expect(saveSettingsSpy).not.toHaveBeenCalled();

    await wrapper.get('[data-testid="open-add-cloud-asr-btn"]').trigger('click');
    await flushPromises();
    expect(wrapper.find('[data-testid="cloud-asr-editor-modal"]').exists()).toBe(true);
    wrapper.unmount();
  });
  it('ModelsEnginesView engines tab follows Scheme A: clean ready state, collapsible details & probes, and install controls only when missing/limited', async () => {
    const base = createMockApiClient();
    setApiClient({
      ...base,
      getEngineStatus: async () => ({
        ...(await base.getEngineStatus()),
        available_encoders: ['nvenc', 'qsv', 'amf', 'video_toolbox', 'vaapi', 'software_libx264'],
        encoder_probes: [
          {
            encoder: 'nvenc',
            codec_name: 'h264_nvenc',
            status: 'available',
            probe_duration_ms: 14,
            reason: null,
          },
          {
            encoder: 'software_libx264',
            codec_name: 'libx264',
            status: 'fallback',
            probe_duration_ms: 19,
            reason: null,
          },
          {
            encoder: 'qsv',
            codec_name: 'h264_qsv',
            status: 'unavailable',
            probe_duration_ms: null,
            reason: null,
          },
        ],
      }),
    });

    const configStore = useConfigStore();
    await configStore.loadAll();

    const wrapper = mount(ModelsEnginesView);
    await flushPromises();

    await wrapper.get('[data-testid="models-tab-engines"]').trigger('click');
    await nextTick();

    // Scheme A: healthy ready state hides download channel bar and primary download button.
    expect(wrapper.find('[data-testid="download-channel-bar"]').exists()).toBe(false);
    expect(wrapper.find('[data-testid="download-ffmpeg-btn"]').exists()).toBe(false);
    expect(wrapper.findAll('.btn-accent')).toHaveLength(0);
    expect(wrapper.get('[data-testid="ffmpeg-status-tile"]').text()).toContain('FFmpeg');
    expect(wrapper.get('[data-testid="ffprobe-status-tile"]').text()).toContain('FFprobe');

    // Expand details accordion to inspect full paths, libass support, and real encoder probes.
    await wrapper.get('[data-testid="engines-details-toggle"]').trigger('click');
    await nextTick();

    const text = wrapper.text();
    expect(text).toContain(useI18n().t('models.encoders.software_libx264'));
    expect(text).toContain(useI18n().t('models.encoders.nvenc'));
    expect(text).toContain(useI18n().t('models.encoders.qsv'));
    expect(text).not.toContain('software_libx264');
    expect(text).not.toMatch(/模拟模式|mock mode/i);
    expect(wrapper.get('[data-testid="ffmpeg-path"]').text()).toBe('/mock/bin/ffmpeg');
    expect(wrapper.get('[data-testid="ffprobe-path"]').text()).toBe('/mock/bin/ffprobe');
    expect(wrapper.get('[data-testid="ffmpeg-libass-status"]').text()).toContain(
      useI18n().t('models.engines.libassSupported'),
    );

    // Expand manual override accordion (no download button inside under Scheme A).
    await wrapper.get('[data-testid="engines-override-toggle"]').trigger('click');
    await nextTick();
    expect(wrapper.find('[data-testid="import-ffmpeg-btn"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="download-ffmpeg-btn"]').exists()).toBe(false);

    // Whisper detection moved to the ASR module; the engines tab must stay media-only.
    expect(wrapper.find('[data-testid="whisper-cli-card"]').exists()).toBe(false);
    expect(wrapper.find('[data-testid="whisper-model-card"]').exists()).toBe(false);
    expect(wrapper.find('[data-testid="download-whisper-cli-btn"]').exists()).toBe(false);
  });

  it('WorkflowPresetsView uses WorkspaceHeader, bg-active-bg selection, ToastBanner, and hides raw node.kind pills', async () => {
    const configStore = useConfigStore();
    await configStore.loadAll();

    const wrapper = mount(WorkflowPresetsView);
    await flushPromises();

    const header = wrapper.findComponent(WorkspaceHeader);
    expect(header.exists()).toBe(true);
    expect(header.find('[data-testid="create-preset-btn"]').exists()).toBe(true);

    const selectedItem = wrapper.get('[data-testid="preset-item-preset-default"]');
    expect(selectedItem.attributes('style') ?? '').not.toContain('var(--accent)');
    expect(selectedItem.classes()).toContain('bg-active-bg');
    expect(selectedItem.classes()).toContain('text-active-fg');

    const text = wrapper.text();
    expect(text).not.toContain('extract_audio');
    expect(text).not.toContain('llm_transform');
    expect(text).not.toContain('smart_split');
    expect(text).toContain(useI18n().t('workflow.node.extract_audio'));
    expect(text).toContain(useI18n().t('workflow.node.translate'));

    const translateToggle = wrapper
      .get('[data-testid="preset-node-translate"]')
      .get('button[aria-expanded]');
    expect(translateToggle.attributes('aria-expanded')).toBe('false');
    await translateToggle.trigger('click');
    await nextTick();
    expect(translateToggle.attributes('aria-expanded')).toBe('true');

    await wrapper.get('[data-testid="duplicate-preset-btn"]').trigger('click');
    await flushPromises();
    await wrapper.get('[data-testid="save-preset-btn"]').trigger('click');
    await flushPromises();

    const toast = wrapper.findComponent(ToastBanner);
    expect(toast.exists()).toBe(true);
    expect(toast.text()).toContain(useI18n().t('presets.savedToast'));
  });

  it('final review fixes: accent budget, SHA-256 details toggle, localized preset descriptions, and encoder labels', async () => {
    const configStore = useConfigStore();
    const appStore = useAppStore();
    const taskStore = useTaskStore();
    await configStore.loadAll();

    // 1. ModelsEnginesView engines tab keeps <= 1 .btn-accent (UI-Q9) in both ready and missing states
    const modelsWrapper = mount(ModelsEnginesView);
    await flushPromises();
    await modelsWrapper.get('[data-testid="models-tab-engines"]').trigger('click');
    await nextTick();

    // Default mock engines are healthy ready: Scheme A shows 0 accent buttons.
    expect(modelsWrapper.findAll('.btn-accent')).toHaveLength(0);

    // When engines are missing, exactly 1 .btn-accent download button appears and starts download.
    if (configStore.engineStatus) {
      configStore.engineStatus = {
        ...configStore.engineStatus,
        ffmpeg_available: false,
        ffmpeg_path: null,
        ffprobe_available: false,
        ffprobe_path: null,
        ffmpeg_supports_libass: false,
        encoder_probes: [],
      };
    }
    await nextTick();
    expect(modelsWrapper.find('[data-testid="download-channel-bar"]').exists()).toBe(true);
    expect(modelsWrapper.findAll('.btn-accent')).toHaveLength(1);
    expect(modelsWrapper.get('[data-testid="download-ffmpeg-btn"]').classes()).toContain(
      'btn-accent',
    );

    await modelsWrapper.get('[data-testid="download-ffmpeg-btn"]').trigger('click');
    await flushPromises();
    // A completed mock download refreshes the engine status without adding another accent button.
    expect(modelsWrapper.findAll('.btn-accent').length).toBeLessThanOrEqual(1);

    // 2. WorkflowPresetsView demotes create-preset-btn and localizes built-in descriptions
    const presetsWrapper = mount(WorkflowPresetsView);
    await flushPromises();
    expect(presetsWrapper.get('[data-testid="create-preset-btn"]').classes()).not.toContain('btn-accent');
    expect(presetsWrapper.findAll('.btn-accent')).toHaveLength(0);
    expect(presetsWrapper.text()).toContain(useI18n().t('workflow.presetDesc.default'));
    expect(
      (presetsWrapper.get('[data-testid="preset-description-input"]').element as HTMLInputElement).value,
    ).toBe(useI18n().t('workflow.presetDesc.default'));

    useI18n().setUiLanguage('ja-JP');
    await nextTick();
    expect(presetsWrapper.text()).toContain(useI18n().t('workflow.presetDesc.default'));
    expect(
      (presetsWrapper.get('[data-testid="preset-description-input"]').element as HTMLInputElement).value,
    ).toBe(useI18n().t('workflow.presetDesc.default'));

    await presetsWrapper.get('[data-testid="duplicate-preset-btn"]').trigger('click');
    await nextTick();
    expect(presetsWrapper.findAll('.btn-accent')).toHaveLength(1);

    // 3. StylePreviewPanel formats encoder labels in export job progress without raw enums
    useI18n().setUiLanguage('en-US');
    await taskStore.selectTask('task-1');
    const styleWrapper = mount(StylePreviewPanel);
    await flushPromises();
    appStore.exportJobs['job-enc-test'] = {
      job_id: 'job-enc-test',
      task_id: 'task-1',
      progress: 0.5,
      encoder: 'software_libx264',
      completed: false,
      output_path: null,
      error: null,
    };
    await nextTick();
    const jobEl = styleWrapper.get('[data-testid="export-job-job-enc-test"]');
    expect(jobEl.text()).toContain(useI18n().t('models.encoders.software_libx264'));
    expect(jobEl.text()).not.toContain('software_libx264');

    // 4. PipelineStepList omits trailing separator when local_asr.model_name is blank
    configStore.settings.active_asr_mode = 'local';
    configStore.settings.local_asr.model_name = '';
    const detail = await apiClient.getTaskDetail('task-1');
    detail.node_runs = [];
    taskStore.activeTaskDetail = detail;
    const pipelineWrapper = mount(PipelineStepList);
    await flushPromises();
    const asrStep = pipelineWrapper.get('[data-testid="step-card-asr"]');
    expect(asrStep.text()).toContain(useI18n().t('models.asrModes.local'));
    expect(asrStep.text()).not.toContain(`${useI18n().t('models.asrModes.local')} ·`);

    // 5. SidebarNav active history task subtitle omits opacity-75 for contrast
    await appStore.refreshHistory();
    appStore.openTask('task-1');
    const sidebarWrapper = mount(SidebarNav);
    const activeTaskItem = sidebarWrapper.get('[data-testid="history-task-task-1"]');
    expect(activeTaskItem.findAll('.opacity-75').filter((el) => el.text().includes('→'))).toHaveLength(0);
  });

  it('CostSummaryPopover renders badges and hints without sub-12px font classes', async () => {
    const wrapper = mount(CostSummaryPopover, {
      props: {
        summary: {
          stage: 'pre_run',
          steps: [
            {
              node_id: 'translate',
              node_name: 'Translate',
              price_state: { kind: 'estimated_range', min: 0.01, max: 0.02 },
              currency: 'usd',
              estimated_tokens_min: 100,
              estimated_tokens_max: 200,
              usage: null,
              actual_cost: null,
              cache_hit_rate: 0.25,
              cache_savings: null,
            },
          ],
          total_usage: {
            prompt_tokens: 0,
            completion_tokens: 0,
            cached_tokens: null,
            reasoning_tokens: null,
          },
          overall_cache_hit_rate: null,
          totals_by_currency: [
            {
              currency: 'usd',
              estimated_min: 0.01,
              estimated_max: 0.02,
              actual_spent: 0,
              cache_savings: 0,
            },
          ],
          has_unconfigured_pricing: true,
        },
        defaultExpanded: true,
      },
    });

    expect(wrapper.html()).not.toContain('text-[11px]');
    expect(wrapper.html()).not.toContain('text-[10px]');

    await wrapper.setProps({
      summary: {
        stage: 'final',
        steps: [
          {
            node_id: 'asr',
            node_name: 'Speech Recognition',
            price_state: { kind: 'local_free' },
            currency: null,
            estimated_tokens_min: null,
            estimated_tokens_max: null,
            usage: null,
            actual_cost: 0,
            cache_hit_rate: null,
            cache_savings: null,
          },
        ],
        total_usage: {
          prompt_tokens: 0,
          completion_tokens: 0,
          cached_tokens: null,
          reasoning_tokens: null,
        },
        overall_cache_hit_rate: null,
        totals_by_currency: [],
        has_unconfigured_pricing: false,
      },
    });

    expect(wrapper.find('[data-testid="cost-local-free-badge"]').exists()).toBe(true);
    expect(wrapper.html()).not.toContain('text-[11px]');
    expect(wrapper.html()).not.toContain('text-[10px]');
  });
});

describe('UX remediation Wave 2: quality warnings, filtering and IME-safe shortcuts', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    resetApiClient();
    useI18n().setUiLanguage('zh-CN');
    document.documentElement.removeAttribute('data-theme');
    document.documentElement.classList.remove('dark');
    document.documentElement.style.cssText = '';
  });

  const mountedWrappers: Array<{ unmount: () => void }> = [];

  afterEach(() => {
    while (mountedWrappers.length > 0) {
      mountedWrappers.pop()?.unmount();
    }
  });

  async function mountSeededProofread(cueCount: number) {
    const mock = createMockApiClient({ cueCount });
    setApiClient(mock);
    const taskStore = useTaskStore();
    await taskStore.selectTask('task-1');
    const doc = taskStore.activeProofreadDoc!.doc;
    const wrapper = mount(ProofreadTable, {
      props: { cues: doc.cues, taskId: 'task-1', language: doc.language },
      attachTo: document.body,
    });
    mountedWrappers.push(wrapper);
    await flushPromises();
    await nextTick();
    return { mock, wrapper, doc };
  }

  it('ux_g5_1_issue_count_and_row_markers_match_the_backend_report', async () => {
    const { mock, wrapper } = await mountSeededProofread(120);
    const report = await mock.evaluateProofreadQuality('task-1', null);
    expect(report.inverted_cues).toHaveLength(12);

    const filterBtn = wrapper.get('[data-testid="proofread-filter-issues"]');
    expect(filterBtn.attributes('data-issue-count')).toBe('12');

    const flaggedRow = wrapper.get('[data-testid="cue-row"][data-cue-id="10"]');
    expect(flaggedRow.attributes('data-issue-severity')).toBe('danger');
    expect(flaggedRow.attributes('class')).toContain('border-l-[color:var(--color-danger)]');

    await filterBtn.trigger('click');
    await nextTick();
    expect(wrapper.findAll('[data-testid="cue-row"]')).toHaveLength(12);
    expect(wrapper.findAll('[data-testid^="cue-issue-"]')).toHaveLength(12);

    await wrapper.get('[data-testid="proofread-filter-all"]').trigger('click');
    await nextTick();
    expect(wrapper.findAll('[data-testid="cue-row"]').length).toBeLessThan(80);

    wrapper.unmount();
  });

  it('ux_g2_1_cue_rows_and_inner_controls_have_no_css_transition', async () => {
    const { wrapper } = await mountSeededProofread(40);

    const row = wrapper.get('[data-testid="cue-row"]');
    expect(row.attributes('class')).not.toMatch(/transition/);

    for (const testId of ['cue-start-1', 'cue-end-1', 'cue-source-1', 'cue-target-1']) {
      const classes = wrapper.get(`[data-testid="${testId}"]`).attributes('class') ?? '';
      expect(classes, `${testId} must not animate inside virtual rows`).not.toMatch(/transition/);
    }

    const target = wrapper.get('[data-testid="cue-target-1"]');
    expect(target.attributes('class')).toContain('text-sm');

    wrapper.unmount();
  });

  it('ux_g2_1_enter_skips_ime_composition_and_ctrl_s_saves', async () => {
    const { mock, wrapper } = await mountSeededProofread(40);
    const saveSpy = vi.spyOn(mock, 'saveProofread');

    const target1 = wrapper.get('[data-testid="cue-target-1"]');
    (target1.element as HTMLTextAreaElement).focus();
    expect((document.activeElement as HTMLElement).dataset.testid).toBe('cue-target-1');

    // IME composition must never be treated as "commit and jump".
    target1.element.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'Enter', isComposing: true, bubbles: true }),
    );
    await nextTick();
    expect((document.activeElement as HTMLElement).dataset.testid).toBe('cue-target-1');

    target1.element.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    await flushPromises();
    await nextTick();
    expect((document.activeElement as HTMLElement).dataset.testid).toBe('cue-target-2');

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 's', ctrlKey: true }));
    await flushPromises();
    // Other suites keep older ProofreadTable instances mounted, so assert this task was saved.
    expect(saveSpy).toHaveBeenCalled();
    expect(saveSpy.mock.calls.some((call) => call[0] === 'task-1')).toBe(true);

    wrapper.unmount();
  });

  it('ux_g5_1_alt_arrow_jumps_from_a_clean_row_to_the_first_issue', async () => {
    const { wrapper } = await mountSeededProofread(120);

    // Starting on a cue without warnings, Alt+Down must land on the first flagged row (id 10).
    (wrapper.get('[data-testid="cue-target-1"]').element as HTMLTextAreaElement).focus();
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', altKey: true }));
    await flushPromises();
    await nextTick();
    await nextTick();
    expect((document.activeElement as HTMLElement).dataset.testid).toBe('cue-target-10');

    // Rows without warnings are skipped: the next flagged cue is 20, never 11.
    expect(wrapper.get('[data-testid="proofread-filter-issues"]').attributes('data-issue-count')).toBe(
      '12',
    );
  });
});

describe('UX remediation Wave 3: three-part error banner, engine guidance and GPU fallback notice', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    resetApiClient();
    useI18n().setUiLanguage('zh-CN');
    document.documentElement.removeAttribute('data-theme');
    document.documentElement.classList.remove('dark');
    document.documentElement.style.cssText = '';
  });

  it('ux_06_error_banner_wraps_full_text_and_offers_a_models_shortcut', async () => {
    const wrapper = mount(App);
    await flushPromises();

    const appStore = useAppStore();
    appStore.setError(new CoreClientError({ error_code: 'ffmpeg_missing', params: {} }));
    await flushPromises();

    const banner = wrapper.get('[data-testid="global-error-banner"]');
    const message = banner.get('[data-testid="global-error-message"]');
    expect(message.classes()).not.toContain('truncate');
    expect(message.classes()).toEqual(
      expect.arrayContaining(['break-words', 'leading-relaxed']),
    );
    expect(message.text().length).toBeGreaterThan(20);

    const shortcut = banner.get('[data-testid="error-goto-models-btn"]');
    await shortcut.trigger('click');
    await flushPromises();
    expect(appStore.activeView).toBe('models');
    expect(appStore.lastError).toBeNull();
    expect(wrapper.find('[data-testid="global-error-banner"]').exists()).toBe(false);

    wrapper.unmount();
  });

  it('ux_06_non_engine_errors_do_not_show_the_models_shortcut', async () => {
    const wrapper = mount(App);
    await flushPromises();

    const appStore = useAppStore();
    appStore.setError(
      new CoreClientError({ error_code: 'storage', params: { detail: 'disk full' } }),
    );
    await flushPromises();

    expect(wrapper.find('[data-testid="error-goto-models-btn"]').exists()).toBe(false);
    expect(wrapper.get('[data-testid="global-error-message"]').text()).toContain('disk full');

    wrapper.unmount();
  });

  it('ux_g4_1_error_banner_never_echoes_credentials_from_error_params', async () => {
    const wrapper = mount(App);
    await flushPromises();

    const appStore = useAppStore();
    appStore.setError(
      new CoreClientError({
        error_code: 'storage',
        params: {
          detail: 'disk full',
          api_key: 'sk-live-super-secret',
          authorization: 'Bearer abc.def.ghi',
        },
      }),
    );
    await flushPromises();

    const text = wrapper.get('[data-testid="global-error-message"]').text();
    expect(text).toContain('disk full');
    expect(text).not.toContain('sk-live-super-secret');
    expect(text).not.toContain('abc.def.ghi');

    wrapper.unmount();
  });

  it('ux_g4_1_redacts_secrets_from_plain_errors_payload_details_and_urls', async () => {
    const wrapper = mount(App);
    await flushPromises();

    const appStore = useAppStore();

    // 1) Plain JS Error (never passed through the Rust sanitizer).
    appStore.setError(
      new Error(
        'upstream rejected: Bearer sk-live-9f8e7d6c5b4a gsk_ABCDEFGH12345678 AIzaSyA1234567890abcdef',
      ),
    );
    await flushPromises();
    let text = wrapper.get('[data-testid="global-error-message"]').text();
    for (const secret of ['sk-live-9f8e7d6c5b4a', 'gsk_ABCDEFGH12345678', 'AIzaSyA1234567890abcdef']) {
      expect(text, `${secret} leaked from a plain Error`).not.toContain(secret);
    }
    expect(text).toContain('***');

    // 2) CoreClientError detail containing a key + URL credentials.
    appStore.setError(
      new CoreClientError({
        error_code: 'storage',
        params: {
          detail:
            'upload failed for api_key=sk-proj-abcdef123456 at https://alice:s3cret@example.com/x',
        },
      }),
    );
    await flushPromises();
    text = wrapper.get('[data-testid="global-error-message"]').text();
    expect(text).not.toContain('sk-proj-abcdef123456');
    expect(text).not.toContain('alice:s3cret');
    expect(text).toContain('***');

    // 3) Structured non-Error object must not render as [object Object].
    appStore.setError({ message: 'boom', token: 'sk-abc123456789' });
    await flushPromises();
    text = wrapper.get('[data-testid="global-error-message"]').text();
    expect(text).not.toContain('[object Object]');
    expect(text).not.toContain('sk-abc123456789');

    wrapper.unmount();
  });

  it('ux_07_gpu_fallback_raises_one_non_blocking_warning_toast', async () => {
    const wrapper = mount(App);
    await flushPromises();

    const appStore = useAppStore();
    appStore.notifyGpuFallback('task-1', 'asr');
    appStore.notifyGpuFallback('task-1', 'asr'); // duplicate events must stay deduped
    await flushPromises();

    const notice = wrapper.get('[data-testid="global-notice"]');
    expect(notice.text()).toContain('CPU');

    appStore.dismissNotice();
    await flushPromises();
    expect(wrapper.find('[data-testid="global-notice"]').exists()).toBe(false);

    wrapper.unmount();
  });

  it('ux_05_engines_view_shows_archive_guidance_and_permission_fix_command', async () => {
    const mock = createMockApiClient();
    setApiClient(mock);
    const importSpy = vi
      .spyOn(mock, 'importLocalAsset')
      .mockRejectedValue(new Error('EACCES: permission denied, open /opt/whisper-cli'));
    const configStore = useConfigStore();
    await configStore.loadAll();

    const wrapper = mount(ModelsEnginesView);
    await flushPromises();
    await wrapper.get('[data-testid="models-tab-engines"]').trigger('click');
    await flushPromises();

    // The import dialog owns the archive guidance, mirroring the native picker flow.
    await wrapper.get('[data-testid="import-ffmpeg-btn"]').trigger('click');
    await nextTick();

    const guide = wrapper.get('[data-testid="engine-archive-guide"]');
    expect(guide.text()).toContain('.zip');
    expect(guide.text()).toContain('.bin');
    expect(guide.text(), 'plain-text hint must not render markdown backticks').not.toContain('`');

    // Simulate a Linux runtime: jsdom reports the host OS (win32) by default.
    vi.stubGlobal('navigator', {
      userAgent: 'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 Chrome/120 Safari/537.36',
      platform: 'Linux x86_64',
      clipboard: { writeText: vi.fn().mockResolvedValue(undefined) },
    });
    await wrapper.get('[data-testid="engine-import-path"]').setValue('/opt/whisper-cli');

    await wrapper.get('[data-testid="engine-import-confirm"]').trigger('click');
    await flushPromises();

    expect(importSpy).toHaveBeenCalled();
    const fix = wrapper.get('[data-testid="permission-fix-command"]');
    expect(fix.text()).toContain('chmod +x');
    expect(fix.text()).toContain('/opt/whisper-cli');
    expect(wrapper.find('[data-testid="permission-fix-copy-btn"]').exists()).toBe(true);

    await wrapper.get('[data-testid="permission-fix-copy-btn"]').trigger('click');
    await flushPromises();
    expect(
      (navigator as unknown as { clipboard: { writeText: ReturnType<typeof vi.fn> } }).clipboard
        .writeText,
    ).toHaveBeenCalledWith("chmod +x '/opt/whisper-cli'");

    vi.unstubAllGlobals();
    wrapper.unmount();
  });
});

describe('Review P0: batch probe error propagation in NewTaskView', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    resetApiClient();
    useI18n().setUiLanguage('zh-CN');
    document.documentElement.removeAttribute('data-theme');
    document.documentElement.classList.remove('dark');
    document.documentElement.style.cssText = '';
  });

  function registerDropHandler(): (event: { payload: unknown }) => void {
    let handler: ((event: { payload: unknown }) => void) | null = null;
    webviewMockState.onDragDropEvent.mockReset();
    webviewMockState.onDragDropEvent.mockImplementationOnce(async (cb) => {
      handler = cb;
      return () => {};
    });
    return (event) => {
      if (!handler) {
        throw new Error('drag-drop handler was not registered');
      }
      handler(event);
    };
  }

  it('surfaces the original ffmpeg_missing error and keeps the models shortcut for a single file', async () => {
    const mock = createMockApiClient();
    const baseProbe = mock.probeFiles.bind(mock);
    vi.spyOn(mock, 'probeFiles').mockImplementation(async (paths) => {
      if (paths.some((p) => p.includes('bad'))) {
        throw new CoreClientError({ error_code: 'ffmpeg_missing', params: {} });
      }
      return baseProbe(paths);
    });
    setApiClient(mock);

    const win = window as unknown as Record<string, unknown>;
    win.__TAURI_INTERNALS__ = {};
    try {
      const drop = registerDropHandler();
      const wrapper = mount(App);
      await flushPromises();

      drop({ payload: { type: 'drop', paths: ['/media/bad.mp4'], position: { x: 0, y: 0 } } });
    await flushPromises();

      const banner = wrapper.get('[data-testid="global-error-banner"]');
      const text = banner.text();
      expect(text).toContain('FFmpeg');
      expect(text).not.toContain('[object Object]');
      expect(banner.find('[data-testid="error-goto-models-btn"]').exists()).toBe(true);
      expect(wrapper.findAll('[data-testid^="selected-file-"]')).toHaveLength(0);

      wrapper.unmount();
    } finally {
      delete win.__TAURI_INTERNALS__;
    }
  });

  it('keeps valid files and names only the skipped one on partial failure', async () => {
    const mock = createMockApiClient();
    const baseProbe = mock.probeFiles.bind(mock);
    vi.spyOn(mock, 'probeFiles').mockImplementation(async (paths) => {
      if (paths.length > 1 && paths.some((p) => p.includes('bad'))) {
        throw new CoreClientError({ error_code: 'no_audio_track', params: {} });
      }
      if (paths.length === 1 && paths[0].includes('bad')) {
        throw new CoreClientError({ error_code: 'no_audio_track', params: {} });
      }
      return baseProbe(paths);
    });
    setApiClient(mock);

    const win = window as unknown as Record<string, unknown>;
    win.__TAURI_INTERNALS__ = {};
    try {
      const drop = registerDropHandler();
      const wrapper = mount(App);
      await flushPromises();

      drop({
        payload: {
          type: 'drop',
          paths: ['/media/ok-1.mp4', '/media/bad.mp4', '/media/ok-2.mp4'],
          position: { x: 0, y: 0 },
        },
      });
      await flushPromises();

      expect(wrapper.findAll('[data-testid^="selected-file-"]')).toHaveLength(2);
      const text = wrapper.get('[data-testid="global-error-banner"]').text();
      expect(text).toContain('bad.mp4');
      expect(text).not.toContain('[object Object]');
      // Partial failures only name the skipped file, never the accepted ones.
      expect(text).not.toContain('ok-1.mp4');

      wrapper.unmount();
    } finally {
      delete win.__TAURI_INTERNALS__;
    }
  });
});

describe('Review P1: ProofreadTable shortcuts survive an empty filter result', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    resetApiClient();
    useI18n().setUiLanguage('zh-CN');
    document.documentElement.removeAttribute('data-theme');
    document.documentElement.classList.remove('dark');
    document.documentElement.style.cssText = '';
  });

  it('keeps Cmd/Ctrl+F and Cmd/Ctrl+S working when the virtual table is unmounted', async () => {
    const mock = createMockApiClient({ cueCount: 40 });
    const saveSpy = vi.spyOn(mock, 'saveProofread');
    setApiClient(mock);
    const taskStore = useTaskStore();
    await taskStore.selectTask('task-1');

    const wrapper = mount(ProofreadTable, {
      props: {
        cues: taskStore.activeProofreadDoc!.doc.cues,
        taskId: 'task-1',
        language: 'zh-CN',
      },
      attachTo: document.body,
    });
    await flushPromises();

    await wrapper.get('[data-testid="proofread-search"]').setValue('no-such-subtitle-text');
    await nextTick();
    expect(wrapper.findAll('[data-testid="cue-row"]')).toHaveLength(0);
    expect(wrapper.find('[data-testid="proofread-filter-empty"]').exists()).toBe(true);

    (document.activeElement as HTMLElement | null)?.blur?.();
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'f', ctrlKey: true }));
    await nextTick();
    expect((document.activeElement as HTMLElement).dataset.testid).toBe('proofread-search');

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 's', ctrlKey: true }));
    await flushPromises();
    expect(saveSpy).toHaveBeenCalled();
    expect(saveSpy.mock.calls.some((call) => call[0] === 'task-1')).toBe(true);

    wrapper.unmount();
  });

  it('does not treat Ctrl+Enter as "commit and jump"', async () => {
    const mock = createMockApiClient({ cueCount: 10 });
    setApiClient(mock);
    const taskStore = useTaskStore();
    await taskStore.selectTask('task-1');

    const wrapper = mount(ProofreadTable, {
      props: { cues: taskStore.activeProofreadDoc!.doc.cues, taskId: 'task-1' },
      attachTo: document.body,
    });
    await flushPromises();

    const target1 = wrapper.get('[data-testid="cue-target-1"]');
    (target1.element as HTMLTextAreaElement).focus();
    target1.element.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'Enter', ctrlKey: true, bubbles: true }),
    );
    await nextTick();

    expect((document.activeElement as HTMLElement).dataset.testid).toBe('cue-target-1');

    wrapper.unmount();
  });
});

describe('Layout v2 code review regressions (dock scroll, meter tooltips, stale savings, presets)', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    resetApiClient();
    useI18n().setUiLanguage('zh-CN');
    document.documentElement.removeAttribute('data-theme');
    document.documentElement.classList.remove('dark');
    document.documentElement.style.cssText = '';
    window.localStorage.clear();
  });

  afterEach(() => {
    window.localStorage.clear();
  });

  function setInnerWidth(width: number): void {
    Object.defineProperty(window, 'innerWidth', { value: width, configurable: true });
  }

  it('dock_scroll_body_is_scrollable_and_width_is_viewport_clamped_and_reset_on_double_click', async () => {
    setInnerWidth(1024);
    // Requested 900px must be clamped to floor(1024 * 0.42) = 430px.
    window.localStorage.setItem('dock-test-width', '900');

    const wrapper = mount(ResizableRightDock, {
      props: {
        storageKey: 'dock-test-width',
        open: true,
        defaultWidth: 390,
        minWidth: 300,
        maxWidth: 580,
      },
      slots: { default: '<div data-testid="dock-body-content">body</div>' },
    });
    await nextTick();

    // P0-1: `.thin-scroll` alone only styles the scrollbar, it must also scroll.
    const body = wrapper.get('[data-testid="dock-scroll-body"]');
    expect(body.classes()).toContain('overflow-y-auto');
    expect(body.classes()).toContain('min-h-0');
    expect(wrapper.find('[data-testid="dock-body-content"]').exists()).toBe(true);

    expect(wrapper.get('aside').attributes('style')).toContain('width: 430px');

    await wrapper.get('.dock-resizer').trigger('dblclick');
    await flushPromises();
    expect(wrapper.get('aside').attributes('style')).toContain('width: 390px');
    expect(wrapper.emitted('reset-width')?.at(-1)).toEqual([390]);
    expect(window.localStorage.getItem('dock-test-width')).toBe('390');
    wrapper.unmount();

    // A wide viewport stops at maxWidth (580), never at 900.
    setInnerWidth(1920);
    window.localStorage.setItem('dock-test-width', '900');
    const wide = mount(ResizableRightDock, {
      props: {
        storageKey: 'dock-test-width',
        open: true,
        defaultWidth: 390,
        minWidth: 300,
        maxWidth: 580,
      },
      slots: { default: '<div />' },
    });
    await nextTick();
    expect(wide.get('aside').attributes('style')).toContain('width: 580px');
    wide.unmount();

    // Closing the dock removes both the panel and the drag handle.
    const closed = mount(ResizableRightDock, {
      props: { storageKey: 'dock-test-width', open: false },
      slots: { default: '<div />' },
    });
    await nextTick();
    expect(closed.find('aside').exists()).toBe(false);
    expect(closed.find('.dock-resizer').exists()).toBe(false);
    closed.unmount();
  });

  it('context_meter_segments_partition_the_total_and_tooltips_match_the_legend', async () => {
    const configStore = useConfigStore();
    const taskStore = useTaskStore();
    await configStore.loadAll();
    await taskStore.selectTask('task-1');

    const wrapper = mount(PipelineStepList);
    await flushPromises();

    // Deterministic usage: 1000 prompt (400 cached) + 500 completion (200 reasoning).
    const detail = taskStore.activeTaskDetail!;
    detail.task.cost_summary = {
      stage: 'pre_run',
      steps: [],
      total_usage: {
        prompt_tokens: 1000,
        completion_tokens: 500,
        cached_tokens: 400,
        reasoning_tokens: 200,
      },
      overall_cache_hit_rate: 0.4,
      totals_by_currency: [],
      has_unconfigured_pricing: false,
    };
    await nextTick();

    const expected: Record<string, number> = {
      input: 600,
      cache: 400,
      output: 300,
      thinking: 200,
    };
    const total = 1500;

    let widthSum = 0;
    for (const [key, value] of Object.entries(expected)) {
      const seg = wrapper.get(`[data-testid="meter-seg-${key}"]`);
      const widthPct = Number.parseFloat(
        ((seg.element as HTMLElement).style.width || '0').replace('%', ''),
      );
      expect(Number.isFinite(widthPct)).toBe(true);
      expect(widthPct).toBeCloseTo((value / total) * 100, 2);
      widthSum += widthPct;

      const legendText = wrapper.get(`[data-testid="meter-legend-pct-${key}"]`).text();
      const legendPct = legendText.match(/([\d.]+)%/)?.[1];
      const tooltip = seg.attributes('title') ?? '';
      const tooltipPct = tooltip.match(/\(([\d.]+)%\)/)?.[1];
      // P1-1: the tooltip must not multiply the already-percentage value by 100 again.
      expect(legendPct, `legend for ${key}`).toBeTruthy();
      expect(tooltipPct, `tooltip for ${key} (${tooltip})`).toBe(legendPct);
    }
    expect(widthSum).toBeCloseTo(100, 1);
    expect(wrapper.get('[data-testid="meter-seg-input"]').attributes('title')).not.toContain(
      '(4000%)',
    );
    wrapper.unmount();
  });

  it('new_task_disabled_node_savings_are_cleared_when_files_or_preset_change', async () => {
    const configStore = useConfigStore();
    await configStore.loadAll();
    // `loadAll` applies the persisted UI language, so pin zh-CN again for stable assertions.
    useI18n().setUiLanguage('zh-CN');

    const wrapper = mount(NewTaskView);
    await flushPromises();

    const fileInput = wrapper.get('[data-testid="media-file-input"]');
    Object.defineProperty(fileInput.element, 'files', {
      value: [
        new File(['a'], 'stale_a.mp4', { type: 'video/mp4' }),
        new File(['b'], 'stale_b.mp4', { type: 'video/mp4' }),
      ],
      configurable: true,
    });
    await fileInput.trigger('change');
    await flushPromises();

    expect(wrapper.find('[data-testid="toggle-node-translate"]').exists()).toBe(true);
    await wrapper.get('[data-testid="toggle-node-translate"]').setValue(false);
    await flushPromises();

    expect(wrapper.text()).toContain('已跳过');

    // P1-4: dropping one file invalidates the remembered "would have cost" figure, so the
    // closed node must stop advertising a saving computed from the old file list.
    await wrapper.get('[data-testid="remove-selected-file-0"]').trigger('click');
    await flushPromises();
    expect(wrapper.text()).not.toContain('已跳过');

    await wrapper.get('[data-testid="toggle-node-translate"]').setValue(true);
    await flushPromises();
    await wrapper.get('[data-testid="toggle-node-translate"]').setValue(false);
    await flushPromises();
    expect(wrapper.text()).toContain('已跳过');

    // Switching the workflow template invalidates it as well.
    await wrapper.get('[data-testid="workflow-preset-select"]').setValue('preset-fast');
    await flushPromises();
    expect(wrapper.text()).not.toContain('已跳过');
    wrapper.unmount();
  });

  it('presets_view_keeps_a_single_duplicate_testid_and_the_fixed_stage_guidance_links_to_models', async () => {
    const configStore = useConfigStore();
    const appStore = useAppStore();
    await configStore.loadAll();

    const wrapper = mount(WorkflowPresetsView);
    await flushPromises();

    await wrapper.get('[data-testid="preset-item-preset-default"]').trigger('click');
    await flushPromises();

    // Selecting a built-in LLM node mounts the dock form next to the basic-info card.
    const smartSplitRow = wrapper.get('[data-testid="preset-node-smart_split"]');
    await smartSplitRow.find('button').trigger('click');
    await flushPromises();

    expect(wrapper.find('[data-testid="dock-duplicate-preset-btn"]').exists()).toBe(true);
    expect(wrapper.findAll('[data-testid="duplicate-preset-btn"]')).toHaveLength(1);

    // P1-3: the fixed-stage guidance is an actionable button, not a decorative paragraph.
    // The ASR node now owns an override form, so `extract_audio` is the remaining fixed stage.
    const extractRow = wrapper.get('[data-testid="preset-node-extract_audio"]');
    await extractRow.find('button').trigger('click');
    await flushPromises();

    const guidance = wrapper.get('[data-testid="preset-fixed-stage-guidance"]');
    const goModels = guidance.get('[data-testid="preset-goto-models-btn"]');
    expect(goModels.element.tagName).toBe('BUTTON');
    await goModels.trigger('click');
    await flushPromises();
    expect(appStore.activeView).toBe('models');
    wrapper.unmount();
  });

  it('llm_providers_tab_falls_back_to_the_first_remaining_model_when_the_default_is_deleted', async () => {
    const configStore = useConfigStore();
    await configStore.loadAll();

    const wrapper = mount(LlmConfigModule);
    await flushPromises();

    const defaultSelect = wrapper.get('[data-testid="llm-default-model-select"]');
    expect((defaultSelect.element as HTMLSelectElement).value).toBe('gpt-4o-mini');

    // P1-5: deleting the current default must not leave a dangling model id behind.
    await wrapper.get('[data-testid="remove-llm-model-0"]').trigger('click');
    await flushPromises();

    expect((defaultSelect.element as HTMLSelectElement).value).toBe('gpt-4o');

    await wrapper.get('[data-testid="remove-llm-model-0"]').trigger('click');
    await flushPromises();
    expect((defaultSelect.element as HTMLSelectElement).value).toBe('');
    wrapper.unmount();
  });
});

describe('Readiness review fixes: asset state, model switching and primary-button styling', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    resetApiClient();
    useI18n().setUiLanguage('zh-CN');
    document.documentElement.removeAttribute('data-theme');
    document.documentElement.classList.remove('dark');
    document.documentElement.style.cssText = '';
  });

  it('AsrConfigModule renders the three cards, the fallback tag and the ja route row', async () => {
    setApiClient(createMockApiClient());
    const configStore = useConfigStore();
    await configStore.loadAll();

    const wrapper = mount(AsrConfigModule, { props: { host: 'workbench' } });
    await flushPromises();

    expect(wrapper.find('[data-testid="asr-readiness-pill"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="asr-card-engine"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="asr-card-models"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="asr-card-routing"]').exists()).toBe(true);

    // The pool is rendered as single-layer rows with their binding badges.
    expect(wrapper.find('[data-testid="configured-model-row-mock-medium"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="configured-model-row-mock-kotoba"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="model-fallback-tag"]').text()).toContain(
      useI18n().t('asr.models.fallbackTag'),
    );
    expect(wrapper.find('[data-testid="asr-rule-row-ja"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="asr-autfo-pre-detect"]').exists()).toBe(false);
    expect(wrapper.find('[data-testid="asr-auto-pre-detect-switch"]').exists()).toBe(true);

    // The module itself never competes for the single accent budget (the header owns it).
    expect(wrapper.findAll('.btn-accent')).toHaveLength(0);
    wrapper.unmount();
  });

  it('AsrConfigModule opens all five migration modals with dialog semantics', async () => {
    setApiClient(createMockApiClient());
    const configStore = useConfigStore();
    await configStore.loadAll();

    const wrapper = mount(AsrConfigModule, { props: { host: 'workbench' } });
    await flushPromises();

    for (const [button, modal] of [
      ['open-download-models-btn', 'download-whisper-models-modal'],
      ['open-import-model-btn', 'import-local-model-modal'],
      ['open-add-cloud-asr-btn', 'cloud-asr-editor-modal'],
    ] as const) {
      await wrapper.get(`[data-testid="${button}"]`).trigger('click');
      await flushPromises();
      const dialog = wrapper.get(`[data-testid="${modal}"]`);
      expect(dialog.attributes('role')).toBe('dialog');
      expect(dialog.attributes('aria-modal')).toBe('true');
      expect(dialog.attributes('aria-labelledby')).toBeTruthy();
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
      await flushPromises();
      expect(wrapper.find(`[data-testid="${modal}"]`).exists()).toBe(false);
    }

    // Storage + delete modals come from the directory and row actions.
    await wrapper.get('[data-testid="change-cli-dir-btn"]').trigger('click');
    await flushPromises();
    expect(wrapper.get('[data-testid="storage-dir-modal"]').attributes('role')).toBe('dialog');
    await wrapper.get('[data-testid="storage-dir-cancel-btn"]').trigger('click');
    await flushPromises();

    await wrapper.get('[data-testid="delete-model-mock-kotoba"]').trigger('click');
    await flushPromises();
    const deleteModal = wrapper.get('[data-testid="delete-configured-model-modal"]');
    expect(deleteModal.attributes('role')).toBe('dialog');
    expect(wrapper.get('[data-testid="delete-model-bindings"]').text()).toContain('ja');
    await wrapper.get('[data-testid="delete-model-cancel-btn"]').trigger('click');
    await flushPromises();
    wrapper.unmount();
  });

  it('AsrConfigModule writes the fallback, route and auto-probe settings', async () => {
    const base = createMockApiClient();
    const saveSpy = vi.spyOn(base, 'saveSettings');
    setApiClient(base);
    const configStore = useConfigStore();
    await configStore.loadAll();

    const wrapper = mount(AsrConfigModule, { props: { host: 'workbench' } });
    await flushPromises();

    await wrapper.get('[data-testid="asr-fallback-select"]').setValue('local:mock-kotoba');
    await flushPromises();
    expect(saveSpy.mock.calls.at(-1)?.[0]?.asr_fallback_model_ref).toBe('local:mock-kotoba');

    // Toggling the Japanese rule off keeps the row but disables it.
    await wrapper.get('[data-testid="rule-enabled-ja"]').setValue(false);
    await flushPromises();
    expect(saveSpy.mock.calls.at(-1)?.[0]?.asr_language_routes?.ja?.enabled).toBe(false);

    await wrapper.get('[data-testid="rule-model-select-ja"]').setValue('local:mock-base');
    await flushPromises();
    expect(saveSpy.mock.calls.at(-1)?.[0]?.asr_language_routes?.ja?.model_ref).toBe(
      'local:mock-base',
    );

    await wrapper.get('[data-testid="asr-auto-pre-detect-switch"]').setValue(false);
    await flushPromises();
    expect(saveSpy.mock.calls.at(-1)?.[0]?.asr_auto_pre_detect).toBe(false);
    wrapper.unmount();
  });

  it('AsrConfigModule hides download CTA when ready, disables 3-point switch without probe, and omits lock-language UI', async () => {
    const base = createMockApiClient();
    setApiClient({
      ...base,
      getEngineStatus: async () => {
        const status = await base.getEngineStatus();
        return {
          ...status,
          whisper_bin_available: true,
          whisper_cli_version: '1.7.4',
          dedicated_probe_available: false,
          dedicated_probe_path: null,
        };
      },
      getSettings: async () => {
        const loaded = await base.getSettings();
        return {
          ...loaded,
          configured_local_models: [
            {
              id: 'turbo-1',
              display_name: 'large-v3-turbo',
              file_name: 'ggml-large-v3-turbo-q5_0.bin',
              path: '/mock/models/ggml-large-v3-turbo-q5_0.bin',
              size_bytes: 573_000_000,
              source: 'imported',
              quantization: 'GGML (ftype 2008)',
              arch: 'multilingual',
              official_tier: 'large-v3-turbo',
            },
          ],
          asr_fallback_model_ref: 'local:turbo-1',
        };
      },
    });
    const configStore = useConfigStore();
    await configStore.loadAll();

    const wrapper = mount(AsrConfigModule, { props: { host: 'workbench' } });
    await flushPromises();

    // Header owns the single ready badge; download button is tucked away inside details.
    expect(wrapper.find('[data-testid="whisper-cli-ready-badge"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="download-whisper-cli-btn"]').exists()).toBe(false);
    expect(wrapper.find('[data-testid="whisper-cli-version"]').text()).toBe('v1.7.4');

    // Duplicate name and raw ftype are normalized.
    expect(wrapper.get('[data-testid="configured-model-row-turbo-1"]').text()).toContain('Q5_0');
    expect(wrapper.get('[data-testid="asr-fallback-select"]').text()).not.toContain(
      'large-v3-turbo · large-v3-turbo',
    );
    expect(wrapper.get('[data-testid="asr-fallback-status-badge"]').text()).toContain(
      useI18n().t('asr.routing.configuredBadge'),
    );

    // Without any probe model installed, the 3-point switch is disabled even when CLI is ready.
    expect(
      (wrapper.get('[data-testid="asr-auto-pre-detect-switch"]').element as HTMLInputElement)
        .disabled,
    ).toBe(true);

    // Lock-language checkbox and help button are removed.
    expect(wrapper.find('[data-testid="toggle-lock-lang-help-btn"]').exists()).toBe(false);
    expect(wrapper.find('[data-testid^="rule-lock-"]').exists()).toBe(false);
    wrapper.unmount();
  });

  it('shows background model download banner, button badge, and clears cleanly on cancel', async () => {
    setActivePinia(createPinia());
    const base = createMockApiClient();
    setApiClient({
      ...base,
      cancelAssetDownload: async () => true,
    });
    const configStore = useConfigStore();
    await configStore.loadAll();

    configStore.activeDownloads = {
      'ggml-small-q5_1': {
        assetId: 'ggml-small-q5_1',
        phase: 'downloading',
        downloadedBytes: 95_000_000,
        totalBytes: 190_085_487,
        error: null,
      },
    };

    const wrapper = mount(AsrConfigModule, { props: { host: 'workbench' } });
    await flushPromises();

    expect(wrapper.findAll('.btn-accent')).toHaveLength(0);
    expect(wrapper.get('[data-testid="open-download-models-badge"]').text()).toBe('1');
    const banner = wrapper.get('[data-testid="asr-background-downloads-banner"]');
    expect(banner.text()).toContain('50%');

    await wrapper.get('[data-testid="asr-bg-cancel-ggml-small-q5_1"]').trigger('click');
    await flushPromises();

    expect(wrapper.find('[data-testid="asr-background-downloads-banner"]').exists()).toBe(false);
    expect(wrapper.find('[data-testid="open-download-models-badge"]').exists()).toBe(false);
    wrapper.unmount();
  });

  it('shows header download pill in ModelsEnginesView and switches to ASR tab on click', async () => {
    setActivePinia(createPinia());
    setApiClient(createMockApiClient());
    const configStore = useConfigStore();
    const appStore = useAppStore();
    await configStore.loadAll();
    appStore.activeModelsTab = 'engines';

    configStore.activeDownloads = {
      'ggml-small-q5_1': {
        assetId: 'ggml-small-q5_1',
        phase: 'downloading',
        downloadedBytes: 40_000_000,
        totalBytes: 100_000_000,
        error: null,
      },
    };

    const wrapper = mount(ModelsEnginesView);
    await flushPromises();

    const pill = wrapper.get('[data-testid="models-header-download-pill"]');
    expect(pill.text()).toContain('40%');

    await pill.trigger('click');
    await flushPromises();
    expect(appStore.activeModelsTab).toBe('asr');
    wrapper.unmount();
  });

  it('DownloadWhisperModelsModal renders hardware list, functional tabs, flat Turbo, and no official wording', async () => {
    setApiClient(createMockApiClient());
    const configStore = useConfigStore();
    await configStore.loadAll();

    const wrapper = mount(AsrConfigModule, { props: { host: 'workbench' } });
    await flushPromises();
    await wrapper.get('[data-testid="open-download-models-btn"]').trigger('click');
    await flushPromises();

    const modal = wrapper.get('[data-testid="download-whisper-models-modal"]');
    expect(modal.text()).not.toMatch(/官方|official/i);
    expect(modal.find('[data-testid="download-models-archive"]').exists()).toBe(false);
    expect(modal.find('[data-testid="large-v3-inline-quant"]').exists()).toBe(true);
    expect(modal.find('[data-testid="download-models-row-ggml-large-v3-turbo-q8_0"]').exists()).toBe(
      true,
    );
    expect(modal.get('[data-testid="download-models-hardware-strip"]').text()).toContain(
      'Apple M2 Pro',
    );

    // Switch to language-specific tab and inspect Japanese specialist first.
    await modal.get('[data-testid="download-tab-language"]').trigger('click');
    await flushPromises();
    await modal.get('[data-testid="lang-rec-chip-ja"]').trigger('click');
    await flushPromises();
    expect(modal.find('[data-testid="lang-rec-row-ggml-kotoba-whisper-v2.0-q5_0"]').exists()).toBe(
      true,
    );
    // Simulate a failed download on the language-specific tab: progress bar must NOT persist.
    configStore.activeDownloads['ggml-kotoba-whisper-v2.0-q5_0'] = {
      assetId: 'ggml-kotoba-whisper-v2.0-q5_0',
      phase: 'failed',
      downloadedBytes: 0,
      totalBytes: 537_819_875,
      error: 'download_integrity_failed',
    };
    await flushPromises();
    expect(modal.find('[data-testid="download-models-progress-ggml-kotoba-whisper-v2.0-q5_0"]').exists()).toBe(false);
    expect(modal.find('[data-testid="download-models-retry-ggml-kotoba-whisper-v2.0-q5_0"]').exists()).toBe(true);
    expect(modal.find('[data-testid="download-models-error-ggml-kotoba-whisper-v2.0-q5_0"]').exists()).toBe(true);

    // Closing the modal clears failed entries so reopening starts clean.
    await modal.get('[data-testid="download-models-close"]').trigger('click');
    await flushPromises();
    expect(configStore.activeDownloads['ggml-kotoba-whisper-v2.0-q5_0']).toBeUndefined();
    wrapper.unmount();
  });

  it('StorageDirModal locks target when opened from model download and SettingsView exposes network test', async () => {
    setApiClient(createMockApiClient());
    const configStore = useConfigStore();
    await configStore.loadAll();

    const asr = mount(AsrConfigModule, { props: { host: 'workbench' } });
    await flushPromises();
    await asr.get('[data-testid="change-cli-dir-btn"]').trigger('click');
    await flushPromises();
    expect(asr.find('[data-testid="storage-dir-target-switch"]').exists()).toBe(false);
    expect(asr.get('[data-testid="storage-dir-modal"]').text()).toContain(
      useI18n().t('asr.modal.storage.titleCli'),
    );
    asr.unmount();

    const settings = mount(SettingsView);
    await flushPromises();
    expect(settings.find('[data-testid="settings-network-section"]').exists()).toBe(true);
    expect(settings.findAll('.btn-accent')).toHaveLength(1);
    await settings.get('[data-testid="settings-test-network-btn"]').trigger('click');
    await flushPromises();
    expect(settings.get('[data-testid="settings-network-test-results"]').text()).toContain(
      'Hugging Face',
    );
    settings.unmount();
  });

  it('AsrConfigModule keeps local options disabled and cloud usable when whisper-cli is missing', async () => {
    const base = createMockApiClient();
    setApiClient({
      ...base,
      getEngineStatus: async () => {
        const status = await base.getEngineStatus();
        return { ...status, whisper_bin_available: false, whisper_bin_path: null };
      },
    });
    const configStore = useConfigStore();
    await configStore.loadAll();

    const wrapper = mount(AsrConfigModule, { props: { host: 'workbench' } });
    await flushPromises();

    // Card one stays neutral: a muted "not installed" chip, no amber/rose global banner.
    expect(wrapper.find('[data-testid="whisper-cli-missing-badge"]').exists()).toBe(true);
    expect(wrapper.html()).not.toContain('bg-amber-500/15 border-amber-500/25');

    // Every local option is disabled, the cloud group stays selectable.
    const options = wrapper.get('[data-testid="asr-fallback-select"]').findAll('option');
    const localOption = options.find((option) => option.attributes('value') === 'local:mock-medium');
    const cloudOption = options.find(
      (option) => option.attributes('value') === 'cloud:groq-whisper',
    );
    expect(localOption?.attributes('disabled')).toBeDefined();
    expect(cloudOption?.attributes('disabled')).toBeUndefined();

    // The probe switch is disabled together with the engine.
    expect(
      (wrapper.get('[data-testid="asr-auto-pre-detect-switch"]').element as HTMLButtonElement)
        .disabled,
    ).toBe(true);
    wrapper.unmount();
  });

  it('the storage modal is the single accent owner while it is open', async () => {
    setApiClient(createMockApiClient());
    const configStore = useConfigStore();
    await configStore.loadAll();

    const wrapper = mount(AsrConfigModule, { props: { host: 'workbench' } });
    await flushPromises();
    await wrapper.get('[data-testid="change-cli-dir-btn"]').trigger('click');
    await flushPromises();

    const apply = wrapper.get('[data-testid="storage-dir-apply-btn"]');
    expect(apply.classes()).toContain('btn-accent');
    expect(apply.classes()).not.toContain('border-hairline');
    expect(wrapper.findAll('.btn-accent')).toHaveLength(1);
    wrapper.unmount();
  });

  it('NewTaskView surfaces the node-level ASR override lane in the pipeline preview', async () => {
    setApiClient(createMockApiClient());
    const configStore = useConfigStore();
    await configStore.loadAll();
    configStore.settings.llm_skip_mode = true;
    configStore.workflowPresets = configStore.workflowPresets.map((preset) => {
      if (preset.id !== 'preset-default') {
        return preset;
      }
      return {
        ...preset,
        nodes: preset.nodes.map((node) =>
          node.kind === 'asr'
            ? {
                ...node,
                asr_config: {
                  mode_override: 'cloud' as const,
                  cloud_provider_id_override: 'groq-whisper',
                  local_model_override: null,
                },
              }
            : node,
        ),
      };
    });

    const wrapper = mount(NewTaskView);
    await flushPromises();

    const fileInput = wrapper.get('[data-testid="media-file-input"]');
    Object.defineProperty(fileInput.element, 'files', {
      value: [new File(['sample'], 'override_demo.mp4', { type: 'video/mp4' })],
      configurable: true,
    });
    await fileInput.trigger('change');
    await flushPromises();

    const preview = wrapper.get('[data-testid="preview-node-asr"]');
    expect(preview.text()).toContain(useI18n().t('newTask.asrRouteNodeOverride'));
    expect(preview.text()).toContain(configStore.asrProviders[0].name);
    wrapper.unmount();
  });

  it('NodeParamsForm exposes the ASR override controls for an asr node', async () => {
    setApiClient(createMockApiClient());
    const configStore = useConfigStore();
    await configStore.loadAll();

    // The parent owns the node object in production, so the test must pass a reactive one too.
    const asrNode = reactive(
      cloneData(configStore.workflowPresets[0].nodes.find((n) => n.kind === 'asr')!),
    );
    const wrapper = mount(NodeParamsForm, { props: { node: asrNode } });
    await flushPromises();

    const select = wrapper.get('[data-testid="asr-override-select"]');
    expect((select.element as HTMLSelectElement).value).toBe('global');
    expect(wrapper.find('[data-testid="asr-override-provider-row"]').exists()).toBe(false);

    await select.setValue('cloud');
    await flushPromises();
    expect(wrapper.find('[data-testid="asr-override-provider"]').exists()).toBe(true);
    // LLM-only fields must not appear on an ASR node.
    expect(wrapper.find('[data-testid="node-prompt-asr"]').exists()).toBe(false);
    wrapper.unmount();
  });
});

describe('Motion system Task 3: shell, sidebar, and new-task micro-interactions', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    resetApiClient();
    useI18n().setUiLanguage('zh-CN');
    document.documentElement.removeAttribute('data-theme');
    document.documentElement.classList.remove('dark');
    document.documentElement.style.cssText = '';
  });

  it('sidebar keeps config above history after a batch collapse and pulses only running dots', async () => {
    const appStore = useAppStore();
    appStore.history = [
      {
        id: 'run-1',
        title: 'running.mp4',
        source_media_path: '/mock/media/running.mp4',
        status: 'running',
        target_language: 'zh-CN',
        source_language: 'en',
        batch_id: 'batch-a',
        batch_name: 'Batch A',
        created_at: '2026-01-01T00:00:00Z',
        updated_at: '2026-01-01T00:00:00Z',
      },
      {
        id: 'done-1',
        title: 'done.mp4',
        source_media_path: '/mock/media/done.mp4',
        status: 'completed',
        target_language: 'zh-CN',
        source_language: 'en',
        batch_id: 'batch-a',
        batch_name: 'Batch A',
        created_at: '2026-01-01T00:00:00Z',
        updated_at: '2026-01-01T00:00:00Z',
      },
    ];

    const wrapper = mount(SidebarNav);

    // Running status must use the restrained ambient pulse, not Tailwind's animate-pulse.
    const runningDot = wrapper.get('[data-testid="history-task-run-1"] span.rounded-full');
    expect(runningDot.classes()).toContain('animate-status-pulse');
    expect(runningDot.classes()).not.toContain('animate-pulse');
    const doneDot = wrapper.get('[data-testid="history-task-done-1"] span.rounded-full');
    expect(doneDot.classes()).not.toContain('animate-status-pulse');

    // The accordion exposes its state instead of ripping the subtree out.
    const accordion = wrapper.get('.accordion-content');
    expect(accordion.attributes('data-open')).toBe('true');
    await wrapper.get('[data-testid="toggle-batch-batch-a"]').trigger('click');
    expect(wrapper.get('.accordion-content').attributes('data-open')).toBe('false');
    expect(wrapper.get('.accordion-content').attributes('data-open')).not.toBe(undefined);

    // Collapsing history must never reorder the pinned configuration section.
    const configSection = wrapper.get('[data-testid="nav-config-section"]').element;
    const historySection = wrapper.get('[data-testid="nav-history-section"]').element;
    expect(configSection.compareDocumentPosition(historySection) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    wrapper.unmount();
  });

  it('sticky cost total is a single parseable text node rendered through NumericTick', async () => {
    const mock = createMockApiClient();
    setApiClient(mock);
    const configStore = useConfigStore();
    await configStore.loadAll();

    const wrapper = mount(NewTaskView);
    await flushPromises();

    const fileInput = wrapper.get('[data-testid="media-file-input"]');
    const sampleFile = new File(['mock-video-bytes'], 'demo_lecture.mp4', { type: 'video/mp4' });
    Object.defineProperty(fileInput.element, 'files', {
      value: [sampleFile],
      configurable: true,
    });
    await fileInput.trigger('change');
    await flushPromises();

    const total = wrapper.get('[data-testid="cost-total-range"]');
    const el = total.element as HTMLElement;
    expect(el.childNodes).toHaveLength(1);
    expect(el.childNodes[0].nodeType).toBe(Node.TEXT_NODE);
    expect(el.classList.contains('tabular-nums')).toBe(true);

    const parsed = parseDisplayedCostRange(el.textContent ?? '');
    expect(parsed.max).toBeGreaterThan(0);
    expect(parsed.min).toBeGreaterThan(0);
    wrapper.unmount();
  });
});

describe('Motion system Task 4: detail stage, dock, pipeline choreography, zero-lag proofread', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    resetApiClient();
    useI18n().setUiLanguage('zh-CN');
    document.documentElement.removeAttribute('data-theme');
    document.documentElement.classList.remove('dark');
    document.documentElement.style.cssText = '';
  });

  it('pipeline renders the SVG check path on completed steps and keeps the context meter contract', async () => {
    const configStore = useConfigStore();
    const taskStore = useTaskStore();
    await configStore.loadAll();
    await taskStore.selectTask('task-1');

    const wrapper = mount(PipelineStepList);
    await flushPromises();

    await taskStore.handleNodeStatusEvent({
      task_id: 'task-1',
      node_id: 'asr',
      step_index: 1,
      status: 'completed',
      progress: 1,
      completed_batches: null,
      total_batches: null,
      partial_usage: null,
      record: null,
      error: null,
    });
    await nextTick();

    const dot = wrapper.get('[data-testid="step-status-dot-asr"]');
    expect(dot.attributes('data-checked')).toBe('true');
    expect(dot.classes()).toContain('check-pop');
    const checkPath = dot.get('svg .check-path');
    // pathLength normalises the dash array so the stroke draws exactly once.
    expect((checkPath.element as SVGPathElement).getAttribute('pathLength')).toBe('24');
    // Stroke draw needs a hidden initial dash offset; the CSS class owns the transition.
    expect(checkPath.classes()).toContain('check-path');

    // Running steps must breathe with the restrained ambient pulse only.
    await taskStore.handleNodeStatusEvent({
      task_id: 'task-1',
      node_id: 'translate',
      step_index: 2,
      status: 'running',
      progress: 0.2,
      completed_batches: null,
      total_batches: null,
      partial_usage: null,
      record: null,
      error: null,
    });
    await nextTick();
    const runningDot = wrapper.get('[data-testid="step-status-dot-translate"] .rounded-full');
    expect(runningDot.classes()).toContain('animate-status-pulse');

    // 4-segment Context Meter + cache hit KPI survive the NumericTick migration.
    expect(wrapper.findAll('[data-testid^="meter-seg-"]')).toHaveLength(4);
    expect(wrapper.find('[data-testid="task-cache-hit-rate"]').exists()).toBe(true);
    expect(wrapper.get('[data-testid="task-cache-hit-rate"]').classes()).toContain('tabular-nums');
    wrapper.unmount();
  });

  it('proofread rows and their four inline controls keep a 0s transition duration', async () => {
    const taskStore = useTaskStore();
    await taskStore.selectTask('task-1');

    const cues = Array.from({ length: 40 }, (_, i) => ({
      id: i + 1,
      start_ms: i * 1000,
      end_ms: i * 1000 + 800,
      source_text: `Source ${i + 1}`,
      target_text: `译文 ${i + 1}`,
      words: null,
    }));

    const wrapper = mount(ProofreadTable, {
      props: { cues, taskId: 'task-1', language: 'en', hasWordTimestamps: true, isManual: false },
    });
    await flushPromises();

    const row = wrapper.get('[data-testid="cue-row"]');
    const candidates = [
      row.element,
      ...row.element.querySelectorAll('[data-testid^="cue-start-"], [data-testid^="cue-end-"]'),
      ...row.element.querySelectorAll('[data-testid^="cue-source-"], [data-testid^="cue-target-"]'),
    ];
    expect(candidates.length).toBeGreaterThanOrEqual(5);

    for (const el of candidates) {
      const classes = Array.from(el.classList).join(' ');
      expect(classes, `row/control must not carry motion classes: ${classes}`).not.toMatch(
        /\btransition(-|\[)|animate-|duration-/,
      );
      // No inline transition either.
      expect((el as HTMLElement).style.transitionDuration).toBe('');
    }
    wrapper.unmount();
  });
});

describe('Motion system Task 5: darkroom, batch, modular config, and settings polish', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    resetApiClient();
    useI18n().setUiLanguage('zh-CN');
    document.documentElement.removeAttribute('data-theme');
    document.documentElement.classList.remove('dark');
    document.documentElement.style.cssText = '';
  });

  it('batch keeps a single visible accent CTA and grows a selection counter badge', async () => {
    setApiClient(createMockApiClient());
    const appStore = useAppStore();
    const configStore = useConfigStore();
    await configStore.loadAll();

    const preset = configStore.workflowPresets[1];
    const created = await apiClient.createTasks(
      [
        {
          source_media_path: '/mock/media/t5_clip.mp4',
          media_probe: null,
          selected_audio_track: 0,
          source_language: 'en',
          target_language: 'zh-CN',
          global_context: null,
          workflow_snapshot: {
            preset_id: preset.id,
            preset_name: preset.name,
            nodes: cloneData(preset.nodes),
          },
          style_template_id: 'style-classic',
          title: 'T5 Clip',
        },
      ],
      'T5 Batch',
      true,
    );
    await appStore.refreshHistory();
    appStore.openBatch(created.batch_id!);

    const wrapper = mount(BatchView);
    await flushPromises();

    // UI-Q9: one accent CTA per screen, badge or not.
    expect(wrapper.findAll('.btn-accent')).toHaveLength(1);
    expect(wrapper.find('[data-testid="batch-export-count"]').exists()).toBe(false);

    await wrapper.get(`[data-testid="batch-select-${created.task_ids[0]}"]`).setValue(true);
    await nextTick();

    const badge = wrapper.get('[data-testid="batch-export-count"]');
    expect(badge.text()).toBe('1');
    expect(wrapper.findAll('.btn-accent')).toHaveLength(1);
    wrapper.unmount();
  });

  it('style preview keeps the subtitle overlay transition-free and styles every native slider', async () => {
    const configStore = useConfigStore();
    const taskStore = useTaskStore();
    await configStore.loadAll();
    await taskStore.selectTask('task-1');

    const wrapper = mount(StylePreviewPanel, {
      props: { task: taskStore.activeTaskDetail!.task, cues: [] },
    });
    await flushPromises();

    for (const testId of ['preview-primary-line', 'preview-secondary-line']) {
      const node = wrapper.find(`[data-testid="${testId}"]`);
      if (!node.exists()) {
        continue;
      }
      const classes = Array.from(node.element.classList).join(' ');
      expect(classes, `${testId} must stay 0s`).not.toMatch(
        /\btransition(-|\[)|animate-|duration-/,
      );
    }

    const ranges = wrapper.findAll('input[type="range"]');
    expect(ranges.length).toBeGreaterThan(0);
    for (const range of ranges) {
      expect(range.classes()).toContain('range-native');
    }
    wrapper.unmount();
  });

  it('models tabs keep readiness dots and settings keeps the instant accent contract after the segmented migration', async () => {
    const configStore = useConfigStore();
    await configStore.loadAll();

    const models = mount(ModelsEnginesView);
    await flushPromises();
    const modelTabs = models.findAll('[role="tab"]');
    expect(modelTabs).toHaveLength(3);
    for (const tab of modelTabs) {
      expect(tab.find('span.rounded-full').exists()).toBe(true);
      expect(tab.classes()).toContain('whitespace-nowrap');
    }
    models.unmount();

    const settings = mount(SettingsView);
    await flushPromises();
    const themeTabs = settings.findAll('[data-testid^="theme-mode-"]');
    expect(themeTabs).toHaveLength(3);
    expect(themeTabs.map((tab) => tab.attributes('role'))).toEqual(['tab', 'tab', 'tab']);
    const activeTheme = themeTabs.find((tab) => tab.attributes('aria-selected') === 'true');
    expect(activeTheme?.classes()).toContain('bg-surface');
    expect(activeTheme?.classes()).toContain('shadow-tab');
    expect(settings.get('[data-testid="save-settings-btn"]').classes()).toContain('btn-accent');
    settings.unmount();
  });
});

describe('Motion system review fixes: template integrity and layer choreography', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    resetApiClient();
    useI18n().setUiLanguage('zh-CN');
    document.documentElement.removeAttribute('data-theme');
    document.documentElement.classList.remove('dark');
    document.documentElement.style.cssText = '';
  });

  it('style preview renders no stray tag fragments and keeps one frame node', async () => {
    const configStore = useConfigStore();
    const taskStore = useTaskStore();
    await configStore.loadAll();
    await taskStore.selectTask('task-1');
    const cues = taskStore.activeProofreadDoc?.doc.cues ?? [];

    const wrapper = mount(StylePreviewPanel, {
      props: { task: taskStore.activeTaskDetail!.task, cues },
    });
    await flushPromises();

    // A stray `>` after `:class="..."` used to leak a literal `/>` text node into the canvas.
    expect(wrapper.text()).not.toContain('/>');
    expect(wrapper.findAll('[data-testid="preview-frame-img"]')).toHaveLength(1);

    // The overlay must sit above the z-[1] fading layer so subtitles are never covered.
    const overlay = wrapper.find('[data-testid="preview-subtitle-overlay"]');
    if (overlay.exists()) {
      expect(overlay.classes()).toContain('z-[2]');
    }
    wrapper.unmount();
  });

  it('cross-fades the outgoing frame above the incoming one and tears it down after the fade', async () => {
    const configStore = useConfigStore();
    const taskStore = useTaskStore();
    await configStore.loadAll();
    await taskStore.selectTask('task-1');
    const cues = taskStore.activeProofreadDoc?.doc.cues ?? [];
    expect(cues.length).toBeGreaterThan(1);

    const wrapper = mount(StylePreviewPanel, {
      props: { task: taskStore.activeTaskDetail!.task, cues },
    });
    await flushPromises();

    const firstSrc = wrapper.get('[data-testid="preview-frame-img"]').attributes('src');
    await wrapper.get('[data-testid="preview-cue-picker"]').trigger('click');
    await nextTick();
    await wrapper.get('[data-testid="preview-cue-option-2"]').trigger('click');
    await flushPromises();
    await new Promise((resolve) => setTimeout(resolve, 40));

    const canvas = wrapper.get('[data-testid="style-preview-stage"]').element;
    const fading = canvas.querySelectorAll('img.z-\\[1\\]');
    expect(fading).toHaveLength(1);
    // The outgoing layer must start opaque and fade out — never start at opacity-0.
    expect(fading[0].className).toContain('opacity-0');
    expect(fading[0].className).toContain('transition-opacity');
    expect((fading[0] as HTMLElement).style.transitionDuration).toBe('160ms');
    expect(wrapper.get('[data-testid="preview-frame-img"]').attributes('src')).not.toBe(firstSrc);

    // ...and it must be gone once the fade plus its teardown delay elapsed.
    await new Promise((resolve) => setTimeout(resolve, 260));
    expect(wrapper.get('[data-testid="style-preview-stage"]').element.querySelectorAll('img.z-\\[1\\]'))
      .toHaveLength(0);
    wrapper.unmount();
  });

  it('batch rows render no stray `>` fragment', async () => {
    setApiClient(createMockApiClient());
    const appStore = useAppStore();
    const configStore = useConfigStore();
    await configStore.loadAll();

    const preset = configStore.workflowPresets[1];
    const created = await apiClient.createTasks(
      [
        {
          source_media_path: '/mock/media/tpl_clip.mp4',
          media_probe: null,
          selected_audio_track: 0,
          source_language: 'en',
          target_language: 'zh-CN',
          global_context: null,
          workflow_snapshot: {
            preset_id: preset.id,
            preset_name: preset.name,
            nodes: cloneData(preset.nodes),
          },
          style_template_id: 'style-classic',
          title: 'Template Clip',
        },
      ],
      'Template Batch',
      true,
    );
    await appStore.refreshHistory();
    appStore.openBatch(created.batch_id!);

    const wrapper = mount(BatchView);
    await flushPromises();

    const row = wrapper.get(`[data-testid="batch-row-${created.task_ids[0]}"]`);
    expect(row.text()).not.toContain('>');
    expect(row.text()).toContain('Template Clip');
    wrapper.unmount();
  });

  it('dock reset toast centres through a flex wrapper instead of a transform', async () => {
    const wrapper = mount(ResizableRightDock, {
      props: { storageKey: 'dock-review-width', open: true, defaultWidth: 390 },
      slots: { default: '<div />' },
    });
    await nextTick();

    await wrapper.get('.dock-resizer').trigger('dblclick');
    await flushPromises();

    const toast = wrapper.get('[data-testid="dock-reset-width-toast"]');
    expect(toast.classes()).not.toContain('-translate-x-1/2');
    expect(toast.classes()).not.toContain('left-1/2');
    // The wrapper owns the centring so `toast-slide` translateY is not contested.
    // (`closest` skips VTU's transition stub, which wraps the node in tests.)
    expect(toast.element.closest('.justify-center')).not.toBeNull();
    wrapper.unmount();
  });

  it('models view never falls back to Tailwind animate-pulse', async () => {
    const configStore = useConfigStore();
    await configStore.loadAll();

    const wrapper = mount(ModelsEnginesView);
    await flushPromises();
    expect(wrapper.html()).not.toContain('animate-pulse');
    wrapper.unmount();
  });

  it('global notice is the banner itself, with no extra slide wrapper', async () => {
    const mock = setApiClient(createMockApiClient());
    const appStore = useAppStore();
    const configStore = useConfigStore();
    await appStore.refreshHistory();
    await configStore.bootstrapConfig();
    void mock;

    appStore.notice = { key: 'taskDetail.gpuFallbackToast', tone: 'warning' };
    const wrapper = mount(App);
    await flushPromises();

    const notice = wrapper.get('[data-testid="global-notice"]');
    // Attrs land on the banner node, so the hook and the status element are the same node.
    expect(notice.attributes('role')).toBe('status');
    expect(notice.classes()).toContain('mx-6');
    wrapper.unmount();
  });
});

describe('Motion system review fixes: frame teardown timing', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    resetApiClient();
    useI18n().setUiLanguage('zh-CN');
    document.documentElement.removeAttribute('data-theme');
    document.documentElement.classList.remove('dark');
    document.documentElement.style.cssText = '';
  });

  it('arms the outgoing frame teardown only after the fade actually starts', async () => {
    const configStore = useConfigStore();
    const taskStore = useTaskStore();
    await configStore.loadAll();
    await taskStore.selectTask('task-1');
    const cues = taskStore.activeProofreadDoc?.doc.cues ?? [];
    expect(cues.length).toBeGreaterThan(1);

    const timeoutSpy = vi.spyOn(globalThis, 'setTimeout');
    try {
      const wrapper = mount(StylePreviewPanel, {
        props: { task: taskStore.activeTaskDetail!.task, cues },
      });
      await flushPromises();

      const canvas = wrapper.get('[data-testid="style-preview-stage"]').element;
      const fadingCount = () => canvas.querySelectorAll('img.z-\\[1\\]').length;
      const teardownArmed = () =>
        timeoutSpy.mock.calls.some((call) => call[1] === 160);

      await wrapper.get('[data-testid="preview-cue-picker"]').trigger('click');
      await nextTick();
      await wrapper.get('[data-testid="preview-cue-option-2"]').trigger('click');

      // Wait for the swap: the outgoing layer is mounted but the fade has not started yet.
      for (let i = 0; i < 40 && fadingCount() === 0; i += 1) {
        await flushPromises();
        await new Promise((resolve) => setTimeout(resolve, 5));
      }
      expect(fadingCount(), 'outgoing layer must appear on the swap').toBe(1);

      // A timer armed on the swap would already exist here and would tear the layer down
      // ~1 frame before the 160ms fade is over.
      expect(teardownArmed()).toBe(false);

      // One animation frame later the fade starts and the teardown timer may be armed.
      await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
      expect(teardownArmed()).toBe(true);
      wrapper.unmount();
    } finally {
      timeoutSpy.mockRestore();
    }
  });
});
