<script setup lang="ts">
import { computed, onMounted, onUnmounted } from 'vue';
import { AlertCircle, Settings2, X } from 'lucide-vue-next';
import AppTooltip from '@/components/AppTooltip.vue';
import SidebarNav from '@/components/SidebarNav.vue';
import ToastBanner from '@/components/ToastBanner.vue';
import BatchView from '@/views/BatchView.vue';
import ModelsEnginesView from '@/views/ModelsEnginesView.vue';
import NewTaskView from '@/views/NewTaskView.vue';
import OnboardingWizard from '@/views/OnboardingWizard.vue';
import SettingsView from '@/views/SettingsView.vue';
import TaskDetailView from '@/views/TaskDetailView.vue';
import WorkflowPresetsView from '@/views/WorkflowPresetsView.vue';
import { useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';

const { t, translateCoreError } = useI18n();
const appStore = useAppStore();
const configStore = useConfigStore();

const errorMessage = computed(() =>
  appStore.lastError ? translateCoreError(appStore.lastError) : null,
);

/** Errors the user can fix directly from the "Models & Engines" workspace. */
const ENGINE_ERROR_CODES = new Set(['ffmpeg_missing', 'unsupported_asr_no_timestamps']);
const showEngineShortcut = computed(
  () => Boolean(appStore.lastError && ENGINE_ERROR_CODES.has(appStore.lastError.error_code)),
);

const noticeMessage = computed(() =>
  appStore.notice ? t(appStore.notice.key, appStore.notice.params) : null,
);

function gotoModels(): void {
  appStore.clearError();
  appStore.navigateTo('models');
}

onMounted(async () => {
  try {
    await appStore.initEventListeners();
    // History first: the bootstrap decision uses it to detect returning users.
    await appStore.refreshHistory();
    await configStore.bootstrapConfig();
  } catch (err) {
    appStore.setError(err);
  }
});

onUnmounted(() => {
  appStore.disposeEventListeners();
  configStore.disposeDownloadListener();
});
</script>

<template>
  <div class="h-screen w-screen flex overflow-hidden bg-app text-ink">
    <!-- The wizard owns the whole window: the workspace is unmounted so keyboard focus can never
         tab into controls hidden behind the overlay. -->
    <OnboardingWizard v-if="appStore.showOnboardingWizard" />

    <template v-else>
    <SidebarNav />

    <main class="flex-1 min-w-0 flex flex-col overflow-hidden">
      <Transition name="toast-slide">
        <div
          v-if="errorMessage"
          data-testid="global-error-banner"
          role="alert"
          class="mx-6 mt-4 shrink-0 px-4 py-2.5 rounded-[12px] border border-rose-500/30 bg-rose-500/10 text-rose-700 dark:text-rose-300 flex items-start justify-between gap-3 text-xs"
        >
          <div class="flex items-start gap-2 min-w-0">
            <AlertCircle class="w-4 h-4 shrink-0 mt-0.5" />
            <span data-testid="global-error-message" class="break-words leading-relaxed min-w-0">
              {{ errorMessage }}
            </span>
          </div>
          <div class="flex items-center gap-2 shrink-0">
            <button
              v-if="showEngineShortcut"
              type="button"
              data-testid="error-goto-models-btn"
              class="inline-flex items-center gap-1 px-2.5 py-1 rounded-[8px] border border-rose-500/35 bg-rose-500/10 font-medium hover:bg-rose-500/20 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="gotoModels"
            >
              <Settings2 class="w-3.5 h-3.5" />
              <span>{{ t('common.gotoModels') }}</span>
            </button>
            <button
              type="button"
              :aria-label="t('common.dismiss')"
              class="p-1 rounded-[8px] hover:bg-rose-500/15 shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="appStore.clearError()"
            >
              <X class="w-3.5 h-3.5" />
            </button>
          </div>
        </div>
      </Transition>

      <!-- ToastBanner owns the slide transition; attrs land on the banner itself. -->
      <ToastBanner
        class="mx-6 mt-4 shrink-0"
        data-testid="global-notice"
        :message="noticeMessage"
        :tone="appStore.notice?.tone ?? 'info'"
        :duration-ms="6000"
        @close="appStore.dismissNotice()"
      />

      <div class="flex-1 min-h-0 flex flex-col overflow-hidden">
        <NewTaskView v-if="appStore.activeView === 'new-task'" />
        <BatchView v-else-if="appStore.activeView === 'batch'" />
        <WorkflowPresetsView v-else-if="appStore.activeView === 'presets'" />
        <ModelsEnginesView v-else-if="appStore.activeView === 'models'" />
        <SettingsView v-else-if="appStore.activeView === 'settings'" />
        <TaskDetailView v-else-if="appStore.activeView === 'task-detail'" />
      </div>
    </main>
    </template>
    <AppTooltip />
  </div>
</template>
