<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue';
import { AlertCircle, CheckCircle2, Plus, Save } from 'lucide-vue-next';
import { CoreClientError } from '@/api/client';
import type { AsrProviderDto, Currency } from '@/bindings';
import ToastBanner from '@/components/ToastBanner.vue';
import { useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import { cloneData } from '@/utils/workflow';

const { t, translateCoreError } = useI18n();
const appStore = useAppStore();
const configStore = useConfigStore();

const selectedAsrId = ref<string>('groq-whisper');
const asrDraft = reactive({
  id: '',
  name: '',
  base_url: '',
  model: '',
  api_key: '',
  has_api_key: false,
  max_file_size_mb: 25,
  price_per_minute: '',
  currency: 'usd' as Currency,
  enabled: true,
  isNew: false,
});
const testingAsr = ref(false);
const savingAsr = ref(false);
const lastAsrTestFailed = ref(false);
const asrTestError = ref<string | null>(null);
const asrTestSuccess = ref<string | null>(null);
const asrSaveNotice = ref<string | null>(null);
let asrTestSeq = 0;

function loadAsrDraft(provider: AsrProviderDto): void {
  asrTestSeq++;
  testingAsr.value = false;
  selectedAsrId.value = provider.id;
  asrDraft.id = provider.id;
  asrDraft.name = provider.name;
  asrDraft.base_url = provider.base_url;
  asrDraft.model = provider.model;
  asrDraft.api_key = '';
  asrDraft.has_api_key = provider.has_api_key;
  asrDraft.max_file_size_mb = Math.max(1, Math.round(provider.max_file_size_bytes / (1024 * 1024)));
  asrDraft.price_per_minute =
    provider.price_per_minute !== null ? String(provider.price_per_minute) : '';
  asrDraft.currency = provider.currency;
  asrDraft.enabled = provider.enabled;
  asrDraft.isNew = false;
  lastAsrTestFailed.value = false;
  asrTestError.value = null;
  asrTestSuccess.value = null;
  asrSaveNotice.value = null;
}

function startNewAsrProvider(): void {
  asrTestSeq++;
  testingAsr.value = false;
  const id = `asr-${Date.now()}`;
  selectedAsrId.value = id;
  asrDraft.id = id;
  asrDraft.name = '';
  asrDraft.base_url = 'https://api.openai.com/v1';
  asrDraft.model = 'whisper-1';
  asrDraft.api_key = '';
  asrDraft.has_api_key = false;
  asrDraft.max_file_size_mb = 25;
  asrDraft.price_per_minute = '0.006';
  asrDraft.currency = 'usd';
  asrDraft.enabled = true;
  asrDraft.isNew = true;
  lastAsrTestFailed.value = false;
  asrTestError.value = null;
  asrTestSuccess.value = null;
  asrSaveNotice.value = null;
}

watch(
  () => configStore.asrProviders,
  (list) => {
    if (!list.length) {
      if (!asrDraft.isNew) {
        asrDraft.id = '';
        asrDraft.name = '';
        asrDraft.base_url = '';
        asrDraft.model = '';
        asrDraft.api_key = '';
        asrDraft.has_api_key = false;
      }
      return;
    }
    const found = list.find((p) => p.id === selectedAsrId.value) ?? list[0];
    if (!asrDraft.id || (!asrDraft.isNew && list.some((p) => p.id === found.id))) {
      loadAsrDraft(found);
    }
  },
  { immediate: true },
);

watch(
  [() => asrDraft.base_url, () => asrDraft.model],
  () => {
    asrTestSeq++;
    testingAsr.value = false;
    if (lastAsrTestFailed.value) {
      lastAsrTestFailed.value = false;
      asrTestError.value = null;
    }
    asrTestSuccess.value = null;
  },
);

async function testAsrConnection(): Promise<void> {
  const seq = ++asrTestSeq;
  testingAsr.value = true;
  asrTestError.value = null;
  asrTestSuccess.value = null;
  lastAsrTestFailed.value = false;
  try {
    const res = await configStore.testProviderConnection({
      kind: 'asr',
      provider_id: asrDraft.isNew ? null : asrDraft.id,
      base_url: asrDraft.base_url.trim(),
      model: asrDraft.model.trim(),
      api_key: asrDraft.api_key.trim() ? asrDraft.api_key.trim() : null,
      supports_thinking: null,
    });
    if (seq !== asrTestSeq) {
      return;
    }
    lastAsrTestFailed.value = false;
    asrTestSuccess.value = `${t('models.testSuccess')} (${res.timestamp_granularity ?? 'segment'})`;
  } catch (err) {
    if (seq !== asrTestSeq) {
      return;
    }
    lastAsrTestFailed.value = true;
    asrTestError.value =
      err instanceof CoreClientError
        ? translateCoreError(err.payload)
        : translateCoreError({ error_code: 'other', params: { detail: String(err) } });
  } finally {
    if (seq === asrTestSeq) {
      testingAsr.value = false;
    }
  }
}

const canSaveAsr = computed(
  () =>
    !lastAsrTestFailed.value &&
    !testingAsr.value &&
    !savingAsr.value &&
    asrDraft.name.trim().length > 0 &&
    asrDraft.base_url.trim().length > 0 &&
    asrDraft.model.trim().length > 0,
);

async function saveAsrProvider(): Promise<void> {
  if (lastAsrTestFailed.value || !canSaveAsr.value) {
    return;
  }
  savingAsr.value = true;
  asrSaveNotice.value = null;
  appStore.clearError();
  try {
    const parsedPrice = asrDraft.price_per_minute.trim()
      ? Number.parseFloat(asrDraft.price_per_minute)
      : null;
    const savedId = asrDraft.id.trim();
    await configStore.saveProvider({
      provider: {
        kind: 'asr',
        id: savedId,
        name: asrDraft.name.trim(),
        base_url: asrDraft.base_url.trim(),
        model: asrDraft.model.trim(),
        max_file_size_bytes: Math.max(1, asrDraft.max_file_size_mb) * 1024 * 1024,
        price_per_minute: parsedPrice !== null && Number.isFinite(parsedPrice) ? parsedPrice : null,
        currency: asrDraft.currency,
        enabled: asrDraft.enabled,
      },
      api_key: asrDraft.api_key.trim() ? asrDraft.api_key.trim() : null,
    });
    const persisted = configStore.asrProviders.find((p) => p.id === savedId);
    if (persisted) {
      loadAsrDraft(persisted);
    } else {
      asrDraft.isNew = false;
      asrDraft.api_key = '';
    }
    asrSaveNotice.value = t('models.providerSaved');
  } catch (err) {
    appStore.setError(err);
  } finally {
    savingAsr.value = false;
  }
}

async function setActiveCloudAsr(id: string): Promise<void> {
  if (!id.trim()) {
    return;
  }
  try {
    await configStore.saveSettings({
      ...cloneData(configStore.settings),
      active_asr_mode: 'cloud',
      active_cloud_asr_id: id,
    });
  } catch (err) {
    appStore.setError(err);
  }
}
</script>

<template>
  <div class="space-y-5">
    <div class="grid grid-cols-2 lg:grid-cols-3 gap-3">
      <button
        v-for="p in configStore.asrProviders"
        :key="p.id"
        type="button"
        class="min-w-0 rounded-[10px] border p-3.5 text-left transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
        :class="
          asrDraft.id === p.id && !asrDraft.isNew
            ? 'bg-active-bg text-active-fg border-accent'
            : 'bg-surface border-hairline text-ink hover:bg-hover-bg shadow-clarity'
        "
        @click="loadAsrDraft(p)"
      >
        <div class="flex items-center justify-between gap-2 min-w-0">
          <span class="text-sm font-semibold truncate">{{ p.name }}</span>
          <span
            v-if="configStore.settings.active_cloud_asr_id === p.id"
            class="text-xs px-2 py-0.5 rounded-full bg-surface text-ink border border-hairline shrink-0"
          >
            {{ t('models.activeCloudAsr') }}
          </span>
        </div>
        <div
          class="text-xs truncate mt-1"
          :class="asrDraft.id === p.id && !asrDraft.isNew ? 'opacity-90' : 'text-ink-secondary'"
        >
          {{ p.model }}
        </div>
      </button>

      <button
        type="button"
        data-testid="add-asr-provider-btn"
        class="min-w-0 min-h-[76px] inline-flex items-center justify-center gap-1.5 px-3 py-2 rounded-[10px] border border-dashed border-hairline-strong text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
        @click="startNewAsrProvider"
      >
        <Plus class="w-3.5 h-3.5" />
        <span>{{ t('models.addProvider') }}</span>
      </button>
    </div>

    <div
      v-if="configStore.asrProviders.length === 0 && !asrDraft.isNew"
      data-testid="empty-asr-providers"
      class="clarity-card p-8 flex flex-col items-center justify-center text-center space-y-2"
    >
      <p class="text-sm text-ink-secondary">{{ t('models.emptyAsrProviders') }}</p>
    </div>

    <section v-else class="clarity-card p-5 space-y-4">
      <div class="grid grid-cols-12 gap-4">
        <label class="col-span-12 sm:col-span-6 lg:col-span-4 block min-w-0 space-y-1.5">
          <span class="text-xs font-medium text-ink-secondary">{{ t('models.providerName') }}</span>
          <input
            v-model="asrDraft.name"
            data-testid="asr-provider-name"
            type="text"
            class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          />
        </label>

        <label class="col-span-12 sm:col-span-6 lg:col-span-8 block min-w-0 space-y-1.5">
          <span class="text-xs font-medium text-ink-secondary">{{ t('models.baseUrl') }}</span>
          <input
            v-model="asrDraft.base_url"
            data-testid="asr-provider-base-url"
            type="text"
            class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          />
        </label>

        <label class="col-span-12 sm:col-span-6 lg:col-span-4 block min-w-0 space-y-1.5">
          <span class="text-xs font-medium text-ink-secondary">{{ t('models.modelId') }}</span>
          <input
            v-model="asrDraft.model"
            data-testid="asr-provider-model"
            type="text"
            class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          />
        </label>

        <label class="col-span-12 sm:col-span-6 lg:col-span-8 block min-w-0 space-y-1.5">
          <span class="text-xs font-medium text-ink-secondary">{{ t('models.apiKey') }}</span>
          <input
            v-model="asrDraft.api_key"
            data-testid="asr-provider-api-key"
            type="password"
            :placeholder="asrDraft.has_api_key ? t('models.apiKeySavedHint') : ''"
            class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          />
        </label>

        <label class="col-span-12 sm:col-span-4 block min-w-0 space-y-1.5">
          <span class="text-xs font-medium text-ink-secondary">{{ t('models.maxFileSizeMb') }}</span>
          <input
            v-model.number="asrDraft.max_file_size_mb"
            data-testid="asr-max-file-mb"
            type="number"
            min="1"
            class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm tabular-nums text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          />
        </label>

        <label class="col-span-6 sm:col-span-4 block min-w-0 space-y-1.5">
          <span class="text-xs font-medium text-ink-secondary">{{ t('models.pricePerMinute') }}</span>
          <input
            v-model="asrDraft.price_per_minute"
            data-testid="asr-price-per-minute"
            type="text"
            class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm tabular-nums text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          />
        </label>

        <label class="col-span-6 sm:col-span-4 block min-w-0 space-y-1.5">
          <span class="text-xs font-medium text-ink-secondary">{{ t('models.currency') }}</span>
          <select
            v-model="asrDraft.currency"
            data-testid="asr-currency"
            class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          >
            <option value="usd">USD</option>
            <option value="cny">CNY</option>
          </select>
        </label>
      </div>

      <div
        v-if="asrTestError"
        data-testid="asr-test-error"
        role="alert"
        class="flex items-start gap-2 px-3.5 py-2.5 rounded-[10px] bg-rose-500/15 border border-rose-500/30 text-xs text-rose-700 dark:text-rose-300"
      >
        <AlertCircle class="w-4 h-4 shrink-0 mt-0.5" />
        <span>{{ asrTestError }}</span>
      </div>

      <div
        v-if="asrTestSuccess"
        data-testid="asr-test-success"
        class="flex items-center gap-2 px-3.5 py-2.5 rounded-[10px] bg-emerald-500/15 text-xs text-emerald-700 dark:text-emerald-300"
      >
        <CheckCircle2 class="w-4 h-4 shrink-0" />
        <span>{{ asrTestSuccess }}</span>
      </div>

      <ToastBanner
        data-testid="asr-save-notice"
        :message="asrSaveNotice"
        tone="success"
        @close="asrSaveNotice = null"
      />

      <div class="flex flex-wrap items-center justify-end gap-2 pt-1">
        <button
          v-if="!asrDraft.isNew && asrDraft.id"
          type="button"
          data-testid="set-active-asr-btn"
          class="mr-auto px-3 py-2 rounded-[10px] border border-hairline text-xs font-medium text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="setActiveCloudAsr(asrDraft.id)"
        >
          {{ t('models.setActive') }}
        </button>

        <button
          type="button"
          data-testid="test-asr-btn"
          :disabled="testingAsr"
          class="px-3.5 py-2 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="testAsrConnection"
        >
          {{ testingAsr ? t('models.testing') : t('models.testConnection') }}
        </button>

        <button
          type="button"
          data-testid="save-asr-btn"
          :disabled="!canSaveAsr"
          class="btn-accent inline-flex items-center gap-1.5 px-4 py-2 text-xs font-semibold focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="saveAsrProvider"
        >
          <Save class="w-3.5 h-3.5" />
          <span>{{ t('models.saveProvider') }}</span>
        </button>
      </div>
    </section>
  </div>
</template>
