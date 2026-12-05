<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue';
import { Pencil, Plus, Save, Trash2 } from 'lucide-vue-next';
import { CoreClientError } from '@/api/client';
import type { Currency, LlmModelConfig, LlmProviderDto } from '@/bindings';
import LlmModelModal from '@/components/models/LlmModelModal.vue';
import ToastBanner from '@/components/ToastBanner.vue';
import { useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import { cloneData } from '@/utils/workflow';

interface LlmModelForm {
  id: string;
  display_name: string;
  supports_thinking: boolean;
  is_local_free: boolean;
  currency: Currency;
  input_per_million: string;
  cached_input_per_million: string;
  output_per_million: string;
}

const { t, translateCoreError } = useI18n();
const appStore = useAppStore();
const configStore = useConfigStore();

const selectedLlmId = ref<string>('openai');
const llmDraft = reactive({
  id: '',
  name: '',
  base_url: '',
  api_key: '',
  has_api_key: false,
  default_model_id: '',
  enabled: true,
  isNew: false,
  models: [] as LlmModelForm[],
});
const llmTesting = ref(false);
const llmTestMsg = ref<string | null>(null);
const llmTestError = ref<string | null>(null);
const llmSaving = ref(false);
const llmSaveNotice = ref<string | null>(null);
let llmTestSeq = 0;

const modelModalOpen = ref(false);
const modelModalIndex = ref(-1);
const modelModalDraft = ref<LlmModelForm>({
  id: '',
  display_name: '',
  supports_thinking: false,
  is_local_free: false,
  currency: 'usd',
  input_per_million: '0.50',
  cached_input_per_million: '',
  output_per_million: '1.50',
});

function toModelForm(m: LlmModelConfig): LlmModelForm {
  return {
    id: m.id,
    display_name: m.display_name,
    supports_thinking: m.supports_thinking,
    is_local_free: m.is_local_free,
    currency: m.pricing?.currency ?? 'usd',
    input_per_million: m.pricing ? String(m.pricing.input_per_million) : '0.15',
    cached_input_per_million:
      m.pricing?.cached_input_per_million !== null &&
      m.pricing?.cached_input_per_million !== undefined
        ? String(m.pricing.cached_input_per_million)
        : '',
    output_per_million: m.pricing ? String(m.pricing.output_per_million) : '0.60',
  };
}

function blankModel(index: number): LlmModelForm {
  return {
    id: `model-${index + 1}`,
    display_name: `Model ${index + 1}`,
    supports_thinking: false,
    is_local_free: false,
    currency: 'usd',
    input_per_million: '0.50',
    cached_input_per_million: '',
    output_per_million: '1.50',
  };
}

function closeModelModal(): void {
  modelModalOpen.value = false;
}

function loadLlmDraft(provider: LlmProviderDto): void {
  llmTestSeq++;
  llmTesting.value = false;
  modelModalOpen.value = false;
  selectedLlmId.value = provider.id;
  llmDraft.id = provider.id;
  llmDraft.name = provider.name;
  llmDraft.base_url = provider.base_url;
  llmDraft.api_key = '';
  llmDraft.has_api_key = provider.has_api_key;
  llmDraft.default_model_id = provider.default_model_id ?? provider.models[0]?.id ?? '';
  llmDraft.enabled = provider.enabled;
  llmDraft.isNew = false;
  llmDraft.models = provider.models.map(toModelForm);
  llmTestMsg.value = null;
  llmTestError.value = null;
  llmSaveNotice.value = null;
}

function startNewLlmProvider(): void {
  llmTestSeq++;
  llmTesting.value = false;
  modelModalOpen.value = false;
  const id = `llm-${Date.now()}`;
  selectedLlmId.value = id;
  llmDraft.id = id;
  llmDraft.name = '';
  llmDraft.base_url = 'https://api.openai.com/v1';
  llmDraft.api_key = '';
  llmDraft.has_api_key = false;
  llmDraft.default_model_id = 'gpt-4o-mini';
  llmDraft.enabled = true;
  llmDraft.isNew = true;
  llmDraft.models = [
    {
      id: 'gpt-4o-mini',
      display_name: 'GPT-4o Mini',
      supports_thinking: false,
      is_local_free: false,
      currency: 'usd',
      input_per_million: '0.15',
      cached_input_per_million: '0.075',
      output_per_million: '0.60',
    },
  ];
  llmTestMsg.value = null;
  llmTestError.value = null;
  llmSaveNotice.value = null;
}

function openAddModel(): void {
  modelModalIndex.value = -1;
  modelModalDraft.value = blankModel(llmDraft.models.length);
  modelModalOpen.value = true;
}

function openEditModel(idx: number): void {
  const model = llmDraft.models[idx];
  if (!model) {
    return;
  }
  modelModalIndex.value = idx;
  modelModalDraft.value = cloneData(model);
  modelModalOpen.value = true;
}

function handleModelSaved(model: LlmModelForm): void {
  if (modelModalIndex.value >= 0) {
    llmDraft.models.splice(modelModalIndex.value, 1, { ...model });
  } else {
    llmDraft.models.push({ ...model });
  }
  modelModalOpen.value = false;
}

function removeLlmModelRow(idx: number): void {
  llmDraft.models.splice(idx, 1);
  // Never leave `default_model_id` pointing at a row that no longer exists: the save path
  // would otherwise write back a dangling model id.
  if (!llmDraft.models.some((m) => m.id === llmDraft.default_model_id)) {
    llmDraft.default_model_id = llmDraft.models[0]?.id ?? '';
  }
}

watch(
  () => configStore.llmProviders,
  (list) => {
    if (!list.length) {
      if (!llmDraft.isNew) {
        llmDraft.id = '';
        llmDraft.name = '';
        llmDraft.base_url = '';
        llmDraft.api_key = '';
        llmDraft.has_api_key = false;
        llmDraft.default_model_id = '';
        llmDraft.models = [];
      }
      return;
    }
    const found = list.find((p) => p.id === selectedLlmId.value) ?? list[0];
    if (!llmDraft.id || (!llmDraft.isNew && list.some((p) => p.id === found.id))) {
      loadLlmDraft(found);
    }
  },
  { immediate: true },
);

const canSaveLlm = computed(
  () =>
    !llmSaving.value &&
    llmDraft.name.trim().length > 0 &&
    llmDraft.base_url.trim().length > 0,
);

async function testLlmConnection(): Promise<void> {
  const seq = ++llmTestSeq;
  llmTesting.value = true;
  llmTestMsg.value = null;
  llmTestError.value = null;
  try {
    const modelId = llmDraft.default_model_id.trim() || llmDraft.models[0]?.id || 'gpt-4o-mini';
    const matchedModel = llmDraft.models.find((m) => m.id === modelId);
    const res = await configStore.testProviderConnection({
      kind: 'llm',
      provider_id: llmDraft.isNew ? null : llmDraft.id,
      base_url: llmDraft.base_url.trim(),
      model: modelId,
      api_key: llmDraft.api_key.trim() ? llmDraft.api_key.trim() : null,
      supports_thinking: matchedModel?.supports_thinking ?? false,
    });
    if (seq !== llmTestSeq) {
      return;
    }
    llmTestMsg.value = `${t('models.testSuccess')} (${res.message})`;
  } catch (err) {
    if (seq !== llmTestSeq) {
      return;
    }
    llmTestError.value =
      err instanceof CoreClientError
        ? translateCoreError(err.payload)
        : translateCoreError({ error_code: 'other', params: { detail: String(err) } });
  } finally {
    if (seq === llmTestSeq) {
      llmTesting.value = false;
    }
  }
}

async function saveLlmProvider(): Promise<void> {
  if (!llmDraft.name.trim() || !llmDraft.base_url.trim() || llmSaving.value) {
    return;
  }
  llmSaving.value = true;
  llmSaveNotice.value = null;
  appStore.clearError();
  try {
    const models: LlmModelConfig[] = llmDraft.models
      .filter((m) => m.id.trim())
      .map((m) => {
        const input = Number.parseFloat(m.input_per_million);
        const output = Number.parseFloat(m.output_per_million);
        const cached = m.cached_input_per_million.trim()
          ? Number.parseFloat(m.cached_input_per_million)
          : null;
        return {
          id: m.id.trim(),
          display_name: m.display_name.trim() || m.id.trim(),
          supports_thinking: m.supports_thinking,
          is_local_free: m.is_local_free,
          pricing:
            m.is_local_free || !Number.isFinite(input) || !Number.isFinite(output)
              ? null
              : {
                  input_per_million: input,
                  cached_input_per_million:
                    cached !== null && Number.isFinite(cached) ? cached : null,
                  output_per_million: output,
                  currency: m.currency,
                },
        };
      });

    const savedId = llmDraft.id.trim();
    // Guard the persisted default against models filtered out of the final list.
    const requestedDefault = llmDraft.default_model_id.trim();
    const resolvedDefault = models.some((m) => m.id === requestedDefault)
      ? requestedDefault
      : (models[0]?.id ?? null);
    await configStore.saveProvider({
      provider: {
        kind: 'llm',
        id: savedId,
        name: llmDraft.name.trim(),
        base_url: llmDraft.base_url.trim(),
        models,
        default_model_id: resolvedDefault,
        enabled: llmDraft.enabled,
      },
      api_key: llmDraft.api_key.trim() ? llmDraft.api_key.trim() : null,
    });
    const persisted = configStore.llmProviders.find((p) => p.id === savedId);
    if (persisted) {
      loadLlmDraft(persisted);
    } else {
      llmDraft.isNew = false;
      llmDraft.api_key = '';
    }
    llmSaveNotice.value = t('models.providerSaved');
  } catch (err) {
    appStore.setError(err);
  } finally {
    llmSaving.value = false;
  }
}

async function setGlobalDefaultLlm(): Promise<void> {
  try {
    await configStore.saveSettings({
      ...cloneData(configStore.settings),
      default_llm_provider_id: llmDraft.id.trim() || null,
      default_llm_model_id: llmDraft.default_model_id.trim() || null,
    });
    llmSaveNotice.value = t('models.providerSaved');
  } catch (err) {
    appStore.setError(err);
  }
}
</script>

<template>
  <div class="space-y-5">
    <div class="grid grid-cols-2 lg:grid-cols-3 gap-3">
      <button
        v-for="p in configStore.llmProviders"
        :key="p.id"
        type="button"
        class="min-w-0 rounded-[10px] border p-3.5 text-left transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
        :class="
          llmDraft.id === p.id && !llmDraft.isNew
            ? 'bg-active-bg text-active-fg border-accent'
            : 'bg-surface border-hairline text-ink hover:bg-hover-bg shadow-clarity'
        "
        @click="loadLlmDraft(p)"
      >
        <div class="flex items-center justify-between gap-2 min-w-0">
          <span class="text-sm font-semibold truncate">{{ p.name }}</span>
          <span
            v-if="configStore.settings.default_llm_provider_id === p.id"
            class="text-xs px-2 py-0.5 rounded-full bg-surface text-ink border border-hairline shrink-0"
          >
            {{ t('models.activeDefaultBadge') }}
          </span>
        </div>
        <div
          class="text-xs truncate mt-1"
          :class="llmDraft.id === p.id && !llmDraft.isNew ? 'opacity-90' : 'text-ink-secondary'"
        >
          {{ p.base_url }}
        </div>
        <div
          class="text-xs truncate"
          :class="llmDraft.id === p.id && !llmDraft.isNew ? 'opacity-90' : 'text-ink-muted'"
        >
          {{ p.models.length }} · {{ p.default_model_id || '—' }}
        </div>
      </button>

      <button
        type="button"
        data-testid="add-llm-provider-btn"
        class="min-w-0 min-h-[86px] inline-flex items-center justify-center gap-1.5 px-3 py-2 rounded-[10px] border border-dashed border-hairline-strong text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
        @click="startNewLlmProvider"
      >
        <Plus class="w-3.5 h-3.5" />
        <span>{{ t('models.addProvider') }}</span>
      </button>
    </div>

    <section class="clarity-card p-5 space-y-4">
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

        <label class="col-span-12 sm:col-span-6 lg:col-span-8 block min-w-0 space-y-1.5">
          <span class="text-xs font-medium text-ink-secondary">{{ t('models.apiKey') }}</span>
          <input
            v-model="llmDraft.api_key"
            data-testid="llm-provider-api-key"
            type="password"
            :placeholder="llmDraft.has_api_key ? t('models.apiKeySavedHint') : ''"
            class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          />
        </label>

        <label class="col-span-12 sm:col-span-6 lg:col-span-4 block min-w-0 space-y-1.5">
          <span class="text-xs font-medium text-ink-secondary">{{ t('models.defaultModel') }}</span>
          <select
            v-model="llmDraft.default_model_id"
            data-testid="llm-default-model-select"
            class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          >
            <option v-for="m in llmDraft.models" :key="m.id" :value="m.id">
              {{ m.display_name || m.id }}
            </option>
          </select>
        </label>
      </div>

      <div
        v-if="llmTestMsg"
        class="px-3 py-2 rounded-[10px] bg-emerald-500/15 text-xs text-emerald-700 dark:text-emerald-300"
      >
        {{ llmTestMsg }}
      </div>
      <div
        v-if="llmTestError"
        class="px-3 py-2 rounded-[10px] bg-rose-500/15 text-xs text-rose-700 dark:text-rose-300"
      >
        {{ llmTestError }}
      </div>
      <ToastBanner
        data-testid="llm-save-notice"
        :message="llmSaveNotice"
        tone="success"
        @close="llmSaveNotice = null"
      />

      <div class="flex flex-wrap items-center justify-end gap-2 pt-1">
        <button
          v-if="!llmDraft.isNew && llmDraft.id"
          type="button"
          data-testid="set-default-llm-btn"
          class="mr-auto px-3 py-2 rounded-[10px] border border-hairline text-xs font-medium text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="setGlobalDefaultLlm"
        >
          {{ t('models.useAsDefault') }}
        </button>

        <button
          type="button"
          data-testid="test-llm-btn"
          :disabled="llmTesting"
          class="px-3.5 py-2 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="testLlmConnection"
        >
          {{ llmTesting ? t('models.testing') : t('models.testConnection') }}
        </button>

        <button
          type="button"
          data-testid="save-llm-btn"
          :disabled="!canSaveLlm"
          class="btn-accent inline-flex items-center gap-1.5 px-4 py-2 text-xs font-semibold focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="saveLlmProvider"
        >
          <Save class="w-3.5 h-3.5" />
          <span>{{ t('models.saveProvider') }}</span>
        </button>
      </div>
    </section>

    <section class="clarity-card overflow-hidden">
      <div class="px-5 py-3.5 border-b border-border-soft flex items-center justify-between gap-3">
        <h2 class="text-[13px] font-semibold text-ink truncate">{{ t('models.tabs.llm') }}</h2>
        <button
          type="button"
          data-testid="add-llm-model-btn"
          class="inline-flex items-center gap-1 text-xs font-medium text-accent-text hover:underline shrink-0 rounded-[6px] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="openAddModel"
        >
          <Plus class="w-3.5 h-3.5" />
          <span>{{ t('models.addModel') }}</span>
        </button>
      </div>

      <div class="overflow-x-auto thin-scroll">
        <table class="clarity-table table-fixed min-w-[560px]">
          <thead>
            <tr>
              <th class="w-[38%]">{{ t('models.modelId') }}</th>
              <th class="w-[22%]">{{ t('models.supportsThinking') }}</th>
              <th>{{ t('models.currency') }}</th>
              <th class="w-[88px] text-right">
                <span class="sr-only">{{ t('models.editModel') }}</span>
              </th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="(m, idx) in llmDraft.models" :key="`${m.id}-${idx}`">
              <td class="min-w-0">
                <div class="text-[13px] font-medium text-ink truncate">{{ m.id || '—' }}</div>
                <div class="text-xs text-ink-muted truncate">{{ m.display_name || '—' }}</div>
              </td>
              <td>
                <div class="flex flex-wrap gap-1">
                  <span
                    v-if="m.supports_thinking"
                    class="px-2 py-0.5 rounded-full text-xs bg-sky-500/15 text-sky-700 dark:text-sky-300"
                  >
                    {{ t('models.supportsThinking') }}
                  </span>
                  <span
                    v-if="m.is_local_free"
                    class="px-2 py-0.5 rounded-full text-xs bg-emerald-500/15 text-emerald-700 dark:text-emerald-300"
                  >
                    {{ t('models.isLocalFree') }}
                  </span>
                  <span v-if="!m.supports_thinking && !m.is_local_free" class="text-xs text-ink-muted">—</span>
                </div>
              </td>
              <td class="min-w-0">
                <div v-if="m.is_local_free" class="text-xs text-ink-muted">
                  {{ t('models.isLocalFree') }}
                </div>
                <div v-else class="space-y-0.5 min-w-0">
                  <div class="flex items-center gap-1.5 min-w-0">
                    <span class="text-xs font-medium text-ink tabular-nums shrink-0">
                      {{ m.currency === 'cny' ? 'CNY' : 'USD' }}
                    </span>
                    <span
                      class="px-1.5 py-0.5 rounded-full text-xs bg-active-bg text-active-fg border border-accent/30 truncate"
                    >
                      {{ t('models.cloudBilledBadge') }}
                    </span>
                  </div>
                  <div class="text-xs text-ink-secondary tabular-nums truncate">
                    {{ m.input_per_million || '0' }} / {{ m.cached_input_per_million || '—' }} /
                    {{ m.output_per_million || '0' }}
                  </div>
                </div>
              </td>
              <td>
                <div class="flex items-center justify-end gap-1">
                  <button
                    type="button"
                    :data-testid="`edit-llm-model-${idx}`"
                    :aria-label="t('models.editModel')"
                    class="p-1.5 rounded-[8px] text-ink-secondary hover:text-ink hover:bg-hover-bg shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                    @click="openEditModel(idx)"
                  >
                    <Pencil class="w-3.5 h-3.5" />
                  </button>
                  <button
                    type="button"
                    :data-testid="`remove-llm-model-${idx}`"
                    :aria-label="t('models.removeModel')"
                    class="p-1.5 rounded-[8px] text-rose-600 dark:text-rose-400 hover:bg-rose-500/10 shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                    @click="removeLlmModelRow(idx)"
                  >
                    <Trash2 class="w-3.5 h-3.5" />
                  </button>
                </div>
              </td>
            </tr>
            <tr v-if="llmDraft.models.length === 0">
              <td colspan="4" class="text-center text-xs text-ink-muted py-8">
                {{ t('models.addModel') }}
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </section>

    <LlmModelModal
      v-if="modelModalOpen"
      :open="modelModalOpen"
      :model="modelModalDraft"
      @close="closeModelModal"
      @save="handleModelSaved"
    />
  </div>
</template>
