import { beforeEach, describe, expect, it, vi } from 'vitest';
import { flushPromises, mount } from '@vue/test-utils';
import { createPinia, setActivePinia } from 'pinia';
import { resetApiClient, setApiClient } from '@/api/client';
import App from '@/App.vue';
import NewTaskView from '@/views/NewTaskView.vue';
import OnboardingWizard from '@/views/OnboardingWizard.vue';
import { createMockApiClient, type MockScenario } from '@/mocks/tauriMock';
import { useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';

const webviewMockState = vi.hoisted(() => ({
  onDragDropEvent: vi.fn(),
}));

vi.mock('@tauri-apps/api/webview', () => ({
  getCurrentWebview: () => ({
    onDragDropEvent: webviewMockState.onDragDropEvent,
  }),
}));

function mockFor(scenario: MockScenario | undefined) {
  const mock = createMockApiClient(scenario ? { scenario } : {});
  setApiClient(mock);
  return mock;
}

async function bootstrap(scenario: MockScenario | undefined) {
  const mock = mockFor(scenario);
  const appStore = useAppStore();
  const configStore = useConfigStore();
  await appStore.refreshHistory();
  await configStore.bootstrapConfig();
  return { mock, appStore, configStore };
}

/**
 * Drives Step 3 to a green state the way a user would: install whisper-cli, then download the
 * recommended base model (which auto-binds the fallback and unlocks "Next").
 */
async function configureAsrInWizard(wrapper: Awaited<ReturnType<typeof mount>>): Promise<void> {
  await wrapper.get('[data-testid="download-whisper-cli-btn"]').trigger('click');
  await flushPromises();
  await wrapper.get('[data-testid="wizard-download-models-tile"]').trigger('click');
  await flushPromises();
  await wrapper.get('[data-testid="download-models-btn-ggml-small-q5_1"]').trigger('click');
  await flushPromises();
  await flushPromises();
}

describe('first-run onboarding & returning-user behaviour', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    resetApiClient();
    useI18n().setUiLanguage('zh-CN');
    document.documentElement.removeAttribute('data-theme');
    document.documentElement.classList.remove('dark');
    document.documentElement.style.cssText = '';
  });

  it('opens the wizard for a brand-new user with nothing configured', async () => {
    const { appStore, configStore } = await bootstrap('fresh');

    expect(configStore.settings.onboarding_completed).toBe(false);
    expect(configStore.readiness.allReady).toBe(false);
    expect(appStore.showOnboardingWizard).toBe(true);

    const wrapper = mount(App);
    await flushPromises();
    expect(wrapper.find('[data-testid="onboarding-wizard"]').exists()).toBe(true);
    expect(wrapper.findComponent(OnboardingWizard).exists()).toBe(true);
  });

  it('silently completes onboarding for a returning user whose environment is already ready', async () => {
    const mock = mockFor(undefined);
    const saveSpy = vi.spyOn(mock, 'saveSettings');
    const appStore = useAppStore();
    const configStore = useConfigStore();

    await appStore.refreshHistory();
    await configStore.bootstrapConfig();

    expect(configStore.readiness.allReady).toBe(true);
    expect(appStore.showOnboardingWizard).toBe(false);
    expect(saveSpy).not.toHaveBeenCalled();

    const wrapper = mount(App);
    await flushPromises();
    expect(wrapper.find('[data-testid="onboarding-wizard"]').exists()).toBe(false);
  });

  it('silently completes onboarding for an upgrade whose history exists but engines are missing', async () => {
    const mock = mockFor('unready');
    const appStore = useAppStore();
    const configStore = useConfigStore();

    // Simulate a database written by an older release: no onboarding flag yet.
    const legacy = await mock.getSettings();
    await mock.saveSettings({ ...legacy, onboarding_completed: false });
    const saveSpy = vi.spyOn(mock, 'saveSettings');

    await appStore.refreshHistory();
    // Give the returning user a task, then run the bootstrap decision.
    appStore.history = [
      {
        id: 'legacy-task',
        title: 'legacy.mp4',
        source_media_path: '/mock/media/legacy.mp4',
        status: 'completed',
        target_language: 'zh-CN',
        source_language: 'en',
        batch_id: null,
        batch_name: null,
        created_at: '2026-01-01T00:00:00Z',
        updated_at: '2026-01-01T00:00:00Z',
      },
    ];
    await configStore.bootstrapConfig();

    expect(configStore.readiness.allReady).toBe(false);
    expect(appStore.showOnboardingWizard).toBe(false);
    expect(saveSpy).toHaveBeenCalled();
  });

  it('skipping the wizard lands on the readiness gate instead of a usable workspace', async () => {
    const { appStore, configStore } = await bootstrap('fresh');
    expect(appStore.showOnboardingWizard).toBe(true);

    const wrapper = mount(OnboardingWizard);
    await flushPromises();
    await wrapper.get('[data-testid="wizard-skip-btn"]').trigger('click');
    await flushPromises();

    expect(appStore.showOnboardingWizard).toBe(false);
    expect(configStore.settings.onboarding_completed).toBe(true);
    // Skipping lands on the task page, where the readiness gate takes over the guidance.
    expect(appStore.activeView).toBe('new-task');

    const gate = mount(NewTaskView);
    await flushPromises();
    expect(gate.find('[data-testid="new-task-readiness-gate"]').exists()).toBe(true);
    expect(gate.find('[data-testid="media-dropzone"]').exists()).toBe(false);
  });

  it('walks all five wizard steps and only unlocks Step 3 once ASR is ready', async () => {
    const { appStore, configStore } = await bootstrap('fresh');
    const wrapper = mount(OnboardingWizard);
    await flushPromises();

    expect(wrapper.find('[data-testid="wizard-preset-hybrid"]').exists()).toBe(true);
    await wrapper.get('[data-testid="wizard-preset-local"]').trigger('click');
    await flushPromises();
    expect(configStore.settings.llm_skip_mode).toBe(true);

    await wrapper.get('[data-testid="wizard-next-btn"]').trigger('click');
    await flushPromises();
    expect(wrapper.find('[data-testid="base-engines-card"]').exists()).toBe(true);

    await wrapper.get('[data-testid="wizard-next-btn"]').trigger('click');
    await flushPromises();
    expect(wrapper.find('[data-testid="wizard-asr-branch-local"]').exists()).toBe(true);

    // Gate: the mandatory fallback model is missing, so "Next" stays locked.
    const nextBtn = wrapper.get('[data-testid="wizard-next-btn"]');
    expect((nextBtn.element as HTMLButtonElement).disabled).toBe(true);
    expect(wrapper.find('[data-testid="wizard-skip-btn"]').exists()).toBe(true);

    await configureAsrInWizard(wrapper);
    expect(configStore.readiness.asr.status).toBe('ready');
    expect(
      (wrapper.get('[data-testid="wizard-next-btn"]').element as HTMLButtonElement).disabled,
    ).toBe(false);

    await wrapper.get('[data-testid="wizard-next-btn"]').trigger('click');
    await flushPromises();
    expect(wrapper.find('[data-testid="llm-skip-strip"]').exists()).toBe(true);

    await wrapper.get('[data-testid="wizard-next-btn"]').trigger('click');
    await flushPromises();
    expect(wrapper.find('[data-testid="wizard-finish-btn"]').exists()).toBe(true);
    expect(wrapper.findAll('.btn-accent')).toHaveLength(1);

    await wrapper.get('[data-testid="wizard-finish-btn"]').trigger('click');
    await flushPromises();

    expect(configStore.settings.onboarding_completed).toBe(true);
    expect(appStore.showOnboardingWizard).toBe(false);
    expect(appStore.activeView).toBe('new-task');
  });

  it('summary rows show the real readiness reason and jump back to the owning step', async () => {
    const { appStore } = await bootstrap('fresh');
    const wrapper = mount(OnboardingWizard);
    await flushPromises();

    // Step 1 → 2 → 3, satisfy the mandatory ASR layer, then 4 → summary.
    for (let i = 0; i < 2; i += 1) {
      await wrapper.get('[data-testid="wizard-next-btn"]').trigger('click');
      await flushPromises();
    }
    await configureAsrInWizard(wrapper);
    for (let i = 0; i < 2; i += 1) {
      await wrapper.get('[data-testid="wizard-next-btn"]').trigger('click');
      await flushPromises();
    }
    expect(wrapper.find('[data-testid="wizard-finish-btn"]').exists()).toBe(true);

    const reason = wrapper.get('[data-testid="wizard-summary-engines-reason"]').text();
    expect(reason).not.toBe(useI18n().t('readiness.summaryHint'));
    expect(reason.length).toBeGreaterThan(0);

    // "Configure" on the ASR row returns to the ASR step instead of leaving the wizard.
    await wrapper.get('[data-testid="wizard-summary-goto-asr"]').trigger('click');
    await flushPromises();
    expect(wrapper.find('[data-testid="wizard-asr-branch-local"]').exists()).toBe(true);
    expect(appStore.showOnboardingWizard).toBe(true);
    expect(appStore.activeView).toBe('new-task');
    wrapper.unmount();
  });

  it('unmounts the workspace while the wizard is open so focus cannot escape', async () => {
    await bootstrap('fresh');
    const wrapper = mount(App);
    await flushPromises();

    expect(wrapper.find('[data-testid="onboarding-wizard"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="nav-new-task"]').exists()).toBe(false);

    await wrapper.get('[data-testid="wizard-skip-btn"]').trigger('click');
    await flushPromises();

    expect(wrapper.find('[data-testid="onboarding-wizard"]').exists()).toBe(false);
    expect(wrapper.find('[data-testid="nav-new-task"]').exists()).toBe(true);
    wrapper.unmount();
  });

  it('keeps exactly one .btn-accent in the wizard while a module is mounted', async () => {
    await bootstrap('fresh');
    const wrapper = mount(OnboardingWizard);
    await flushPromises();

    await wrapper.get('[data-testid="wizard-next-btn"]').trigger('click');
    await flushPromises();
    expect(wrapper.find('[data-testid="base-engines-card"]').exists()).toBe(true);
    expect(wrapper.findAll('.btn-accent')).toHaveLength(1);
  });
});

describe('wizard motion: clipped step slides and immediate unmount', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    resetApiClient();
    useI18n().setUiLanguage('zh-CN');
    document.documentElement.removeAttribute('data-theme');
    document.documentElement.classList.remove('dark');
    document.documentElement.style.cssText = '';
  });

  it('clips step slides horizontally and removes the wizard synchronously after finishing', async () => {
    const { appStore } = await bootstrap('fresh');
    const wrapper = mount(App);
    await flushPromises();

    const wizard = wrapper.find('[data-testid="onboarding-wizard"]');
    expect(wizard.exists()).toBe(true);
    // The transition wrapper must clip X so directional slides never overflow 1024×680.
    expect(wrapper.find('[data-testid="onboarding-wizard"] .overflow-x-hidden').exists()).toBe(
      true,
    );

    for (let i = 0; i < 2; i += 1) {
      await wrapper.get('[data-testid="wizard-next-btn"]').trigger('click');
      await flushPromises();
    }
    await configureAsrInWizard(wrapper);
    for (let i = 0; i < 2; i += 1) {
      await wrapper.get('[data-testid="wizard-next-btn"]').trigger('click');
      await flushPromises();
    }
    expect(wrapper.find('[data-testid="wizard-finish-btn"]').exists()).toBe(true);

    await wrapper.get('[data-testid="wizard-finish-btn"]').trigger('click');
    await flushPromises();

    expect(appStore.showOnboardingWizard).toBe(false);
    expect(wrapper.findAll('[data-testid="onboarding-wizard"]')).toHaveLength(0);
    expect(wrapper.find('[data-testid="nav-new-task"]').exists()).toBe(true);
    wrapper.unmount();
  });
});

describe('wizard step circles play the completion pop exactly once', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    resetApiClient();
    useI18n().setUiLanguage('zh-CN');
    document.documentElement.removeAttribute('data-theme');
    document.documentElement.classList.remove('dark');
    document.documentElement.style.cssText = '';
  });

  it('marks only completed steps with the one-shot pop class', async () => {
    await bootstrap('fresh');
    const wrapper = mount(OnboardingWizard);
    await flushPromises();

    const completedCount = () =>
      wrapper.findAll("[data-completed='true']").length;
    const popCount = () => wrapper.findAll("[data-completed='true'].step-complete-pop").length;

    // Step 1 is active, nothing is completed yet.
    expect(completedCount()).toBe(0);
    expect(popCount()).toBe(0);

    await wrapper.get('[data-testid="wizard-next-btn"]').trigger('click');
    await flushPromises();

    // Exactly the first circle is now completed and carries the animation hook.
    expect(completedCount()).toBe(1);
    expect(popCount()).toBe(1);
    expect(wrapper.findAll("[data-completed='true']")[0].classes()).toContain('step-complete-pop');
    // No leftover transform transition on the circle.
    expect(wrapper.findAll("[data-completed='true']")[0].classes()).not.toContain(
      'transition-transform',
    );
    wrapper.unmount();
  });
});
