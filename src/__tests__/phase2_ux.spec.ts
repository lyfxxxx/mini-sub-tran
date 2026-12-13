import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils';
import { nextTick } from 'vue';
import { resetApiClient, setApiClient } from '@/api/client';
import { createMockApiClient } from '@/mocks/tauriMock';
import AsrConfigModule from '@/components/config-modules/AsrConfigModule.vue';
import CloudAsrEditorModal from '@/components/config-modules/asr-modals/CloudAsrEditorModal.vue';
import LlmConfigModule from '@/components/config-modules/LlmConfigModule.vue';
import ResizableRightDock from '@/components/ResizableRightDock.vue';
import SidebarNav from '@/components/SidebarNav.vue';
import { useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import { useTaskStore } from '@/stores/useTaskStore';
import { cloneData } from '@/utils/workflow';
import SettingsView from '@/views/SettingsView.vue';
import WorkflowPresetsView from '@/views/WorkflowPresetsView.vue';

const mountedWrappers: VueWrapper[] = [];

function trackWrapper<T extends VueWrapper>(wrapper: T): T {
  mountedWrappers.push(wrapper);
  return wrapper;
}

describe('Phase 2 UX upgrade gates', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    resetApiClient();
    useI18n().setUiLanguage('zh-CN');
    document.documentElement.removeAttribute('data-theme');
    document.documentElement.classList.remove('dark');
  });

  afterEach(() => {
    while (mountedWrappers.length > 0) {
      mountedWrappers.pop()?.unmount();
    }
  });

  it('SidebarNav supports source reveal, safe single deletion with active-task redirect, and batch deletion', async () => {
    const mock = createMockApiClient();
    const revealSpy = vi.spyOn(mock, 'revealInFileManager');
    const deleteSpy = vi.spyOn(mock, 'deleteTask');
    const deleteBatchSpy = vi.spyOn(mock, 'deleteTasksBatch');
    setApiClient(mock);

    const appStore = useAppStore();
    const configStore = useConfigStore();
    const taskStore = useTaskStore();
    await configStore.loadAll();

    const defaultPreset = configStore.workflowPresets[0];
    await mock.createTasks(
      [
        {
          source_media_path: '/mock/media/Live_Run_Sample.mp4',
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
          title: 'Live_Run_Sample.mp4',
        },
      ],
      null,
      false,
    );

    await appStore.refreshHistory();
    expect(appStore.history.length).toBeGreaterThanOrEqual(3);
    const firstItem = appStore.history[0];

    appStore.openTask(firstItem.id);
    await taskStore.selectTask(firstItem.id);

    const wrapper = trackWrapper(mount(SidebarNav));
    await flushPromises();

    // 1. Source reveal calls revealInFileManager with task's source_media_path
    await wrapper.get(`[data-testid="reveal-task-${firstItem.id}"]`).trigger('click');
    await flushPromises();
    expect(revealSpy).toHaveBeenCalledWith(firstItem.source_media_path);

    // 2. Single task delete shows safe-notice modal and redirects off deleted active task
    await wrapper.get(`[data-testid="delete-task-${firstItem.id}"]`).trigger('click');
    await flushPromises();

    const modal = document.body.querySelector('[data-testid="delete-task-modal"]');
    expect(modal).not.toBeNull();
    expect(
      document.body.querySelector('[data-testid="delete-task-safe-notice"]')?.textContent,
    ).toContain(useI18n().t('nav.deleteModal.safeNotice'));
    expect(document.body.querySelector('[data-testid="delete-task-running-warning"]')).toBeNull();

    (document.body.querySelector('[data-testid="delete-task-confirm-btn"]') as HTMLButtonElement).click();
    await flushPromises();

    expect(deleteSpy).toHaveBeenCalledWith(firstItem.id);
    expect(appStore.history.some((i) => i.id === firstItem.id)).toBe(false);
    expect(appStore.activeView).toBe('new-task');
    expect(taskStore.activeTaskId).toBeNull();
    expect(appStore.history.length).toBeGreaterThanOrEqual(2);

    // Mark one remaining task as running so batch delete surfaces the running-task warning.
    appStore.history = appStore.history.map((item, idx) =>
      idx === 0 ? { ...item, status: 'running' } : item,
    );
    await nextTick();

    // 3. Deleting a running task surfaces the running-task warning and batch mode works cleanly
    await wrapper.get('[data-testid="sidebar-manage-btn"]').trigger('click');
    await nextTick();
    expect(wrapper.find('[data-testid="sidebar-batch-toolbar"]').exists()).toBe(true);

    const checkboxes = wrapper.findAll('input[data-testid^="select-history-task-"]');
    expect(checkboxes.length).toBeGreaterThanOrEqual(2);
    for (const cb of checkboxes.slice(0, 2)) {
      await cb.setValue(true);
    }
    await nextTick();
    await wrapper.get('[data-testid="sidebar-batch-delete-btn"]').trigger('click');
    await flushPromises();

    expect(document.body.querySelector('[data-testid="delete-task-running-warning"]')).not.toBeNull();

    (document.body.querySelector('[data-testid="delete-task-confirm-btn"]') as HTMLButtonElement).click();
    await flushPromises();

    // Batch delete sends all selected task IDs in one batch call (deleteTask delegates internally in mock)
    expect(deleteBatchSpy).toHaveBeenCalledTimes(2);
    expect(deleteBatchSpy.mock.calls.at(-1)?.[0]).toHaveLength(2);
  });

  it('SettingsView manages display currency, refreshes live rates without clobbering draft, and toggles manual overrides', async () => {
    const mock = createMockApiClient();
    const refreshSpy = vi.spyOn(mock, 'refreshExchangeRates');
    setApiClient(mock);

    const configStore = useConfigStore();
    await configStore.loadAll();

    const wrapper = trackWrapper(mount(SettingsView));
    await flushPromises();

    expect(wrapper.find('[data-testid="settings-unsaved-hint"]').exists()).toBe(false);

    // 1. Display currency selection marks unsaved draft
    const currencySelect = wrapper.get('[data-testid="settings-display-currency"]');
    expect(currencySelect.findAll('option')).toHaveLength(12); // Auto + 11 currencies
    await currencySelect.setValue('eur');
    await nextTick();
    expect(wrapper.find('[data-testid="settings-unsaved-hint"]').exists()).toBe(true);

    // 2. Refresh FX keeps the unsaved display currency selection intact
    await wrapper.get('[data-testid="settings-refresh-rates-btn"]').trigger('click');
    await flushPromises();
    expect(refreshSpy).toHaveBeenCalledTimes(1);
    expect(wrapper.find('[data-testid="settings-rate-refresh-notice"]').exists()).toBe(true);
    expect((currencySelect.element as HTMLSelectElement).value).toBe('eur');
    expect(wrapper.find('[data-testid="settings-unsaved-hint"]').exists()).toBe(true);

    // 3. Manual FX override panel + persist
    await wrapper.get('[data-testid="settings-manual-rates-toggle"]').setValue(true);
    await nextTick();
    await wrapper.get('[data-testid="settings-manual-rate-CNY"]').setValue('7.42');
    await nextTick();

    await wrapper.get('[data-testid="save-settings-btn"]').trigger('click');
    await flushPromises();

    expect(configStore.settings.display_currency).toBe('eur');
    expect(configStore.settings.use_manual_exchange_rates).toBe(true);
    expect(configStore.settings.manual_exchange_rates?.CNY).toBe(7.42);
    expect(wrapper.find('[data-testid="settings-unsaved-hint"]').exists()).toBe(false);
  });

  it('11-currency options render consistently across LLM, Cloud ASR modal, and Wizard Cloud ASR', async () => {
    const configStore = useConfigStore();
    await configStore.loadAll();

    const llmWrapper = trackWrapper(mount(LlmConfigModule));
    await flushPromises();
    const llmCurrSelect = llmWrapper.get('[data-testid="llm-model-currency-0"]');
    expect(llmCurrSelect.findAll('option')).toHaveLength(11);

    const cloudModalWrapper = trackWrapper(
      mount(CloudAsrEditorModal, { props: { open: true, providerId: null } }),
    );
    await flushPromises();
    expect(cloudModalWrapper.get('[data-testid="cloud-asr-currency"]').findAll('option')).toHaveLength(11);

    const asrModuleWrapper = trackWrapper(mount(AsrConfigModule, { props: { host: 'wizard' } }));
    await flushPromises();
    await asrModuleWrapper.get('[data-testid="wizard-asr-branch-cloud"]').trigger('click');
    await nextTick();
    expect(asrModuleWrapper.get('[data-testid="wizard-cloud-currency"]').findAll('option')).toHaveLength(11);
  });

  it('WorkflowPresetsView right dock starts collapsed, opens on node selection, shows empty guidance when opened manually, and collapses on preset switch', async () => {
    const configStore = useConfigStore();
    await configStore.loadAll();

    const wrapper = trackWrapper(mount(WorkflowPresetsView));
    await flushPromises();

    const dock = wrapper.getComponent(ResizableRightDock);
    expect(dock.props('open')).toBe(false);

    // Manually toggling open with no selected node renders empty-state guidance
    await wrapper.get('[data-testid="preset-dock-toggle-btn"]').trigger('click');
    await nextTick();
    expect(dock.props('open')).toBe(true);
    expect(wrapper.find('[data-testid="preset-dock-empty"]').exists()).toBe(true);

    // Selecting a node opens node form
    await wrapper.get('[data-testid="preset-node-translate"]').find('button').trigger('click');
    await flushPromises();
    expect(dock.props('open')).toBe(true);
    expect(wrapper.find('[data-testid="preset-dock-empty"]').exists()).toBe(false);

    // Switching preset collapses dock and clears selection
    await wrapper.get('[data-testid="preset-item-preset-fast"]').trigger('click');
    await flushPromises();
    expect(dock.props('open')).toBe(false);
  });
});
