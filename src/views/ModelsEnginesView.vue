<script setup lang="ts">
import { computed, watch } from 'vue';
import AsrConfigModule from '@/components/config-modules/AsrConfigModule.vue';
import BaseEnginesModule from '@/components/config-modules/BaseEnginesModule.vue';
import LlmConfigModule from '@/components/config-modules/LlmConfigModule.vue';
import WorkspaceHeader from '@/components/WorkspaceHeader.vue';
import { useI18n } from '@/composables/useI18n';
import { useAppStore, type ModelsTab } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import type { ReadinessStatus } from '@/utils/readiness';

const { t } = useI18n();
const appStore = useAppStore();
const configStore = useConfigStore();

/** Dependency order: media engines first, then ASR, then the LLM. */
const modelTabs: Array<{ id: ModelsTab; testId: string; labelKey: string }> = [
  { id: 'engines', testId: 'models-tab-engines', labelKey: 'models.tabs.engines' },
  { id: 'asr', testId: 'models-tab-asr', labelKey: 'models.tabs.asr' },
  { id: 'llm', testId: 'models-tab-llm', labelKey: 'models.tabs.llm' },
];

const activeTab = computed({
  get: () => appStore.activeModelsTab,
  set: (value: ModelsTab) => {
    appStore.activeModelsTab = value;
  },
});

watch(
  () => appStore.activeModelsTab,
  () => undefined,
  { immediate: true },
);

/** Semantic dot per dimension; never a solid `var(--accent)` fill (UI-Q5). */
const DOT_CLASSES: Record<ReadinessStatus, string> = {
  ready: 'bg-emerald-500',
  checking: 'bg-sky-500 animate-pulse',
  unverified: 'bg-amber-500',
  failed: 'bg-rose-500',
  missing: 'bg-amber-500',
  optional: 'bg-ink-muted',
};

const dotClassByTab = computed<Record<ModelsTab, string>>(() => ({
  engines: DOT_CLASSES[configStore.readiness.engines.status],
  asr: DOT_CLASSES[configStore.readiness.asr.status],
  llm: DOT_CLASSES[configStore.readiness.llm.status],
}));
</script>

<template>
  <div class="flex-1 min-h-0 flex flex-col overflow-hidden">
    <WorkspaceHeader :centered="true" :title="t('models.title')" :subtitle="t('models.subtitle')" />

    <div class="fluid-scroll flex-1 min-h-0 bg-app">
      <div class="stage-inner py-5 space-y-5">
        <div
          role="tablist"
          :aria-label="t('models.title')"
          class="inline-flex flex-wrap gap-1 p-1 rounded-[12px] bg-surface-muted border border-hairline max-w-full"
        >
          <button
            v-for="tab in modelTabs"
            :key="tab.id"
            type="button"
            role="tab"
            :data-testid="tab.testId"
            :aria-selected="activeTab === tab.id"
            class="inline-flex items-center gap-1.5 px-3.5 py-1.5 rounded-[9px] text-xs transition-[background-color,color,box-shadow] duration-fast ease-out-expo focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            :class="
              activeTab === tab.id
                ? 'bg-surface shadow-tab text-ink font-semibold'
                : 'text-ink-secondary hover:text-ink font-medium'
            "
            @click="activeTab = tab.id"
          >
            <span
              class="w-1.5 h-1.5 rounded-full shrink-0"
              :class="dotClassByTab[tab.id]"
              aria-hidden="true"
            />
            <span>{{ t(tab.labelKey) }}</span>
          </button>
        </div>

        <BaseEnginesModule v-if="activeTab === 'engines'" host="workbench" />
        <AsrConfigModule v-else-if="activeTab === 'asr'" host="workbench" />
        <LlmConfigModule v-else host="workbench" />
      </div>
    </div>
  </div>
</template>
