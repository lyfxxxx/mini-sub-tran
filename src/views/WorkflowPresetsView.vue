<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import {
  ArrowDown,
  ArrowUp,
  ChevronRight,
  Copy,
  Cpu,
  MousePointerClick,
  PanelRightClose,
  PanelRightOpen,
  Plus,
  Save,
  Trash2,
} from 'lucide-vue-next';
import type { PipelineNode, WorkflowPreset } from '@/bindings';
import NodeParamsForm from '@/components/NodeParamsForm.vue';
import ResizableRightDock from '@/components/ResizableRightDock.vue';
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
const selectedNodeId = ref<string | null>(null);
const dockOpen = ref(false);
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

const selectedNode = computed<PipelineNode | null>(
  () => draft.value?.nodes.find((n) => n.id === selectedNodeId.value) ?? null,
);

const selectedIsFixedStage = computed(() => selectedNode.value?.kind === 'extract_audio');

const canRestorePrompt = computed(
  () =>
    Boolean(selectedNode.value) &&
    !draft.value?.is_builtin &&
    Boolean(DEFAULT_PROMPT_BY_ID[selectedNode.value!.id]),
);

const dockToggleLabel = computed(
  () => `${dockOpen.value ? t('dock.collapse') : t('dock.expand')} ${t('dock.toggleNodeParams')}`,
);

function loadDraftFromPreset(preset: WorkflowPreset): void {
  selectedPresetId.value = preset.id;
  draft.value = cloneData(preset);
  selectedNodeId.value = null;
  dockOpen.value = false;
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

function selectNode(node: PipelineNode): void {
  selectedNodeId.value = node.id;
  dockOpen.value = true;
}

function toggleDock(): void {
  dockOpen.value = !dockOpen.value;
}

function nodeSubtitle(node: PipelineNode): string {
  if (node.llm_config) {
    return `${t(`presets.ioModes.${node.llm_config.io_mode}`)} · ${t(
      `presets.strategies.${node.llm_config.strategy}`,
    )}`;
  }
  if (node.kind === 'asr') {
    return configStore.settings.active_asr_mode === 'local'
      ? t('newTask.asrLocalFree')
      : t('newTask.asrCloudPaid');
  }
  return '';
}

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
  selectedNodeId.value = null;
  dockOpen.value = false;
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
  selectedNodeId.value = null;
  dockOpen.value = false;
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
  selectedNodeId.value = node.id;
  dockOpen.value = true;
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
  selectedNodeId.value = node.id;
  dockOpen.value = true;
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
  if (selectedNodeId.value === node.id) {
    selectedNodeId.value = null;
  }
}

function restoreDefaultPrompt(): void {
  const node = selectedNode.value;
  if (!node?.llm_config) {
    return;
  }
  const fallback = DEFAULT_PROMPT_BY_ID[node.id];
  if (fallback) {
    node.llm_config.prompt_template = fallback;
  }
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
  <div class="flex-1 min-h-0 flex flex-col overflow-hidden">
    <WorkspaceHeader :centered="false" :title="t('presets.title')" :subtitle="t('presets.subtitle')">
      <template #actions>
        <button
          type="button"
          data-testid="create-preset-btn"
          class="inline-flex items-center gap-1.5 px-3.5 py-1.5 rounded-[10px] border border-hairline bg-surface text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg shadow-clarity shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="createBlankPreset"
        >
          <Plus class="w-4 h-4" />
          <span>{{ t('presets.createPreset') }}</span>
        </button>

        <button
          type="button"
          data-testid="preset-dock-toggle-btn"
          :aria-expanded="dockOpen"
          :aria-label="dockToggleLabel"
          :title="dockToggleLabel"
          class="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-[10px] border text-xs font-medium shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          :class="
            dockOpen
              ? 'bg-active-bg text-active-fg border-transparent'
              : 'bg-surface text-ink-secondary border-hairline hover:bg-hover-bg'
          "
          @click="toggleDock"
        >
          <PanelRightClose v-if="dockOpen" class="w-4 h-4" />
          <PanelRightOpen v-else class="w-4 h-4" />
          <span class="hidden xl:inline">{{ t('dock.toggleNodeParams') }}</span>
        </button>
      </template>
    </WorkspaceHeader>

    <div class="flex flex-1 min-h-0 overflow-hidden bg-app">
      <div class="flex-1 min-w-0 flex flex-col overflow-hidden">
        <div class="fluid-scroll flex-1 min-h-0">
          <div class="stage-inner py-5 space-y-5">
            <ToastBanner
              data-testid="preset-saved-toast"
              :message="savedToast ? t('presets.savedToast') : null"
              tone="success"
              @close="savedToast = false"
            />

            <!-- Top horizontal template strip (mode A) -->
            <div class="grid grid-cols-2 lg:grid-cols-4 gap-3">
              <button
                v-for="preset in configStore.workflowPresets"
                :key="preset.id"
                type="button"
                :data-testid="`preset-item-${preset.id}`"
                class="min-w-0 rounded-[12px] border p-3 text-left interactive-press space-y-1 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                :class="
                  draft?.id === preset.id
                    ? 'bg-active-bg text-active-fg border-accent'
                    : 'bg-surface border-hairline text-ink hover:bg-hover-bg shadow-clarity'
                "
                @click="loadDraftFromPreset(preset)"
              >
                <div class="flex items-center justify-between gap-2 min-w-0">
                  <span class="text-sm font-semibold truncate min-w-0">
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
                  class="text-xs line-clamp-2 min-w-0"
                  :class="draft?.id === preset.id ? 'opacity-90' : 'text-ink-secondary'"
                >
                  {{ translatePresetDescription(preset) }}
                </p>
              </button>

              <button
                type="button"
                class="min-h-[76px] rounded-[12px] border border-dashed border-hairline-strong bg-transparent flex flex-col items-center justify-center gap-1 text-xs font-medium text-ink-secondary hover:bg-hover-bg hover:text-ink transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click="createBlankPreset"
              >
                <Plus class="w-4 h-4" />
                <span>{{ t('presets.createPreset') }}</span>
              </button>
            </div>

            <template v-if="draft">
              <!-- Basic info unit card -->
              <section class="clarity-card overflow-hidden">
                <div class="px-5 py-3.5 border-b border-border-soft flex flex-wrap items-center justify-between gap-2">
                  <div class="flex items-center gap-2 min-w-0">
                    <h2 class="text-sm font-semibold text-ink truncate">
                      {{ translateBuiltinName(draft.i18n_key, draft.name) || t('presets.presetName') }}
                    </h2>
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

                  <div class="flex flex-wrap items-center gap-2 shrink-0">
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

                <div class="p-5 space-y-4">
                  <div
                    v-if="draft.is_builtin"
                    class="px-3 py-2 rounded-[10px] bg-accent-soft text-xs text-ink-secondary leading-relaxed"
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
                    <label class="block space-y-1 min-w-0">
                      <span class="text-xs font-medium text-ink-secondary">{{ t('presets.presetName') }}</span>
                      <input
                        v-model="draft.name"
                        data-testid="preset-name-input"
                        type="text"
                        :disabled="draft.is_builtin"
                        class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] disabled:opacity-65"
                      />
                    </label>

                    <label class="block space-y-1 min-w-0">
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
                </div>
              </section>

              <!-- Node pipeline unit card (flat divide-y) -->
              <section class="clarity-card overflow-hidden">
                <div class="px-5 py-3.5 border-b border-border-soft flex flex-wrap items-center justify-between gap-2">
                  <div class="min-w-0">
                    <h2 class="text-sm font-semibold text-ink">{{ t('newTask.pipelinePreview') }}</h2>
                  </div>
                  <div v-if="!draft.is_builtin" class="flex flex-wrap items-center gap-2 shrink-0">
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
                    class="px-5 py-3 flex items-center justify-between gap-3 transition-colors"
                    :class="selectedNodeId === node.id ? 'bg-active-bg' : ''"
                  >
                    <button
                      type="button"
                      :aria-expanded="selectedNodeId === node.id && dockOpen"
                      class="flex items-center gap-3 min-w-0 flex-1 text-left rounded-[8px] py-0.5 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                      @click="selectNode(node)"
                    >
                      <span class="text-xs tabular-nums text-ink-muted w-5 shrink-0">{{ idx + 1 }}.</span>
                      <span class="min-w-0 flex-1">
                        <span
                          class="block text-sm font-semibold truncate"
                          :class="node.enabled ? 'text-ink' : 'text-ink-muted line-through'"
                        >
                          {{ translateBuiltinName(node.i18n_key, node.name) }}
                        </span>
                        <span v-if="nodeSubtitle(node)" class="block text-xs text-ink-muted truncate mt-0.5">
                          {{ nodeSubtitle(node) }}
                        </span>
                      </span>
                      <ChevronRight
                        v-if="selectedNodeId === node.id"
                        class="w-4 h-4 shrink-0 text-active-fg"
                        aria-hidden="true"
                      />
                    </button>

                    <div class="flex items-center gap-1.5 shrink-0">
                      <label
                        v-if="node.kind === 'smart_split' || node.kind === 'llm_transform'"
                        class="inline-flex items-center mr-1 cursor-pointer"
                        :title="node.enabled ? t('common.enabled') : t('common.disabled')"
                      >
                        <span class="clarity-switch">
                          <input
                            v-model="node.enabled"
                            type="checkbox"
                            :disabled="draft.is_builtin"
                            :aria-label="`${translateBuiltinName(node.i18n_key, node.name)} — ${
                              node.enabled ? t('common.enabled') : t('common.disabled')
                            }`"
                          />
                          <span class="clarity-switch-track" aria-hidden="true" />
                        </span>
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
                </div>
              </section>
            </template>
          </div>
        </div>
      </div>

      <!-- Docked node parameter inspector -->
      <ResizableRightDock
        storage-key="dock-width-presets"
        :open="dockOpen"
        :default-width="390"
        :min-width="300"
        :resizer-label="t('dock.resizerTitle')"
      >
        <template #header>
          <div class="min-w-0 flex flex-col">
            <h2 class="text-sm font-semibold text-ink truncate">{{ t('dock.toggleNodeParams') }}</h2>
            <p v-if="selectedNode" class="text-xs text-ink-muted truncate">
              {{ translateBuiltinName(selectedNode.i18n_key, selectedNode.name) }}
            </p>
          </div>
        </template>

        <div
          v-if="!selectedNode"
          data-testid="preset-dock-empty"
          class="flex flex-col items-center justify-center gap-2.5 py-12 px-4 text-center"
        >
          <span class="w-10 h-10 rounded-[12px] border border-hairline bg-surface-muted inline-flex items-center justify-center text-ink-secondary">
            <MousePointerClick class="w-5 h-5" aria-hidden="true" />
          </span>
          <p class="text-sm font-medium text-ink">{{ t('dock.emptyNodeTitle') }}</p>
          <p class="text-xs text-ink-muted leading-relaxed max-w-[26ch]">{{ t('dock.emptyNodeHint') }}</p>
        </div>

        <div
          v-else-if="selectedIsFixedStage"
          data-testid="preset-fixed-stage-guidance"
          class="rounded-[12px] border border-hairline bg-surface-muted/50 p-4 space-y-2"
        >
          <div class="flex items-center gap-2 text-sm font-semibold text-ink">
            <Cpu class="w-4 h-4 shrink-0 text-ink-secondary" aria-hidden="true" />
            <span>{{ t('models.title') }}</span>
          </div>
          <p class="text-xs text-ink-secondary leading-relaxed">{{ t('models.subtitle') }}</p>
          <button
            type="button"
            data-testid="preset-goto-models-btn"
            class="inline-flex items-center gap-1 self-start rounded-[6px] text-xs font-medium text-accent-text hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="appStore.navigateTo('models')"
          >
            {{ t('common.gotoModels') }}
            <ChevronRight class="w-3 h-3" aria-hidden="true" />
          </button>
        </div>

        <NodeParamsForm
          v-else-if="selectedNode.llm_config || selectedNode.kind === 'asr'"
          :node="selectedNode"
          :readonly="draft?.is_builtin ?? false"
          :all-models="allModels"
          :show-builtin-banner="draft?.is_builtin ?? false"
          :can-restore-default="canRestorePrompt"
          :prompt-test-id="`node-prompt-${selectedNode.id}`"
          @duplicate-preset="duplicateCurrentPreset"
          @restore-default="restoreDefaultPrompt"
        />
      </ResizableRightDock>
    </div>
  </div>
</template>
