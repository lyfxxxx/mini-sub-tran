<script setup lang="ts">
import { computed, onMounted, onUnmounted } from 'vue';
import { AlertCircle, X } from 'lucide-vue-next';
import SidebarNav from '@/components/SidebarNav.vue';
import BatchView from '@/views/BatchView.vue';
import ModelsEnginesView from '@/views/ModelsEnginesView.vue';
import NewTaskView from '@/views/NewTaskView.vue';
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

onMounted(async () => {
  try {
    await appStore.initEventListeners();
    await Promise.all([configStore.loadAll(), appStore.refreshHistory()]);
  } catch (err) {
    appStore.setError(err);
  }
});

onUnmounted(() => {
  appStore.disposeEventListeners();
});
</script>

<template>
  <div class="h-screen w-screen flex overflow-hidden bg-app text-ink">
    <SidebarNav />

    <main class="flex-1 min-w-0 flex flex-col overflow-hidden">
      <div
        v-if="errorMessage"
        data-testid="global-error-banner"
        role="alert"
        class="mx-6 mt-4 px-4 py-2.5 rounded-[12px] border border-rose-500/30 bg-rose-500/10 text-rose-700 dark:text-rose-300 flex items-center justify-between gap-3 text-xs"
      >
        <div class="flex items-center gap-2 min-w-0">
          <AlertCircle class="w-4 h-4 shrink-0" />
          <span class="truncate">{{ errorMessage }}</span>
        </div>
        <button
          type="button"
          :aria-label="t('common.dismiss')"
          class="p-1 rounded-[8px] hover:bg-rose-500/15 shrink-0"
          @click="appStore.clearError()"
        >
          <X class="w-3.5 h-3.5" />
        </button>
      </div>

      <div class="flex-1 min-h-0 overflow-y-auto">
        <NewTaskView v-if="appStore.activeView === 'new-task'" />
        <BatchView v-else-if="appStore.activeView === 'batch'" />
        <WorkflowPresetsView v-else-if="appStore.activeView === 'presets'" />
        <ModelsEnginesView v-else-if="appStore.activeView === 'models'" />
        <SettingsView v-else-if="appStore.activeView === 'settings'" />
        <TaskDetailView v-else-if="appStore.activeView === 'task-detail'" />
      </div>
    </main>
  </div>
</template>
