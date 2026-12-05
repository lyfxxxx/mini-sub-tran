<script setup lang="ts">
import { reactive, watch } from 'vue';
import { Save, X } from 'lucide-vue-next';
import type { Currency } from '@/bindings';
import { useEscapeToClose } from '@/composables/useEscapeToClose';
import { useI18n } from '@/composables/useI18n';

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

const props = defineProps<{
  open: boolean;
  model: LlmModelForm;
}>();

const emit = defineEmits<{
  close: [];
  save: [model: LlmModelForm];
}>();

const { t } = useI18n();

const form = reactive<LlmModelForm>({
  id: '',
  display_name: '',
  supports_thinking: false,
  is_local_free: false,
  currency: 'usd',
  input_per_million: '0.50',
  cached_input_per_million: '',
  output_per_million: '1.50',
});

watch(
  () => props.model,
  (model) => {
    Object.assign(form, model);
  },
  { immediate: true, deep: true },
);

useEscapeToClose(
  () => props.open,
  () => emit('close'),
);

function submit(): void {
  // A blank model id would persist an unusable model row and a dangling default reference.
  if (!form.id.trim()) {
    return;
  }
  emit('save', { ...form });
}
</script>

<template>
  <div
    v-if="open"
    class="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4"
    @click.self="emit('close')"
  >
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="llm-model-modal-title"
      data-testid="llm-model-modal"
      class="clarity-card w-full max-w-lg max-h-[90vh] flex flex-col overflow-hidden"
    >
      <div class="flex items-center justify-between gap-3 px-5 py-3.5 border-b border-hairline shrink-0">
        <h2 id="llm-model-modal-title" class="text-sm font-semibold text-ink truncate">
          {{ t('models.editModel') }}
        </h2>
        <button
          type="button"
          :aria-label="t('common.dismiss')"
          class="p-1.5 rounded-[8px] text-ink-secondary hover:bg-hover-bg shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="emit('close')"
        >
          <X class="w-4 h-4" />
        </button>
      </div>

      <div class="flex-1 min-h-0 overflow-y-auto thin-scroll p-5 space-y-4">
        <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
          <label class="block space-y-1.5 min-w-0">
            <span class="text-xs font-medium text-ink-secondary">{{ t('models.modelId') }}</span>
            <input
              v-model="form.id"
              data-testid="llm-model-id"
              type="text"
              class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            />
          </label>

          <label class="block space-y-1.5 min-w-0">
            <span class="text-xs font-medium text-ink-secondary">{{ t('models.modelDisplayName') }}</span>
            <input
              v-model="form.display_name"
              data-testid="llm-model-display-name"
              type="text"
              class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            />
          </label>
        </div>

        <div class="flex flex-wrap items-center gap-x-6 gap-y-3">
          <label class="inline-flex items-center gap-2 text-xs text-ink cursor-pointer">
            <span class="clarity-switch">
              <input v-model="form.supports_thinking" type="checkbox" />
              <span class="clarity-switch-track" />
            </span>
            <span>{{ t('models.supportsThinking') }}</span>
          </label>
          <label class="inline-flex items-center gap-2 text-xs text-ink cursor-pointer">
            <span class="clarity-switch">
              <input v-model="form.is_local_free" type="checkbox" />
              <span class="clarity-switch-track" />
            </span>
            <span>{{ t('models.isLocalFree') }}</span>
          </label>
        </div>

        <div v-if="!form.is_local_free" class="space-y-3 rounded-[10px] border border-border-soft bg-surface-muted/40 p-3">
          <div class="flex items-center justify-between gap-2">
            <span class="text-xs font-semibold text-ink">{{ t('models.currency') }}</span>
            <span class="px-2 py-0.5 rounded-full text-xs font-medium bg-active-bg text-active-fg border border-accent/30">
              {{ t('models.cloudBilledBadge') }}
            </span>
          </div>
          <div class="grid grid-cols-2 sm:grid-cols-4 gap-3">
            <label class="block space-y-1.5 min-w-0">
              <span class="text-xs text-ink-muted">{{ t('models.currency') }}</span>
              <select
                v-model="form.currency"
                class="block w-full rounded-[8px] border border-hairline bg-input-bg px-2.5 py-2 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              >
                <option value="usd">USD</option>
                <option value="cny">CNY</option>
              </select>
            </label>
            <label class="block space-y-1.5 min-w-0">
              <span class="text-xs text-ink-muted">{{ t('models.inputPrice') }}</span>
              <input
                v-model="form.input_per_million"
                type="text"
                class="block w-full rounded-[8px] border border-hairline bg-input-bg px-2.5 py-2 text-xs tabular-nums text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              />
            </label>
            <label class="block space-y-1.5 min-w-0">
              <span class="text-xs text-ink-muted">{{ t('models.cachedInputPrice') }}</span>
              <input
                v-model="form.cached_input_per_million"
                type="text"
                class="block w-full rounded-[8px] border border-hairline bg-input-bg px-2.5 py-2 text-xs tabular-nums text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              />
            </label>
            <label class="block space-y-1.5 min-w-0">
              <span class="text-xs text-ink-muted">{{ t('models.outputPrice') }}</span>
              <input
                v-model="form.output_per_million"
                type="text"
                class="block w-full rounded-[8px] border border-hairline bg-input-bg px-2.5 py-2 text-xs tabular-nums text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              />
            </label>
          </div>
        </div>
      </div>

      <div class="flex items-center justify-end gap-2 px-5 py-3 border-t border-hairline shrink-0">
        <button
          type="button"
          class="px-3 py-2 rounded-[10px] border border-hairline text-xs font-medium text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="emit('close')"
        >
          {{ t('common.cancel') }}
        </button>
        <button
          type="button"
          data-testid="llm-model-save-btn"
          :disabled="!form.id.trim()"
          class="btn-accent inline-flex items-center gap-1.5 px-4 py-2 text-xs font-semibold focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] disabled:cursor-not-allowed"
          @click="submit"
        >
          <Save class="w-3.5 h-3.5" />
          <span>{{ t('models.saveModel') }}</span>
        </button>
      </div>
    </div>
  </div>
</template>
