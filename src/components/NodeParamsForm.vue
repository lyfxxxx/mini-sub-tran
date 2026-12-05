<script setup lang="ts">
import { computed } from 'vue';
import { ChevronRight, Copy, RotateCcw } from 'lucide-vue-next';
import type { PipelineNode } from '@/bindings';
import { useI18n } from '@/composables/useI18n';

const props = withDefaults(
  defineProps<{
    node: PipelineNode;
    readonly?: boolean;
    allModels?: Array<{ id: string; label: string }>;
    /** Built-in presets show a read-only banner with a "duplicate" affordance. */
    showBuiltinBanner?: boolean;
    canRestoreDefault?: boolean;
    promptTestId?: string;
    /**
     * Testid for the banner duplicate button. The presets view keeps the primary
     * `duplicate-preset-btn` in its basic-info card, so this one must differ to avoid
     * duplicate testids when both are mounted.
     */
    duplicateTestId?: string;
  }>(),
  {
    readonly: false,
    allModels: () => [],
    showBuiltinBanner: false,
    canRestoreDefault: false,
    promptTestId: undefined,
    duplicateTestId: 'dock-duplicate-preset-btn',
  },
);

const emit = defineEmits<{
  (e: 'duplicate-preset'): void;
  (e: 'restore-default'): void;
}>();

const { t } = useI18n();

const llm = computed(() => props.node.llm_config);
const isSmartSplit = computed(() => props.node.kind === 'smart_split');
const inputsDisabled = computed(() => props.readonly);

function setMaxLineChars(raw: string): void {
  const config = props.node.llm_config;
  if (!config) {
    return;
  }
  const trimmed = raw.trim();
  if (!trimmed) {
    config.max_line_chars = null;
    return;
  }
  const parsed = Number.parseInt(trimmed, 10);
  config.max_line_chars = Number.isFinite(parsed) && parsed > 0 ? parsed : 1;
}

function setModelOverride(raw: string): void {
  if (!props.node.llm_config) {
    return;
  }
  props.node.llm_config.model_override_id = raw || null;
}
</script>

<template>
  <div v-if="llm" class="space-y-4">
    <div
      v-if="showBuiltinBanner"
      class="flex items-start justify-between gap-3 px-3 py-2 rounded-[10px] bg-accent-soft text-xs text-ink-secondary"
    >
      <span class="leading-relaxed">{{ t('presets.builtinReadonlyHint') }}</span>
      <button
        type="button"
        :data-testid="duplicateTestId"
        class="inline-flex items-center gap-1 px-2 py-1 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink shrink-0 hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
        @click="emit('duplicate-preset')"
      >
        <Copy class="w-3 h-3" />
        <span>{{ t('presets.duplicate') }}</span>
      </button>
    </div>

    <label class="block space-y-1">
      <span class="text-xs font-medium text-ink-secondary">{{ t('presets.nodeName') }}</span>
      <input
        v-model="node.name"
        type="text"
        :disabled="inputsDisabled"
        class="w-full h-9 rounded-[10px] border border-hairline bg-input-bg px-2.5 text-[13px] text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] disabled:opacity-65"
      />
    </label>

    <div class="grid grid-cols-2 gap-3">
      <label class="block space-y-1 min-w-0">
        <span class="text-xs font-medium text-ink-secondary">{{ t('presets.ioMode') }}</span>
        <select
          v-model="llm.io_mode"
          :disabled="inputsDisabled || isSmartSplit"
          class="w-full h-9 rounded-[10px] border border-hairline bg-input-bg px-2.5 text-[13px] text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] disabled:opacity-60"
        >
          <option value="source_to_source">{{ t('presets.ioModes.source_to_source') }}</option>
          <option value="source_to_target">{{ t('presets.ioModes.source_to_target') }}</option>
          <option value="bilingual_to_target">{{ t('presets.ioModes.bilingual_to_target') }}</option>
        </select>
      </label>

      <label class="block space-y-1 min-w-0">
        <span class="text-xs font-medium text-ink-secondary">{{ t('presets.strategy') }}</span>
        <select
          v-model="llm.strategy"
          :disabled="inputsDisabled || isSmartSplit"
          class="w-full h-9 rounded-[10px] border border-hairline bg-input-bg px-2.5 text-[13px] text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] disabled:opacity-60"
        >
          <option value="single_pass">{{ t('presets.strategies.single_pass') }}</option>
          <option value="two_pass_reflection">
            {{ t('presets.strategies.two_pass_reflection') }}
          </option>
        </select>
      </label>
    </div>

    <label class="block space-y-1">
      <span class="text-xs font-medium text-ink-secondary">{{ t('presets.modelOverride') }}</span>
      <select
        :value="llm.model_override_id ?? ''"
        :disabled="inputsDisabled"
        class="w-full h-9 rounded-[10px] border border-hairline bg-input-bg px-2.5 text-[13px] text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] disabled:opacity-60"
        @change="setModelOverride(($event.target as HTMLSelectElement).value)"
      >
        <option value="">{{ t('presets.followDefaultModel') }}</option>
        <option v-for="m in allModels" :key="m.id" :value="m.id">{{ m.label }}</option>
      </select>
    </label>

    <div class="space-y-1">
      <div class="h-5 flex items-center justify-between gap-2">
        <span class="text-xs font-medium text-ink-secondary">{{ t('presets.promptTemplate') }}</span>
        <button
          v-if="canRestoreDefault"
          type="button"
          :disabled="inputsDisabled"
          class="inline-flex items-center gap-1 text-xs font-medium text-accent-text hover:underline disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] rounded-[6px]"
          @click="emit('restore-default')"
        >
          <RotateCcw class="w-3 h-3" />
          <span>{{ t('presets.restoreDefault') }}</span>
        </button>
      </div>
      <textarea
        v-model="llm.prompt_template"
        :data-testid="promptTestId"
        rows="3"
        :disabled="inputsDisabled"
        class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-[13px] leading-relaxed text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] disabled:opacity-65"
      />
      <p class="text-xs leading-relaxed text-ink-muted">{{ t('presets.promptVariablesHint') }}</p>
    </div>

    <details class="clarity-details rounded-[10px] border border-hairline bg-surface-muted/40">
      <summary class="px-3 py-2 flex items-center gap-1.5 text-xs font-medium text-ink-secondary">
        <ChevronRight class="chev w-3.5 h-3.5 shrink-0" />
        <span>{{ t('taskDetail.advancedTuning') }}</span>
      </summary>
      <div class="px-3 pb-3 pt-1 space-y-3 border-t border-border-soft">
        <div class="grid grid-cols-2 gap-3">
          <label class="block space-y-1 min-w-0">
            <span class="text-xs font-medium text-ink-secondary">{{ t('presets.temperature') }}</span>
            <input
              v-model.number="llm.temperature"
              type="number"
              step="0.1"
              min="0"
              max="2"
              :disabled="inputsDisabled"
              class="w-full h-9 rounded-[10px] border border-hairline bg-input-bg px-2.5 text-[13px] tabular-nums text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] disabled:opacity-65"
            />
          </label>

          <label class="block space-y-1 min-w-0">
            <span class="text-xs font-medium text-ink-secondary">{{ t('presets.batchSize') }}</span>
            <input
              v-model.number="llm.batch_size"
              type="number"
              min="1"
              :disabled="inputsDisabled"
              class="w-full h-9 rounded-[10px] border border-hairline bg-input-bg px-2.5 text-[13px] tabular-nums text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] disabled:opacity-65"
            />
          </label>

          <label class="block space-y-1 min-w-0">
            <span class="text-xs font-medium text-ink-secondary">{{ t('presets.concurrency') }}</span>
            <input
              v-model.number="llm.concurrency"
              type="number"
              min="1"
              :disabled="inputsDisabled"
              class="w-full h-9 rounded-[10px] border border-hairline bg-input-bg px-2.5 text-[13px] tabular-nums text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] disabled:opacity-65"
            />
          </label>

          <label class="block space-y-1 min-w-0">
            <span class="text-xs font-medium text-ink-secondary">{{ t('presets.maxLineChars') }}</span>
            <input
              type="number"
              min="1"
              :value="llm.max_line_chars ?? ''"
              :disabled="inputsDisabled"
              class="w-full h-9 rounded-[10px] border border-hairline bg-input-bg px-2.5 text-[13px] tabular-nums text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] disabled:opacity-65"
              @input="setMaxLineChars(($event.target as HTMLInputElement).value)"
            />
          </label>
        </div>

        <label class="inline-flex items-center gap-2 text-xs text-ink">
          <span class="clarity-switch">
            <input
              v-model="llm.thinking_enabled"
              type="checkbox"
              :disabled="inputsDisabled"
            />
            <span class="clarity-switch-track" aria-hidden="true" />
          </span>
          <span>{{ t('presets.thinkingEnabled') }}</span>
        </label>
      </div>
    </details>
  </div>
</template>
