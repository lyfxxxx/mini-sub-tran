<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { FolderOpen, X } from 'lucide-vue-next';
import { CoreClientError, isMockRuntime } from '@/api/client';
import { open as openDirectoryDialog } from '@tauri-apps/plugin-dialog';
import SegmentedControl from '@/components/SegmentedControl.vue';
import { useEscapeToClose } from '@/composables/useEscapeToClose';
import { useI18n } from '@/composables/useI18n';
import { useConfigStore } from '@/stores/useConfigStore';
import { formatBytes } from '@/utils/format';

const props = defineProps<{
  open: boolean;
  /** Which directory the modal should edit first. */
  initialTarget?: 'model' | 'cli' | 'probe';
  /** When true, hides the model/engine switcher and scopes the modal strictly to `initialTarget`. */
  lockTarget?: boolean;
}>();
const emit = defineEmits<{ close: []; applied: [] }>();

const { t, translateCoreError } = useI18n();
const configStore = useConfigStore();

const titleId = 'storage-dir-title';
const target = ref<'model' | 'cli' | 'probe'>('model');
const candidate = ref('');
const migrate = ref(true);
const checking = ref(false);
const applying = ref(false);
const checkResult = ref<{ writable: boolean; freeBytes: number; path: string } | null>(null);
const errorText = ref<string | null>(null);

const targetOptions = computed(() => [
  { id: 'model', label: t('asr.modal.storage.targetModel') },
  { id: 'cli', label: t('asr.modal.storage.targetCli') },
]);

const currentDir = computed(() => {
  if (target.value === 'model') {
    return configStore.engineStatus?.effective_model_download_dir ?? '';
  }
  if (target.value === 'probe') {
    return configStore.engineStatus?.effective_probe_download_dir ?? '';
  }
  return configStore.engineStatus?.effective_whisper_cli_dir ?? '';
});

const modalTitle = computed(() => {
  if (props.lockTarget) {
    if (target.value === 'model') {
      return t('asr.modal.storage.titleModel');
    }
    if (target.value === 'probe') {
      return t('asr.modal.storage.titleProbe');
    }
    return t('asr.modal.storage.titleCli');
  }
  return t('asr.modal.storage.title');
});

const migrateLabel = computed(() => {
  if (props.lockTarget) {
    if (target.value === 'model') {
      return t('asr.modal.storage.migrateModel');
    }
    if (target.value === 'probe') {
      return t('asr.modal.storage.migrateProbe');
    }
    return t('asr.modal.storage.migrateCli');
  }
  return t('asr.modal.storage.migrate');
});

function resetState(): void {
  target.value = props.initialTarget ?? 'model';
  candidate.value = '';
  migrate.value = true;
  checkResult.value = null;
  errorText.value = null;
  checking.value = false;
  applying.value = false;
}

watch(
  () => props.open,
  (isOpen) => {
    if (isOpen) {
      resetState();
      candidate.value = currentDir.value;
    }
  },
  { immediate: true },
);

watch(target, () => {
  candidate.value = currentDir.value;
  checkResult.value = null;
});

async function pickDirectory(): Promise<void> {
  if (isMockRuntime()) {
    candidate.value =
      target.value === 'model'
        ? '/mock/models-custom'
        : target.value === 'probe'
          ? '/mock/probe-custom'
          : '/mock/whisper-custom';
    return;
  }
  try {
    const picked = await openDirectoryDialog({
      directory: true,
      multiple: false,
      title: t('asr.modal.storage.pickTitle'),
    });
    if (typeof picked === 'string') {
      candidate.value = picked;
    }
  } catch (err) {
    errorText.value = translateCoreError({ error_code: 'other', params: { detail: String(err) } });
  }
}

async function verify(): Promise<void> {
  const path = candidate.value.trim();
  if (!path) {
    return;
  }
  checking.value = true;
  errorText.value = null;
  try {
    const result = await configStore.validateStorageDir(path);
    checkResult.value = {
      writable: result.writable,
      freeBytes: result.free_bytes,
      path: result.dir_path,
    };
  } catch (err) {
    checkResult.value = null;
    errorText.value =
      err instanceof CoreClientError
        ? translateCoreError(err.payload)
        : translateCoreError({ error_code: 'other', params: { detail: String(err) } });
  } finally {
    checking.value = false;
  }
}

async function apply(): Promise<void> {
  const path = candidate.value.trim();
  if (!path || applying.value) {
    return;
  }
  applying.value = true;
  errorText.value = null;
  try {
    await configStore.updateStorageDir(target.value, path, migrate.value);
    emit('applied');
    emit('close');
  } catch (err) {
    errorText.value =
      err instanceof CoreClientError
        ? translateCoreError(err.payload)
        : translateCoreError({ error_code: 'other', params: { detail: String(err) } });
  } finally {
    applying.value = false;
  }
}

useEscapeToClose(
  () => props.open,
  () => emit('close'),
  () => !applying.value,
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
        data-testid="storage-dir-modal"
        class="clarity-card w-full max-w-lg p-5 space-y-4"
      >
        <div class="flex items-start justify-between gap-3">
          <div class="min-w-0">
            <h2 :id="titleId" class="text-sm font-semibold text-ink">
              {{ modalTitle }}
            </h2>
            <p class="text-xs text-ink-secondary mt-1 leading-relaxed">
              {{ t('asr.modal.storage.desc') }}
            </p>
          </div>
          <button
            type="button"
            data-testid="storage-dir-close"
            :aria-label="t('common.dismiss')"
            class="p-1.5 rounded-[8px] text-ink-muted hover:text-ink hover:bg-hover-bg shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="emit('close')"
          >
            <X class="w-4 h-4" />
          </button>
        </div>

        <SegmentedControl
          v-if="!lockTarget"
          v-model="target"
          data-testid="storage-dir-target-switch"
          :options="targetOptions"
          :aria-label="t('asr.modal.storage.targetLabel')"
        />

        <p class="text-xs text-ink-muted">
          {{ t('asr.modal.storage.current') }}
          <span class="font-mono break-all">{{ currentDir }}</span>
        </p>

        <div class="flex flex-wrap items-center gap-2">
          <button
            type="button"
            data-testid="storage-dir-pick-btn"
            class="inline-flex items-center gap-1.5 px-3 py-2 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="pickDirectory"
          >
            <FolderOpen class="w-3.5 h-3.5" />
            <span>{{ t('asr.modal.storage.pick') }}</span>
          </button>
          <input
            v-model="candidate"
            data-testid="storage-dir-input"
            type="text"
            :placeholder="t('asr.modal.storage.placeholder')"
            class="flex-1 min-w-[200px] rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink font-mono focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          />
        </div>

        <div class="flex flex-wrap items-center gap-2">
          <button
            type="button"
            data-testid="storage-dir-validate-btn"
            class="px-2.5 py-1.5 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            :disabled="checking || !candidate.trim()"
            @click="verify"
          >
            {{ checking ? t('asr.modal.storage.checking') : t('asr.modal.storage.check') }}
          </button>
          <span
            v-if="checkResult"
            data-testid="storage-dir-check-result"
            class="text-xs tabular-nums"
            :class="checkResult.writable ? 'text-emerald-700 dark:text-emerald-300' : 'text-rose-700 dark:text-rose-300'"
          >
            {{
              checkResult.writable
                ? t('asr.modal.storage.writable', { free: formatBytes(checkResult.freeBytes) })
                : t('asr.modal.storage.notWritable')
            }}
          </span>
        </div>

        <label class="flex items-start gap-2 text-xs text-ink-secondary leading-relaxed">
          <input
            v-model="migrate"
            data-testid="storage-dir-migrate-checkbox"
            type="checkbox"
            class="mt-0.5 accent-[var(--accent)]"
          />
          <span>{{ migrateLabel }}</span>
        </label>

        <div
          v-if="errorText"
          role="alert"
          data-testid="storage-dir-error"
          class="px-3 py-2 rounded-[10px] bg-rose-500/10 border border-rose-500/30 text-xs text-rose-700 dark:text-rose-300"
        >
          {{ errorText }}
        </div>

        <div class="flex items-center justify-end gap-2">
          <button
            type="button"
            data-testid="storage-dir-cancel-btn"
            class="px-3 py-2 rounded-[10px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="emit('close')"
          >
            {{ t('common.cancel') }}
          </button>
          <button
            type="button"
            data-testid="storage-dir-apply-btn"
            class="btn-accent interactive-press px-3 py-2 rounded-[10px] text-xs font-semibold disabled:opacity-50"
            :disabled="applying || !candidate.trim()"
            @click="apply"
          >
            {{ applying ? t('asr.modal.storage.applying') : t('asr.modal.storage.apply') }}
          </button>
        </div>
      </div>
    </div>
  </Transition>
</template>
