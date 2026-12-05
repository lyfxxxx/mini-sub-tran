<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue';
import { open as openFileDialog } from '@tauri-apps/plugin-dialog';
import { Copy, FolderOpen, Minus, Plus, Save } from 'lucide-vue-next';
import { apiClient, isMockRuntime } from '@/api/client';
import type { AsrMode, LocalAsrBackend } from '@/bindings';
import ToastBanner from '@/components/ToastBanner.vue';
import { useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import { extractPathFromError, shellQuotePosix } from '@/utils/shell';
import { cloneData } from '@/utils/workflow';

const emit = defineEmits<{
  'go-engines': [];
}>();

const { t } = useI18n();
const appStore = useAppStore();
const configStore = useConfigStore();

const activeAsrMode = ref<AsrMode>(configStore.settings.active_asr_mode);
const localModelName = ref<string>(configStore.settings.local_asr.model_name);
const localBackend = ref<LocalAsrBackend>(configStore.settings.local_asr.backend);
const localThreads = ref<number>(configStore.settings.local_asr.threads);
const localSavedNotice = ref<string | null>(null);

const WHISPER_MODEL_OPTIONS: Array<{ value: string; label: string }> = [
  { value: 'tiny', label: 'tiny (q5_1)' },
  { value: 'base', label: 'base (q5_1)' },
  { value: 'small', label: 'small (q5_1)' },
  { value: 'medium', label: 'medium (q5_0)' },
  { value: 'large-v3', label: 'large-v3 (q5_0)' },
  { value: 'large-v3-turbo', label: 'large-v3-turbo (q8_0)' },
];

const localModelOptions = computed(() => {
  const options = [...WHISPER_MODEL_OPTIONS];
  const current = localModelName.value;
  if (current && !options.some((o) => o.value === current)) {
    options.push({ value: current, label: current });
  }
  return options;
});

watch(
  () => configStore.settings,
  (s) => {
    activeAsrMode.value = s.active_asr_mode;
    localModelName.value = s.local_asr.model_name;
    localBackend.value = s.local_asr.backend;
    localThreads.value = s.local_asr.threads;
  },
  { deep: true, immediate: true },
);

const whisperBinaryAvailable = computed(() => {
  const status = configStore.engineStatus;
  return Boolean(status && (status.whisper_bin_available || status.cpu_whisper_bin_available));
});

const whisperBinaryPath = computed(() => {
  const status = configStore.engineStatus;
  return status?.whisper_bin_path ?? status?.cpu_whisper_bin_path ?? null;
});

const whisperModelAvailable = computed(() =>
  Boolean(configStore.engineStatus?.whisper_model_available),
);

const whisperModelPath = computed(() => configStore.engineStatus?.whisper_model_path ?? null);

const localWhisperMissingHint = computed(() => {
  if (whisperBinaryAvailable.value && !whisperModelAvailable.value) {
    return t('models.modelMissingHint');
  }
  if (!whisperBinaryAvailable.value && whisperModelAvailable.value) {
    return t('models.binaryMissingHint');
  }
  return t('models.whisperMissingHint');
});

const PERMISSION_ERROR_RE = /permission denied|eacces|operation not permitted|quarantine|gatekeeper/i;
const permissionFixCommand = ref<string | null>(null);
const permissionFixCopied = ref(false);
let permissionFixTimer: ReturnType<typeof setTimeout> | null = null;

const isNonWindowsRuntime = (): boolean => {
  if (typeof navigator === 'undefined') {
    return false;
  }
  const probe = `${navigator.userAgent ?? ''} ${navigator.platform ?? ''}`;
  return !/windows|win32|win64/i.test(probe);
};

const isMacRuntime = (): boolean => {
  if (typeof navigator === 'undefined') {
    return false;
  }
  return /mac/i.test(navigator.platform ?? '') || /mac os x/i.test(navigator.userAgent ?? '');
};

function detectPermissionFix(error: unknown, targetPath: string): void {
  const message = error instanceof Error ? error.message : String(error);
  if (!isNonWindowsRuntime() || !PERMISSION_ERROR_RE.test(message)) {
    permissionFixCommand.value = null;
    return;
  }
  const resolvedPath = targetPath.trim() || extractPathFromError(message);
  if (!resolvedPath) {
    permissionFixCommand.value = null;
    return;
  }
  const quoted = shellQuotePosix(resolvedPath);
  permissionFixCommand.value = isMacRuntime()
    ? `chmod +x ${quoted} && xattr -cr ${quoted}`
    : `chmod +x ${quoted}`;
}

onBeforeUnmount(() => {
  if (permissionFixTimer !== null) {
    clearTimeout(permissionFixTimer);
    permissionFixTimer = null;
  }
});

async function copyPermissionFixCommand(): Promise<void> {
  if (!permissionFixCommand.value) {
    return;
  }
  try {
    await navigator.clipboard.writeText(permissionFixCommand.value);
    permissionFixCopied.value = true;
    if (permissionFixTimer !== null) {
      clearTimeout(permissionFixTimer);
    }
    permissionFixTimer = setTimeout(() => {
      permissionFixCopied.value = false;
      permissionFixTimer = null;
    }, 2000);
  } catch {
    // Clipboard may be blocked; the command stays selectable in the <code> block.
  }
}

function stepThreads(delta: number): void {
  const next = Math.min(64, Math.max(1, (Number(localThreads.value) || 1) + delta));
  localThreads.value = next;
}

async function saveLocalWhisperConfig(): Promise<void> {
  localSavedNotice.value = null;
  appStore.clearError();
  try {
    await configStore.saveSettings({
      ...cloneData(configStore.settings),
      active_asr_mode: activeAsrMode.value,
      local_asr: {
        ...cloneData(configStore.settings.local_asr),
        model_name: localModelName.value,
        backend: localBackend.value,
        threads: Math.max(1, localThreads.value || 1),
      },
    });
    await Promise.all([configStore.loadSettings(), configStore.refreshEngineStatus()]);
    localSavedNotice.value = t('models.localWhisperSaved');
  } catch (err) {
    appStore.setError(err);
  }
}

async function pickLocalAsrAsset(
  kind: 'whisper_cli' | 'whisper_cpu_cli' | 'whisper_model',
): Promise<void> {
  if (isMockRuntime()) {
    return;
  }
  localSavedNotice.value = null;
  appStore.clearError();
  let pickedPath = '';
  try {
    const picked = await openFileDialog({ multiple: false });
    if (typeof picked !== 'string' || !picked) {
      return;
    }
    pickedPath = picked;
    await apiClient.importLocalAsset(kind, picked);
    await Promise.all([configStore.loadSettings(), configStore.refreshEngineStatus()]);
    localSavedNotice.value = t('models.localWhisperSaved');
    permissionFixCommand.value = null;
  } catch (err) {
    detectPermissionFix(err, pickedPath);
    appStore.setError(err);
  }
}
</script>

<template>
  <div class="space-y-5">
    <section class="clarity-card p-5 space-y-4">
      <h2 class="text-[13px] font-semibold text-ink truncate">
        {{ t('models.tabs.localAsr') }}
      </h2>

      <div class="grid grid-cols-1 sm:grid-cols-2 gap-3 text-xs">
        <div class="p-3 rounded-[10px] bg-surface-muted/60 border border-hairline space-y-1.5 min-w-0">
          <div class="flex items-center justify-between gap-2 min-w-0">
            <span class="font-medium text-ink truncate">{{ t('models.whisperStatus') }}</span>
            <span
              data-testid="local-whisper-binary-badge"
              class="px-2 py-0.5 rounded-full font-medium shrink-0"
              :class="
                whisperBinaryAvailable
                  ? 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300'
                  : 'bg-amber-500/15 text-amber-700 dark:text-amber-300'
              "
            >
              {{ whisperBinaryAvailable ? t('models.available') : t('models.missing') }}
            </span>
          </div>
          <div class="text-ink-muted truncate" :title="whisperBinaryPath ?? ''">
            {{ whisperBinaryPath || '—' }}
          </div>
          <div v-if="!isMockRuntime()" class="flex flex-wrap gap-1.5 pt-0.5">
            <button
              type="button"
              data-testid="local-whisper-binary-pick"
              class="inline-flex items-center gap-1 px-2.5 py-1 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="pickLocalAsrAsset('whisper_cli')"
            >
              <FolderOpen class="w-3.5 h-3.5" />
              <span>{{ t('models.chooseFile') }}</span>
            </button>
            <button
              type="button"
              data-testid="local-whisper-cpu-binary-pick"
              class="px-2.5 py-1 rounded-[8px] border border-hairline text-xs text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              :title="t('models.cpuFallbackHint')"
              @click="pickLocalAsrAsset('whisper_cpu_cli')"
            >
              {{ t('models.cpuFallback') }}
            </button>
          </div>
        </div>

        <div class="p-3 rounded-[10px] bg-surface-muted/60 border border-hairline space-y-1.5 min-w-0">
          <div class="flex items-center justify-between gap-2 min-w-0">
            <span class="font-medium text-ink truncate">{{ t('models.whisperModelStatus') }}</span>
            <span
              data-testid="local-whisper-model-badge"
              class="px-2 py-0.5 rounded-full font-medium shrink-0"
              :class="
                whisperModelAvailable
                  ? 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300'
                  : 'bg-amber-500/15 text-amber-700 dark:text-amber-300'
              "
            >
              {{ whisperModelAvailable ? t('models.available') : t('models.missing') }}
            </span>
          </div>
          <div class="text-ink-muted truncate" :title="whisperModelPath ?? ''">
            {{ whisperModelPath || '—' }}
          </div>
          <div v-if="!isMockRuntime()" class="pt-0.5">
            <button
              type="button"
              data-testid="local-whisper-model-pick"
              class="inline-flex items-center gap-1 px-2.5 py-1 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="pickLocalAsrAsset('whisper_model')"
            >
              <FolderOpen class="w-3.5 h-3.5" />
              <span>{{ t('models.chooseFile') }}</span>
            </button>
          </div>
        </div>
      </div>

      <div
        v-if="!whisperBinaryAvailable || !whisperModelAvailable"
        data-testid="local-whisper-missing-hint"
        class="flex flex-wrap items-center justify-between gap-2 px-3.5 py-2.5 rounded-[10px] bg-amber-500/15 text-xs text-amber-800 dark:text-amber-200"
      >
        <span>{{ localWhisperMissingHint }}</span>
        <button
          type="button"
          class="px-2.5 py-1.5 rounded-[8px] border border-amber-500/40 font-medium hover:bg-amber-500/10 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="emit('go-engines')"
        >
          {{ t('models.goToEngines') }}
        </button>
      </div>

      <div
        v-if="permissionFixCommand"
        data-testid="permission-fix-hint"
        class="space-y-1.5 px-3 py-2 rounded-[10px] border border-amber-500/30 bg-amber-500/10"
      >
        <p class="text-xs leading-relaxed text-amber-700 dark:text-amber-300">
          {{ t('models.permissionFixHint') }}
        </p>
        <div class="flex items-center gap-2 min-w-0">
          <code
            data-testid="permission-fix-command"
            class="flex-1 min-w-0 truncate rounded-[8px] bg-surface px-2 py-1 text-xs text-ink"
          >{{ permissionFixCommand }}</code>
          <button
            type="button"
            data-testid="permission-fix-copy-btn"
            class="inline-flex items-center gap-1 px-2 py-1 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="copyPermissionFixCommand"
          >
            <Copy class="w-3.5 h-3.5" />
            <span>{{ permissionFixCopied ? t('models.commandCopied') : t('models.copyCommand') }}</span>
          </button>
        </div>
      </div>
    </section>

    <section class="clarity-card p-5 space-y-4">
      <div class="grid grid-cols-1 sm:grid-cols-2 gap-4">
        <label class="block min-w-0 space-y-1.5">
          <span class="text-xs font-medium text-ink-secondary">{{ t('models.asrMode') }}</span>
          <select
            v-model="activeAsrMode"
            data-testid="active-asr-mode-select"
            class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          >
            <option value="local">{{ t('models.asrModes.local') }}</option>
            <option value="cloud">{{ t('models.asrModes.cloud') }}</option>
          </select>
        </label>

        <label class="block min-w-0 space-y-1.5">
          <span class="text-xs font-medium text-ink-secondary">{{ t('models.localModel') }}</span>
          <select
            v-model="localModelName"
            data-testid="local-whisper-model-select"
            class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          >
            <option v-for="opt in localModelOptions" :key="opt.value" :value="opt.value">
              {{ opt.label }}
            </option>
          </select>
        </label>

        <label class="block min-w-0 space-y-1.5">
          <span class="text-xs font-medium text-ink-secondary">{{ t('models.backend') }}</span>
          <select
            v-model="localBackend"
            data-testid="local-whisper-backend-select"
            class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          >
            <option value="auto">{{ t('models.backends.auto') }}</option>
            <option value="cpu_only">{{ t('models.backends.cpu_only') }}</option>
          </select>
        </label>

        <div class="block min-w-0 space-y-1.5">
          <span class="text-xs font-medium text-ink-secondary">{{ t('models.threads') }}</span>
          <div class="flex items-center gap-2">
            <button
              type="button"
              data-testid="local-whisper-threads-decrease"
              :disabled="localThreads <= 1"
              class="p-2 rounded-[10px] border border-hairline bg-surface text-ink hover:bg-hover-bg disabled:opacity-50 shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              :aria-label="t('models.threads')"
              @click="stepThreads(-1)"
            >
              <Minus class="w-4 h-4" />
            </button>
            <input
              v-model.number="localThreads"
              data-testid="local-whisper-threads"
              type="number"
              min="1"
              max="64"
              step="1"
              class="block w-full min-w-0 rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm tabular-nums text-center text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            />
            <button
              type="button"
              data-testid="local-whisper-threads-increase"
              :disabled="localThreads >= 64"
              class="p-2 rounded-[10px] border border-hairline bg-surface text-ink hover:bg-hover-bg disabled:opacity-50 shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              :aria-label="t('models.threads')"
              @click="stepThreads(1)"
            >
              <Plus class="w-4 h-4" />
            </button>
          </div>
          <span class="block text-xs text-ink-muted">{{ t('models.threadsHint') }}</span>
        </div>
      </div>

      <ToastBanner
        data-testid="local-whisper-save-notice"
        :message="localSavedNotice"
        tone="success"
        @close="localSavedNotice = null"
      />

      <div class="flex justify-end">
        <button
          type="button"
          data-testid="save-local-whisper-btn"
          class="btn-accent inline-flex items-center gap-1.5 px-4 py-2 text-xs font-semibold focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="saveLocalWhisperConfig"
        >
          <Save class="w-3.5 h-3.5" />
          <span>{{ t('models.saveLocalSettings') }}</span>
        </button>
      </div>
    </section>
  </div>
</template>
