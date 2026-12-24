<script setup lang="ts">
import { computed, ref } from 'vue';
import { ChevronRight, Globe, Loader2, Network, Zap } from 'lucide-vue-next';
import type { ConnectivityTargetResult } from '@/bindings';
import AccordionPanel from '@/components/AccordionPanel.vue';
import { useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';

const props = withDefaults(
  defineProps<{
    mode: 'github' | 'hf' | 'both';
    host: 'wizard' | 'workbench';
    showGlobalSettingsLink?: boolean;
  }>(),
  { host: 'workbench', showGlobalSettingsLink: false },
);

const emit = defineEmits<{ openSettings: [] }>();

const { t } = useI18n();
const appStore = useAppStore();
const configStore = useConfigStore();

const expanded = ref(false);
const githubDraft = ref('');
const hfDraft = ref('');
const proxyDraft = ref('');
const dirty = ref(false);
const testing = ref(false);
const testResults = ref<ConnectivityTargetResult[]>([]);
const testError = ref<string | null>(null);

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

async function fillMirror(kind: 'hf' | 'github'): Promise<void> {
  if (kind === 'hf') {
    hfDraft.value = 'https://hf-mirror.com';
  } else {
    githubDraft.value = 'https://ghfast.top/';
  }
  dirty.value = true;
  await commitDrafts();
}

async function resetDirect(): Promise<void> {
  githubDraft.value = '';
  hfDraft.value = '';
  proxyDraft.value = '';
  dirty.value = true;
  await commitDrafts();
  testResults.value = [];
  testError.value = null;
}

async function runConnectivityTest(): Promise<void> {
  if (testing.value) {
    return;
  }
  testing.value = true;
  testError.value = null;
  testResults.value = [];
  try {
    const res = await configStore.testNetworkConnectivity({
      github_mirror_prefix: showsGithub.value && githubDraft.value.trim() ? githubDraft.value.trim() : null,
      hf_mirror_base: showsHf.value && hfDraft.value.trim() ? hfDraft.value.trim() : null,
      proxy_url: proxyDraft.value.trim() ? proxyDraft.value.trim() : null,
      include_github: showsGithub.value,
    });
    testResults.value = res.results;
  } catch (err) {
    testError.value = String(err);
  } finally {
    testing.value = false;
  }
}

function goGlobalSettings(): void {
  emit('openSettings');
  appStore.navigateTo('settings');
}

function expand(): void {
  if (!expanded.value) {
    syncDrafts();
    expanded.value = true;
  }
}

defineExpose({ expand });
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

      <div class="pt-2.5 flex flex-wrap items-center justify-between gap-2">
        <div class="flex flex-wrap items-center gap-1.5">
          <button
            type="button"
            data-testid="download-channel-test-btn"
            :disabled="testing"
            class="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="runConnectivityTest"
          >
            <Loader2 v-if="testing" class="w-3 h-3 animate-spin" />
            <span>{{ testing ? t('models.downloadChannel.testingBtn') : t('models.downloadChannel.testBtn') }}</span>
          </button>
          <button
            v-if="showsHf"
            type="button"
            data-testid="download-channel-fill-hf"
            class="px-2 py-1 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink-secondary hover:text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="fillMirror('hf')"
          >
            {{ t('models.downloadChannel.fillHfMirror') }}
          </button>
          <button
            v-if="showsGithub"
            type="button"
            data-testid="download-channel-fill-gh"
            class="px-2 py-1 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink-secondary hover:text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="fillMirror('github')"
          >
            {{ t('models.downloadChannel.fillGhMirror') }}
          </button>
          <button
            type="button"
            data-testid="download-channel-reset"
            class="px-2 py-1 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink-secondary hover:text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="resetDirect"
          >
            {{ t('models.downloadChannel.resetDirect') }}
          </button>
        </div>

        <button
          v-if="showGlobalSettingsLink"
          type="button"
          data-testid="download-channel-open-settings"
          class="text-xs font-medium text-accent-text hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] rounded"
          @click="goGlobalSettings"
        >
          {{ t('models.downloadChannel.openGlobalSettings') }}
        </button>
      </div>

      <div
        v-if="testResults.length > 0 || testError"
        data-testid="download-channel-test-results"
        class="mt-2 rounded-[8px] border border-hairline bg-surface px-2.5 py-2 space-y-1 text-xs"
      >
        <p v-if="testError" class="text-rose-700 dark:text-rose-300">{{ testError }}</p>
        <div
          v-for="item in testResults"
          :key="item.target"
          class="flex flex-wrap items-center justify-between gap-2"
          :class="item.reachable ? 'text-emerald-700 dark:text-emerald-300' : 'text-rose-700 dark:text-rose-300'"
        >
          <span class="inline-flex items-center gap-1.5">
            <span
              class="w-2 h-2 rounded-full shrink-0"
              :class="item.reachable ? 'bg-emerald-500' : 'bg-rose-500'"
              aria-hidden="true"
            />
            <span>{{ item.target === 'huggingface' ? 'Hugging Face' : 'GitHub' }} ({{ item.host }})</span>
          </span>
          <span class="tabular-nums">
            {{
              item.reachable
                ? t('models.downloadChannel.reachableMs', { ms: item.latency_ms ?? 0 })
                : item.error || t('models.downloadChannel.unreachable')
            }}
          </span>
        </div>
      </div>
    </AccordionPanel>
  </div>
</template>
