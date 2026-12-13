<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue';
import {
  AlertTriangle,
  ChevronRight,
  Cpu,
  FolderOpen,
  Moon,
  Plus,
  Settings,
  ShieldCheck,
  Sliders,
  Subtitles,
  Sun,
  Trash2,
  X,
} from 'lucide-vue-next';
import { apiClient } from '@/api/client';
import type { TaskHistoryItem, TaskStatus } from '@/bindings';
import AccordionPanel from '@/components/AccordionPanel.vue';
import { useEscapeToClose } from '@/composables/useEscapeToClose';
import { useI18n } from '@/composables/useI18n';
import { useTheme } from '@/composables/useTheme';
import { useTooltip } from '@/composables/useTooltip';
import { useAppStore, type WorkspaceView } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import { useTaskStore } from '@/stores/useTaskStore';
import { formatBytes } from '@/utils/format';

type HistoryEntry =
  | { kind: 'standalone'; item: TaskHistoryItem }
  | { kind: 'batch'; batchId: string; batchName: string | null; items: TaskHistoryItem[] };

const STATUS_DOT_CLASSES: Record<TaskStatus, string> = {
  pending: 'bg-ink-muted/60',
  running: 'bg-accent animate-status-pulse',
  paused: 'bg-amber-500',
  awaiting_review: 'bg-sky-500',
  completed: 'bg-emerald-500',
  failed: 'bg-rose-500',
  cancelled: 'bg-ink-muted',
};

const { t } = useI18n();

/** Readiness badge tone -> dot colour. Never uses a solid accent fill (UI-Q5). */
const readinessDotClass = computed(() => {
  switch (configStore.readiness.badgeTone) {
    case 'ready':
      return 'bg-emerald-500';
    case 'failed':
      return 'bg-rose-500';
    default:
      return 'bg-amber-500';
  }
});

const readinessBadgeLabel = computed(() => {
  const readiness = configStore.readiness;
  switch (readiness.badgeTone) {
    case 'ready':
      return t('readiness.badgeReady');
    case 'failed':
      return t('readiness.badgeFailed');
    default:
      return t('readiness.badgePending', {
        count: readiness.pendingCount + readiness.failedCount,
      });
  }
});
const { resolvedTheme, applyTheme } = useTheme();
const { showTooltip, hideTooltip } = useTooltip();
const appStore = useAppStore();
const configStore = useConfigStore();
const taskStore = useTaskStore();

const collapsedBatches = reactive<Record<string, boolean>>({});
const manageMode = ref(false);
const selectedTaskIds = ref<string[]>([]);
const deleteTargetItems = ref<TaskHistoryItem[]>([]);
const deleting = ref(false);

const hasRunningDeleteTarget = computed(() =>
  deleteTargetItems.value.some((item) => item.status === 'running'),
);

const allSelected = computed(
  () =>
    appStore.history.length > 0 &&
    selectedTaskIds.value.length === appStore.history.length,
);

watch(
  () => appStore.history,
  (items) => {
    const validIds = new Set(items.map((item) => item.id));
    selectedTaskIds.value = selectedTaskIds.value.filter((id) => validIds.has(id));
    if (items.length === 0) {
      manageMode.value = false;
    }
  },
);

useEscapeToClose(
  () => deleteTargetItems.value.length > 0,
  () => {
    deleteTargetItems.value = [];
  },
  () => !deleting.value,
);

function toggleManageMode(): void {
  manageMode.value = !manageMode.value;
  selectedTaskIds.value = [];
}

function isTaskSelected(taskId: string): boolean {
  return selectedTaskIds.value.includes(taskId);
}

function toggleTaskSelected(taskId: string): void {
  if (isTaskSelected(taskId)) {
    selectedTaskIds.value = selectedTaskIds.value.filter((id) => id !== taskId);
  } else {
    selectedTaskIds.value = [...selectedTaskIds.value, taskId];
  }
}

function toggleSelectAll(): void {
  if (allSelected.value) {
    selectedTaskIds.value = [];
  } else {
    selectedTaskIds.value = appStore.history.map((item) => item.id);
  }
}

function isTaskRowActive(taskId: string): boolean {
  return appStore.activeView === 'task-detail' && appStore.selectedTaskId === taskId;
}

function onTaskRowClick(item: TaskHistoryItem): void {
  if (manageMode.value) {
    toggleTaskSelected(item.id);
    return;
  }
  appStore.openTask(item.id);
}

async function revealSourceMedia(item: TaskHistoryItem): Promise<void> {
  if (!item.source_media_path) {
    return;
  }
  hideTooltip(true);
  appStore.clearError();
  try {
    await apiClient.revealInFileManager(item.source_media_path);
  } catch (err) {
    appStore.setError(err);
  }
}

function requestDeleteTasks(items: TaskHistoryItem[]): void {
  if (items.length === 0 || deleting.value) {
    return;
  }
  hideTooltip(true);
  deleteTargetItems.value = items;
}

function requestBatchDelete(): void {
  const selected = new Set(selectedTaskIds.value);
  const targets = appStore.history.filter((item) => selected.has(item.id));
  requestDeleteTasks(targets);
}

function closeDeleteModal(): void {
  if (!deleting.value) {
    deleteTargetItems.value = [];
  }
}

async function confirmDeleteTasks(): Promise<void> {
  const targets = deleteTargetItems.value;
  if (targets.length === 0 || deleting.value) {
    return;
  }
  deleting.value = true;
  appStore.clearError();
  try {
    const result =
      targets.length === 1
        ? await taskStore.deleteTask(targets[0].id)
        : await taskStore.deleteTasksBatch(targets.map((item) => item.id));
    if (result.deleted_ids.length > 0) {
      const count = result.deleted_ids.length;
      appStore.notice =
        result.freed_bytes > 0
          ? {
              key: 'nav.deleteModal.deletedWithFreed',
              tone: 'success',
              params: { count, size: formatBytes(result.freed_bytes) },
            }
          : {
              key: 'nav.deleteModal.deleted',
              tone: 'success',
              params: { count },
            };
    }
    deleteTargetItems.value = [];
    if (manageMode.value && selectedTaskIds.value.length === 0) {
      manageMode.value = false;
    }
  } catch (err) {
    appStore.setError(err);
  } finally {
    deleting.value = false;
  }
}

function onActionEnter(event: MouseEvent | FocusEvent, text: string): void {
  const el = event.currentTarget as HTMLElement | null;
  if (el) {
    showTooltip(el, text, { placement: 'top' });
  }
}

function onActionLeave(): void {
  hideTooltip();
}

const groupedHistory = computed<HistoryEntry[]>(() => {
  const entries: HistoryEntry[] = [];
  const batchMap = new Map<string, Extract<HistoryEntry, { kind: 'batch' }>>();

  for (const item of appStore.history) {
    if (!item.batch_id) {
      entries.push({ kind: 'standalone', item });
      continue;
    }
    let group = batchMap.get(item.batch_id);
    if (!group) {
      group = {
        kind: 'batch',
        batchId: item.batch_id,
        batchName: item.batch_name,
        items: [],
      };
      batchMap.set(item.batch_id, group);
      entries.push(group);
    }
    group.items.push(item);
  }
  return entries;
});

function isConfigActive(view: WorkspaceView): boolean {
  return appStore.activeView === view;
}

function toggleBatchCollapse(batchId: string): void {
  collapsedBatches[batchId] = !collapsedBatches[batchId];
}

function isBatchCollapsed(batchId: string): boolean {
  return Boolean(collapsedBatches[batchId]);
}

function formatLangPair(item: TaskHistoryItem): string {
  const src = item.source_language?.trim() || 'auto';
  return `${src.toUpperCase()} → ${item.target_language}`;
}

function statusDotClass(status: TaskStatus): string {
  return STATUS_DOT_CLASSES[status] ?? STATUS_DOT_CLASSES.pending;
}

function toggleTheme(): void {
  const nextMode: 'light' | 'dark' = resolvedTheme.value === 'dark' ? 'light' : 'dark';
  applyTheme(nextMode, configStore.settings.accent_color);
  configStore
    .saveSettings({ ...configStore.settings, theme_mode: nextMode })
    .catch((err) => appStore.setError(err));
}
</script>

<template>
  <aside
    class="w-[212px] xl:w-[236px] shrink-0 h-full flex flex-col bg-sidebar border-r border-hairline select-none"
  >
    <!-- Brand + quick light/dark toggle -->
    <div class="h-12 shrink-0 px-3.5 flex items-center justify-between border-b border-hairline">
      <div class="flex items-center gap-2 min-w-0 font-semibold text-sm text-ink">
        <span
          class="w-[22px] h-[22px] rounded-md inline-flex items-center justify-center shrink-0 bg-accent text-accent-fg"
        >
          <Subtitles class="w-3.5 h-3.5" />
        </span>
        <span class="truncate whitespace-nowrap">{{ t('app.name') }}</span>
      </div>

      <button
        type="button"
        data-testid="quick-theme-btn"
        :aria-label="t('nav.toggleTheme')"
        :title="t('nav.toggleTheme')"
        class="p-1.5 rounded-[8px] text-ink-muted hover:text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] shrink-0 interactive-press-sm"
        @click="toggleTheme"
      >
        <Moon v-if="resolvedTheme !== 'dark'" class="w-4 h-4" />
        <Sun v-else class="w-4 h-4" />
      </button>
    </div>

    <!-- Primary CTA -->
    <div class="p-3 pb-2 shrink-0">
      <button
        type="button"
        data-testid="nav-new-task"
        class="btn-accent w-full flex items-center justify-center gap-2 px-3.5 py-2.5 text-sm font-medium shadow-clarity"
        @click="appStore.navigateTo('new-task')"
      >
        <Plus class="w-4 h-4 shrink-0" />
        <span>{{ t('nav.newTask') }}</span>
      </button>
    </div>

    <!-- Workspace configuration (pinned above history) -->
    <nav
      data-testid="nav-config-section"
      class="px-2 pb-2.5 shrink-0 flex flex-col gap-0.5 border-b border-hairline"
      :aria-label="t('nav.configSection')"
    >
      <div class="px-2 pt-1.5 pb-1 text-xs font-medium text-ink-muted">
        {{ t('nav.configSection') }}
      </div>

      <button
        type="button"
        data-testid="nav-presets"
        class="w-full flex items-center gap-2.5 px-3 py-2 rounded-[10px] text-[13px] interactive-press"
        :class="
          isConfigActive('presets')
            ? 'bg-active-bg text-active-fg font-medium'
            : 'text-ink-secondary hover:bg-hover-bg hover:text-ink'
        "
        @click="appStore.navigateTo('presets')"
      >
        <Sliders class="w-4 h-4 shrink-0" />
        <span class="truncate">{{ t('nav.workflowPresets') }}</span>
      </button>

      <button
        type="button"
        data-testid="nav-models"
        class="w-full flex items-center gap-2.5 px-3 py-2 rounded-[10px] text-[13px] interactive-press"
        :class="
          isConfigActive('models')
            ? 'bg-active-bg text-active-fg font-medium'
            : 'text-ink-secondary hover:bg-hover-bg hover:text-ink'
        "
        @click="appStore.navigateTo('models')"
      >
        <Cpu class="w-4 h-4 shrink-0" />
        <span class="truncate">{{ t('nav.modelsEngines') }}</span>
        <span
          data-testid="sidebar-models-badge"
          class="ml-auto inline-flex items-center gap-1 px-1.5 py-0.5 rounded-full border border-hairline bg-surface text-xs font-medium text-ink-secondary shrink-0"
        >
          <span class="w-1.5 h-1.5 rounded-full shrink-0" :class="readinessDotClass" aria-hidden="true" />
          <span data-testid="sidebar-models-badge-label" class="whitespace-nowrap">
            {{ readinessBadgeLabel }}
          </span>
        </span>
      </button>

      <button
        type="button"
        data-testid="nav-settings"
        class="w-full flex items-center gap-2.5 px-3 py-2 rounded-[10px] text-[13px] interactive-press"
        :class="
          isConfigActive('settings')
            ? 'bg-active-bg text-active-fg font-medium'
            : 'text-ink-secondary hover:bg-hover-bg hover:text-ink'
        "
        @click="appStore.navigateTo('settings')"
      >
        <Settings class="w-4 h-4 shrink-0" />
        <span class="truncate">{{ t('nav.settings') }}</span>
      </button>
    </nav>

    <!-- History: flat navigation rows, scrolls independently -->
    <section data-testid="nav-history-section" class="flex-1 min-h-0 overflow-y-auto thin-scroll px-2 pb-3">
      <div class="px-2 pt-2.5 pb-1 flex items-center justify-between gap-2">
        <span class="text-xs font-medium text-ink-muted truncate">
          {{ t('nav.historySection') }}
        </span>
        <button
          v-if="appStore.history.length > 0"
          type="button"
          data-testid="sidebar-manage-btn"
          class="px-1.5 py-0.5 rounded-[6px] text-xs font-medium text-ink-secondary hover:bg-hover-bg hover:text-ink shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="toggleManageMode"
        >
          {{ manageMode ? t('common.done') : t('nav.manageHistory') }}
        </button>
      </div>

      <div
        v-if="manageMode && appStore.history.length > 0"
        data-testid="sidebar-batch-toolbar"
        class="mx-1 mb-1.5 px-2 py-1.5 rounded-[9px] border border-hairline bg-surface flex items-center justify-between gap-2 text-xs"
      >
        <button
          type="button"
          data-testid="sidebar-select-all-btn"
          class="text-xs font-medium text-ink-secondary hover:text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] rounded-[4px] px-1"
          @click="toggleSelectAll"
        >
          {{ allSelected ? t('nav.clearSelection') : t('nav.selectAll') }}
        </button>
        <button
          type="button"
          data-testid="sidebar-batch-delete-btn"
          :disabled="selectedTaskIds.length === 0"
          class="inline-flex items-center gap-1 px-2 py-0.5 rounded-[6px] bg-rose-500/12 text-rose-700 dark:text-rose-300 font-medium hover:bg-rose-500/20 disabled:opacity-40 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="requestBatchDelete"
        >
          <Trash2 class="w-3 h-3" />
          <span>{{ t('nav.deleteSelected', { count: selectedTaskIds.length }) }}</span>
        </button>
      </div>

      <div
        v-if="groupedHistory.length === 0"
        class="px-3 py-6 text-center text-xs text-ink-muted"
      >
        {{ t('nav.emptyHistory') }}
      </div>

      <div v-else class="flex flex-col gap-0.5">
        <template
          v-for="entry in groupedHistory"
          :key="entry.kind === 'batch' ? `batch-${entry.batchId}` : `task-${entry.item.id}`"
        >
          <!-- Batch group -->
          <div
            v-if="entry.kind === 'batch'"
            class="flex flex-col"
            :data-open="isBatchCollapsed(entry.batchId) ? 'false' : 'true'"
          >
            <div
              class="flex items-center gap-0.5 rounded-[10px] pr-1 hover:bg-hover-bg transition-colors"
            >
              <button
                type="button"
                :data-testid="`toggle-batch-${entry.batchId}`"
                :aria-label="isBatchCollapsed(entry.batchId) ? t('nav.expand') : t('nav.collapse')"
                :title="isBatchCollapsed(entry.batchId) ? t('nav.expand') : t('nav.collapse')"
                :aria-expanded="!isBatchCollapsed(entry.batchId)"
                class="w-6 h-6 inline-flex items-center justify-center rounded-[8px] text-ink-muted hover:text-ink shrink-0 interactive-press-sm"
                @click.stop="toggleBatchCollapse(entry.batchId)"
              >
                <ChevronRight class="w-3.5 h-3.5 chevron-rotate" />
              </button>

              <button
                type="button"
                :data-testid="`history-batch-${entry.batchId}`"
                class="flex-1 min-w-0 flex items-center gap-2 py-1.5 pr-1 text-left text-[13px] font-medium interactive-press"
                :class="
                  appStore.activeView === 'batch' && appStore.selectedBatchId === entry.batchId
                    ? 'bg-active-bg text-active-fg'
                    : 'text-ink-secondary hover:text-ink'
                "
                @click="appStore.openBatch(entry.batchId)"
              >
                <span class="w-2 h-2 rounded-full shrink-0 bg-sky-500" aria-hidden="true" />
                <span class="truncate flex-1">
                  {{ entry.batchName || t('nav.batchGroup', { count: entry.items.length }) }}
                </span>
                <span class="tabular-nums text-xs text-ink-muted shrink-0">
                  {{ entry.items.length }}
                </span>
              </button>
            </div>

            <AccordionPanel :open="!isBatchCollapsed(entry.batchId)" class="pl-4 mb-1">
              <div class="flex flex-col gap-0.5">
                <div
                  v-for="child in entry.items"
                  :key="child.id"
                  class="group relative flex items-center gap-0.5 rounded-[10px] transition-colors"
                  :class="
                    isTaskRowActive(child.id)
                      ? 'bg-active-bg text-active-fg font-medium'
                      : 'text-ink hover:bg-hover-bg'
                  "
                >
                  <input
                    v-if="manageMode"
                    type="checkbox"
                    :data-testid="`select-history-task-${child.id}`"
                    :checked="isTaskSelected(child.id)"
                    :aria-label="child.title"
                    class="ml-1.5 h-3.5 w-3.5 rounded border-hairline accent-[var(--accent)] shrink-0"
                    @change="toggleTaskSelected(child.id)"
                  />
                  <button
                    type="button"
                    :data-testid="`history-task-${child.id}`"
                    class="flex-1 min-w-0 flex items-start gap-2 pl-2 pr-1.5 py-1.5 rounded-[10px] text-left interactive-press"
                    @click="onTaskRowClick(child)"
                  >
                    <span
                      class="w-2 h-2 rounded-full shrink-0 mt-1.5"
                      :class="statusDotClass(child.status)"
                      aria-hidden="true"
                    />
                    <span class="min-w-0 flex-1">
                      <span class="block truncate text-[13px] leading-tight">{{ child.title }}</span>
                      <span class="block truncate text-xs text-ink-muted tabular-nums leading-tight mt-0.5">
                        {{ formatLangPair(child) }}
                      </span>
                    </span>
                    <span class="sr-only">{{ t(`status.${child.status}`) }}</span>
                  </button>
                  <div
                    v-if="!manageMode"
                    class="shrink-0 flex items-center gap-0.5 pr-1 opacity-0 group-hover:opacity-100 group-focus-within:opacity-100 focus-within:opacity-100 transition-opacity duration-fast"
                  >
                    <button
                      v-if="child.source_media_path"
                      type="button"
                      :data-testid="`reveal-task-${child.id}`"
                      :aria-label="t('nav.revealSourceMedia')"
                      class="p-1 rounded-[6px] text-ink-muted hover:text-ink hover:bg-surface-muted focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                      @click.stop="revealSourceMedia(child)"
                      @mouseenter="onActionEnter($event, t('nav.revealSourceMedia'))"
                      @mouseleave="onActionLeave"
                      @focus="onActionEnter($event, t('nav.revealSourceMedia'))"
                      @blur="onActionLeave"
                    >
                      <FolderOpen class="w-3.5 h-3.5" />
                    </button>
                    <button
                      type="button"
                      :data-testid="`delete-task-${child.id}`"
                      :aria-label="t('nav.deleteTask')"
                      class="p-1 rounded-[6px] text-ink-muted hover:text-rose-600 dark:hover:text-rose-400 hover:bg-rose-500/10 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                      @click.stop="requestDeleteTasks([child])"
                      @mouseenter="onActionEnter($event, t('nav.deleteTask'))"
                      @mouseleave="onActionLeave"
                      @focus="onActionEnter($event, t('nav.deleteTask'))"
                      @blur="onActionLeave"
                    >
                      <Trash2 class="w-3.5 h-3.5" />
                    </button>
                  </div>
                </div>
              </div>
            </AccordionPanel>
          </div>

          <!-- Standalone task -->
          <div
            v-else
            class="group relative flex items-center gap-0.5 rounded-[10px] transition-colors"
            :class="
              isTaskRowActive(entry.item.id)
                ? 'bg-active-bg text-active-fg font-medium'
                : 'text-ink hover:bg-hover-bg'
            "
          >
            <input
              v-if="manageMode"
              type="checkbox"
              :data-testid="`select-history-task-${entry.item.id}`"
              :checked="isTaskSelected(entry.item.id)"
              :aria-label="entry.item.title"
              class="ml-1.5 h-3.5 w-3.5 rounded border-hairline accent-[var(--accent)] shrink-0"
              @change="toggleTaskSelected(entry.item.id)"
            />
            <button
              type="button"
              :data-testid="`history-task-${entry.item.id}`"
              class="flex-1 min-w-0 flex items-start gap-2 pl-2 pr-1.5 py-1.5 rounded-[10px] text-left interactive-press"
              @click="onTaskRowClick(entry.item)"
            >
              <span
                class="w-2 h-2 rounded-full shrink-0 mt-1.5"
                :class="statusDotClass(entry.item.status)"
                aria-hidden="true"
              />
              <span class="min-w-0 flex-1">
                <span class="block truncate text-[13px] leading-tight">{{ entry.item.title }}</span>
                <span class="block truncate text-xs text-ink-muted tabular-nums leading-tight mt-0.5">
                  {{ formatLangPair(entry.item) }}
                </span>
              </span>
              <span class="sr-only">{{ t(`status.${entry.item.status}`) }}</span>
            </button>
            <div
              v-if="!manageMode"
              class="shrink-0 flex items-center gap-0.5 pr-1 opacity-0 group-hover:opacity-100 group-focus-within:opacity-100 focus-within:opacity-100 transition-opacity duration-fast"
            >
              <button
                v-if="entry.item.source_media_path"
                type="button"
                :data-testid="`reveal-task-${entry.item.id}`"
                :aria-label="t('nav.revealSourceMedia')"
                class="p-1 rounded-[6px] text-ink-muted hover:text-ink hover:bg-surface-muted focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click.stop="revealSourceMedia(entry.item)"
                @mouseenter="onActionEnter($event, t('nav.revealSourceMedia'))"
                @mouseleave="onActionLeave"
                @focus="onActionEnter($event, t('nav.revealSourceMedia'))"
                @blur="onActionLeave"
              >
                <FolderOpen class="w-3.5 h-3.5" />
              </button>
              <button
                type="button"
                :data-testid="`delete-task-${entry.item.id}`"
                :aria-label="t('nav.deleteTask')"
                class="p-1 rounded-[6px] text-ink-muted hover:text-rose-600 dark:hover:text-rose-400 hover:bg-rose-500/10 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click.stop="requestDeleteTasks([entry.item])"
                @mouseenter="onActionEnter($event, t('nav.deleteTask'))"
                @mouseleave="onActionLeave"
                @focus="onActionEnter($event, t('nav.deleteTask'))"
                @blur="onActionLeave"
              >
                <Trash2 class="w-3.5 h-3.5" />
              </button>
            </div>
          </div>
        </template>
      </div>
    </section>

    <Teleport to="body">
      <Transition name="modal">
        <div
          v-if="deleteTargetItems.length > 0"
          class="fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-4"
          @click.self="closeDeleteModal"
        >
          <div
            data-testid="delete-task-modal"
            role="dialog"
            aria-modal="true"
            aria-labelledby="delete-task-modal-title"
            class="clarity-panel w-full max-w-md p-5 space-y-4"
          >
            <div class="flex items-start justify-between gap-3">
              <div class="flex items-start gap-3 min-w-0">
                <span class="w-9 h-9 rounded-[10px] bg-rose-500/12 text-rose-600 dark:text-rose-400 flex items-center justify-center shrink-0">
                  <Trash2 class="w-4 h-4" />
                </span>
                <div class="min-w-0">
                  <h3 id="delete-task-modal-title" class="text-base font-semibold text-ink break-words">
                    {{
                      deleteTargetItems.length === 1
                        ? t('nav.deleteModal.singleTitle', { title: deleteTargetItems[0].title })
                        : t('nav.deleteModal.batchTitle', { count: deleteTargetItems.length })
                    }}
                  </h3>
                </div>
              </div>
              <button
                type="button"
                :aria-label="t('common.cancel')"
                :disabled="deleting"
                class="p-1 rounded-[8px] text-ink-muted hover:text-ink hover:bg-hover-bg disabled:opacity-40"
                @click="closeDeleteModal"
              >
                <X class="w-4 h-4" />
              </button>
            </div>

            <div
              data-testid="delete-task-safe-notice"
              class="flex items-start gap-2.5 px-3.5 py-2.5 rounded-[10px] border border-emerald-500/25 bg-emerald-500/10 text-xs text-emerald-700 dark:text-emerald-300 leading-relaxed"
            >
              <ShieldCheck class="w-4 h-4 shrink-0 mt-0.5" />
              <span>{{ t('nav.deleteModal.safeNotice') }}</span>
            </div>

            <div
              v-if="hasRunningDeleteTarget"
              data-testid="delete-task-running-warning"
              class="flex items-start gap-2.5 px-3.5 py-2.5 rounded-[10px] border border-amber-500/30 bg-amber-500/12 text-xs text-amber-700 dark:text-amber-300 leading-relaxed"
            >
              <AlertTriangle class="w-4 h-4 shrink-0 mt-0.5" />
              <span>{{ t('nav.deleteModal.runningWarning') }}</span>
            </div>

            <div class="flex items-center justify-end gap-2 pt-1">
              <button
                type="button"
                data-testid="delete-task-cancel-btn"
                :disabled="deleting"
                class="px-3.5 py-2 rounded-[10px] border border-hairline text-xs font-medium text-ink-secondary hover:bg-hover-bg disabled:opacity-40 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click="closeDeleteModal"
              >
                {{ t('common.cancel') }}
              </button>
              <button
                type="button"
                data-testid="delete-task-confirm-btn"
                :disabled="deleting"
                class="px-4 py-2 rounded-[10px] bg-rose-600 text-white text-xs font-semibold hover:bg-rose-700 disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-rose-500"
                @click="confirmDeleteTasks"
              >
                {{ deleting ? t('nav.deleteModal.deleting') : t('nav.deleteModal.confirm') }}
              </button>
            </div>
          </div>
        </div>
      </Transition>
    </Teleport>
  </aside>
</template>
