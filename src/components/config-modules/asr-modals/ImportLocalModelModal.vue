<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { FileSearch, Link2, X } from 'lucide-vue-next';
import { open as openFileDialog } from '@tauri-apps/plugin-dialog';
import { CoreClientError, isMockRuntime } from '@/api/client';
import type { GgmlHeaderInfo } from '@/bindings';
import SegmentedControl from '@/components/SegmentedControl.vue';
import { useEscapeToClose } from '@/composables/useEscapeToClose';
import { useI18n } from '@/composables/useI18n';
import { useConfigStore } from '@/stores/useConfigStore';
import { formatBytes } from '@/utils/format';

const props = defineProps<{ open: boolean }>();
const emit = defineEmits<{ close: []; imported: [] }>();

const { t, translateCoreError } = useI18n();
const configStore = useConfigStore();

const titleId = 'import-local-model-title';
const tab = ref<'file' | 'url'>('file');
const selectedPath = ref('');
const displayName = ref('');
const url = ref('');
const header = ref<GgmlHeaderInfo | null>(null);
const inspecting = ref(false);
const busy = ref(false);
const errorText = ref<string | null>(null);
const successText = ref<string | null>(null);

const tabs = computed(() => [
  { id: 'file', label: t('asr.modal.import.tabFile'), testId: 'import-model-tab-file' },
  { id: 'url', label: t('asr.modal.import.tabUrl'), testId: 'import-model-tab-url' },
]);

const archLabel = computed(() => {
  switch (header.value?.arch) {
    case 'multilingual':
      return t('asr.modal.import.archMultilingual');
    case 'english_only':
      return t('asr.modal.import.archEnglishOnly');
    default:
      return t('asr.modal.import.archUnknown');
  }
});

function resetState(): void {
  tab.value = 'file';
  selectedPath.value = '';
  displayName.value = '';
  url.value = '';
  header.value = null;
  inspecting.value = false;
  busy.value = false;
  errorText.value = null;
  successText.value = null;
}

watch(
  () => props.open,
  (isOpen) => {
    if (isOpen) {
      resetState();
    }
  },
);

async function pickFile(): Promise<void> {
  errorText.value = null;
  try {
    const picked = await openFileDialog({
      multiple: false,
      directory: false,
      title: t('asr.modal.import.pickTitle'),
      filters: [{ name: 'GGML', extensions: ['bin'] }],
    });
    if (typeof picked === 'string') {
      selectedPath.value = picked;
      await inspect();
    }
  } catch (err) {
    errorText.value = translateCoreError({ error_code: 'other', params: { detail: String(err) } });
  }
}

/** Reads the 48-byte header so the user sees arch/quantization before importing. */
async function inspect(): Promise<void> {
  const path = selectedPath.value.trim();
  if (!path) {
    return;
  }
  inspecting.value = true;
  header.value = null;
  errorText.value = null;
  try {
    header.value = await configStore.inspectGgmlModel(path);
  } catch (err) {
    errorText.value =
      err instanceof CoreClientError
        ? translateCoreError(err.payload)
        : translateCoreError({ error_code: 'other', params: { detail: String(err) } });
  } finally {
    inspecting.value = false;
  }
}

async function submitFile(): Promise<void> {
  const path = selectedPath.value.trim();
  if (!path || busy.value) {
    return;
  }
  busy.value = true;
  errorText.value = null;
  successText.value = null;
  try {
    const model = await configStore.importLocalWhisperModel(
      path,
      displayName.value.trim() || null,
    );
    successText.value = t('asr.modal.import.imported', { name: model.display_name });
    emit('imported');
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

async function submitUrl(): Promise<void> {
  const href = url.value.trim();
  if (!href || busy.value) {
    return;
  }
  busy.value = true;
  errorText.value = null;
  successText.value = null;
  try {
    const model = await configStore.downloadCustomWhisperUrl(
      href,
      displayName.value.trim() || null,
    );
    successText.value = t('asr.modal.import.imported', { name: model.display_name });
    emit('imported');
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
        data-testid="import-local-model-modal"
        class="clarity-card w-full max-w-xl p-5 space-y-4"
      >
        <div class="flex items-start justify-between gap-3">
          <div class="min-w-0">
            <h2 :id="titleId" class="text-sm font-semibold text-ink">
              {{ t('asr.modal.import.title') }}
            </h2>
            <p class="text-xs text-ink-secondary mt-1 leading-relaxed">
              {{ t('asr.modal.import.desc') }}
            </p>
          </div>
          <button
            type="button"
            data-testid="import-model-close"
            :aria-label="t('common.dismiss')"
            class="p-1.5 rounded-[8px] text-ink-muted hover:text-ink hover:bg-hover-bg shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="emit('close')"
          >
            <X class="w-4 h-4" />
          </button>
        </div>

        <SegmentedControl
          v-model="tab"
          :options="tabs"
          :aria-label="t('asr.modal.import.tabLabel')"
        />

        <div class="space-y-2">
          <label class="text-xs font-medium text-ink-secondary" for="import-model-name">
            {{ t('asr.modal.import.displayName') }}
          </label>
          <input
            id="import-model-name"
            v-model="displayName"
            data-testid="import-model-name"
            type="text"
            :placeholder="t('asr.modal.import.displayNamePlaceholder')"
            class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          />
        </div>

        <template v-if="tab === 'file'">
          <div class="flex flex-wrap items-center gap-2">
            <button
              type="button"
              data-testid="import-model-pick-btn"
              class="inline-flex items-center gap-1.5 px-3 py-2 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="pickFile"
            >
              <FileSearch class="w-3.5 h-3.5" />
              <span>{{ t('asr.modal.import.pick') }}</span>
            </button>
            <input
              v-model="selectedPath"
              data-testid="import-model-path"
              type="text"
              :placeholder="isMockRuntime() ? t('asr.modal.import.pathPlaceholder') : t('asr.modal.import.pathPlaceholder')"
              class="flex-1 min-w-[220px] rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink font-mono focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @change="inspect"
            />
          </div>

          <div
            v-if="inspecting"
            data-testid="import-model-inspecting"
            class="text-xs text-ink-muted"
          >
            {{ t('asr.modal.import.inspecting') }}
          </div>

          <dl
            v-if="header"
            data-testid="import-model-preview"
            class="grid grid-cols-2 gap-x-4 gap-y-1 px-3 py-2.5 rounded-[10px] border border-hairline bg-surface-muted text-xs"
          >
            <dt class="text-ink-muted">{{ t('asr.modal.import.previewArch') }}</dt>
            <dd class="text-ink tabular-nums">{{ archLabel }}</dd>
            <dt class="text-ink-muted">{{ t('asr.modal.import.previewQuantization') }}</dt>
            <dd class="text-ink tabular-nums">{{ header.quantization }}</dd>
            <dt class="text-ink-muted">{{ t('asr.modal.import.previewSize') }}</dt>
            <dd class="text-ink tabular-nums">{{ formatBytes(header.size_bytes) }}</dd>
            <dt class="text-ink-muted">{{ t('asr.modal.import.previewVocab') }}</dt>
            <dd class="text-ink tabular-nums">{{ header.n_vocab }}</dd>
          </dl>

          <button
            type="button"
            data-testid="import-model-submit"
            class="btn-accent interactive-press w-full px-3 py-2 rounded-[10px] text-xs font-semibold disabled:opacity-50"
            :disabled="busy || !selectedPath.trim()"
            @click="submitFile"
          >
            {{ busy ? t('asr.modal.import.working') : t('asr.modal.import.submitFile') }}
          </button>
        </template>

        <template v-else>
          <div class="flex flex-wrap items-center gap-2">
            <Link2 class="w-4 h-4 text-ink-muted shrink-0" />
            <input
              v-model="url"
              data-testid="import-model-url"
              type="url"
              placeholder="https://example.com/ggml-custom.bin"
              class="flex-1 min-w-[220px] rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink font-mono focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            />
          </div>
          <p class="text-xs text-ink-muted leading-relaxed">
            {{ t('asr.modal.import.urlHint') }}
          </p>
          <button
            type="button"
            data-testid="import-model-url-submit"
            class="btn-accent interactive-press w-full px-3 py-2 rounded-[10px] text-xs font-semibold disabled:opacity-50"
            :disabled="busy || !url.trim()"
            @click="submitUrl"
          >
            {{ busy ? t('asr.modal.import.downloading') : t('asr.modal.import.submitUrl') }}
          </button>
        </template>

        <div
          v-if="errorText"
          role="alert"
          data-testid="import-model-error"
          class="px-3 py-2 rounded-[10px] bg-rose-500/10 border border-rose-500/30 text-xs text-rose-700 dark:text-rose-300"
        >
          {{ errorText }}
        </div>
        <p
          v-if="successText"
          data-testid="import-model-success"
          class="text-xs text-emerald-700 dark:text-emerald-300"
        >
          {{ successText }}
        </p>
      </div>
    </div>
  </Transition>
</template>
