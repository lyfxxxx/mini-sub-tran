<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import {
  AlertCircle,
  CheckCircle2,
  ClipboardCopy,
  FileArchive,
  FileSearch,
  X,
} from 'lucide-vue-next';
import { open as openFileDialog } from '@tauri-apps/plugin-dialog';
import { CoreClientError, isMockRuntime } from '@/api/client';
import { useEscapeToClose } from '@/composables/useEscapeToClose';
import { useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';

/** Asset kinds the import dialog can register. */
export type ImportAssetKind =
  | 'ffmpeg'
  | 'ffprobe'
  | 'whisper_cli'
  | 'whisper_cpu_cli'
  | 'whisper_model';

const props = defineProps<{
  open: boolean;
  assetKind: ImportAssetKind;
  /** Extra explanation rendered above the picker (e.g. model tier hint). */
  hint?: string;
}>();

const emit = defineEmits<{ close: [] }>();

const { t, translateCoreError } = useI18n();
const appStore = useAppStore();
const configStore = useConfigStore();

const selectedPath = ref('');
const importing = ref(false);
const errorText = ref<string | null>(null);
const successText = ref<string | null>(null);
/** `chmod +x` hint shown when a non-Windows import fails on file permissions. */
const permissionFixCommand = ref<string | null>(null);
const copyNotice = ref(false);
const isWindowsHost =
  typeof navigator !== 'undefined'
    ? /windows/i.test(navigator.userAgent) || /^win/i.test(navigator.platform)
    : true;
/** Mock runtime cannot open a native picker, so a text field is the fallback. */
const manualEntry = ref(isMockRuntime());

const dialogTitleId = 'engine-import-title';
const isArchiveHint = computed(() =>
  ['ffmpeg', 'whisper_cli', 'whisper_cpu_cli'].includes(props.assetKind),
);
const kindLabel = computed(() => {
  switch (props.assetKind) {
    case 'ffmpeg':
      return 'FFmpeg';
    case 'ffprobe':
      return 'ffprobe';
    case 'whisper_cli':
      return 'whisper-cli';
    case 'whisper_cpu_cli':
      return 'whisper-cli (CPU)';
    default:
      return t('models.localAssetKind');
  }
});

function resetState(): void {
  selectedPath.value = '';
  importing.value = false;
  errorText.value = null;
  successText.value = null;
  permissionFixCommand.value = null;
  copyNotice.value = false;
}

/** Maps a permission failure onto the copyable `chmod +x` command shown to the user. */
function detectPermissionFix(err: unknown, path: string): void {
  if (isWindowsHost || !path.trim()) {
    return;
  }
  const text = err instanceof Error ? err.message : String(err);
  if (/permission|EACCES|EPERM|not executable/i.test(text)) {
    permissionFixCommand.value = `chmod +x '${path.trim()}'`;
  }
}

async function copyPermissionFix(): Promise<void> {
  if (!permissionFixCommand.value) {
    return;
  }
  try {
    await navigator.clipboard.writeText(permissionFixCommand.value);
    copyNotice.value = true;
    window.setTimeout(() => {
      copyNotice.value = false;
    }, 2000);
  } catch {
    copyNotice.value = false;
  }
}

watch(
  () => props.open,
  (isOpen) => {
    if (isOpen) {
      resetState();
    }
  },
);

useEscapeToClose(
  () => props.open,
  () => emit('close'),
  () => !importing.value,
);

async function pickFile(): Promise<void> {
  errorText.value = null;
  try {
    const picked = await openFileDialog({
      multiple: false,
      directory: false,
      title: t('models.chooseFile'),
      filters:
        props.assetKind === 'whisper_model'
          ? [{ name: 'GGML', extensions: ['bin'] }]
          : undefined,
    });
    if (typeof picked === 'string') {
      selectedPath.value = picked;
    }
  } catch (err) {
    errorText.value = translateCoreError({
      error_code: 'other',
      params: { detail: String(err) },
    });
  }
}

async function confirmImport(): Promise<void> {
  const path = selectedPath.value.trim();
  if (!path) {
    return;
  }
  importing.value = true;
  errorText.value = null;
  successText.value = null;
  appStore.clearError();
  try {
    const result = await configStore.importLocalAssetWithStatus(props.assetKind, path);
    successText.value = result.auto_linked_ffprobe
      ? t('models.importAutoLinkedFfprobe', { path })
      : t('models.assetImported', { path });
  } catch (err) {
    detectPermissionFix(err, path);
    errorText.value =
      err instanceof CoreClientError
        ? translateCoreError(err.payload)
        : translateCoreError({ error_code: 'other', params: { detail: String(err) } });
  } finally {
    importing.value = false;
  }
}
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
      :aria-labelledby="dialogTitleId"
      data-testid="engine-import-modal"
      class="clarity-card w-full max-w-lg p-5 space-y-4"
    >
      <div class="flex items-start justify-between gap-3">
        <div class="min-w-0">
          <h2 :id="dialogTitleId" class="text-sm font-semibold text-ink">
            {{ t('models.importTitle', { kind: kindLabel }) }}
          </h2>
          <p class="text-xs text-ink-secondary mt-1 leading-relaxed">
            {{ hint || t('models.importHint') }}
          </p>
        </div>
        <button
          type="button"
          data-testid="engine-import-close"
          :aria-label="t('common.dismiss')"
          class="p-1.5 rounded-[8px] text-ink-muted hover:text-ink hover:bg-hover-bg shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="emit('close')"
        >
          <X class="w-4 h-4" />
        </button>
      </div>

      <div class="flex flex-wrap items-center gap-2">
        <button
          v-if="!manualEntry"
          type="button"
          data-testid="engine-import-pick"
          class="inline-flex items-center gap-1.5 px-3 py-2 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="pickFile"
        >
          <FileSearch class="w-3.5 h-3.5" />
          <span>{{ t('models.chooseFile') }}</span>
        </button>
        <input
          v-model="selectedPath"
          data-testid="engine-import-path"
          type="text"
          :placeholder="t('models.localAssetPath')"
          class="flex-1 min-w-[200px] rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
        />
      </div>

      <div
        v-if="isArchiveHint"
        data-testid="engine-archive-guide"
        class="flex items-start gap-2 px-3 py-2.5 rounded-[10px] bg-surface-muted border border-hairline text-xs text-ink-secondary"
      >
        <FileArchive class="w-4 h-4 shrink-0 mt-0.5" />
        <div class="space-y-1 min-w-0">
          <p>{{ t('models.archiveGuide') }}</p>
          <p class="text-ink-muted">{{ t('models.permissionFixHint') }}</p>
        </div>
      </div>

      <div
        v-if="errorText"
        data-testid="engine-import-error"
        role="alert"
        class="flex items-start gap-2 px-3 py-2.5 rounded-[10px] bg-rose-500/10 border border-rose-500/30 text-xs text-rose-700 dark:text-rose-300"
      >
        <AlertCircle class="w-4 h-4 shrink-0 mt-0.5" />
        <span>{{ errorText }}</span>
      </div>

      <div
        v-if="permissionFixCommand"
        data-testid="permission-fix-command"
        class="flex flex-wrap items-center justify-between gap-2 px-3 py-2.5 rounded-[10px] bg-surface-muted border border-hairline text-xs text-ink-secondary"
      >
        <code class="font-mono text-xs text-ink break-all">{{ permissionFixCommand }}</code>
        <button
          type="button"
          data-testid="permission-fix-copy-btn"
          class="inline-flex items-center gap-1 px-2 py-1 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="copyPermissionFix"
        >
          <ClipboardCopy class="w-3 h-3" />
          <span>{{ copyNotice ? t('models.commandCopied') : t('models.copyCommand') }}</span>
        </button>
      </div>

      <div
        v-if="successText"
        data-testid="engine-import-success"
        class="flex items-start gap-2 px-3 py-2.5 rounded-[10px] bg-emerald-500/10 border border-emerald-500/30 text-xs text-emerald-700 dark:text-emerald-300"
      >
        <CheckCircle2 class="w-4 h-4 shrink-0 mt-0.5" />
        <span class="break-all">{{ successText }}</span>
      </div>

      <div class="flex items-center justify-end gap-2 pt-1">
        <button
          type="button"
          class="px-3 py-2 rounded-[10px] border border-hairline text-xs font-medium text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="emit('close')"
        >
          {{ t('common.cancel') }}
        </button>
        <button
          type="button"
          data-testid="engine-import-confirm"
          :disabled="importing || !selectedPath.trim()"
          class="px-3.5 py-2 rounded-[10px] border border-hairline bg-surface-muted text-xs font-semibold text-ink hover:border-hairline-strong hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="confirmImport"
        >
          {{ importing ? t('common.loading') : t('models.localAssetImportBtn') }}
        </button>
      </div>
    </div>
  </div>
  </Transition>
</template>
