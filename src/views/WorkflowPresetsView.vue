<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import {
  ArrowDown,
  ArrowUp,
  ChevronDown,
  ChevronUp,
  Copy,
  Plus,
  RotateCcw,
  Save,
  Trash2,
} from 'lucide-vue-next';
import type { PipelineNode, WorkflowPreset } from '@/bindings';
import ToastBanner from '@/components/ToastBanner.vue';
import WorkspaceHeader from '@/components/WorkspaceHeader.vue';
import { useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import {
  canMoveWorkflowNode,
  cloneData,
  createCustomLlmNode,
  createDefaultSkeletonNodes,
  createSmartSplitNode,
  validateWorkflowNodes,
} from '@/utils/workflow';

const DEFAULT_PROMPT_BY_ID: Record<string, string> = {
  smart_split:
    'Split long transcripts into natural, readable subtitle segments along punctuation and semantic boundaries without altering words. {{context}}',
  proofread_source:
    'Fix obvious ASR homophone typos, punctuation, and capitalization errors in the source subtitles while preserving exact cue meaning. {{context}}',
  translate:
    'Translate each subtitle cue concisely and naturally into {{target_language}}. {{context}}',
  reflection_translate:
    'Translate each subtitle cue into {{target_language}} with faithful terminology, then critique and polish phrasing for natural subtitle readability. {{context}}',
};

const PRESET_DESC_KEYS: Record<string, string> = {
  'workflow.preset.fast': 'workflow.presetDesc.fast',
  'workflow.preset.default': 'workflow.presetDesc.default',
  'workflow.preset.reflection': 'workflow.presetDesc.reflection',
};

const { t, translateBuiltinName } = useI18n();
const appStore = useAppStore();
const configStore = useConfigStore();

function translatePresetDescription(preset: WorkflowPreset): string {
  const descKey = preset.i18n_key ? PRESET_DESC_KEYS[preset.i18n_key] : undefined;
  return translateBuiltinName(descKey ?? null, preset.description ?? '');
}

const selectedPresetId = ref<string>('preset-default');
const draft = ref<WorkflowPreset | null>(null);
const expandedNodeId = ref<string | null>(null);
const saving = ref(false);
const deleting = ref(false);
const savedToast = ref(false);

const allModels = computed(() =>
  configStore.llmProviders.flatMap((p) =>
    p.models.map((m) => ({
      id: m.id,
      label: `${p.name} · ${m.display_name || m.id}`,
    })),
  ),
);

function loadDraftFromPreset(preset: WorkflowPreset): void {
  selectedPresetId.value = preset.id;
  draft.value = cloneData(preset);
  expandedNodeId.value =
    draft.value.nodes.find((n) => n.kind === 'llm_transform' || n.kind === 'smart_split')?.id ??
    null;
  savedToast.value = false;
}

watch(
  () => configStore.workflowPresets,
  (presets) => {
    if (!presets.length) {
      return;
    }
    const matched =
      presets.find((p) => p.id === selectedPresetId.value) ??
      presets.find((p) => p.id === 'preset-default') ??
      presets[0];
    if (!draft.value || !presets.some((p) => p.id === draft.value?.id)) {
      loadDraftFromPreset(matched);
    }
  },
  { immediate: true },
);

const validationError = computed<string | null>(() => {
  if (!draft.value) {
    return null;
  }
  if (!draft.value.name.trim()) {
    return t('presets.validation.emptyPresetName');
  }
  const issue = validateWorkflowNodes(draft.value.nodes);
  return issue ? t(issue.key, issue.params) : null;
});

const hasSmartSplit = computed(() =>
  Boolean(draft.value?.nodes.some((n) => n.kind === 'smart_split')),
);

function createBlankPreset(): void {
  const fastPreset = configStore.workflowPresets.find((p) => p.id === 'preset-fast');
  const baseNodes: PipelineNode[] = fastPreset
    ? cloneData(fastPreset.nodes)
    : createDefaultSkeletonNodes();
  const newPreset: WorkflowPreset = {
    id: `preset-custom-${Date.now()}`,
    name: `${t('presets.customBadge')} ${configStore.workflowPresets.length + 1}`,
    i18n_key: null,
    description: '',
    is_builtin: false,
    nodes: baseNodes,
    created_at: new Date().toISOString(),
  };
  selectedPresetId.value = newPreset.id;
  draft.value = newPreset;
  expandedNodeId.value = newPreset.nodes.find((n) => n.kind === 'llm_transform')?.id ?? null;
  savedToast.value = false;
}

function duplicateCurrentPreset(): void {
  if (!draft.value) {
    return;
  }
  const copy: WorkflowPreset = {
    ...cloneData(draft.value),
    id: `preset-custom-${Date.now()}`,
    name: `${translateBuiltinName(draft.value.i18n_key, draft.value.name)} (Copy)`,
    description: translatePresetDescription(draft.value),
    i18n_key: null,
    is_builtin: false,
    created_at: new Date().toISOString(),
  };
  selectedPresetId.value = copy.id;
  draft.value = copy;
  savedToast.value = false;
}

function addSmartSplitNode(): void {
  if (!draft.value || draft.value.is_builtin || hasSmartSplit.value) {
    return;
  }
  const asrIdx = draft.value.nodes.findIndex((n) => n.kind === 'asr');
  const insertAt = asrIdx >= 0 ? asrIdx + 1 : 0;
  const node = createSmartSplitNode();
  draft.value.nodes.splice(insertAt, 0, node);
  expandedNodeId.value = node.id;
}

function addCustomLlm(): void {
  if (!draft.value || draft.value.is_builtin) {
    return;
  }
  const node = createCustomLlmNode(
    draft.value.nodes,
    `Step ${draft.value.nodes.length + 1}`,
  );
  draft.value.nodes.push(node);
  expandedNodeId.value = node.id;
}

function moveNode(index: number, direction: -1 | 1): void {
  if (!draft.value || draft.value.is_builtin || !canMoveWorkflowNode(draft.value.nodes, index, direction)) {
    return;
  }
  const nodes = draft.value.nodes;
  const target = index + direction;
  const tmp = nodes[index];
  nodes[index] = nodes[target];
  nodes[target] = tmp;
}

function removeNode(index: number): void {
  if (!draft.value || draft.value.is_builtin) {
    return;
  }
  const node = draft.value.nodes[index];
  if (!node || node.kind === 'extract_audio' || node.kind === 'asr') {
    return;
  }
  draft.value.nodes.splice(index, 1);
  if (expandedNodeId.value === node.id) {
    expandedNodeId.value = null;
  }
}

function restoreDefaultPrompt(node: PipelineNode): void {
  if (!node.llm_config) {
    return;
  }
  const fallback = DEFAULT_PROMPT_BY_ID[node.id];
  if (fallback) {
    node.llm_config.prompt_template = fallback;
  }
}

function setMaxLineChars(node: PipelineNode, raw: string): void {
  if (!node.llm_config) {
    return;
  }
  const trimmed = raw.trim();
  if (!trimmed) {
    node.llm_config.max_line_chars = null;
    return;
  }
  const parsed = Number.parseInt(trimmed, 10);
  node.llm_config.max_line_chars = Number.isFinite(parsed) && parsed > 0 ? parsed : 1;
}

async function saveCurrentPreset(): Promise<void> {
  if (!draft.value || draft.value.is_builtin || validationError.value || saving.value) {
    return;
  }
  saving.value = true;
  appStore.clearError();
  try {
    await configStore.saveWorkflowPreset(cloneData(draft.value));
    savedToast.value = true;
    const saved = configStore.workflowPresets.find((p) => p.id === draft.value?.id);
    if (saved) {
      loadDraftFromPreset(saved);
      savedToast.value = true;
    }
  } catch (err) {
    appStore.setError(err);
  } finally {
    saving.value = false;
  }
}

async function deleteCurrentPreset(): Promise<void> {
  if (!draft.value || draft.value.is_builtin || deleting.value) {
    return;
  }
  deleting.value = true;
  appStore.clearError();
  try {
    const id = draft.value.id;
    const existsInStore = configStore.workflowPresets.some((p) => p.id === id);
    if (existsInStore) {
      await configStore.deleteWorkflowPreset(id);
    }
    const next = configStore.workflowPresets[0];
    if (next) {
      loadDraftFromPreset(next);
    } else {
      draft.value = null;
    }
  } catch (err) {
    appStore.setError(err);
  } finally {
    deleting.value = false;
  }
}
</script>

<template>
  <div>
    <WorkspaceHeader :title="t('presets.title')" :subtitle="t('presets.subtitle')">
      <template #actions>
        <button
          type="button"
          data-testid="create-preset-btn"
          class="inline-flex items-center gap-1.5 px-3.5 py-1.5 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg shadow-clarity focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="createBlankPreset"
        >
          <Plus class="w-4 h-4" />
          <span>{{ t('presets.createPreset') }}</span>
        </button>
      </template>
    </WorkspaceHeader>

    <div class="max-w-5xl mx-auto p-6 space-y-5">
      <ToastBanner
        data-testid="preset-saved-toast"
        :message="savedToast ? t('presets.savedToast') : null"
        tone="success"
        @close="savedToast = false"
      />

      <div class="grid grid-cols-1 lg:grid-cols-12 gap-5">
        <!-- Preset list -->
        <div class="lg:col-span-4 space-y-2">
          <button
            v-for="preset in configStore.workflowPresets"
            :key="preset.id"
            type="button"
            :data-testid="`preset-item-${preset.id}`"
            class="w-full rounded-[12px] border p-3.5 text-left transition-colors space-y-1 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            :class="
              draft?.id === preset.id
                ? 'bg-active-bg text-active-fg border-accent/30'
                : 'bg-surface border-hairline text-ink hover:bg-hover-bg shadow-clarity'
            "
            @click="loadDraftFromPreset(preset)"
          >
            <div class="flex items-center justify-between gap-2">
              <span class="text-sm font-semibold truncate">
                {{ translateBuiltinName(preset.i18n_key, preset.name) }}
              </span>
              <span
                class="text-xs px-2 py-0.5 rounded-full font-medium shrink-0"
                :class="
                  draft?.id === preset.id
                    ? 'bg-surface text-ink'
                    : preset.is_builtin
                      ? 'bg-accent-soft text-accent-text'
                      : 'bg-surface-muted text-ink-secondary'
                "
              >
                {{ preset.is_builtin ? t('presets.builtinBadge') : t('presets.customBadge') }}
              </span>
            </div>
            <p
              v-if="translatePresetDescription(preset)"
              class="text-xs line-clamp-2"
              :class="draft?.id === preset.id ? 'opacity-90' : 'text-ink-secondary'"
            >
              {{ translatePresetDescription(preset) }}
            </p>
          </button>
        </div>

        <!-- Preset editor -->
        <div v-if="draft" class="lg:col-span-8 space-y-4">
          <section class="clarity-card p-5 space-y-4">
            <div class="flex flex-wrap items-center justify-between gap-2">
              <div class="flex items-center gap-2 min-w-0">
                <span class="text-base font-semibold text-ink truncate">
                  {{ translateBuiltinName(draft.i18n_key, draft.name) }}
                </span>
                <span
                  class="text-xs px-2 py-0.5 rounded-full font-medium shrink-0"
                  :class="
                    draft.is_builtin
                      ? 'bg-accent-soft text-accent-text'
                      : 'bg-surface-muted text-ink-secondary'
                  "
                >
                  {{ draft.is_builtin ? t('presets.builtinBadge') : t('presets.customBadge') }}
                </span>
              </div>

              <div class="flex items-center gap-2">
                <button
                  type="button"
                  data-testid="duplicate-preset-btn"
                  class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="duplicateCurrentPreset"
                >
                  <Copy class="w-3.5 h-3.5" />
                  <span>{{ t('presets.duplicate') }}</span>
                </button>

                <button
                  type="button"
                  data-testid="delete-preset-btn"
                  :disabled="draft.is_builtin || deleting"
                  :title="draft.is_builtin ? t('presets.cannotDeleteBuiltin') : t('presets.delete')"
                  class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-[10px] border border-hairline text-xs font-medium text-rose-600 dark:text-rose-400 hover:bg-rose-500/10 disabled:opacity-40 disabled:cursor-not-allowed focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="deleteCurrentPreset"
                >
                  <Trash2 class="w-3.5 h-3.5" />
                  <span>{{ t('presets.delete') }}</span>
                </button>

                <button
                  v-if="!draft.is_builtin"
                  type="button"
                  data-testid="save-preset-btn"
                  :disabled="Boolean(validationError) || saving"
                  class="btn-accent inline-flex items-center gap-1.5 px-3.5 py-1.5 text-xs font-semibold focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="saveCurrentPreset"
                >
                  <Save class="w-3.5 h-3.5" />
                  <span>{{ t('presets.save') }}</span>
                </button>
              </div>
            </div>

            <div
              v-if="draft.is_builtin"
              class="px-3 py-2 rounded-[10px] bg-accent-soft text-xs text-ink-secondary"
            >
              {{ t('presets.builtinReadonlyHint') }}
            </div>

            <div
              v-if="validationError"
              class="px-3 py-2 rounded-[10px] bg-rose-500/15 text-xs text-rose-700 dark:text-rose-300"
            >
              {{ t('presets.validationError') }}: {{ validationError }}
            </div>

            <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
              <label class="block space-y-1">
                <span class="text-xs font-medium text-ink-secondary">{{ t('presets.presetName') }}</span>
                <input
                  v-model="draft.name"
                  data-testid="preset-name-input"
                  type="text"
                  :disabled="draft.is_builtin"
                  class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] disabled:opacity-65"
                />
              </label>

              <label class="block space-y-1">
                <span class="text-xs font-medium text-ink-secondary">{{ t('presets.presetDescription') }}</span>
                <input
                  :value="draft.is_builtin ? translatePresetDescription(draft) : (draft.description ?? '')"
                  data-testid="preset-description-input"
                  type="text"
                  :disabled="draft.is_builtin"
                  class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] disabled:opacity-65"
                  @input="
                    if (draft && !draft.is_builtin) {
                      draft.description = ($event.target as HTMLInputElement).value;
                    }
                  "
                />
              </label>
            </div>
          </section>

          <!-- Linear nodes editor -->
          <section class="clarity-card p-5 space-y-3">
            <div class="flex flex-wrap items-center justify-between gap-2">
              <h2 class="text-sm font-semibold text-ink">{{ t('newTask.pipelinePreview') }}</h2>
              <div v-if="!draft.is_builtin" class="flex items-center gap-2">
                <button
                  v-if="!hasSmartSplit"
                  type="button"
                  data-testid="add-smart-split-btn"
                  class="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="addSmartSplitNode"
                >
                  <Plus class="w-3.5 h-3.5" />
                  <span>{{ t('presets.addSmartSplit') }}</span>
                </button>

                <button
                  type="button"
                  data-testid="add-node-btn"
                  class="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="addCustomLlm"
                >
                  <Plus class="w-3.5 h-3.5" />
                  <span>{{ t('presets.addNode') }}</span>
                </button>
              </div>
            </div>

            <div class="divide-y divide-border-soft">
              <div
                v-for="(node, idx) in draft.nodes"
                :key="node.id"
                :data-testid="`preset-node-${node.id}`"
                class="py-3 first:pt-1 last:pb-1 space-y-3"
              >
                <div class="flex flex-wrap items-center justify-between gap-2">
                  <button
                    type="button"
                    :aria-expanded="node.llm_config ? expandedNodeId === node.id : undefined"
                    class="flex items-center gap-2 text-left min-w-0 flex-1 rounded-[8px] py-0.5 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                    :class="node.llm_config ? 'cursor-pointer hover:text-accent-text' : 'cursor-default'"
                    @click="
                      node.llm_config
                        ? (expandedNodeId = expandedNodeId === node.id ? null : node.id)
                        : undefined
                    "
                  >
                    <span class="text-xs tabular-nums text-ink-muted w-5 shrink-0">{{ idx + 1 }}.</span>
                    <span
                      class="text-sm font-semibold truncate"
                      :class="node.enabled ? 'text-ink' : 'text-ink-muted line-through'"
                    >
                      {{ translateBuiltinName(node.i18n_key, node.name) }}
                    </span>
                    <span
                      v-if="node.llm_config"
                      class="ml-auto inline-flex items-center text-ink-muted shrink-0"
                      aria-hidden="true"
                    >
                      <ChevronUp v-if="expandedNodeId === node.id" class="w-4 h-4" />
                      <ChevronDown v-else class="w-4 h-4" />
                    </span>
                  </button>

                  <div class="flex items-center gap-1.5 shrink-0">
                    <label
                      v-if="node.kind === 'smart_split' || node.kind === 'llm_transform'"
                      class="inline-flex items-center gap-1 text-xs text-ink-secondary mr-1 cursor-pointer"
                    >
                      <input
                        v-model="node.enabled"
                        type="checkbox"
                        :disabled="draft.is_builtin"
                        class="rounded accent-[var(--accent)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                      />
                      <span>{{ node.enabled ? t('common.enabled') : t('common.disabled') }}</span>
                    </label>

                    <template v-if="!draft.is_builtin && node.kind !== 'extract_audio' && node.kind !== 'asr'">
                      <button
                        type="button"
                        :disabled="!canMoveWorkflowNode(draft.nodes, idx, -1)"
                        :aria-label="t('taskDetail.moveUp')"
                        class="p-1.5 rounded-[8px] border border-hairline text-ink-secondary hover:bg-hover-bg disabled:opacity-35 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                        @click="moveNode(idx, -1)"
                      >
                        <ArrowUp class="w-3.5 h-3.5" />
                      </button>
                      <button
                        type="button"
                        :disabled="!canMoveWorkflowNode(draft.nodes, idx, 1)"
                        :aria-label="t('taskDetail.moveDown')"
                        class="p-1.5 rounded-[8px] border border-hairline text-ink-secondary hover:bg-hover-bg disabled:opacity-35 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                        @click="moveNode(idx, 1)"
                      >
                        <ArrowDown class="w-3.5 h-3.5" />
                      </button>
                      <button
                        type="button"
                        :aria-label="t('taskDetail.deleteNode')"
                        class="p-1.5 rounded-[8px] border border-hairline text-rose-600 dark:text-rose-400 hover:bg-rose-500/10 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                        @click="removeNode(idx)"
                      >
                        <Trash2 class="w-3.5 h-3.5" />
                      </button>
                    </template>
                  </div>
                </div>

                <!-- LLM Node Config Editor -->
                <div
                  v-if="node.llm_config && expandedNodeId === node.id"
                  class="pt-3 border-t border-border-soft space-y-3"
                >
                  <div class="grid grid-cols-1 sm:grid-cols-3 gap-3">
                    <label class="block space-y-1">
                      <span class="text-xs font-medium text-ink-secondary">{{ t('presets.nodeName') }}</span>
                      <input
                        v-model="node.name"
                        type="text"
                        :disabled="draft.is_builtin"
                        class="w-full rounded-[10px] border border-hairline bg-input-bg px-2.5 py-1.5 text-[13px] text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] disabled:opacity-65"
                      />
                    </label>

                    <label class="block space-y-1">
                      <span class="text-xs font-medium text-ink-secondary">{{ t('presets.ioMode') }}</span>
                      <select
                        v-model="node.llm_config.io_mode"
                        :disabled="draft.is_builtin || node.kind === 'smart_split'"
                        class="w-full rounded-[10px] border border-hairline bg-input-bg px-2.5 py-1.5 text-[13px] text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] disabled:opacity-65"
                      >
                        <option value="source_to_source">{{ t('presets.ioModes.source_to_source') }}</option>
                        <option value="source_to_target">{{ t('presets.ioModes.source_to_target') }}</option>
                        <option value="bilingual_to_target">{{ t('presets.ioModes.bilingual_to_target') }}</option>
                      </select>
                    </label>

                    <label class="block space-y-1">
                      <span class="text-xs font-medium text-ink-secondary">{{ t('presets.strategy') }}</span>
                      <select
                        v-model="node.llm_config.strategy"
                        :disabled="draft.is_builtin || node.kind === 'smart_split'"
                        class="w-full rounded-[10px] border border-hairline bg-input-bg px-2.5 py-1.5 text-[13px] text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] disabled:opacity-65"
                      >
                        <option value="single_pass">{{ t('presets.strategies.single_pass') }}</option>
                        <option value="two_pass_reflection">
                          {{ t('presets.strategies.two_pass_reflection') }}
                        </option>
                      </select>
                    </label>
                  </div>

                  <div class="space-y-1">
                    <div class="flex items-center justify-between">
                      <span class="text-xs font-medium text-ink-secondary">{{ t('presets.promptTemplate') }}</span>
                      <button
                        v-if="!draft.is_builtin && DEFAULT_PROMPT_BY_ID[node.id]"
                        type="button"
                        class="inline-flex items-center gap-1 text-xs font-medium text-accent-text hover:underline rounded-[6px] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                        @click="restoreDefaultPrompt(node)"
                      >
                        <RotateCcw class="w-3 h-3" />
                        <span>{{ t('presets.restoreDefault') }}</span>
                      </button>
                    </div>
                    <textarea
                      v-model="node.llm_config.prompt_template"
                      rows="3"
                      :disabled="draft.is_builtin"
                      class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-[13px] text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] disabled:opacity-65"
                    />
                    <p class="text-xs text-ink-muted">{{ t('presets.promptVariablesHint') }}</p>
                  </div>

                  <div class="grid grid-cols-2 sm:grid-cols-5 gap-3">
                    <label class="block space-y-1 sm:col-span-2">
                      <span class="text-xs font-medium text-ink-secondary">{{ t('presets.modelOverride') }}</span>
                      <select
                        :value="node.llm_config.model_override_id ?? ''"
                        :disabled="draft.is_builtin"
                        class="w-full rounded-[10px] border border-hairline bg-input-bg px-2.5 py-1.5 text-[13px] text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] disabled:opacity-65"
                        @change="
                          node.llm_config.model_override_id =
                            ($event.target as HTMLSelectElement).value || null
                        "
                      >
                        <option value="">{{ t('presets.followDefaultModel') }}</option>
                        <option v-for="m in allModels" :key="m.id" :value="m.id">
                          {{ m.label }}
                        </option>
                      </select>
                    </label>

                    <label class="block space-y-1">
                      <span class="text-xs font-medium text-ink-secondary">{{ t('presets.temperature') }}</span>
                      <input
                        v-model.number="node.llm_config.temperature"
                        type="number"
                        step="0.1"
                        min="0"
                        max="2"
                        :disabled="draft.is_builtin"
                        class="w-full rounded-[10px] border border-hairline bg-input-bg px-2.5 py-1.5 text-[13px] tabular-nums text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] disabled:opacity-65"
                      />
                    </label>

                    <label class="block space-y-1">
                      <span class="text-xs font-medium text-ink-secondary">{{ t('presets.batchSize') }}</span>
                      <input
                        v-model.number="node.llm_config.batch_size"
                        type="number"
                        min="1"
                        :disabled="draft.is_builtin"
                        class="w-full rounded-[10px] border border-hairline bg-input-bg px-2.5 py-1.5 text-[13px] tabular-nums text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] disabled:opacity-65"
                      />
                    </label>

                    <label class="block space-y-1">
                      <span class="text-xs font-medium text-ink-secondary">{{ t('presets.concurrency') }}</span>
                      <input
                        v-model.number="node.llm_config.concurrency"
                        type="number"
                        min="1"
                        :disabled="draft.is_builtin"
                        class="w-full rounded-[10px] border border-hairline bg-input-bg px-2.5 py-1.5 text-[13px] tabular-nums text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] disabled:opacity-65"
                      />
                    </label>
                  </div>

                  <div class="flex flex-wrap items-center justify-between gap-4 pt-1">
                    <label class="flex items-center gap-2 text-xs text-ink-secondary">
                      <span>{{ t('presets.maxLineChars') }}</span>
                      <input
                        type="number"
                        min="1"
                        :value="node.llm_config.max_line_chars ?? ''"
                        :disabled="draft.is_builtin"
                        class="w-24 rounded-[10px] border border-hairline bg-input-bg px-2.5 py-1 text-[13px] tabular-nums text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] disabled:opacity-65"
                        @input="setMaxLineChars(node, ($event.target as HTMLInputElement).value)"
                      />
                    </label>

                    <label class="inline-flex items-center gap-2 text-xs text-ink cursor-pointer">
                      <input
                        v-model="node.llm_config.thinking_enabled"
                        type="checkbox"
                        :disabled="draft.is_builtin"
                        class="rounded accent-[var(--accent)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                      />
                      <span>{{ t('presets.thinkingEnabled') }}</span>
                    </label>
                  </div>
                </div>
              </div>
            </div>
          </section>
        </div>
      </div>
    </div>
  </div>
</template>
