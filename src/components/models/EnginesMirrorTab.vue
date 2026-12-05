<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue';
import { open as openFileDialog } from '@tauri-apps/plugin-dialog';
import {
  ChevronRight,
  Copy,
  Download,
  FolderOpen,
  RefreshCw,
  Save,
} from 'lucide-vue-next';
import { apiClient, isMockRuntime } from '@/api/client';
import type { AssetKind } from '@/bindings';
import ToastBanner from '@/components/ToastBanner.vue';
import { useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import { formatEncoderLabel, formatPercent } from '@/utils/format';
import { extractPathFromError, shellQuotePosix } from '@/utils/shell';
import { cloneData } from '@/utils/workflow';

const { t } = useI18n();
const appStore = useAppStore();
const configStore = useConfigStore();

const localModelName = ref<string>(configStore.settings.local_asr.model_name);
const githubMirrorPrefix = ref<string>(configStore.settings.github_mirror_prefix ?? '');
const hfMirrorBase = ref<string>(configStore.settings.hf_mirror_base ?? '');
const proxyUrl = ref<string>(configStore.settings.proxy_url ?? '');
const mirrorsSavedNotice = ref<string | null>(null);

const WHISPER_MODEL_FILES: Record<string, string> = {
  tiny: 'ggml-tiny-q5_1.bin',
  base: 'ggml-base-q5_1.bin',
  small: 'ggml-small-q5_1.bin',
  medium: 'ggml-medium-q5_0.bin',
  'large-v3': 'ggml-large-v3-q5_0.bin',
  'large-v3-turbo': 'ggml-large-v3-turbo-q8_0.bin',
};

function whisperModelFileName(modelName: string): string {
  return WHISPER_MODEL_FILES[modelName] ?? `ggml-${modelName}.bin`;
}

watch(
  () => configStore.settings,
  (s) => {
    localModelName.value = s.local_asr.model_name;
    githubMirrorPrefix.value = s.github_mirror_prefix ?? '';
    hfMirrorBase.value = s.hf_mirror_base ?? '';
    proxyUrl.value = s.proxy_url ?? '';
  },
  { deep: true, immediate: true },
);

const SHA256_RE = /^[0-9a-fA-F]{64}$/;

const localAssetKind = ref<string>('ffmpeg');
const localAssetPath = ref<string>('');
const expectedSha256 = ref<string>('');
const sha256Error = ref<string | null>(null);
const sha256Expanded = ref(false);
const downloading = ref(false);
const assetNotice = ref<string | null>(null);
const activeDownloadId = ref<string | null>(null);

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

watch(sha256Error, (err) => {
  if (err) {
    sha256Expanded.value = true;
  }
});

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

const activeDownloadProgress = computed(() => {
  if (!activeDownloadId.value) {
    return null;
  }
  return appStore.downloadJobs[activeDownloadId.value] ?? null;
});

async function saveMirrorsConfig(): Promise<void> {
  mirrorsSavedNotice.value = null;
  appStore.clearError();
  try {
    await configStore.saveSettings({
      ...cloneData(configStore.settings),
      github_mirror_prefix: githubMirrorPrefix.value.trim() || null,
      hf_mirror_base: hfMirrorBase.value.trim() || null,
      proxy_url: proxyUrl.value.trim() || null,
    });
    mirrorsSavedNotice.value = t('models.mirrorsSaved');
  } catch (err) {
    appStore.setError(err);
  }
}

async function triggerDownloadAsset(
  assetId: string,
  kind: AssetKind,
  url: string,
  fileName: string,
): Promise<void> {
  if (downloading.value) {
    return;
  }
  const trimmedSha = expectedSha256.value.trim().toLowerCase();
  if (trimmedSha.length > 0 && !SHA256_RE.test(trimmedSha)) {
    sha256Error.value = t('models.sha256InvalidError');
    sha256Expanded.value = true;
    return;
  }
  if (!trimmedSha && !isMockRuntime()) {
    sha256Error.value = t('models.sha256InvalidError');
    sha256Expanded.value = true;
    return;
  }

  sha256Error.value = null;
  downloading.value = true;
  activeDownloadId.value = assetId;
  assetNotice.value = null;
  appStore.clearError();
  try {
    const dest = await apiClient.downloadAsset({
      asset_id: assetId,
      kind,
      url,
      sha256: trimmedSha || '0'.repeat(64),
      file_name: fileName,
      github_mirror_prefix: githubMirrorPrefix.value.trim() || null,
      hf_mirror_base: hfMirrorBase.value.trim() || null,
      proxy_url: proxyUrl.value.trim() || null,
    });
    await Promise.all([configStore.loadSettings(), configStore.refreshEngineStatus()]);
    assetNotice.value = t('models.downloadComplete', { path: dest });
    permissionFixCommand.value = null;
  } catch (err) {
    detectPermissionFix(err, localAssetPath.value);
    appStore.setError(err);
  } finally {
    downloading.value = false;
  }
}

async function browseLocalAssetFile(): Promise<void> {
  if (isMockRuntime()) {
    return;
  }
  try {
    const picked = await openFileDialog({ multiple: false });
    if (typeof picked === 'string' && picked) {
      localAssetPath.value = picked;
    }
  } catch (err) {
    appStore.setError(err);
  }
}

async function importManualAsset(): Promise<void> {
  if (!localAssetPath.value.trim()) {
    return;
  }
  assetNotice.value = null;
  appStore.clearError();
  try {
    const registered = await apiClient.importLocalAsset(
      localAssetKind.value,
      localAssetPath.value.trim(),
    );
    await Promise.all([configStore.loadSettings(), configStore.refreshEngineStatus()]);
    assetNotice.value = t('models.assetImported', { path: registered });
    permissionFixCommand.value = null;
  } catch (err) {
    detectPermissionFix(err, localAssetPath.value);
    appStore.setError(err);
  }
}

async function pickEngineAsset(kind: 'whisper_cli' | 'whisper_cpu_cli' | 'whisper_model'): Promise<void> {
  if (isMockRuntime()) {
    return;
  }
  assetNotice.value = null;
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
    assetNotice.value = t('models.assetImported', { path: pickedPath });
    permissionFixCommand.value = null;
  } catch (err) {
    detectPermissionFix(err, pickedPath);
    appStore.setError(err);
  }
}

function openManualImport(kind: string): void {
  localAssetKind.value = kind;
  sha256Expanded.value = true;
}
</script>

<template>
  <div class="space-y-5">
    <section class="clarity-card overflow-hidden">
      <div class="px-5 py-3.5 border-b border-border-soft flex items-center justify-between gap-3">
        <div class="min-w-0">
          <h2 class="text-[13px] font-semibold text-ink truncate">
            {{ t('models.coreComponentsTitle') }}
          </h2>
          <p class="text-xs text-ink-muted truncate">{{ t('models.coreComponentsHint') }}</p>
        </div>
        <button
          type="button"
          data-testid="refresh-engine-status-btn"
          class="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-[10px] border border-hairline text-xs text-ink-secondary hover:bg-hover-bg shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="configStore.refreshEngineStatus()"
        >
          <RefreshCw class="w-3.5 h-3.5" />
          <span>{{ t('models.refreshStatus') }}</span>
        </button>
      </div>

      <div class="overflow-x-auto thin-scroll">
        <table class="clarity-table table-fixed min-w-[600px]">
          <thead>
            <tr>
              <th class="w-[22%]">{{ t('models.localAssetKind') }}</th>
              <th class="w-[14%]">{{ t('models.available') }}</th>
              <th>{{ t('models.localAssetPath') }}</th>
              <th class="w-[42%] text-right">
                <span class="sr-only">{{ t('models.localAssetImportBtn') }}</span>
              </th>
            </tr>
          </thead>
          <tbody>
            <tr>
              <td class="font-medium text-ink">{{ t('models.ffmpegStatus') }}</td>
              <td>
                <span
                  class="px-2 py-0.5 rounded-full text-xs font-medium"
                  :class="
                    configStore.engineStatus?.ffmpeg_available
                      ? 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300'
                      : 'bg-amber-500/15 text-amber-700 dark:text-amber-300'
                  "
                >
                  {{
                    configStore.engineStatus?.ffmpeg_available
                      ? t('models.available')
                      : t('models.missing')
                  }}
                </span>
              </td>
              <td class="min-w-0">
                <div
                  class="text-xs text-ink-muted truncate"
                  :title="configStore.engineStatus?.ffmpeg_path ?? ''"
                >
                  {{ configStore.engineStatus?.ffmpeg_path || '—' }}
                </div>
              </td>
              <td>
                <div class="flex flex-wrap items-center justify-end gap-1.5">
                  <button
                    type="button"
                    data-testid="download-ffmpeg-btn"
                    :disabled="downloading"
                    class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                    @click="
                      triggerDownloadAsset(
                        'ffmpeg',
                        'ffmpeg',
                        'https://github.com/mini-sub-tran/assets/releases/latest/download/ffmpeg',
                        'ffmpeg',
                      )
                    "
                  >
                    <Download class="w-3.5 h-3.5" />
                    <span>{{ t('models.downloadFfmpeg') }}</span>
                  </button>
                  <button
                    type="button"
                    data-testid="ffmpeg-manual-import-btn"
                    class="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-[10px] border border-hairline text-xs text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                    @click="openManualImport('ffmpeg')"
                  >
                    {{ t('models.manualPathImport') }}
                  </button>
                </div>
              </td>
            </tr>

            <tr>
              <td class="font-medium text-ink">{{ t('models.ffprobeStatus') }}</td>
              <td>
                <span
                  class="px-2 py-0.5 rounded-full text-xs font-medium"
                  :class="
                    configStore.engineStatus?.ffprobe_available
                      ? 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300'
                      : 'bg-amber-500/15 text-amber-700 dark:text-amber-300'
                  "
                >
                  {{
                    configStore.engineStatus?.ffprobe_available
                      ? t('models.available')
                      : t('models.missing')
                  }}
                </span>
              </td>
              <td class="min-w-0">
                <div
                  class="text-xs text-ink-muted truncate"
                  :title="configStore.engineStatus?.ffprobe_path ?? ''"
                >
                  {{ configStore.engineStatus?.ffprobe_path || '—' }}
                </div>
              </td>
              <td>
                <div class="flex items-center justify-end">
                  <button
                    type="button"
                    data-testid="ffprobe-manual-import-btn"
                    class="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-[10px] border border-hairline text-xs text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                    @click="openManualImport('ffprobe')"
                  >
                    {{ t('models.manualPathImport') }}
                  </button>
                </div>
              </td>
            </tr>

            <tr>
              <td class="font-medium text-ink">{{ t('models.whisperStatus') }}</td>
              <td>
                <span
                  class="px-2 py-0.5 rounded-full text-xs font-medium"
                  :class="
                    whisperBinaryAvailable
                      ? 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300'
                      : 'bg-amber-500/15 text-amber-700 dark:text-amber-300'
                  "
                >
                  {{ whisperBinaryAvailable ? t('models.available') : t('models.missing') }}
                </span>
              </td>
              <td class="min-w-0">
                <div class="text-xs text-ink-muted truncate" :title="whisperBinaryPath ?? ''">
                  {{ whisperBinaryPath || '—' }}
                </div>
              </td>
              <td>
                <div class="flex flex-wrap items-center justify-end gap-1.5">
                  <button
                    v-if="!isMockRuntime()"
                    type="button"
                    data-testid="engine-whisper-cli-pick"
                    class="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-[10px] border border-hairline bg-surface text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                    @click="pickEngineAsset('whisper_cli')"
                  >
                    <FolderOpen class="w-3.5 h-3.5" />
                    <span>{{ t('models.chooseFile') }}</span>
                  </button>
                  <button
                    v-if="!isMockRuntime()"
                    type="button"
                    data-testid="engine-whisper-cpu-pick"
                    class="px-2.5 py-1.5 rounded-[10px] border border-hairline text-xs text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                    :title="t('models.cpuFallbackHint')"
                    @click="pickEngineAsset('whisper_cpu_cli')"
                  >
                    {{ t('models.cpuFallback') }}
                  </button>
                  <button
                    type="button"
                    data-testid="download-whisper-cli-btn"
                    :disabled="downloading"
                    class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                    @click="
                      triggerDownloadAsset(
                        'whisper-cli',
                        'whisper_cli',
                        'https://github.com/mini-sub-tran/assets/releases/latest/download/whisper-cli',
                        'whisper-cli',
                      )
                    "
                  >
                    <Download class="w-3.5 h-3.5" />
                    <span>{{ t('models.downloadWhisperCli') }}</span>
                  </button>
                </div>
              </td>
            </tr>

            <tr>
              <td class="font-medium text-ink">{{ t('models.whisperModelStatus') }}</td>
              <td>
                <span
                  class="px-2 py-0.5 rounded-full text-xs font-medium"
                  :class="
                    whisperModelAvailable
                      ? 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300'
                      : 'bg-amber-500/15 text-amber-700 dark:text-amber-300'
                  "
                >
                  {{ whisperModelAvailable ? t('models.available') : t('models.missing') }}
                </span>
              </td>
              <td class="min-w-0">
                <div class="text-xs text-ink-muted truncate" :title="whisperModelPath ?? ''">
                  {{ whisperModelPath || '—' }}
                </div>
              </td>
              <td>
                <div class="flex flex-wrap items-center justify-end gap-1.5">
                  <button
                    v-if="!isMockRuntime()"
                    type="button"
                    data-testid="engine-whisper-model-pick"
                    class="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-[10px] border border-hairline bg-surface text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                    @click="pickEngineAsset('whisper_model')"
                  >
                    <FolderOpen class="w-3.5 h-3.5" />
                    <span>{{ t('models.chooseFile') }}</span>
                  </button>
                  <button
                    type="button"
                    data-testid="download-whisper-model-btn"
                    :disabled="downloading"
                    class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg disabled:opacity-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                    @click="
                      triggerDownloadAsset(
                        localModelName,
                        'whisper_model',
                        `https://huggingface.co/ggerganov/whisper.cpp/resolve/main/${whisperModelFileName(localModelName)}`,
                        whisperModelFileName(localModelName),
                      )
                    "
                  >
                    <Download class="w-3.5 h-3.5" />
                    <span>{{ t('models.downloadWhisperModel') }} ({{ localModelName }})</span>
                  </button>
                </div>
              </td>
            </tr>
          </tbody>
        </table>
      </div>

      <div class="px-5 py-3 border-t border-border-soft flex flex-wrap items-center gap-2 text-xs">
        <span class="text-ink-secondary font-medium">{{ t('models.hardwareEncoders') }}:</span>
        <template v-if="configStore.engineStatus">
          <span
            v-for="enc in configStore.engineStatus.available_encoders"
            :key="typeof enc === 'string' ? enc : enc.custom"
            class="px-2.5 py-0.5 rounded-full bg-surface-muted border border-hairline text-ink"
          >
            {{ formatEncoderLabel(t, enc) }}
          </span>
          <span
            v-if="configStore.engineStatus.available_encoders.length === 0"
            class="text-ink-muted"
          >
            {{ t('models.noEncoders') }}
          </span>
        </template>
      </div>

      <p data-testid="engine-archive-guide" class="px-5 pb-3 text-xs leading-relaxed text-ink-muted">
        {{ t('models.archiveGuide') }}
      </p>

      <div class="px-5 pb-4 space-y-3">
        <details
          class="clarity-details rounded-[10px] border border-border-soft bg-surface-muted/40 px-3 py-2"
          :open="sha256Expanded"
          @toggle="sha256Expanded = ($event.target as HTMLDetailsElement).open"
        >
          <summary
            data-testid="advanced-sha256-toggle"
            class="flex items-center justify-between gap-2 text-xs font-medium text-ink-secondary hover:text-ink rounded-[6px] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          >
            <span>{{ t('models.advancedSha256') }}</span>
            <ChevronRight class="chev w-3.5 h-3.5 shrink-0" />
          </summary>

          <div class="pt-3 space-y-3">
            <label class="block space-y-1">
              <span class="text-xs font-medium text-ink-secondary">{{ t('models.expectedSha256') }}</span>
              <input
                v-model="expectedSha256"
                data-testid="asset-sha256-input"
                type="text"
                :placeholder="t('models.sha256Placeholder')"
                class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-1.5 text-xs font-mono text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              />
            </label>

            <div class="pt-3 border-t border-border-soft space-y-2">
              <h3 class="text-xs font-semibold text-ink">{{ t('models.manualPathImport') }}</h3>
              <div class="flex flex-wrap items-end gap-2">
                <label class="block min-w-0 w-full sm:w-40 space-y-1">
                  <span class="text-xs font-medium text-ink-secondary">{{ t('models.localAssetKind') }}</span>
                  <select
                    v-model="localAssetKind"
                    class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  >
                    <option value="ffmpeg">ffmpeg</option>
                    <option value="ffprobe">ffprobe</option>
                    <option value="whisper_cli">whisper-cli</option>
                    <option value="whisper_cpu_cli">whisper-cli (CPU)</option>
                    <option value="whisper_model">Whisper Model (.bin)</option>
                  </select>
                </label>

                <label class="block min-w-0 flex-1 basis-[200px] space-y-1">
                  <span class="text-xs font-medium text-ink-secondary">{{ t('models.localAssetPath') }}</span>
                  <input
                    v-model="localAssetPath"
                    data-testid="local-asset-path-input"
                    type="text"
                    class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  />
                </label>

                <button
                  v-if="!isMockRuntime()"
                  type="button"
                  class="inline-flex items-center gap-1.5 px-3 py-2 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="browseLocalAssetFile"
                >
                  <FolderOpen class="w-3.5 h-3.5" />
                  <span>{{ t('newTask.browseFiles') }}</span>
                </button>

                <button
                  type="button"
                  data-testid="local-asset-import-btn"
                  class="px-4 py-2 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  @click="importManualAsset"
                >
                  {{ t('models.localAssetImportBtn') }}
                </button>
              </div>
            </div>
          </div>
        </details>

        <div
          v-if="sha256Error"
          data-testid="sha256-validation-error"
          class="px-3 py-2 rounded-[10px] bg-rose-500/15 text-xs text-rose-700 dark:text-rose-300"
        >
          {{ sha256Error }}
        </div>

        <div v-if="activeDownloadProgress" class="space-y-1 pt-1">
          <div class="flex justify-between text-xs text-ink-secondary tabular-nums">
            <span>{{ activeDownloadProgress.asset_id }}</span>
            <span>
              {{
                activeDownloadProgress.total_bytes > 0
                  ? t('models.downloadProgress', {
                      percent: formatPercent(
                        activeDownloadProgress.downloaded_bytes /
                          activeDownloadProgress.total_bytes,
                      ),
                    })
                  : '0%'
              }}
            </span>
          </div>
          <div class="h-2 rounded-full bg-surface-muted overflow-hidden">
            <div
              class="h-full bg-accent transition-[width]"
              :style="{
                width: `${
                  activeDownloadProgress.total_bytes > 0
                    ? Math.min(
                        100,
                        (activeDownloadProgress.downloaded_bytes /
                          activeDownloadProgress.total_bytes) *
                          100,
                      )
                    : 0
                }%`,
              }"
            />
          </div>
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

        <ToastBanner
          data-testid="asset-save-notice"
          :message="assetNotice"
          tone="success"
          @close="assetNotice = null"
        />
      </div>
    </section>

    <section class="clarity-card p-5 space-y-4">
      <h2 class="text-[13px] font-semibold text-ink truncate">{{ t('models.mirrorsAndProxy') }}</h2>

      <div class="grid grid-cols-12 gap-4">
        <label class="col-span-12 sm:col-span-4 block min-w-0">
          <span class="h-5 flex items-center justify-between mb-1.5 text-xs font-medium text-ink-secondary">
            {{ t('models.githubMirror') }}
          </span>
          <input
            v-model="githubMirrorPrefix"
            type="text"
            placeholder="https://ghfast.top/"
            class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          />
        </label>

        <div class="col-span-12 sm:col-span-4 min-w-0">
          <div class="h-5 flex items-center justify-between mb-1.5 gap-2">
            <label for="hf-mirror-input" class="text-xs font-medium text-ink-secondary truncate">
              {{ t('models.hfMirror') }}
            </label>
            <button
              type="button"
              data-testid="hf-mirror-quick-btn"
              class="text-xs font-medium text-accent-text hover:underline shrink-0 rounded-[6px] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="hfMirrorBase = 'https://hf-mirror.com'"
            >
              {{ t('models.hfMirrorQuick') }}
            </button>
          </div>
          <input
            id="hf-mirror-input"
            v-model="hfMirrorBase"
            type="text"
            placeholder="https://hf-mirror.com"
            class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          />
        </div>

        <label class="col-span-12 sm:col-span-4 block min-w-0">
          <span class="h-5 flex items-center justify-between mb-1.5 text-xs font-medium text-ink-secondary">
            {{ t('models.proxyUrl') }}
          </span>
          <input
            v-model="proxyUrl"
            type="text"
            placeholder="http://127.0.0.1:7890"
            class="block w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          />
        </label>
      </div>

      <ToastBanner
        data-testid="mirrors-save-notice"
        :message="mirrorsSavedNotice"
        tone="success"
        @close="mirrorsSavedNotice = null"
      />

      <div class="flex justify-end">
        <button
          type="button"
          data-testid="save-mirrors-btn"
          class="btn-accent inline-flex items-center gap-1.5 px-4 py-2 text-xs font-semibold focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          @click="saveMirrorsConfig"
        >
          <Save class="w-3.5 h-3.5" />
          <span>{{ t('models.saveMirrors') }}</span>
        </button>
      </div>
    </section>
  </div>
</template>
