<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue';
import { X } from 'lucide-vue-next';
import { CoreClientError } from '@/api/client';
import type { AsrProviderDto, Currency, ProviderTestResult } from '@/bindings';
import { getModelBindings } from '@/utils/readiness';
import { useEscapeToClose } from '@/composables/useEscapeToClose';
import { useI18n } from '@/composables/useI18n';
import { useConfigStore } from '@/stores/useConfigStore';
import { ALL_CURRENCIES } from '@/utils/currency';

const props = defineProps<{
  open: boolean;
  /** `null` creates a new provider; a provider id loads that row for editing. */
  providerId?: string | null;
}>();
const emit = defineEmits<{ close: []; saved: [] }>();

const { t, translateCoreError } = useI18n();
const configStore = useConfigStore();

const titleId = 'cloud-asr-editor-title';
const saving = ref(false);
const testing = ref(false);
const deleting = ref(false);
const errorText = ref<string | null>(null);
const testResult = ref<string | null>(null);
const testFailed = ref(false);

interface DraftProbe {
  snapshot: string;
  granularity: ProviderTestResult['timestamp_granularity'];
}

const draftProbe = ref<DraftProbe | null>(null);

/** 12-column manual form: nothing is pre-filled except sensible transport defaults. */
const form = reactive({
  id: '',
  name: '',
  baseUrl: 'https://api.openai.com/v1',
  model: 'whisper-1',
  apiKey: '',
  hasApiKey: false,
  maxFileSizeMb: 25,
  pricePerMinute: '0.006',
  currency: 'usd' as Currency,
  enabled: true,
  proxyUrl: '',
  proxyTouched: false,
});

/** Any edit after a probe invalidates the remembered result and clears a stale error. */
watch(
  () => [form.baseUrl, form.model, form.apiKey, form.proxyUrl, form.name],
  () => {
    testFailed.value = false;
    errorText.value = null;
    testResult.value = null;
    draftProbe.value = null;
  },
);

const isExisting = computed(() =>
  configStore.asrProviders.some((p) => p.id === form.id),
);

const bindingHint = computed(() => {
  const bindings = getModelBindings(configStore.settings, `cloud:${form.id}`);
  const parts: string[] = [];
  if (bindings.fallbackModelRef) {
    parts.push(t('asr.modal.delete.warnFallback'));
  }
  if (bindings.routeLanguages.length > 0) {
    parts.push(t('asr.modal.delete.warnRoutes', { langs: bindings.routeLanguages.join(', ') }));
  }
  return parts.join(' ');
});

async function confirmDelete(): Promise<void> {
  if (deleting.value) {
    return;
  }
  deleting.value = true;
  errorText.value = null;
  try {
    await configStore.deleteProvider('asr', form.id.trim());
    emit('saved');
    emit('close');
  } catch (err) {
    errorText.value =
      err instanceof CoreClientError
        ? translateCoreError(err.payload)
        : translateCoreError({ error_code: 'other', params: { detail: String(err) } });
  } finally {
    deleting.value = false;
  }
}

const titleText = computed(() =>
  form.hasApiKey || configStore.asrProviders.some((p) => p.id === form.id)
    ? t('asr.modal.cloud.editTitle')
    : t('asr.modal.cloud.createTitle'),
);

/** Reads the current fallback ref without importing Vue reactivity into the modal logic. */
function mini_sub_core_fallback_ref(): string | null {
  return configStore.settings.asr_fallback_model_ref ?? null;
}

function loadFrom(providerId: string | null | undefined): void {
  errorText.value = null;
  testResult.value = null;
  testFailed.value = false;
  draftProbe.value = null;
  form.apiKey = '';
  form.proxyUrl = configStore.settings.proxy_url ?? '';
  form.proxyTouched = false;
  const provider: AsrProviderDto | undefined = providerId
    ? configStore.asrProviders.find((p) => p.id === providerId)
    : undefined;
  if (!provider) {
    form.id = `asr-${Date.now()}`;
    form.name = '';
    form.baseUrl = 'https://api.openai.com/v1';
    form.model = 'whisper-1';
    form.hasApiKey = false;
    form.maxFileSizeMb = 25;
    form.pricePerMinute = '0.006';
    form.currency = 'usd';
    form.enabled = true;
    return;
  }
  form.id = provider.id;
  form.name = provider.name;
  form.baseUrl = provider.base_url;
  form.model = provider.model;
  form.hasApiKey = provider.has_api_key;
  form.maxFileSizeMb = Math.max(1, Math.round(provider.max_file_size_bytes / (1024 * 1024)));
  form.pricePerMinute =
    provider.price_per_minute !== null ? String(provider.price_per_minute) : '';
  form.currency = provider.currency;
  form.enabled = provider.enabled;
}

watch(
  () => props.open,
  (isOpen) => {
    if (isOpen) {
      loadFrom(props.providerId ?? null);
    }
  },
  { immediate: true },
);

const canSubmit = computed(
  () =>
    !saving.value &&
    form.name.trim().length > 0 &&
    form.baseUrl.trim().length > 0 &&
    form.model.trim().length > 0 &&
    (form.hasApiKey || form.apiKey.trim().length > 0),
);

/** Identity of the form state a probe covered; any later edit invalidates it. */
function draftSnapshot(): string {
  return [
    form.baseUrl.trim(),
    form.model.trim(),
    form.apiKey.trim(),
    form.proxyUrl.trim(),
  ].join('|');
}

async function testConnection(): Promise<void> {
  testing.value = true;
  errorText.value = null;
  testResult.value = null;
  testFailed.value = false;
  try {
    // A draft probe must never mark the stored provider verified; it is promoted on save instead.
    const outcome = await configStore.testAndPersistProvider({
      kind: 'asr',
      provider_id: configStore.asrProviders.some((p) => p.id === form.id) ? form.id : null,
      base_url: form.baseUrl.trim(),
      model: form.model.trim(),
      api_key: form.apiKey.trim() ? form.apiKey.trim() : null,
      supports_thinking: null,
      proxy_url: form.proxyUrl.trim(),
    });
    draftProbe.value = outcome.persisted
      ? null
      : { snapshot: draftSnapshot(), granularity: outcome.result.timestamp_granularity };
    testResult.value = `${t('asr.modal.cloud.testOk')} (${outcome.result.timestamp_granularity ?? 'segment'})`;
  } catch (err) {
    testFailed.value = true;
    errorText.value =
      err instanceof CoreClientError
        ? translateCoreError(err.payload)
        : translateCoreError({ error_code: 'other', params: { detail: String(err) } });
  } finally {
    testing.value = false;
  }
}

async function save(): Promise<void> {
  if (!canSubmit.value) {
    return;
  }
  saving.value = true;
  errorText.value = null;
  try {
    const price = form.pricePerMinute.trim()
      ? Number.parseFloat(form.pricePerMinute)
      : null;
    await configStore.saveProvider({
      provider: {
        kind: 'asr',
        id: form.id.trim(),
        name: form.name.trim(),
        base_url: form.baseUrl.trim(),
        model: form.model.trim(),
        max_file_size_bytes: Math.max(1, form.maxFileSizeMb) * 1024 * 1024,
        price_per_minute: price !== null && Number.isFinite(price) ? price : null,
        currency: form.currency,
        enabled: form.enabled,
      },
      api_key: form.apiKey.trim() ? form.apiKey.trim() : null,
    });
    // The first enabled cloud provider auto-binds as the mandatory fallback.
    if (form.enabled && !mini_sub_core_fallback_ref()) {
      await configStore.setAsrFallbackModelRef(`cloud:${form.id.trim()}`);
    }
    // The shared proxy is global: only persist it when the user actually edited the field.
    if (form.proxyTouched) {
      await configStore.patchSettings({
        proxy_url: form.proxyUrl.trim() ? form.proxyUrl.trim() : null,
      });
    }
    // Promote a draft probe that covered exactly this payload; otherwise an edited proxy
    // invalidates the stored verification so the UI can never claim a stale green state.
    const probe = draftProbe.value;
    if (probe && probe.snapshot === draftSnapshot()) {
      await configStore.confirmProviderVerified('asr', form.id.trim(), probe.granularity);
    } else if (form.proxyTouched) {
      await configStore.clearProviderVerification('asr', form.id.trim());
    }
    draftProbe.value = null;
    emit('saved');
    emit('close');
  } catch (err) {
    errorText.value =
      err instanceof CoreClientError
        ? translateCoreError(err.payload)
        : translateCoreError({ error_code: 'other', params: { detail: String(err) } });
  } finally {
    saving.value = false;
  }
}

useEscapeToClose(
  () => props.open,
  () => emit('close'),
  () => !saving.value,
);
</script>

<template>
  <Transition name="modal">
    <div
      v-if="open"
      class="fixed inset-0 z-40 flex items-center justify-center bg-black/40 px-4 py-6"
      @click.self="emit('close')"
    >
      <div
        role="dialog"
        aria-modal="true"
        :aria-labelledby="titleId"
        data-testid="cloud-asr-editor-modal"
        class="clarity-card w-full max-w-2xl max-h-[calc(100vh-48px)] overflow-y-auto p-5 space-y-4"
      >
        <div class="flex items-start justify-between gap-3">
          <div class="min-w-0">
            <h2 :id="titleId" class="text-sm font-semibold text-ink">{{ titleText }}</h2>
            <p class="text-xs text-ink-secondary mt-1 leading-relaxed">
              {{ t('asr.modal.cloud.desc') }}
            </p>
          </div>
          <button
            type="button"
            data-testid="cloud-asr-editor-close"
            :aria-label="t('common.dismiss')"
            class="p-1.5 rounded-[8px] text-ink-muted hover:text-ink hover:bg-hover-bg shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="emit('close')"
          >
            <X class="w-4 h-4" />
          </button>
        </div>

        <div class="grid grid-cols-1 sm:grid-cols-2 gap-x-4 gap-y-3">
          <label class="space-y-1">
            <span class="text-xs font-medium text-ink-secondary">{{ t('asr.modal.cloud.name') }}</span>
            <input
              v-model="form.name"
              data-testid="cloud-asr-name"
              type="text"
              placeholder="Groq"
              class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            />
          </label>
          <label class="space-y-1">
            <span class="text-xs font-medium text-ink-secondary">{{ t('asr.modal.cloud.id') }}</span>
            <input
              v-model="form.id"
              data-testid="cloud-asr-id"
              type="text"
              class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink font-mono focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            />
          </label>
          <label class="space-y-1 sm:col-span-2">
            <span class="text-xs font-medium text-ink-secondary">{{ t('asr.modal.cloud.baseUrl') }}</span>
            <input
              v-model="form.baseUrl"
              data-testid="cloud-asr-base-url"
              type="url"
              class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink font-mono focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            />
          </label>
          <label class="space-y-1">
            <span class="text-xs font-medium text-ink-secondary">{{ t('asr.modal.cloud.model') }}</span>
            <input
              v-model="form.model"
              data-testid="cloud-asr-model"
              type="text"
              class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink font-mono focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            />
          </label>
          <label class="space-y-1">
            <span class="text-xs font-medium text-ink-secondary">{{ t('asr.modal.cloud.apiKey') }}</span>
            <input
              v-model="form.apiKey"
              data-testid="cloud-asr-api-key"
              type="password"
              autocomplete="off"
              :placeholder="form.hasApiKey ? t('asr.modal.cloud.apiKeySaved') : 'sk-...'"
              class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink font-mono focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            />
          </label>
          <label class="space-y-1">
            <span class="text-xs font-medium text-ink-secondary">{{ t('asr.modal.cloud.maxFileSize') }}</span>
            <input
              v-model.number="form.maxFileSizeMb"
              data-testid="cloud-asr-max-size"
              type="number"
              min="1"
              class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink tabular-nums focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            />
          </label>
          <label class="space-y-1">
            <span class="text-xs font-medium text-ink-secondary">{{ t('asr.modal.cloud.price') }}</span>
            <input
              v-model="form.pricePerMinute"
              data-testid="cloud-asr-price"
              type="text"
              inputmode="decimal"
              class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink tabular-nums focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            />
          </label>
          <label class="space-y-1">
            <span class="text-xs font-medium text-ink-secondary">{{ t('asr.modal.cloud.currency') }}</span>
            <select
              v-model="form.currency"
              data-testid="cloud-asr-currency"
              class="w-full rounded-[10px] border border-hairline bg-surface px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            >
              <option v-for="curr in ALL_CURRENCIES" :key="curr.code" :value="curr.code">
                {{ curr.iso }} ({{ curr.symbol }})
              </option>
            </select>
          </label>
          <label class="space-y-1 sm:col-span-2">
            <span class="text-xs font-medium text-ink-secondary">{{ t('asr.modal.cloud.proxy') }}</span>
            <input
              v-model="form.proxyUrl"
              data-testid="cloud-asr-proxy"
              type="text"
              :placeholder="t('asr.modal.cloud.proxyPlaceholder')"
              class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink font-mono focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @input="form.proxyTouched = true"
            />
            <span class="block text-xs text-ink-muted leading-relaxed">
              {{ t('asr.modal.cloud.proxyHint') }}
            </span>
          </label>
          <label class="flex items-center gap-2 text-xs text-ink-secondary sm:col-span-2">
            <input
              v-model="form.enabled"
              data-testid="cloud-asr-enabled"
              type="checkbox"
              class="accent-[var(--accent)]"
            />
            <span>{{ t('asr.modal.cloud.enabled') }}</span>
          </label>
        </div>

        <div
          v-if="errorText"
          role="alert"
          data-testid="cloud-asr-error"
          class="px-3 py-2 rounded-[10px] bg-rose-500/10 border border-rose-500/30 text-xs text-rose-700 dark:text-rose-300"
        >
          {{ errorText }}
        </div>
        <p
          v-if="testResult"
          data-testid="cloud-asr-test-ok"
          class="text-xs text-emerald-700 dark:text-emerald-300"
        >
          {{ testResult }}
        </p>

        <div
          v-if="isExisting"
          class="flex flex-wrap items-center justify-start gap-2"
        >
          <button
            type="button"
            data-testid="cloud-asr-delete-btn"
            class="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-[8px] border border-rose-500/30 bg-rose-500/10 text-xs font-medium text-rose-700 dark:text-rose-300 hover:bg-rose-500/20 disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            :disabled="deleting || testing || saving"
            @click="confirmDelete"
          >
            {{ deleting ? t('asr.modal.delete.working') : t('asr.models.remove') }}
          </button>
          <p v-if="bindingHint" class="text-xs text-amber-700 dark:text-amber-300 tabular-nums">
            {{ bindingHint }}
          </p>
        </div>

        <div class="flex flex-wrap items-center justify-between gap-2">
          <button
            type="button"
            data-testid="cloud-asr-test-btn"
            class="px-3 py-2 rounded-[10px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            :disabled="testing || !form.baseUrl.trim() || !form.model.trim()"
            @click="testConnection"
          >
            {{ testing ? t('asr.modal.cloud.testing') : t('asr.modal.cloud.test') }}
          </button>
          <div class="flex items-center gap-2">
            <button
              type="button"
              data-testid="cloud-asr-cancel-btn"
              class="px-3 py-2 rounded-[10px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="emit('close')"
            >
              {{ t('common.cancel') }}
            </button>
            <button
              type="button"
              data-testid="cloud-asr-save-btn"
              class="btn-accent interactive-press px-3 py-2 rounded-[10px] text-xs font-semibold disabled:opacity-50"
              :disabled="!canSubmit || testFailed"
              @click="save"
            >
              {{ saving ? t('asr.modal.cloud.saving') : t('asr.modal.cloud.save') }}
            </button>
          </div>
        </div>
      </div>
    </div>
  </Transition>
</template>
