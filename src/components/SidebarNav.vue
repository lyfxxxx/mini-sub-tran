<script setup lang="ts">
import { computed, reactive } from 'vue';
import {
  ChevronDown,
  ChevronRight,
  Cpu,
  Film,
  Layers,
  Plus,
  Settings,
  Sliders,
} from 'lucide-vue-next';
import type { TaskHistoryItem } from '@/bindings';
import { useI18n } from '@/composables/useI18n';
import { useAppStore, type WorkspaceView } from '@/stores/useAppStore';
import { statusBadgeClass } from '@/utils/format';

type HistoryEntry =
  | { kind: 'standalone'; item: TaskHistoryItem }
  | { kind: 'batch'; batchId: string; batchName: string | null; items: TaskHistoryItem[] };

const { t } = useI18n();
const appStore = useAppStore();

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
</script>

<template>
  <aside
    class="w-[264px] shrink-0 h-full flex flex-col bg-sidebar border-r border-hairline select-none"
  >
    <div class="p-3.5 pb-2 space-y-3 border-b border-hairline">
      <div class="flex items-center justify-between px-1">
        <span class="text-sm font-semibold tracking-tight text-ink">{{ t('app.name') }}</span>
        <span
          class="text-[11px] font-medium px-2 py-0.5 rounded-full bg-accent-soft text-ink-secondary"
        >
          {{ t('app.statusReady') }}
        </span>
      </div>

      <button
        type="button"
        data-testid="nav-new-task"
        class="btn-accent w-full flex items-center justify-center gap-2 px-3.5 py-2.5 text-sm font-medium shadow-clarity"
        :class="appStore.activeView === 'new-task' ? 'ring-2 ring-hairline-strong' : ''"
        @click="appStore.navigateTo('new-task')"
      >
        <Plus class="w-4 h-4 shrink-0" />
        <span>{{ t('nav.newTask') }}</span>
      </button>

      <nav data-testid="nav-config-section" class="space-y-1 pt-1">
        <div class="px-2 pb-1 text-[11px] font-medium uppercase tracking-wider text-ink-muted">
          {{ t('nav.configSection') }}
        </div>

        <button
          type="button"
          data-testid="nav-presets"
          class="w-full flex items-center gap-2.5 px-3 py-2 rounded-[10px] text-sm font-medium transition-colors"
          :style="
            isConfigActive('presets')
              ? { backgroundColor: 'var(--accent)', color: 'var(--accent-fg)' }
              : undefined
          "
          :class="
            isConfigActive('presets')
              ? 'shadow-clarity'
              : 'text-ink-secondary hover:bg-surface-muted hover:text-ink'
          "
          @click="appStore.navigateTo('presets')"
        >
          <Sliders class="w-4 h-4 shrink-0" />
          <span class="truncate">{{ t('nav.workflowPresets') }}</span>
        </button>

        <button
          type="button"
          data-testid="nav-models"
          class="w-full flex items-center gap-2.5 px-3 py-2 rounded-[10px] text-sm font-medium transition-colors"
          :style="
            isConfigActive('models')
              ? { backgroundColor: 'var(--accent)', color: 'var(--accent-fg)' }
              : undefined
          "
          :class="
            isConfigActive('models')
              ? 'shadow-clarity'
              : 'text-ink-secondary hover:bg-surface-muted hover:text-ink'
          "
          @click="appStore.navigateTo('models')"
        >
          <Cpu class="w-4 h-4 shrink-0" />
          <span class="truncate">{{ t('nav.modelsEngines') }}</span>
        </button>

        <button
          type="button"
          data-testid="nav-settings"
          class="w-full flex items-center gap-2.5 px-3 py-2 rounded-[10px] text-sm font-medium transition-colors"
          :style="
            isConfigActive('settings')
              ? { backgroundColor: 'var(--accent)', color: 'var(--accent-fg)' }
              : undefined
          "
          :class="
            isConfigActive('settings')
              ? 'shadow-clarity'
              : 'text-ink-secondary hover:bg-surface-muted hover:text-ink'
          "
          @click="appStore.navigateTo('settings')"
        >
          <Settings class="w-4 h-4 shrink-0" />
          <span class="truncate">{{ t('nav.settings') }}</span>
        </button>
      </nav>
    </div>

    <section
      data-testid="nav-history-section"
      class="flex-1 min-h-0 overflow-y-auto p-3 space-y-2"
    >
      <div class="px-2 text-[11px] font-medium uppercase tracking-wider text-ink-muted">
        {{ t('nav.historySection') }}
      </div>

      <div
        v-if="groupedHistory.length === 0"
        class="px-3 py-6 text-center text-xs text-ink-muted rounded-[12px] border border-dashed border-hairline"
      >
        {{ t('nav.emptyHistory') }}
      </div>

      <div v-else class="space-y-1.5">
        <template
          v-for="entry in groupedHistory"
          :key="entry.kind === 'batch' ? `batch-${entry.batchId}` : `task-${entry.item.id}`"
        >
          <!-- Batch group -->
          <div
            v-if="entry.kind === 'batch'"
            class="rounded-[12px] border border-hairline bg-surface/60 overflow-hidden"
          >
            <div class="flex items-center gap-1 px-2 py-1.5">
              <button
                type="button"
                :data-testid="`toggle-batch-${entry.batchId}`"
                :aria-label="isBatchCollapsed(entry.batchId) ? t('nav.expand') : t('nav.collapse')"
                class="p-1 rounded-[8px] text-ink-muted hover:text-ink hover:bg-surface-muted"
                @click.stop="toggleBatchCollapse(entry.batchId)"
              >
                <ChevronRight v-if="isBatchCollapsed(entry.batchId)" class="w-3.5 h-3.5" />
                <ChevronDown v-else class="w-3.5 h-3.5" />
              </button>

              <button
                type="button"
                :data-testid="`history-batch-${entry.batchId}`"
                class="flex-1 min-w-0 flex items-center justify-between gap-2 px-2 py-1 rounded-[8px] text-left text-xs font-medium transition-colors"
                :style="
                  appStore.activeView === 'batch' && appStore.selectedBatchId === entry.batchId
                    ? { backgroundColor: 'var(--accent)', color: 'var(--accent-fg)' }
                    : undefined
                "
                :class="
                  appStore.activeView === 'batch' && appStore.selectedBatchId === entry.batchId
                    ? ''
                    : 'text-ink hover:bg-surface-muted'
                "
                @click="appStore.openBatch(entry.batchId)"
              >
                <span class="flex items-center gap-1.5 min-w-0">
                  <Layers class="w-3.5 h-3.5 shrink-0" />
                  <span class="truncate">
                    {{ entry.batchName || t('nav.batchGroup', { count: entry.items.length }) }}
                  </span>
                </span>
                <span class="tabular-nums text-[11px] opacity-80 shrink-0">
                  {{ entry.items.length }}
                </span>
              </button>
            </div>

            <div v-if="!isBatchCollapsed(entry.batchId)" class="pl-5 pr-1.5 pb-1.5 space-y-1">
              <button
                v-for="child in entry.items"
                :key="child.id"
                type="button"
                :data-testid="`history-task-${child.id}`"
                class="w-full flex flex-col gap-1 px-2.5 py-1.5 rounded-[10px] text-left transition-colors"
                :style="
                  appStore.activeView === 'task-detail' && appStore.selectedTaskId === child.id
                    ? { backgroundColor: 'var(--accent)', color: 'var(--accent-fg)' }
                    : undefined
                "
                :class="
                  appStore.activeView === 'task-detail' && appStore.selectedTaskId === child.id
                    ? ''
                    : 'hover:bg-surface-muted text-ink'
                "
                @click="appStore.openTask(child.id)"
              >
                <span class="text-xs font-medium truncate">{{ child.title }}</span>
                <span class="flex items-center justify-between gap-1 text-[11px]">
                  <span class="opacity-75 truncate tabular-nums">{{ formatLangPair(child) }}</span>
                  <span
                    class="px-1.5 py-0.5 rounded-full border text-[10px] font-medium shrink-0"
                    :class="
                      appStore.activeView === 'task-detail' && appStore.selectedTaskId === child.id
                        ? 'border-current/30 bg-black/10'
                        : statusBadgeClass(child.status)
                    "
                  >
                    {{ t(`status.${child.status}`) }}
                  </span>
                </span>
              </button>
            </div>
          </div>

          <!-- Standalone task -->
          <button
            v-else
            type="button"
            :data-testid="`history-task-${entry.item.id}`"
            class="w-full flex flex-col gap-1 px-3 py-2 rounded-[12px] border text-left transition-colors"
            :style="
              appStore.activeView === 'task-detail' && appStore.selectedTaskId === entry.item.id
                ? {
                    backgroundColor: 'var(--accent)',
                    color: 'var(--accent-fg)',
                    borderColor: 'var(--accent)',
                  }
                : undefined
            "
            :class="
              appStore.activeView === 'task-detail' && appStore.selectedTaskId === entry.item.id
                ? 'shadow-clarity'
                : 'border-hairline bg-surface/70 hover:bg-surface-muted text-ink'
            "
            @click="appStore.openTask(entry.item.id)"
          >
            <span class="flex items-center gap-1.5 min-w-0">
              <Film class="w-3.5 h-3.5 shrink-0 opacity-75" />
              <span class="text-xs font-medium truncate">{{ entry.item.title }}</span>
            </span>
            <span class="flex items-center justify-between gap-2 text-[11px]">
              <span class="opacity-75 truncate tabular-nums">{{ formatLangPair(entry.item) }}</span>
              <span
                class="px-1.5 py-0.5 rounded-full border text-[10px] font-medium shrink-0"
                :class="
                  appStore.activeView === 'task-detail' &&
                  appStore.selectedTaskId === entry.item.id
                    ? 'border-current/30 bg-black/10'
                    : statusBadgeClass(entry.item.status)
                "
              >
                {{ t(`status.${entry.item.status}`) }}
              </span>
            </span>
          </button>
        </template>
      </div>
    </section>
  </aside>
</template>
