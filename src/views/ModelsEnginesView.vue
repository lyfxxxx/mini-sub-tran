<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import type { DownloadableAssetDto } from '@/bindings';
import AsrConfigModule from '@/components/config-modules/AsrConfigModule.vue';
import BaseEnginesModule from '@/components/config-modules/BaseEnginesModule.vue';
import LlmConfigModule from '@/components/config-modules/LlmConfigModule.vue';
import SegmentedControl from '@/components/SegmentedControl.vue';
import WorkspaceHeader from '@/components/WorkspaceHeader.vue';
import { useI18n } from '@/composables/useI18n';
import { useAppStore, type ModelsTab } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import type { ReadinessStatus } from '@/utils/readiness';

const { t, currentLocale } = useI18n();
const appStore = useAppStore();
const configStore = useConfigStore();
const openDownloadModalSignal = ref(0);

const bgDownloads = computed(() => configStore.activeWhisperModelDownloads);
const allBgPaused = computed(
  () => bgDownloads.value.length > 0 && bgDownloads.value.every((item) => item.phase === 'paused'),
);

function localizedModelTitle(entry: DownloadableAssetDto | null, fallbackId: string): string {
  if (!entry) {
    return fallbackId;
  }
  const key = currentLocale.value;
  return (
    entry.display_titles[key] ??
    entry.display_titles[key.split('-')[0]] ??
    entry.display_titles['en-US'] ??
    entry.display_name ??
    fallbackId
  );
}

const headerDownloadLabel = computed(() => {
  const list = bgDownloads.value;
  if (list.length === 0) {
    return '';
  }
  if (list.length === 1) {
    const item = list[0];
    const name = localizedModelTitle(item.catalogEntry, item.assetId);
    return item.phase === 'paused'
      ? t('asr.backgroundDownloads.headerPausedSingle', { name, percent: item.percent })
      : t('asr.backgroundDownloads.headerActiveSingle', { name, percent: item.percent });
  }
  return allBgPaused.value
    ? t('asr.backgroundDownloads.headerPausedMulti', { count: list.length })
    : t('asr.backgroundDownloads.headerActiveMulti', { count: list.length });
});

function openDownloadsFromHeader(): void {
  activeTab.value = 'asr';
  openDownloadModalSignal.value += 1;
}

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
  checking: 'bg-sky-500 animate-status-pulse',
  unverified: 'bg-amber-500',
  failed: 'bg-rose-500',
  missing: 'bg-amber-500',
  optional: 'bg-ink-muted',
};

/** SegmentedControl options: readiness dot colour rides along per tab. */
const segmentedOptions = computed(() =>
  modelTabs.map((tab) => ({
    id: tab.id,
    label: t(tab.labelKey),
    testId: tab.testId,
    dotClass: dotClassByTab.value[tab.id],
  })),
);

const dotClassByTab = computed<Record<ModelsTab, string>>(() => ({
  engines: DOT_CLASSES[configStore.readiness.engines.status],
  asr: DOT_CLASSES[configStore.readiness.asr.status],
  llm: DOT_CLASSES[configStore.readiness.llm.status],
}));
</script>

<template>
  <div class="flex-1 min-h-0 flex flex-col overflow-hidden">
    <WorkspaceHeader :centered="true" :title="t('models.title')">
      <template #actions>
        <button
          v-if="bgDownloads.length > 0"
          type="button"
          data-testid="models-header-download-pill"
          :title="t('asr.backgroundDownloads.headerTooltip')"
          class="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full border text-xs font-medium whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          :class="
            allBgPaused
              ? 'border-amber-500/30 bg-amber-500/12 text-amber-700 dark:text-amber-300'
              : 'border-[var(--accent)]/30 bg-accent-soft text-accent-text'
          "
          @click="openDownloadsFromHeader"
        >
          <span
            class="w-2 h-2 rounded-full shrink-0"
            :class="allBgPaused ? 'bg-amber-500' : 'bg-[var(--accent)] animate-status-pulse'"
            aria-hidden="true"
          />
          <span class="tabular-nums">{{ headerDownloadLabel }}</span>
        </button>
      </template>
    </WorkspaceHeader>

    <div class="fluid-scroll flex-1 min-h-0 bg-app">
      <div class="stage-inner py-5 space-y-5">
        <SegmentedControl
          :model-value="activeTab"
          :options="segmentedOptions"
          :aria-label="t('models.title')"
          class="border border-hairline max-w-full flex-wrap"
          @update:model-value="(id) => (activeTab = id as ModelsTab)"
        />

        <BaseEnginesModule v-if="activeTab === 'engines'" host="workbench" />
        <AsrConfigModule
          v-else-if="activeTab === 'asr'"
          host="workbench"
          :open-download-modal-signal="openDownloadModalSignal"
        />
        <LlmConfigModule v-else host="workbench" />
      </div>
    </div>
  </div>
</template>
