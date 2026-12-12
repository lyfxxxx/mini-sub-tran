<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { AlertTriangle, X } from 'lucide-vue-next';
import { CoreClientError } from '@/api/client';
import { useEscapeToClose } from '@/composables/useEscapeToClose';
import { useI18n } from '@/composables/useI18n';
import { useConfigStore } from '@/stores/useConfigStore';
import { getModelBindings, localModels, parseModelRef } from '@/utils/readiness';

const props = defineProps<{
  open: boolean;
  modelId: string;
}>();
const emit = defineEmits<{ close: []; deleted: [] }>();

const { t, translateCoreError } = useI18n();
const configStore = useConfigStore();

const titleId = 'delete-configured-model-title';
const mode = ref<'record' | 'file'>('record');
const busy = ref(false);
const errorText = ref<string | null>(null);

const model = computed(() =>
  localModels(configStore.settings).find((item) => item.id === props.modelId) ?? null,
);
const isLocal = computed(() => Boolean(model.value));
const bindings = computed(() =>
  getModelBindings(configStore.settings, `local:${props.modelId}`),
);
const fallbackBound = computed(() => Boolean(bindings.value.fallbackModelRef));
const routeLangs = computed(() => bindings.value.routeLanguages.join(', '));

/** When the deleted model carries the fallback, suggest a cloud replacement explicitly. */
const cloudSuggestions = computed(() =>
  configStore.asrProviders
    .filter((provider) => provider.enabled)
    .map((provider) => ({ id: `cloud:${provider.id}`, label: `${provider.name} (${provider.model})` })),
);

const replacement = ref('');

watch(
  () => props.open,
  (isOpen) => {
    if (isOpen) {
      mode.value = 'record';
      busy.value = false;
      errorText.value = null;
      replacement.value = '';
    }
  },
);

async function confirm(): Promise<void> {
  if (busy.value) {
    return;
  }
  busy.value = true;
  errorText.value = null;
  try {
    await configStore.deleteConfiguredLocalModel(props.modelId, mode.value === 'file');
    // Optionally rebind the fallback so readiness recovers in one step.
    if (fallbackBound.value && replacement.value) {
      await configStore.setAsrFallbackModelRef(replacement.value);
    }
    emit('deleted');
    emit('close');
  } catch (err) {
    errorText.value =
      err instanceof CoreClientError
        ? translateCoreError(err.payload)
        : translateCoreError({ error_code: 'other', params: { detail: String(err) } });
  } finally {
    busy.value = false;
  }
}

useEscapeToClose(
  () => props.open,
  () => emit('close'),
  () => !busy.value,
);

/** Keeps the parsed ref unused-warning free while documenting the pool reference shape. */
const parsedRef = computed(() => parseModelRef(`local:${props.modelId}`));
</script>

<template>
  <Transition name="modal">
    <div
      v-if="open"
      class="fixed inset-0 z-40 flex items-center justify-center bg-black/40 px-4"
      @click.self="emit('close')"
    >
      <div
        role="dialog"
        aria-modal="true"
        :aria-labelledby="titleId"
        data-testid="delete-configured-model-modal"
        class="clarity-card w-full max-w-lg p-5 space-y-4"
      >
        <div class="flex items-start justify-between gap-3">
          <div class="min-w-0">
            <h2 :id="titleId" class="text-sm font-semibold text-ink">
              {{ t('asr.modal.delete.title', { name: model?.display_name ?? modelId }) }}
            </h2>
            <p class="text-xs text-ink-secondary mt-1 leading-relaxed">
              {{ t('asr.modal.delete.desc') }}
            </p>
          </div>
          <button
            type="button"
            data-testid="delete-model-close"
            :aria-label="t('common.dismiss')"
            class="p-1.5 rounded-[8px] text-ink-muted hover:text-ink hover:bg-hover-bg shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="emit('close')"
          >
            <X class="w-4 h-4" />
          </button>
        </div>

        <div
          v-if="fallbackBound || routeLangs"
          data-testid="delete-model-bindings"
          class="flex items-start gap-2 px-3 py-2.5 rounded-[10px] bg-amber-500/12 border border-amber-500/30 text-xs text-amber-700 dark:text-amber-300"
        >
          <AlertTriangle class="w-4 h-4 shrink-0 mt-0.5" />
          <div class="space-y-1 min-w-0">
            <p v-if="fallbackBound">{{ t('asr.modal.delete.warnFallback') }}</p>
            <p v-if="routeLangs">{{ t('asr.modal.delete.warnRoutes', { langs: routeLangs }) }}</p>
          </div>
        </div>

        <div
          v-if="fallbackBound && cloudSuggestions.length > 0"
          data-testid="delete-model-replacement"
          class="space-y-1"
        >
          <label class="text-xs font-medium text-ink-secondary" for="delete-model-replacement-select">
            {{ t('asr.modal.delete.replacement') }}
          </label>
          <select
            id="delete-model-replacement-select"
            v-model="replacement"
            data-testid="delete-model-replacement-select"
            class="w-full rounded-[10px] border border-hairline bg-surface px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          >
            <option value="">{{ t('asr.modal.delete.replacementNone') }}</option>
            <option v-for="option in cloudSuggestions" :key="option.id" :value="option.id">
              {{ option.label }}
            </option>
          </select>
        </div>

        <fieldset v-if="isLocal" class="space-y-2">
          <legend class="text-xs font-medium text-ink-secondary">
            {{ t('asr.modal.delete.fileHandling') }}
          </legend>
          <label class="flex items-start gap-2 text-xs text-ink leading-relaxed">
            <input
              v-model="mode"
              data-testid="delete-model-mode-record"
              type="radio"
              value="record"
              class="mt-0.5 accent-[var(--accent)]"
            />
            <span>{{ t('asr.modal.delete.keepFile') }}</span>
          </label>
          <label class="flex items-start gap-2 text-xs text-ink leading-relaxed">
            <input
              v-model="mode"
              data-testid="delete-model-mode-file"
              type="radio"
              value="file"
              class="mt-0.5 accent-[var(--accent)]"
            />
            <span>{{ t('asr.modal.delete.deleteFile') }}</span>
          </label>
        </fieldset>

        <p v-if="parsedRef" class="text-xs text-ink-muted font-mono break-all">
          {{ model?.path }}
        </p>

        <div
          v-if="errorText"
          role="alert"
          data-testid="delete-model-error"
          class="px-3 py-2 rounded-[10px] bg-rose-500/10 border border-rose-500/30 text-xs text-rose-700 dark:text-rose-300"
        >
          {{ errorText }}
        </div>

        <div class="flex items-center justify-end gap-2">
          <button
            type="button"
            data-testid="delete-model-cancel-btn"
            class="px-3 py-2 rounded-[10px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="emit('close')"
          >
            {{ t('common.cancel') }}
          </button>
          <button
            type="button"
            data-testid="delete-model-confirm-btn"
            class="interactive-press px-3 py-2 rounded-[10px] text-xs font-semibold text-white bg-rose-600 hover:bg-rose-700 disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-rose-400"
            :disabled="busy"
            @click="confirm"
          >
            {{ busy ? t('asr.modal.delete.working') : t('asr.modal.delete.confirm') }}
          </button>
        </div>
      </div>
    </div>
  </Transition>
</template>
