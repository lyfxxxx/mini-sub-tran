<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { open as openFileDialog } from '@tauri-apps/plugin-dialog';
import { Film, FolderOpen, Play, Sparkles, Trash2, Upload, X } from 'lucide-vue-next';
import { apiClient, CoreClientError, isMockRuntime } from '@/api/client';
import type {
  CreateTaskRequest,
  MediaProbe,
  PipelineNode,
  TaskCostSummary,
  WorkflowSnapshot,
} from '@/bindings';
import CostSummaryPopover from '@/components/CostSummaryPopover.vue';
import TargetLanguageSelector from '@/components/TargetLanguageSelector.vue';
import WorkspaceHeader from '@/components/WorkspaceHeader.vue';
import { SUPPORTED_MAJOR_LANGUAGES, useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import { fileBasename, formatMediaDuration } from '@/utils/format';
import { probeFilesIsolated } from '@/utils/mediaProbe';
import { cloneData } from '@/utils/workflow';

interface SelectedMediaItem {
  path: string;
  title: string;
  probe: MediaProbe;
  selectedAudioTrack: number;
}

const { t, translateBuiltinName } = useI18n();
const appStore = useAppStore();
const configStore = useConfigStore();

const fileInputRef = ref<HTMLInputElement | null>(null);
const dragOver = ref(false);
const probingCount = ref(0);
const probing = computed(() => probingCount.value > 0);
const submitting = ref(false);

const selectedFiles = ref<SelectedMediaItem[]>([]);
const sourceLanguage = ref<string>('auto');
const targetLanguage = ref<string>(configStore.settings.default_target_language || 'zh-CN');
const targetLanguageTouched = ref(false);
const batchName = ref<string>('');
const globalContext = ref<string>('');

const selectedPresetId = ref<string>('preset-default');
const editableNodes = ref<PipelineNode[]>([]);
const costSummary = ref<TaskCostSummary | null>(null);

let estimateSeq = 0;
let filesEpoch = 0;
let dragDropEpoch = 0;
let isUnmounted = false;
let unlistenDragDrop: (() => void) | null = null;

onMounted(async () => {
  if (isMockRuntime()) {
    return;
  }
  const epoch = ++dragDropEpoch;
  try {
    const unlisten = await getCurrentWebview().onDragDropEvent((event) => {
      if (isUnmounted) {
        return;
      }
      const payload = event.payload;
      if (payload.type === 'enter' || payload.type === 'over') {
        dragOver.value = true;
      } else if (payload.type === 'leave') {
        dragOver.value = false;
      } else if (payload.type === 'drop') {
        dragOver.value = false;
        void addMediaPaths(payload.paths);
      }
    });
    if (isUnmounted || epoch !== dragDropEpoch) {
      unlisten();
      return;
    }
    unlistenDragDrop = unlisten;
  } catch (err) {
    if (!isUnmounted && epoch === dragDropEpoch) {
      appStore.setError(err);
    }
  }
});

onUnmounted(() => {
  isUnmounted = true;
  dragDropEpoch++;
  if (unlistenDragDrop) {
    unlistenDragDrop();
    unlistenDragDrop = null;
  }
});

const selectedPreset = computed(
  () =>
    configStore.workflowPresets.find((p) => p.id === selectedPresetId.value) ??
    configStore.workflowPresets[0] ??
    null,
);

function syncNodesFromPreset(presetId?: string): void {
  const presets = configStore.workflowPresets;
  if (!presets.length) {
    return;
  }
  const target =
    (presetId ? presets.find((p) => p.id === presetId) : undefined) ??
    presets.find((p) => p.id === 'preset-default') ??
    presets[0];
  selectedPresetId.value = target.id;
  editableNodes.value = cloneData(target.nodes);
}

watch(
  () => configStore.workflowPresets,
  (presets) => {
    if (presets.length > 0 && editableNodes.value.length === 0) {
      syncNodesFromPreset(selectedPresetId.value);
    }
  },
  { immediate: true },
);

watch(
  () => configStore.settings.default_target_language,
  (nextDefault) => {
    if (!targetLanguageTouched.value && nextDefault?.trim()) {
      targetLanguage.value = nextDefault.trim();
    }
  },
);

function onTargetLanguageUpdate(next: string): void {
  targetLanguageTouched.value = true;
  targetLanguage.value = next;
}

function onPresetChange(event: Event): void {
  const id = (event.target as HTMLSelectElement).value;
  syncNodesFromPreset(id);
}

async function addMediaPaths(rawPaths: string[]): Promise<void> {
  const existing = new Set(selectedFiles.value.map((f) => f.path));
  const uniqueNew = rawPaths
    .map((p) => p.trim())
    .filter((p) => p.length > 0 && !existing.has(p));
  if (uniqueNew.length === 0) {
    return;
  }

  const epoch = filesEpoch;
  probingCount.value++;
  try {
    // Batch probing first; on failure the helper isolates offenders per file so a single
    // unreadable media never blocks the rest of the drop.
    const { probes, failed } = await probeFilesIsolated(
      (paths) => apiClient.probeFiles(paths),
      uniqueNew,
    );
    if (epoch !== filesEpoch) {
      return;
    }
    const currentExisting = new Set(selectedFiles.value.map((f) => f.path));
    for (const probe of probes) {
      if (currentExisting.has(probe.path)) {
        continue;
      }
      currentExisting.add(probe.path);
      selectedFiles.value.push({
        path: probe.path,
        title: fileBasename(probe.path),
        probe,
        selectedAudioTrack: probe.audio_tracks[0]?.index ?? 0,
      });
    }

    if (failed.length === 0) {
      return;
    }
    if (probes.length === 0) {
      // Nothing was added: surface the original error (keeps `ffmpeg_missing` / no-audio
      // copy and the "Models & Engines" shortcut instead of a generic wrapper message).
      appStore.setError(failed[0].error);
      return;
    }
    // Partial success: name the skipped files, keep the rest of the drop queued.
    appStore.setError(
      new CoreClientError({
        error_code: 'partial_probe_failed',
        params: { detail: failed.map((item) => fileBasename(item.path)).join(', ') },
      }),
    );
  } catch (err) {
    if (epoch === filesEpoch) {
      appStore.setError(err);
    }
  } finally {
    probingCount.value = Math.max(0, probingCount.value - 1);
  }
}

async function onBrowseClick(): Promise<void> {
  if (!isMockRuntime()) {
    try {
      const picked = await openFileDialog({
        multiple: true,
        filters: [
          {
            name: 'Media',
            extensions: [
              'mp4',
              'mkv',
              'mov',
              'webm',
              'avi',
              'flv',
              'mp3',
              'wav',
              'm4a',
              'flac',
              'aac',
            ],
          },
        ],
      });
      if (Array.isArray(picked) && picked.length > 0) {
        await addMediaPaths(picked);
      } else if (typeof picked === 'string' && picked) {
        await addMediaPaths([picked]);
      }
      return;
    } catch (err) {
      appStore.setError(err);
      return;
    }
  }
  fileInputRef.value?.click();
}

async function onFileInputChange(event: Event): Promise<void> {
  const input = event.target as HTMLInputElement;
  const files = input.files ? Array.from(input.files) : [];
  if (files.length > 0) {
    const paths = files.map((f) => (f as File & { path?: string }).path || f.name);
    await addMediaPaths(paths);
  }
  input.value = '';
}

async function onDrop(event: DragEvent): Promise<void> {
  dragOver.value = false;
  const files = event.dataTransfer?.files ? Array.from(event.dataTransfer.files) : [];
  if (files.length === 0) {
    return;
  }
  const paths = files.map((f) => (f as File & { path?: string }).path || f.name);
  await addMediaPaths(paths);
}

function removeFile(index: number): void {
  selectedFiles.value.splice(index, 1);
}

function clearFiles(): void {
  filesEpoch++;
  estimateSeq++;
  selectedFiles.value = [];
  costSummary.value = null;
}

async function refreshCostEstimate(): Promise<void> {
  const seq = ++estimateSeq;
  if (selectedFiles.value.length === 0 || editableNodes.value.length === 0) {
    costSummary.value = null;
    return;
  }
  const totalDurationMs = selectedFiles.value.reduce(
    (sum, item) => sum + item.probe.duration_ms,
    0,
  );
  const snapshot: WorkflowSnapshot = {
    preset_id: selectedPreset.value?.id ?? null,
    preset_name: selectedPreset.value?.name ?? null,
    nodes: cloneData(editableNodes.value),
  };
  try {
    const nextSummary = await apiClient.estimateTaskCost(totalDurationMs, snapshot);
    if (seq === estimateSeq) {
      costSummary.value = nextSummary;
    }
  } catch (err) {
    if (seq === estimateSeq) {
      appStore.setError(err);
    }
  }
}

watch(
  [
    () => selectedFiles.value.map((f) => `${f.path}:${f.probe.duration_ms}`).join('|'),
    editableNodes,
    () => configStore.settings,
    () => configStore.llmProviders,
    () => configStore.asrProviders,
  ],
  () => {
    void refreshCostEstimate();
  },
  { deep: true, immediate: true },
);

const canStart = computed(
  () =>
    selectedFiles.value.length > 0 &&
    targetLanguage.value.trim().length > 0 &&
    editableNodes.value.length > 0 &&
    !probing.value &&
    !submitting.value,
);

async function startTasks(): Promise<void> {
  if (!canStart.value) {
    return;
  }
  submitting.value = true;
  appStore.clearError();
  try {
    const snapshot: WorkflowSnapshot = {
      preset_id: selectedPreset.value?.id ?? null,
      preset_name: selectedPreset.value?.name ?? null,
      nodes: cloneData(editableNodes.value),
    };
    const defaultStyleId = configStore.styleTemplates[0]?.id ?? 'style-classic';
    const requests: CreateTaskRequest[] = selectedFiles.value.map((item) => ({
      source_media_path: item.path,
      media_probe: cloneData(item.probe),
      selected_audio_track: item.selectedAudioTrack,
      source_language: sourceLanguage.value === 'auto' ? null : sourceLanguage.value,
      target_language: targetLanguage.value.trim(),
      global_context: globalContext.value.trim() || null,
      workflow_snapshot: cloneData(snapshot),
      style_template_id: defaultStyleId,
      title: item.title,
    }));

    const effectiveBatchName =
      requests.length >= 2 ? batchName.value.trim() || null : null;
    const response = await apiClient.createTasks(requests, effectiveBatchName, true);
    await appStore.refreshHistory();

    if (requests.length >= 2 && response.batch_id) {
      appStore.openBatch(response.batch_id);
    } else if (response.task_ids[0]) {
      appStore.openTask(response.task_ids[0]);
    }
    selectedFiles.value = [];
    batchName.value = '';
  } catch (err) {
    appStore.setError(err);
  } finally {
    submitting.value = false;
  }
}
</script>

<template>
  <div>
    <WorkspaceHeader :title="t('newTask.title')" :subtitle="t('newTask.subtitle')" />

    <div class="max-w-5xl mx-auto p-6 space-y-5">
      <!-- Unified single / batch dropzone -->
      <section
        data-testid="media-dropzone"
        class="clarity-card p-6 transition-colors border-dashed border-2"
        :class="dragOver ? 'border-accent bg-accent-soft/40' : 'border-hairline-strong'"
        @dragenter.prevent="dragOver = true"
        @dragover.prevent="dragOver = true"
        @dragleave.prevent="dragOver = false"
        @drop.prevent="onDrop"
      >
        <input
          ref="fileInputRef"
          data-testid="media-file-input"
          type="file"
          multiple
          accept="video/*,audio/*,.mp4,.mkv,.mov,.webm,.avi,.mp3,.wav,.m4a,.flac,.aac"
          class="sr-only"
          @change="onFileInputChange"
        />

        <div class="flex flex-col items-center text-center gap-3 py-2">
          <div
            class="w-11 h-11 rounded-[12px] bg-accent-soft flex items-center justify-center text-ink"
          >
            <Upload class="w-5 h-5" />
          </div>
          <div class="space-y-1">
            <p class="text-sm font-medium text-ink">{{ t('newTask.dropzoneTitle') }}</p>
            <p class="text-xs text-ink-muted">{{ t('newTask.dropzoneHint') }}</p>
          </div>
          <div class="flex items-center gap-2.5 pt-1">
            <button
              type="button"
              data-testid="browse-files-btn"
              class="inline-flex items-center gap-2 px-4 py-2 rounded-[10px] border border-hairline bg-surface-muted text-sm font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="onBrowseClick"
            >
              <FolderOpen class="w-4 h-4" />
              <span>
                {{ selectedFiles.length > 0 ? t('newTask.addMoreFiles') : t('newTask.browseFiles') }}
              </span>
            </button>

            <button
              v-if="selectedFiles.length > 0"
              type="button"
              data-testid="clear-files-btn"
              class="inline-flex items-center gap-1.5 px-3 py-2 rounded-[10px] border border-hairline text-xs font-medium text-ink-secondary hover:text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="clearFiles"
            >
              <Trash2 class="w-3.5 h-3.5" />
              <span>{{ t('newTask.clearFiles') }}</span>
            </button>
          </div>

          <p v-if="probing" class="text-xs text-ink-secondary">{{ t('newTask.probingFiles') }}</p>
        </div>

        <!-- Probed files list -->
        <div v-if="selectedFiles.length > 0" class="mt-4 pt-4 border-t border-hairline space-y-2.5">
          <div class="flex items-center justify-between text-xs text-ink-secondary">
            <span class="font-medium">{{ t('newTask.fileCount', { count: selectedFiles.length }) }}</span>
            <span class="text-emerald-600 dark:text-emerald-400">{{ t('newTask.probeSuccess') }}</span>
          </div>

          <div class="divide-y divide-border-soft">
            <div
              v-for="(item, idx) in selectedFiles"
              :key="item.path"
              :data-testid="`selected-file-${idx}`"
              class="flex flex-wrap items-center justify-between gap-3 py-2.5"
            >
              <div class="flex items-center gap-2.5 min-w-0 flex-1">
                <Film class="w-4 h-4 text-ink-secondary shrink-0" />
                <div class="min-w-0">
                  <div class="text-sm font-medium text-ink truncate">{{ item.title }}</div>
                  <div class="text-xs text-ink-muted tabular-nums">
                    {{ formatMediaDuration(item.probe.duration_ms) }}
                    <template v-if="item.probe.width > 0">
                      · {{ item.probe.width }}×{{ item.probe.height }}
                    </template>
                    <template v-else> · {{ item.probe.format_name }}</template>
                  </div>
                </div>
              </div>

              <div class="flex items-center gap-2 shrink-0">
                <label v-if="item.probe.audio_tracks.length > 0" class="flex items-center gap-1.5 text-xs">
                  <span class="text-ink-muted">{{ t('newTask.audioTrack') }}</span>
                  <select
                    v-model.number="item.selectedAudioTrack"
                    class="rounded-[10px] border border-hairline bg-input-bg px-2 py-1 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  >
                    <option
                      v-for="track in item.probe.audio_tracks"
                      :key="track.index"
                      :value="track.index"
                    >
                      #{{ track.index + 1 }} {{ track.language || '' }}
                      {{ track.title ? `(${track.title})` : track.codec_name }}
                    </option>
                  </select>
                </label>

                <button
                  type="button"
                  :aria-label="t('common.remove')"
                  class="p-1.5 rounded-[8px] text-ink-muted hover:text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="removeFile(idx)"
                >
                  <X class="w-3.5 h-3.5" />
                </button>
              </div>
            </div>
          </div>

          <div v-if="selectedFiles.length >= 2" class="pt-1">
            <label class="block space-y-1">
              <span class="text-xs font-medium text-ink-secondary">{{ t('newTask.batchName') }}</span>
              <input
                v-model="batchName"
                data-testid="batch-name-input"
                type="text"
                :placeholder="t('newTask.batchNamePlaceholder')"
                class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-1.5 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              />
            </label>
          </div>
        </div>
      </section>

      <!-- Parameters & Cost grid -->
      <div class="grid grid-cols-1 lg:grid-cols-12 gap-5">
        <div class="lg:col-span-7 space-y-4">
          <section class="clarity-card p-4 space-y-4">
            <div class="grid grid-cols-1 sm:grid-cols-2 gap-4">
              <label class="block space-y-1.5">
                <span class="text-xs font-medium text-ink-secondary">{{ t('newTask.sourceLanguage') }}</span>
                <select
                  v-model="sourceLanguage"
                  data-testid="source-language-select"
                  class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                >
                  <option value="auto">{{ t('languages.auto') }}</option>
                  <option v-for="lang in SUPPORTED_MAJOR_LANGUAGES" :key="lang" :value="lang">
                    {{ t(`languages.${lang}`) }}
                  </option>
                </select>
              </label>

              <div class="space-y-1.5">
                <span class="block text-xs font-medium text-ink-secondary">
                  {{ t('newTask.targetLanguage') }}
                </span>
                <TargetLanguageSelector
                  :model-value="targetLanguage"
                  select-test-id="target-language-select"
                  custom-input-test-id="custom-target-language-input"
                  @update:model-value="onTargetLanguageUpdate"
                />
              </div>
            </div>

            <div class="space-y-1.5">
              <div class="flex items-center justify-between">
                <span class="text-xs font-medium text-ink-secondary">{{ t('newTask.workflowPreset') }}</span>
                <button
                  type="button"
                  class="text-xs font-medium text-accent-text hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] rounded"
                  @click="appStore.navigateTo('presets')"
                >
                  {{ t('newTask.editNodes') }}
                </button>
              </div>
              <select
                :value="selectedPresetId"
                data-testid="workflow-preset-select"
                class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @change="onPresetChange"
              >
                <option
                  v-for="preset in configStore.workflowPresets"
                  :key="preset.id"
                  :value="preset.id"
                >
                  {{ translateBuiltinName(preset.i18n_key, preset.name) }}
                </option>
              </select>
            </div>

            <label class="block space-y-1.5">
              <span class="text-xs font-medium text-ink-secondary">{{ t('newTask.globalContext') }}</span>
              <textarea
                v-model="globalContext"
                data-testid="global-context-input"
                rows="2"
                :placeholder="t('newTask.globalContextPlaceholder')"
                class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              />
            </label>
          </section>

          <!-- Compact pipeline preview with inline toggles -->
          <section class="clarity-card p-4 space-y-3">
            <div class="flex items-center justify-between">
              <span class="text-sm font-semibold text-ink flex items-center gap-2">
                <Sparkles class="w-4 h-4 text-ink-secondary" />
                {{ t('newTask.pipelinePreview') }}
              </span>
            </div>

            <div class="divide-y divide-border-soft">
              <div
                v-for="(node, idx) in editableNodes"
                :key="node.id"
                :data-testid="`preview-node-${node.id}`"
                class="flex items-center justify-between gap-3 py-2.5"
              >
                <div class="flex items-center gap-2.5 min-w-0">
                  <span class="text-xs tabular-nums text-ink-muted w-5">{{ idx + 1 }}.</span>
                  <span
                    class="text-[13px] font-medium truncate"
                    :class="node.enabled ? 'text-ink' : 'text-ink-muted line-through'"
                  >
                    {{ translateBuiltinName(node.i18n_key, node.name) }}
                  </span>
                  <span
                    v-if="node.llm_config?.strategy === 'two_pass_reflection'"
                    class="text-xs px-2 py-0.5 rounded-full bg-accent-soft text-accent-text font-medium shrink-0"
                  >
                    2-Pass
                  </span>
                </div>

                <label
                  v-if="node.kind === 'smart_split' || node.kind === 'llm_transform'"
                  class="inline-flex items-center gap-1.5 text-xs text-ink-secondary cursor-pointer shrink-0"
                >
                  <input
                    v-model="node.enabled"
                    :data-testid="`toggle-node-${node.id}`"
                    type="checkbox"
                    class="rounded accent-[var(--accent)]"
                  />
                  <span>{{ node.enabled ? t('common.enabled') : t('common.disabled') }}</span>
                </label>

                <span v-else class="text-xs text-ink-muted shrink-0">
                  {{ t('common.enabled') }}
                </span>
              </div>
            </div>
          </section>
        </div>

        <div class="lg:col-span-5 space-y-4">
          <CostSummaryPopover
            data-testid="new-task-cost-summary"
            :summary="costSummary"
            :nodes="editableNodes"
          />

          <button
            type="button"
            data-testid="start-tasks-btn"
            :disabled="!canStart"
            class="btn-accent w-full flex items-center justify-center gap-2 px-5 py-3 text-sm font-semibold shadow-clarity"
            @click="startTasks"
          >
            <Play class="w-4 h-4 shrink-0" />
            <span>
              {{ selectedFiles.length > 1 ? t('newTask.startBatch') : t('newTask.startSingle') }}
            </span>
          </button>

          <p v-if="selectedFiles.length === 0" class="text-xs text-center text-ink-muted">
            {{ t('newTask.noFilesYet') }}
          </p>
        </div>
      </div>
    </div>
  </div>
</template>
