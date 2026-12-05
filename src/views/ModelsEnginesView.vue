<script setup lang="ts">
import { ref } from 'vue';
import CloudAsrTab from '@/components/models/CloudAsrTab.vue';
import EnginesMirrorTab from '@/components/models/EnginesMirrorTab.vue';
import LlmProvidersTab from '@/components/models/LlmProvidersTab.vue';
import LocalWhisperTab from '@/components/models/LocalWhisperTab.vue';
import WorkspaceHeader from '@/components/WorkspaceHeader.vue';
import { useI18n } from '@/composables/useI18n';

type ModelsTab = 'llm' | 'cloud_asr' | 'local_asr' | 'engines';

const modelTabs: Array<{ id: ModelsTab; testId: string; labelKey: string }> = [
  { id: 'llm', testId: 'models-tab-llm', labelKey: 'models.tabs.llm' },
  { id: 'cloud_asr', testId: 'models-tab-cloud-asr', labelKey: 'models.tabs.cloudAsr' },
  { id: 'local_asr', testId: 'models-tab-local-asr', labelKey: 'models.tabs.localAsr' },
  { id: 'engines', testId: 'models-tab-engines', labelKey: 'models.tabs.engines' },
];

const { t } = useI18n();
const activeTab = ref<ModelsTab>('llm');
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
            class="px-3.5 py-1.5 rounded-[9px] text-xs transition-[background-color,color,box-shadow] duration-fast ease-out-expo focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            :class="
              activeTab === tab.id
                ? 'bg-surface shadow-tab text-ink font-semibold'
                : 'text-ink-secondary hover:text-ink font-medium'
            "
            @click="activeTab = tab.id"
          >
            {{ t(tab.labelKey) }}
          </button>
        </div>

        <LlmProvidersTab v-if="activeTab === 'llm'" />
        <CloudAsrTab v-else-if="activeTab === 'cloud_asr'" />
        <LocalWhisperTab v-else-if="activeTab === 'local_asr'" @go-engines="activeTab = 'engines'" />
        <EnginesMirrorTab v-else />
      </div>
    </div>
  </div>
</template>
