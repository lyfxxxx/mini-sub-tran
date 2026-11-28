<script setup lang="ts">
import { computed, onMounted, onUnmounted } from 'vue';
import { AlertCircle, ArrowLeft, X } from 'lucide-vue-next';
import SidebarNav from '@/components/SidebarNav.vue';
import BatchView from '@/views/BatchView.vue';
import ModelsEnginesView from '@/views/ModelsEnginesView.vue';
import NewTaskView from '@/views/NewTaskView.vue';
import SettingsView from '@/views/SettingsView.vue';
import WorkflowPresetsView from '@/views/WorkflowPresetsView.vue';
import { useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import { statusBadgeClass } from '@/utils/format';

const { t, translateCoreError } = useI18n();
const appStore = useAppStore();
const configStore = useConfigStore();

const errorMessage = computed(() =>
  appStore.lastError ? translateCoreError(appStore.lastError) : null,
);

const selectedHistoryItem = computed(
  () => appStore.history.find((item) => item.id === appStore.selectedTaskId) ?? null,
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

        <!-- TaskDetailView placeholder slot (replaced in Task 4) -->
        <div
          v-else-if="appStore.activeView === 'task-detail'"
          data-testid="task-detail-placeholder"
          class="max-w-4xl mx-auto p-6 space-y-4"
        >
          <div v-if="selectedHistoryItem" class="clarity-card p-5 space-y-3">
            <div class="flex flex-wrap items-center justify-between gap-3">
              <div class="flex items-center gap-2.5 min-w-0">
                <button
                  v-if="selectedHistoryItem.batch_id"
                  type="button"
                  class="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink"
                  @click="appStore.openBatch(selectedHistoryItem.batch_id)"
                >
                  <ArrowLeft class="w-3.5 h-3.5" />
                  <span>{{ t('taskDetail.backToBatch') }}</span>
                </button>
                <h1 class="text-lg font-semibold text-ink truncate">
                  {{ selectedHistoryItem.title }}
                </h1>
              </div>

              <span
                class="px-2.5 py-0.5 rounded-full border text-xs font-medium"
                :class="statusBadgeClass(selectedHistoryItem.status)"
              >
                {{ t(`status.${selectedHistoryItem.status}`) }}
              </span>
            </div>

            <p class="text-xs text-ink-secondary">
              {{ t('taskDetail.placeholderNote') }}
            </p>
          </div>

          <div v-else class="clarity-card p-8 text-center text-sm text-ink-muted">
            {{ t('taskDetail.noTaskSelected') }}
          </div>
        </div>
      </div>
    </main>
  </div>
</template>
