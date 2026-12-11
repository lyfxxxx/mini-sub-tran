<script setup lang="ts">
import { computed, ref } from 'vue';
import { ChevronRight, Globe, Network, Zap } from 'lucide-vue-next';
import AccordionPanel from '@/components/AccordionPanel.vue';
import { useI18n } from '@/composables/useI18n';
import { useConfigStore } from '@/stores/useConfigStore';

const props = withDefaults(
  defineProps<{
    mode: 'github' | 'hf' | 'both';
    host: 'wizard' | 'workbench';
  }>(),
  { host: 'workbench' },
);

const { t } = useI18n();
const configStore = useConfigStore();

const expanded = ref(false);
const githubDraft = ref('');
const hfDraft = ref('');
const proxyDraft = ref('');
const dirty = ref(false);

const showsGithub = computed(() => props.mode === 'github' || props.mode === 'both');
const showsHf = computed(() => props.mode === 'hf' || props.mode === 'both');

const channelKind = computed<'mirror' | 'proxy' | 'direct'>(() => {
  const settings = configStore.settings;
  if (settings.proxy_url?.trim()) {
    return 'proxy';
  }
  if (
    (showsGithub.value && settings.github_mirror_prefix?.trim()) ||
    (showsHf.value && settings.hf_mirror_base?.trim())
  ) {
    return 'mirror';
  }
  return 'direct';
});

const channelLabel = computed(() => {
  switch (channelKind.value) {
    case 'proxy':
      return t('models.downloadChannel.proxyActive');
    case 'mirror':
      return t('models.downloadChannel.mirrorActive');
    default:
      return t('models.downloadChannel.directActive');
  }
});

const isChinaRegion = computed(() => configStore.networkRegion?.region === 'cn');

const cnAccelerationOn = computed(() => {
  const settings = configStore.settings;
  return Boolean(
    settings.github_mirror_prefix?.trim() || settings.hf_mirror_base?.trim(),
  );
});

function syncDrafts(): void {
  const settings = configStore.settings;
  githubDraft.value = settings.github_mirror_prefix ?? '';
  hfDraft.value = settings.hf_mirror_base ?? '';
  proxyDraft.value = settings.proxy_url ?? '';
  dirty.value = false;
}

function toggleExpanded(): void {
  if (!expanded.value) {
    syncDrafts();
  }
  expanded.value = !expanded.value;
}

/** One-tap China acceleration: fills the suggested presets and clears any custom proxy. */
async function toggleCnAcceleration(): Promise<void> {
  const settings = configStore.settings;
  if (cnAccelerationOn.value) {
    await configStore.patchSettings({ github_mirror_prefix: null, hf_mirror_base: null });
  } else {
    const region = configStore.networkRegion;
    await configStore.patchSettings({
      github_mirror_prefix: region?.suggested_github_mirror ?? null,
      hf_mirror_base: region?.suggested_hf_mirror ?? null,
    });
  }
  syncDrafts();
}

function markDirty(): void {
  dirty.value = true;
}

async function commitDrafts(): Promise<void> {
  if (!dirty.value) {
    return;
  }
  await configStore.patchSettings({
    github_mirror_prefix: githubDraft.value.trim() ? githubDraft.value.trim() : null,
    hf_mirror_base: hfDraft.value.trim() ? hfDraft.value.trim() : null,
    proxy_url: proxyDraft.value.trim() ? proxyDraft.value.trim() : null,
  });
  dirty.value = false;
}
</script>

<template>
  <div
    data-testid="download-channel-bar"
    class="rounded-[12px] border border-hairline bg-surface-muted px-3.5 py-2.5 space-y-2"
  >
    <div class="flex flex-wrap items-center justify-between gap-2 min-w-0">
      <div class="flex items-center gap-2 min-w-0">
        <span
          class="inline-flex items-center gap-1.5 px-2 py-0.5 rounded-full text-xs font-medium border shrink-0"
          :class="
            channelKind === 'direct'
              ? 'bg-surface text-ink-secondary border-hairline'
              : 'bg-emerald-500/12 text-emerald-700 dark:text-emerald-300 border-emerald-500/30'
          "
        >
          <Network v-if="channelKind === 'mirror'" class="w-3 h-3" />
          <Globe v-else-if="channelKind === 'proxy'" class="w-3 h-3" />
          <Zap v-else class="w-3 h-3" />
          <span data-testid="download-channel-label">{{ channelLabel }}</span>
        </span>
        <span class="text-xs text-ink-muted truncate hidden sm:inline">
          {{ t('models.downloadChannel.hint') }}
        </span>
      </div>

      <div class="flex items-center gap-2 shrink-0">
        <label
          v-if="isChinaRegion"
          class="inline-flex items-center gap-1.5 text-xs text-ink-secondary cursor-pointer"
        >
          <input
            type="checkbox"
            data-testid="download-channel-cn-toggle"
            class="sr-only peer"
            :checked="cnAccelerationOn"
            @change="toggleCnAcceleration"
          />
          <span
            class="w-7 h-4 rounded-full bg-surface border border-hairline-strong relative transition-colors peer-checked:bg-emerald-500/70"
            aria-hidden="true"
          >
            <span
              class="absolute top-0.5 left-0.5 w-3 h-3 rounded-full bg-surface shadow-clarity transition-transform"
              :class="cnAccelerationOn ? 'translate-x-3' : ''"
            />
          </span>
          <span class="whitespace-nowrap">{{ t('models.downloadChannel.cnAcceleration') }}</span>
        </label>

        <button
          type="button"
          data-testid="download-channel-expand"
          :data-open="expanded ? 'true' : 'false'"
          class="inline-flex items-center gap-1 px-2 py-1 rounded-[8px] text-xs font-medium text-ink-secondary hover:text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          :aria-expanded="expanded"
          @click="toggleExpanded"
        >
          <span>{{ t('models.downloadChannel.adjust') }}</span>
          <ChevronRight class="w-3 h-3 chevron-rotate" />
        </button>
      </div>
    </div>

    <AccordionPanel :open="expanded">
      <div
        data-testid="download-channel-panel"
        class="grid grid-cols-1 lg:grid-cols-3 gap-3 pt-1"
      >
      <label v-if="showsGithub" class="block min-w-0 space-y-1">
        <span class="text-xs font-medium text-ink-secondary">{{ t('models.githubMirror') }}</span>
        <input
          v-model="githubDraft"
          data-testid="download-channel-github-mirror"
          type="text"
          placeholder="https://ghfast.top/"
          class="block w-full rounded-[8px] border border-hairline bg-input-bg px-2.5 py-1.5 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @input="markDirty"
          @blur="commitDrafts"
        />
      </label>

      <label v-if="showsHf" class="block min-w-0 space-y-1">
        <span class="text-xs font-medium text-ink-secondary">{{ t('models.hfMirror') }}</span>
        <input
          v-model="hfDraft"
          data-testid="download-channel-hf-mirror"
          type="text"
          placeholder="https://hf-mirror.com"
          class="block w-full rounded-[8px] border border-hairline bg-input-bg px-2.5 py-1.5 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @input="markDirty"
          @blur="commitDrafts"
        />
      </label>

      <label class="block min-w-0 space-y-1">
        <span class="text-xs font-medium text-ink-secondary">{{ t('models.proxyUrl') }}</span>
        <input
          v-model="proxyDraft"
          data-testid="download-channel-proxy"
          type="text"
          placeholder="http://127.0.0.1:7890"
          class="block w-full rounded-[8px] border border-hairline bg-input-bg px-2.5 py-1.5 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @input="markDirty"
          @blur="commitDrafts"
        />
        <span class="block text-xs text-ink-muted leading-relaxed">
          {{ t('models.proxyContext.sharedHint') }}
        </span>
      </label>
      </div>
    </AccordionPanel>
  </div>
</template>
