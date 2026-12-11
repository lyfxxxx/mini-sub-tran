<script setup lang="ts">
import { computed, reactive } from 'vue';
import {
  ChevronRight,
  Cpu,
  Moon,
  Plus,
  Settings,
  Sliders,
  Subtitles,
  Sun,
} from 'lucide-vue-next';
import type { TaskHistoryItem, TaskStatus } from '@/bindings';
import AccordionPanel from '@/components/AccordionPanel.vue';
import { useI18n } from '@/composables/useI18n';
import { useTheme } from '@/composables/useTheme';
import { useAppStore, type WorkspaceView } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';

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
const appStore = useAppStore();
const configStore = useConfigStore();

const collapsedBatches = reactive<Record<string, boolean>>({});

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
      <div class="px-2 pt-2.5 pb-1 text-xs font-medium text-ink-muted">
        {{ t('nav.historySection') }}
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
                <button
                  v-for="child in entry.items"
                  :key="child.id"
                  type="button"
                  :data-testid="`history-task-${child.id}`"
                  class="w-full flex items-start gap-2 pl-2 pr-2 py-1.5 rounded-[10px] text-left interactive-press"
                  :class="
                    appStore.activeView === 'task-detail' && appStore.selectedTaskId === child.id
                      ? 'bg-active-bg text-active-fg font-medium'
                      : 'text-ink hover:bg-hover-bg'
                  "
                  @click="appStore.openTask(child.id)"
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
              </div>
            </AccordionPanel>
          </div>

          <!-- Standalone task -->
          <button
            v-else
            type="button"
            :data-testid="`history-task-${entry.item.id}`"
            class="w-full flex items-start gap-2 pl-2 pr-2 py-1.5 rounded-[10px] text-left interactive-press"
            :class="
              appStore.activeView === 'task-detail' && appStore.selectedTaskId === entry.item.id
                ? 'bg-active-bg text-active-fg font-medium'
                : 'text-ink hover:bg-hover-bg'
            "
            @click="appStore.openTask(entry.item.id)"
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
        </template>
      </div>
    </section>
  </aside>
</template>
