<script setup lang="ts">
import { computed } from 'vue';
import { ChevronRight, Copy, RotateCcw } from 'lucide-vue-next';
import type { AsrNodeConfig, PipelineNode } from '@/bindings';
import { useI18n } from '@/composables/useI18n';
import { useConfigStore } from '@/stores/useConfigStore';
import { localModels } from '@/utils/readiness';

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
const configStore = useConfigStore();

const isAsrNode = computed(() => props.node.kind === 'asr');
const asrOverrideMode = computed<'global' | 'local' | 'cloud'>(() => {
  const cfg = props.node.asr_config;
  if (!cfg) {
    return 'global';
  }
  const hasOverride =
    Boolean(cfg.mode_override) ||
    Boolean(cfg.cloud_provider_id_override?.trim()) ||
    Boolean(cfg.local_model_override?.trim());
  if (!hasOverride) {
    return 'global';
  }
  return cfg.mode_override === 'cloud' ? 'cloud' : 'local';
});

const enabledAsrProviders = computed(() =>
  configStore.asrProviders.filter((provider) => provider.enabled),
);

/** GGML tiers that are actually present on disk can be pinned to this step. */
/**
 * Node overrides only offer models from the explicit pool whose file still exists.
 *
 * The catalog is a download list, not an inventory: offering an "installed" tier that the user
 * deleted from the pool would silently pin a step to a missing engine.
 */
const readyWhisperModels = computed(() => {
  const exists = configStore.engineStatus?.local_model_file_exists ?? {};
  return localModels(configStore.settings)
    .filter((model) => exists[model.id] !== false)
    .map((model) => ({
      id: model.id,
      tier: model.official_tier ?? model.display_name,
      quantization: model.quantization,
    }));
});

function ensureAsrConfig(): AsrNodeConfig {
  if (!props.node.asr_config) {
    props.node.asr_config = {
      mode_override: null,
      cloud_provider_id_override: null,
      local_model_override: null,
    };
  }
  return props.node.asr_config;
}

function setAsrOverrideMode(next: 'global' | 'local' | 'cloud'): void {
  if (next === 'global') {
    props.node.asr_config = null;
    return;
  }
  const cfg = ensureAsrConfig();
  cfg.mode_override = next;
  if (next === 'cloud') {
    cfg.local_model_override = null;
    if (!cfg.cloud_provider_id_override?.trim()) {
      cfg.cloud_provider_id_override = enabledAsrProviders.value[0]?.id ?? '';
    }
  } else {
    cfg.cloud_provider_id_override = null;
    if (!cfg.local_model_override?.trim()) {
      cfg.local_model_override = readyWhisperModels.value[0]?.id ?? '';
    }
  }
}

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
  <div v-if="isAsrNode" class="space-y-4" data-testid="asr-override-block">
    <div class="flex items-start justify-between gap-3 px-3 py-2 rounded-[10px] bg-accent-soft text-xs text-ink-secondary">
      <span class="leading-relaxed">{{ t('workflow.asrOverride.hint') }}</span>
    </div>

    <label class="block space-y-1">
      <span class="text-xs font-medium text-ink-secondary">{{ t('presets.nodeName') }}</span>
      <input
        v-model="node.name"
        type="text"
        data-testid="asr-node-name"
        :disabled="inputsDisabled"
        class="w-full h-9 rounded-[10px] border border-hairline bg-input-bg px-2.5 text-[13px] text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] disabled:opacity-65"
      />
    </label>

    <label class="block space-y-1">
      <span class="text-xs font-medium text-ink-secondary">
        {{ t('workflow.asrOverride.engine') }}
      </span>
      <select
        data-testid="asr-override-select"
        :value="asrOverrideMode"
        :disabled="inputsDisabled"
        class="w-full h-9 rounded-[10px] border border-hairline bg-input-bg px-2.5 text-[13px] text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] disabled:opacity-60"
        @change="
          setAsrOverrideMode(
            ($event.target as HTMLSelectElement).value as 'global' | 'local' | 'cloud',
          )
        "
      >
        <option value="global">{{ t('workflow.asrOverride.followGlobal') }}</option>
        <option value="local">{{ t('workflow.asrOverride.pinLocal') }}</option>
        <option value="cloud">{{ t('workflow.asrOverride.pinCloud') }}</option>
      </select>
    </label>

    <label
      v-if="asrOverrideMode === 'local'"
      class="block space-y-1"
      data-testid="asr-override-model-row"
    >
      <span class="text-xs font-medium text-ink-secondary">
        {{ t('workflow.asrOverride.localModel') }}
      </span>
      <select
        data-testid="asr-override-model"
        :value="node.asr_config?.local_model_override ?? ''"
        :disabled="inputsDisabled"
        class="w-full h-9 rounded-[10px] border border-hairline bg-input-bg px-2.5 text-[13px] text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] disabled:opacity-60"
        @change="
          ensureAsrConfig().local_model_override =
            ($event.target as HTMLSelectElement).value || null
        "
      >
        <option value="">{{ t('workflow.asrOverride.chooseModel') }}</option>
        <option v-for="model in readyWhisperModels" :key="model.id" :value="model.id">
          {{ model.tier }} · {{ model.quantization?.toUpperCase() ?? 'FP16' }}
        </option>
      </select>
      <p v-if="readyWhisperModels.length === 0" class="text-xs text-ink-muted leading-relaxed">
        {{ t('workflow.asrOverride.noLocalModel') }}
      </p>
    </label>

    <label
      v-if="asrOverrideMode === 'cloud'"
      class="block space-y-1"
      data-testid="asr-override-provider-row"
    >
      <span class="text-xs font-medium text-ink-secondary">
        {{ t('workflow.asrOverride.cloudProvider') }}
      </span>
      <select
        data-testid="asr-override-provider"
        :value="node.asr_config?.cloud_provider_id_override ?? ''"
        :disabled="inputsDisabled"
        class="w-full h-9 rounded-[10px] border border-hairline bg-input-bg px-2.5 text-[13px] text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] disabled:opacity-60"
        @change="
          ensureAsrConfig().cloud_provider_id_override =
            ($event.target as HTMLSelectElement).value || null
        "
      >
        <option value="">{{ t('workflow.asrOverride.chooseProvider') }}</option>
        <option v-for="provider in enabledAsrProviders" :key="provider.id" :value="provider.id">
          {{ provider.name }} · {{ provider.model }}
        </option>
      </select>
      <p v-if="enabledAsrProviders.length === 0" class="text-xs text-ink-muted leading-relaxed">
        {{ t('workflow.asrOverride.noCloudProvider') }}
      </p>
    </label>
  </div>

  <div v-else-if="llm" class="space-y-4">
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
