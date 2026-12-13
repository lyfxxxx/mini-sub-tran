<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue';
import { AlertCircle, CheckCircle2, Loader2, Plus, Save, Trash2 } from 'lucide-vue-next';
import { CoreClientError } from '@/api/client';
import type { Currency, LlmModelConfig, LlmProviderDto } from '@/bindings';
import { useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import { ALL_CURRENCIES } from '@/utils/currency';
import { READINESS_STATUS_TONE } from '@/utils/readiness';

const props = withDefaults(
  defineProps<{
    host?: 'wizard' | 'workbench';
  }>(),
  { host: 'workbench' },
);

const { t, translateCoreError } = useI18n();
const appStore = useAppStore();
const configStore = useConfigStore();

const selectedLlmId = ref('');
const saving = ref(false);
const saveNotice = ref<string | null>(null);
const lastTestFailed = ref(false);
const lastTestError = ref<string | null>(null);
const lastTestSuccess = ref<string | null>(null);
const proxyDraft = ref(configStore.settings.proxy_url ?? '');
/** A probe of an unsaved draft, remembered so saving the same draft can promote it to verified. */
const draftProbe = ref<{ snapshot: string; granularity: 'word' | 'segment' | null } | null>(null);

/** Identity of the form state a probe covered; any later edit invalidates it. */
function draftSnapshot(): string {
  return [
    llmDraft.base_url.trim(),
    llmDraft.default_model_id.trim(),
    proxyDraft.value.trim(),
    llmDraft.api_key.trim(),
    llmDraft.models.map((m) => `${m.id.trim()}:${m.supports_thinking ? 1 : 0}`).join(','),
  ].join('|');
}

interface ModelDraft {
  id: string;
  display_name: string;
  supports_thinking: boolean;
  is_local_free: boolean;
  input_price: string;
  cached_price: string;
  output_price: string;
  currency: Currency;
}

const llmDraft = reactive({
  id: '',
  name: '',
  base_url: '',
  api_key: '',
  has_api_key: false,
  default_model_id: '',
  enabled: true,
  isNew: false,
  models: [] as ModelDraft[],
});

const llmReadiness = computed(() => configStore.readiness.llm);
const isTesting = computed(() => {
  const key = llmDraft.id ? `llm:${llmDraft.id}` : '';
  return Boolean(key && configStore.testingProviderIds[key]);
});
const skipMode = computed(() => configStore.settings.llm_skip_mode);

function toDraft(model: LlmModelConfig): ModelDraft {
  return {
    id: model.id,
    display_name: model.display_name,
    supports_thinking: model.supports_thinking,
    is_local_free: model.is_local_free,
    input_price: model.pricing ? String(model.pricing.input_per_million) : '',
    cached_price:
      model.pricing?.cached_input_per_million !== null &&
      model.pricing?.cached_input_per_million !== undefined
        ? String(model.pricing.cached_input_per_million)
        : '',
    output_price: model.pricing ? String(model.pricing.output_per_million) : '',
    currency: model.pricing?.currency ?? 'usd',
  };
}

function parsePrice(raw: string): number | null {
  const trimmed = raw.trim();
  if (!trimmed) {
    return null;
  }
  const parsed = Number.parseFloat(trimmed);
  return Number.isFinite(parsed) && parsed >= 0 ? parsed : null;
}

function buildModels(): LlmModelConfig[] {
  return llmDraft.models
    .filter((model) => model.id.trim().length > 0)
    .map((model) => {
      const isFree = model.is_local_free;
      const input = parsePrice(model.input_price);
      const output = parsePrice(model.output_price);
      return {
        id: model.id.trim(),
        display_name: model.display_name.trim() || model.id.trim(),
        supports_thinking: model.supports_thinking,
        is_local_free: isFree,
        pricing:
          isFree || input === null || output === null
            ? null
            : {
                input_per_million: input,
                cached_input_per_million: parsePrice(model.cached_price),
                output_per_million: output,
                currency: model.currency,
              },
      };
    });
}

function loadLlmDraft(provider: LlmProviderDto): void {
  selectedLlmId.value = provider.id;
  llmDraft.id = provider.id;
  llmDraft.name = provider.name;
  llmDraft.base_url = provider.base_url;
  llmDraft.api_key = '';
  llmDraft.has_api_key = provider.has_api_key;
  llmDraft.default_model_id = provider.default_model_id ?? '';
  llmDraft.enabled = provider.enabled;
  llmDraft.isNew = false;
  llmDraft.models = provider.models.map(toDraft);
  lastTestFailed.value = false;
  lastTestError.value = null;
  lastTestSuccess.value = null;
  saveNotice.value = null;
}

function startNewLlmProvider(): void {
  const id = `llm-${Date.now()}`;
  selectedLlmId.value = id;
  llmDraft.id = id;
  llmDraft.name = '';
  llmDraft.base_url = 'https://api.openai.com/v1';
  llmDraft.api_key = '';
  llmDraft.has_api_key = false;
  llmDraft.default_model_id = '';
  llmDraft.enabled = true;
  llmDraft.isNew = true;
  llmDraft.models = [
    {
      id: 'gpt-4o-mini',
      display_name: 'GPT-4o Mini',
      supports_thinking: false,
      is_local_free: false,
      input_price: '0.15',
      cached_price: '0.075',
      output_price: '0.6',
      currency: 'usd',
    },
  ];
  lastTestFailed.value = false;
  lastTestError.value = null;
  lastTestSuccess.value = null;
}

watch(
  () => configStore.llmProviders,
  (list) => {
    if (!list.length) {
      return;
    }
    const current = list.find((p) => p.id === selectedLlmId.value);
    if (current && !llmDraft.isNew) {
      return;
    }
    const preferred =
      list.find((p) => p.id === configStore.settings.default_llm_provider_id) ?? list[0];
    loadLlmDraft(preferred);
  },
  { immediate: true },
);

watch(
  () => configStore.settings.proxy_url,
  (next) => {
    proxyDraft.value = next ?? '';
  },
);

watch(
  [() => llmDraft.base_url, () => llmDraft.api_key, () => llmDraft.default_model_id, proxyDraft],
  () => {
    draftProbe.value = null;
    lastTestFailed.value = false;
    lastTestError.value = null;
    lastTestSuccess.value = null;
  },
);

function addModel(): void {
  llmDraft.models.push({
    id: '',
    display_name: '',
    supports_thinking: false,
    is_local_free: false,
    input_price: '',
    cached_price: '',
    output_price: '',
    currency: 'usd',
  });
}

function removeModel(index: number): void {
  const removed = llmDraft.models[index];
  llmDraft.models.splice(index, 1);
  // Never leave a dangling default model id behind after deleting it.
  if (removed && llmDraft.default_model_id === removed.id) {
    llmDraft.default_model_id = llmDraft.models[0]?.id?.trim() ?? '';
  }
}

async function toggleSkipMode(): Promise<void> {
  await configStore
    .patchSettings({ llm_skip_mode: !skipMode.value })
    .catch((err) => appStore.setError(err));
}

async function testLlmConnection(): Promise<void> {
  lastTestFailed.value = false;
  lastTestError.value = null;
  lastTestSuccess.value = null;
  const model = llmDraft.default_model_id.trim() || llmDraft.models[0]?.id?.trim() || '';
  try {
    const outcome = await configStore.testAndPersistProvider({
      kind: 'llm',
      provider_id: llmDraft.id.trim() ? llmDraft.id.trim() : null,
      base_url: llmDraft.base_url.trim(),
      model,
      api_key: llmDraft.api_key.trim() ? llmDraft.api_key.trim() : null,
      supports_thinking: llmDraft.models[0]?.supports_thinking ?? false,
      proxy_url: proxyDraft.value.trim(),
    });
    draftProbe.value = outcome.persisted
      ? null
      : {
          snapshot: draftSnapshot(),
          granularity: outcome.result.timestamp_granularity ?? null,
        };
    lastTestSuccess.value = t('models.testSuccess');
  } catch (err) {
    lastTestFailed.value = true;
    lastTestError.value =
      err instanceof CoreClientError
        ? translateCoreError(err.payload)
        : translateCoreError({ error_code: 'other', params: { detail: String(err) } });
  }
}

const canSave = computed(
  () =>
    !saving.value &&
    !isTesting.value &&
    !lastTestFailed.value &&
    llmDraft.name.trim().length > 0 &&
    llmDraft.base_url.trim().length > 0 &&
    buildModels().length > 0,
);

async function saveLlmProvider(): Promise<void> {
  if (!canSave.value) {
    return;
  }
  saving.value = true;
  saveNotice.value = null;
  appStore.clearError();
  try {
    const savedId = llmDraft.id.trim();
    await configStore.saveProvider({
      provider: {
        kind: 'llm',
        id: savedId,
        name: llmDraft.name.trim(),
        base_url: llmDraft.base_url.trim(),
        models: buildModels(),
        default_model_id: llmDraft.default_model_id.trim()
          ? llmDraft.default_model_id.trim()
          : null,
        enabled: llmDraft.enabled,
      },
      api_key: llmDraft.api_key.trim() ? llmDraft.api_key.trim() : null,
    });
    if (proxyDraft.value.trim() !== (configStore.settings.proxy_url ?? '')) {
      await configStore.patchSettings({
        proxy_url: proxyDraft.value.trim() ? proxyDraft.value.trim() : null,
      });
    }
    const probe = draftProbe.value;
    if (probe && probe.snapshot === draftSnapshot()) {
      await configStore.confirmProviderVerified('llm', savedId, probe.granularity);
    }
    draftProbe.value = null;
    const persisted = configStore.llmProviders.find((p) => p.id === savedId);
    if (persisted) {
      loadLlmDraft(persisted);
    } else {
      llmDraft.isNew = false;
      llmDraft.api_key = '';
    }
    saveNotice.value = t('models.providerSaved');
  } catch (err) {
    appStore.setError(err);
  } finally {
    saving.value = false;
  }
}

async function useAsDefault(id: string): Promise<void> {
  const provider = configStore.llmProviders.find((p) => p.id === id);
  if (!provider) {
    return;
  }
  await configStore
    .patchSettings({
      default_llm_provider_id: id,
      default_llm_model_id:
        provider.default_model_id ??
        (provider.models.length === 1 ? provider.models[0].id : null),
    })
    .catch((err) => appStore.setError(err));
}

/** `true` when this module owns the single primary action (skip mode leaves only the toggle). */
const saveButtonClass = computed(() => props.host === 'workbench' && !skipMode.value);
</script>

<template>
  <div class="space-y-4">
    <!-- Skip-mode strip -->
    <div
      data-testid="llm-skip-strip"
      class="rounded-[12px] border border-hairline bg-surface px-4 py-3 flex flex-wrap items-center justify-between gap-3"
    >
      <div class="min-w-0">
        <p class="text-xs font-medium text-ink">{{ t('models.llmSkip.title') }}</p>
        <p class="text-xs text-ink-muted mt-0.5 leading-relaxed">
          {{ t('models.llmSkip.hint') }}
        </p>
      </div>
      <div class="flex items-center gap-2 shrink-0">
        <span
          data-testid="llm-readiness-pill"
          class="inline-flex items-center gap-1.5 px-2.5 py-0.5 rounded-full text-xs font-medium border"
          :class="READINESS_STATUS_TONE[llmReadiness.status]"
        >
          <CheckCircle2 v-if="llmReadiness.status === 'ready'" class="w-3 h-3" />
          <AlertCircle v-else class="w-3 h-3" />
          <span>{{ t(`readiness.status.${llmReadiness.status}`) }}</span>
        </span>
        <label class="inline-flex items-center gap-1.5 text-xs text-ink-secondary cursor-pointer">
          <input
            type="checkbox"
            data-testid="llm-skip-toggle"
            class="sr-only peer"
            :checked="skipMode"
            @change="toggleSkipMode"
          />
          <span
            class="w-7 h-4 rounded-full bg-surface-muted border border-hairline-strong relative transition-colors peer-checked:bg-emerald-500/70"
            aria-hidden="true"
          >
            <span
              class="absolute top-0.5 left-0.5 w-3 h-3 rounded-full bg-surface shadow-clarity transition-transform"
              :class="skipMode ? 'translate-x-3' : ''"
            />
          </span>
        </label>
      </div>
    </div>

    <div class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-3">
      <button
        v-for="provider in configStore.llmProviders"
        :key="provider.id"
        type="button"
        :data-testid="`llm-provider-${provider.id}`"
        class="min-w-0 rounded-[10px] border p-3.5 text-left transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
        :class="
          llmDraft.id === provider.id && !llmDraft.isNew
            ? 'bg-active-bg text-ink border-accent'
            : 'bg-surface border-hairline text-ink hover:bg-hover-bg shadow-clarity'
        "
        @click="loadLlmDraft(provider)"
      >
        <div class="flex items-center justify-between gap-2 min-w-0">
          <span class="text-sm font-semibold truncate">{{ provider.name }}</span>
          <span
            v-if="configStore.settings.default_llm_provider_id === provider.id"
            class="text-xs px-1.5 py-0.5 rounded-full bg-surface text-ink border border-hairline shrink-0"
          >
            {{ t('models.activeDefaultBadge') }}
          </span>
        </div>
        <div class="text-xs truncate mt-1 text-ink-secondary">
          {{ provider.default_model_id || provider.models[0]?.id || '—' }}
        </div>
      </button>

      <button
        type="button"
        data-testid="add-llm-provider-btn"
        class="min-w-0 min-h-[76px] inline-flex items-center justify-center gap-1.5 px-3 py-2 rounded-[10px] border border-dashed border-hairline-strong text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
        @click="startNewLlmProvider"
      >
        <Plus class="w-3.5 h-3.5" />
        <span>{{ t('models.addProvider') }}</span>
      </button>
    </div>

    <section
      v-if="configStore.llmProviders.length > 0 || llmDraft.isNew"
      data-testid="llm-provider-form"
      class="clarity-card p-5 space-y-4"
    >
      <div class="grid grid-cols-12 gap-4">
        <label class="col-span-12 sm:col-span-6 lg:col-span-4 block min-w-0 space-y-1.5">
          <span class="text-xs font-medium text-ink-secondary">{{ t('models.providerName') }}</span>
          <input
            v-model="llmDraft.name"
            data-testid="llm-provider-name"
            type="text"
            class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          />
        </label>

        <label class="col-span-12 sm:col-span-6 lg:col-span-8 block min-w-0 space-y-1.5">
          <span class="text-xs font-medium text-ink-secondary">{{ t('models.baseUrl') }}</span>
          <input
            v-model="llmDraft.base_url"
            data-testid="llm-provider-base-url"
            type="text"
            class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          />
        </label>

        <label class="col-span-12 sm:col-span-6 lg:col-span-4 block min-w-0 space-y-1.5">
          <span class="text-xs font-medium text-ink-secondary">{{ t('models.apiKey') }}</span>
          <input
            v-model="llmDraft.api_key"
            data-testid="llm-provider-api-key"
            type="password"
            :placeholder="llmDraft.has_api_key ? t('models.apiKeySavedHint') : ''"
            class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          />
        </label>

        <label class="col-span-12 sm:col-span-6 lg:col-span-8 block min-w-0 space-y-1.5">
          <span class="text-xs font-medium text-ink-secondary">
            {{ t('models.proxyContext.llmLabel') }}
          </span>
          <input
            v-model="proxyDraft"
            data-testid="llm-provider-proxy"
            type="text"
            placeholder="http://127.0.0.1:7890"
            class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          />
          <span class="block text-xs text-ink-muted leading-relaxed">
            {{ t('models.proxyContext.llmHint') }}
          </span>
        </label>
      </div>

      <!-- Models and pricing -->
      <div class="space-y-2">
        <div class="flex items-center justify-between gap-2">
          <p class="text-xs font-medium text-ink-secondary">{{ t('models.defaultModel') }}</p>
          <button
            type="button"
            data-testid="add-llm-model-btn"
            class="inline-flex items-center gap-1 px-2 py-1 rounded-[8px] text-xs font-medium text-ink-secondary hover:text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="addModel"
          >
            <Plus class="w-3 h-3" />
            <span>{{ t('models.addModel') }}</span>
          </button>
        </div>

        <div class="overflow-x-auto">
          <table class="w-full text-xs">
            <thead>
              <tr class="text-left text-ink-muted">
                <th class="py-1.5 pr-2 font-medium">{{ t('models.modelId') }}</th>
                <th class="py-1.5 pr-2 font-medium">{{ t('models.modelDisplayName') }}</th>
                <th class="py-1.5 pr-2 font-medium">{{ t('models.inputPrice') }}</th>
                <th class="py-1.5 pr-2 font-medium">{{ t('models.cachedInputPrice') }}</th>
                <th class="py-1.5 pr-2 font-medium">{{ t('models.outputPrice') }}</th>
                <th class="py-1.5 pr-2 font-medium">{{ t('models.currency') }}</th>
                <th class="py-1.5 pr-2 font-medium">{{ t('models.supportsThinking') }}</th>
                <th class="py-1.5 pr-2 font-medium">{{ t('models.isLocalFree') }}</th>
                <th class="py-1.5 font-medium" />
              </tr>
            </thead>
            <tbody>
              <tr
                v-for="(model, index) in llmDraft.models"
                :key="index"
                :data-testid="`llm-model-row-${index}`"
                class="border-t border-hairline"
              >
                <td class="py-1.5 pr-2">
                  <input
                    v-model="model.id"
                    type="text"
                    class="w-[130px] rounded-[7px] border border-hairline bg-input-bg px-2 py-1 text-xs text-ink"
                  />
                </td>
                <td class="py-1.5 pr-2">
                  <input
                    v-model="model.display_name"
                    type="text"
                    class="w-[130px] rounded-[7px] border border-hairline bg-input-bg px-2 py-1 text-xs text-ink"
                  />
                </td>
                <td class="py-1.5 pr-2">
                  <input
                    v-model="model.input_price"
                    type="text"
                    :disabled="model.is_local_free"
                    class="w-[72px] rounded-[7px] border border-hairline bg-input-bg px-2 py-1 text-xs tabular-nums text-ink disabled:opacity-50"
                  />
                </td>
                <td class="py-1.5 pr-2">
                  <input
                    v-model="model.cached_price"
                    type="text"
                    :disabled="model.is_local_free"
                    class="w-[72px] rounded-[7px] border border-hairline bg-input-bg px-2 py-1 text-xs tabular-nums text-ink disabled:opacity-50"
                  />
                </td>
                <td class="py-1.5 pr-2">
                  <input
                    v-model="model.output_price"
                    type="text"
                    :disabled="model.is_local_free"
                    class="w-[72px] rounded-[7px] border border-hairline bg-input-bg px-2 py-1 text-xs tabular-nums text-ink disabled:opacity-50"
                  />
                </td>
                <td class="py-1.5 pr-2">
                  <select
                    v-model="model.currency"
                    :data-testid="`llm-model-currency-${index}`"
                    :disabled="model.is_local_free"
                    :aria-label="t('models.currency')"
                    class="w-[96px] rounded-[7px] border border-hairline bg-input-bg px-2 py-1 text-xs text-ink disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  >
                    <option v-for="curr in ALL_CURRENCIES" :key="curr.code" :value="curr.code">
                      {{ curr.iso }} ({{ curr.symbol }})
                    </option>
                  </select>
                </td>
                <td class="py-1.5 pr-2">
                  <input
                    v-model="model.supports_thinking"
                    type="checkbox"
                    class="h-3.5 w-3.5 rounded border-hairline"
                  />
                </td>
                <td class="py-1.5 pr-2">
                  <input
                    v-model="model.is_local_free"
                    type="checkbox"
                    class="h-3.5 w-3.5 rounded border-hairline"
                  />
                </td>
                <td class="py-1.5">
                  <button
                    type="button"
                    :data-testid="`remove-llm-model-${index}`"
                    :aria-label="t('models.removeModel')"
                    class="p-1 rounded-[6px] text-ink-muted hover:text-rose-600 hover:bg-rose-500/10"
                    @click="removeModel(index)"
                  >
                    <Trash2 class="w-3.5 h-3.5" />
                  </button>
                </td>
              </tr>
            </tbody>
          </table>
        </div>

        <label class="block max-w-xs space-y-1.5">
          <span class="text-xs font-medium text-ink-secondary">{{ t('models.defaultModel') }}</span>
          <select
            v-model="llmDraft.default_model_id"
            data-testid="llm-default-model-select"
            class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          >
            <option value="">{{ t('common.optional') }}</option>
            <option
              v-for="model in llmDraft.models.filter((m) => m.id.trim())"
              :key="model.id"
              :value="model.id"
            >
              {{ model.display_name || model.id }}
            </option>
          </select>
        </label>
      </div>

      <div
        v-if="lastTestError"
        data-testid="llm-test-error"
        role="alert"
        class="flex items-start gap-2 px-3.5 py-2.5 rounded-[10px] bg-rose-500/12 border border-rose-500/30 text-xs text-rose-700 dark:text-rose-300"
      >
        <AlertCircle class="w-4 h-4 shrink-0 mt-0.5" />
        <span>{{ lastTestError }}</span>
      </div>

      <div
        v-if="lastTestSuccess"
        data-testid="llm-test-success"
        class="flex items-center gap-2 px-3.5 py-2.5 rounded-[10px] bg-emerald-500/12 border border-emerald-500/30 text-xs text-emerald-700 dark:text-emerald-300"
      >
        <CheckCircle2 class="w-4 h-4 shrink-0" />
        <span>{{ lastTestSuccess }}</span>
      </div>

      <p
        v-if="saveNotice"
        data-testid="llm-save-notice"
        class="text-xs text-emerald-700 dark:text-emerald-300"
      >
        {{ saveNotice }}
      </p>

      <div class="flex flex-wrap items-center justify-end gap-2 pt-1">
        <button
          v-if="!llmDraft.isNew && llmDraft.id"
          type="button"
          data-testid="use-default-llm-btn"
          class="mr-auto px-3 py-2 rounded-[10px] border border-hairline text-xs font-medium text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="useAsDefault(llmDraft.id)"
        >
          {{ t('models.useAsDefault') }}
        </button>

        <button
          type="button"
          data-testid="test-llm-btn"
          :disabled="isTesting"
          class="relative px-3.5 py-2 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] interactive-press-sm"
          @click="testLlmConnection"
        >
          <!-- In-flight label stays in flow (transparent) so the button never resizes. -->
          <span :class="isTesting ? 'invisible' : ''">
            {{ isTesting ? t('models.testing') : t('models.testConnection') }}
          </span>
          <Loader2 v-if="isTesting" class="absolute inset-0 m-auto w-3.5 h-3.5 animate-spin" />
        </button>

        <button
          type="button"
          data-testid="save-llm-btn"
          :disabled="!canSave"
          :class="saveButtonClass ? 'btn-accent inline-flex items-center gap-1.5 px-4 py-2 text-xs font-semibold disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]' : 'inline-flex items-center gap-1.5 px-4 py-2 rounded-[10px] border border-hairline bg-surface-muted text-xs font-semibold text-ink hover:border-hairline-strong hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]'"
          @click="saveLlmProvider"
        >
          <Save class="w-3.5 h-3.5" />
          <span>{{ t('models.saveProvider') }}</span>
        </button>
      </div>
    </section>
  </div>
</template>
