<script setup lang="ts">
import { computed, onBeforeUnmount, reactive, ref, watch } from 'vue';
import { open as openFileDialog } from '@tauri-apps/plugin-dialog';
import {
  AlertCircle,
  CheckCircle2,
  Copy,
  Cpu,
  Download,
  FolderOpen,
  Plus,
  RefreshCw,
  Save,
  Trash2,
} from 'lucide-vue-next';
import { apiClient, CoreClientError, isMockRuntime } from '@/api/client';
import type {
  AsrMode,
  AsrProviderDto,
  AssetKind,
  Currency,
  LlmModelConfig,
  LlmProviderDto,
  LocalAsrBackend,
} from '@/bindings';
import ToastBanner from '@/components/ToastBanner.vue';
import WorkspaceHeader from '@/components/WorkspaceHeader.vue';
import { useI18n } from '@/composables/useI18n';
import { useAppStore } from '@/stores/useAppStore';
import { useConfigStore } from '@/stores/useConfigStore';
import { formatEncoderLabel, formatPercent } from '@/utils/format';
import { extractPathFromError, shellQuotePosix } from '@/utils/shell';
import { cloneData } from '@/utils/workflow';

type ModelsTab = 'llm' | 'cloud_asr' | 'local_asr' | 'engines';

const modelTabs: Array<{ id: ModelsTab; testId: string; labelKey: string }> = [
  { id: 'llm', testId: 'models-tab-llm', labelKey: 'models.tabs.llm' },
  { id: 'cloud_asr', testId: 'models-tab-cloud-asr', labelKey: 'models.tabs.cloudAsr' },
  { id: 'local_asr', testId: 'models-tab-local-asr', labelKey: 'models.tabs.localAsr' },
  { id: 'engines', testId: 'models-tab-engines', labelKey: 'models.tabs.engines' },
];

const { t, translateCoreError } = useI18n();
const appStore = useAppStore();
const configStore = useConfigStore();

const activeTab = ref<ModelsTab>('llm');

// ---------------- LLM Providers ----------------
interface LlmModelForm {
  id: string;
  display_name: string;
  supports_thinking: boolean;
  is_local_free: boolean;
  currency: Currency;
  input_per_million: string;
  cached_input_per_million: string;
  output_per_million: string;
}

const selectedLlmId = ref<string>('openai');
const llmDraft = reactive({
  id: '',
  name: '',
  base_url: '',
  api_key: '',
  has_api_key: false,
  default_model_id: '',
  enabled: true,
  isNew: false,
  models: [] as LlmModelForm[],
});
const llmTesting = ref(false);
const llmTestMsg = ref<string | null>(null);
const llmTestError = ref<string | null>(null);
const llmSaving = ref(false);
const llmSaveNotice = ref<string | null>(null);
let llmTestSeq = 0;

function toModelForm(m: LlmModelConfig): LlmModelForm {
  return {
    id: m.id,
    display_name: m.display_name,
    supports_thinking: m.supports_thinking,
    is_local_free: m.is_local_free,
    currency: m.pricing?.currency ?? 'usd',
    input_per_million: m.pricing ? String(m.pricing.input_per_million) : '0.15',
    cached_input_per_million:
      m.pricing?.cached_input_per_million !== null &&
      m.pricing?.cached_input_per_million !== undefined
        ? String(m.pricing.cached_input_per_million)
        : '',
    output_per_million: m.pricing ? String(m.pricing.output_per_million) : '0.60',
  };
}

function loadLlmDraft(provider: LlmProviderDto): void {
  llmTestSeq++;
  llmTesting.value = false;
  selectedLlmId.value = provider.id;
  llmDraft.id = provider.id;
  llmDraft.name = provider.name;
  llmDraft.base_url = provider.base_url;
  llmDraft.api_key = '';
  llmDraft.has_api_key = provider.has_api_key;
  llmDraft.default_model_id = provider.default_model_id ?? provider.models[0]?.id ?? '';
  llmDraft.enabled = provider.enabled;
  llmDraft.isNew = false;
  llmDraft.models = provider.models.map(toModelForm);
  llmTestMsg.value = null;
  llmTestError.value = null;
  llmSaveNotice.value = null;
}

function startNewLlmProvider(): void {
  llmTestSeq++;
  llmTesting.value = false;
  const id = `llm-${Date.now()}`;
  selectedLlmId.value = id;
  llmDraft.id = id;
  llmDraft.name = '';
  llmDraft.base_url = 'https://api.openai.com/v1';
  llmDraft.api_key = '';
  llmDraft.has_api_key = false;
  llmDraft.default_model_id = 'gpt-4o-mini';
  llmDraft.enabled = true;
  llmDraft.isNew = true;
  llmDraft.models = [
    {
      id: 'gpt-4o-mini',
      display_name: 'GPT-4o Mini',
      supports_thinking: false,
      is_local_free: false,
      currency: 'usd',
      input_per_million: '0.15',
      cached_input_per_million: '0.075',
      output_per_million: '0.60',
    },
  ];
  llmTestMsg.value = null;
  llmTestError.value = null;
  llmSaveNotice.value = null;
}

function addLlmModelRow(): void {
  llmDraft.models.push({
    id: `model-${llmDraft.models.length + 1}`,
    display_name: `Model ${llmDraft.models.length + 1}`,
    supports_thinking: false,
    is_local_free: false,
    currency: 'usd',
    input_per_million: '0.50',
    cached_input_per_million: '',
    output_per_million: '1.50',
  });
}

function removeLlmModelRow(idx: number): void {
  llmDraft.models.splice(idx, 1);
}

watch(
  () => configStore.llmProviders,
  (list) => {
    if (!list.length) {
      if (!llmDraft.isNew) {
        llmDraft.id = '';
        llmDraft.name = '';
        llmDraft.base_url = '';
        llmDraft.api_key = '';
        llmDraft.has_api_key = false;
        llmDraft.default_model_id = '';
        llmDraft.models = [];
      }
      return;
    }
    const found = list.find((p) => p.id === selectedLlmId.value) ?? list[0];
    if (!llmDraft.id || (!llmDraft.isNew && list.some((p) => p.id === found.id))) {
      loadLlmDraft(found);
    }
  },
  { immediate: true },
);

async function testLlmConnection(): Promise<void> {
  const seq = ++llmTestSeq;
  llmTesting.value = true;
  llmTestMsg.value = null;
  llmTestError.value = null;
  try {
    const modelId = llmDraft.default_model_id.trim() || llmDraft.models[0]?.id || 'gpt-4o-mini';
    const matchedModel = llmDraft.models.find((m) => m.id === modelId);
    const res = await configStore.testProviderConnection({
      kind: 'llm',
      provider_id: llmDraft.isNew ? null : llmDraft.id,
      base_url: llmDraft.base_url.trim(),
      model: modelId,
      api_key: llmDraft.api_key.trim() ? llmDraft.api_key.trim() : null,
      supports_thinking: matchedModel?.supports_thinking ?? false,
    });
    if (seq !== llmTestSeq) {
      return;
    }
    llmTestMsg.value = `${t('models.testSuccess')} (${res.message})`;
  } catch (err) {
    if (seq !== llmTestSeq) {
      return;
    }
    llmTestError.value =
      err instanceof CoreClientError
        ? translateCoreError(err.payload)
        : translateCoreError({ error_code: 'other', params: { detail: String(err) } });
  } finally {
    if (seq === llmTestSeq) {
      llmTesting.value = false;
    }
  }
}

async function saveLlmProvider(): Promise<void> {
  if (!llmDraft.name.trim() || !llmDraft.base_url.trim() || llmSaving.value) {
    return;
  }
  llmSaving.value = true;
  llmSaveNotice.value = null;
  appStore.clearError();
  try {
    const models: LlmModelConfig[] = llmDraft.models
      .filter((m) => m.id.trim())
      .map((m) => {
        const input = Number.parseFloat(m.input_per_million);
        const output = Number.parseFloat(m.output_per_million);
        const cached = m.cached_input_per_million.trim()
          ? Number.parseFloat(m.cached_input_per_million)
          : null;
        return {
          id: m.id.trim(),
          display_name: m.display_name.trim() || m.id.trim(),
          supports_thinking: m.supports_thinking,
          is_local_free: m.is_local_free,
          pricing:
            m.is_local_free || !Number.isFinite(input) || !Number.isFinite(output)
              ? null
              : {
                  input_per_million: input,
                  cached_input_per_million:
                    cached !== null && Number.isFinite(cached) ? cached : null,
                  output_per_million: output,
                  currency: m.currency,
                },
        };
      });

    const savedId = llmDraft.id.trim();
    await configStore.saveProvider({
      provider: {
        kind: 'llm',
        id: savedId,
        name: llmDraft.name.trim(),
        base_url: llmDraft.base_url.trim(),
        models,
        default_model_id: llmDraft.default_model_id.trim() || models[0]?.id || null,
        enabled: llmDraft.enabled,
      },
      api_key: llmDraft.api_key.trim() ? llmDraft.api_key.trim() : null,
    });
    const persisted = configStore.llmProviders.find((p) => p.id === savedId);
    if (persisted) {
      loadLlmDraft(persisted);
    } else {
      llmDraft.isNew = false;
      llmDraft.api_key = '';
    }
    llmSaveNotice.value = t('models.providerSaved');
  } catch (err) {
    appStore.setError(err);
  } finally {
    llmSaving.value = false;
  }
}

async function setGlobalDefaultLlm(): Promise<void> {
  try {
    await configStore.saveSettings({
      ...cloneData(configStore.settings),
      default_llm_provider_id: llmDraft.id.trim() || null,
      default_llm_model_id: llmDraft.default_model_id.trim() || null,
    });
    llmSaveNotice.value = t('models.providerSaved');
  } catch (err) {
    appStore.setError(err);
  }
}

// ---------------- Cloud ASR ----------------
const selectedAsrId = ref<string>('groq-whisper');
const asrDraft = reactive({
  id: '',
  name: '',
  base_url: '',
  model: '',
  api_key: '',
  has_api_key: false,
  max_file_size_mb: 25,
  price_per_minute: '',
  currency: 'usd' as Currency,
  enabled: true,
  isNew: false,
});
const testingAsr = ref(false);
const savingAsr = ref(false);
const lastAsrTestFailed = ref(false);
const asrTestError = ref<string | null>(null);
const asrTestSuccess = ref<string | null>(null);
const asrSaveNotice = ref<string | null>(null);
let asrTestSeq = 0;

function loadAsrDraft(provider: AsrProviderDto): void {
  asrTestSeq++;
  testingAsr.value = false;
  selectedAsrId.value = provider.id;
  asrDraft.id = provider.id;
  asrDraft.name = provider.name;
  asrDraft.base_url = provider.base_url;
  asrDraft.model = provider.model;
  asrDraft.api_key = '';
  asrDraft.has_api_key = provider.has_api_key;
  asrDraft.max_file_size_mb = Math.max(1, Math.round(provider.max_file_size_bytes / (1024 * 1024)));
  asrDraft.price_per_minute =
    provider.price_per_minute !== null ? String(provider.price_per_minute) : '';
  asrDraft.currency = provider.currency;
  asrDraft.enabled = provider.enabled;
  asrDraft.isNew = false;
  lastAsrTestFailed.value = false;
  asrTestError.value = null;
  asrTestSuccess.value = null;
  asrSaveNotice.value = null;
}

function startNewAsrProvider(): void {
  asrTestSeq++;
  testingAsr.value = false;
  const id = `asr-${Date.now()}`;
  selectedAsrId.value = id;
  asrDraft.id = id;
  asrDraft.name = '';
  asrDraft.base_url = 'https://api.openai.com/v1';
  asrDraft.model = 'whisper-1';
  asrDraft.api_key = '';
  asrDraft.has_api_key = false;
  asrDraft.max_file_size_mb = 25;
  asrDraft.price_per_minute = '0.006';
  asrDraft.currency = 'usd';
  asrDraft.enabled = true;
  asrDraft.isNew = true;
  lastAsrTestFailed.value = false;
  asrTestError.value = null;
  asrTestSuccess.value = null;
  asrSaveNotice.value = null;
}

watch(
  () => configStore.asrProviders,
  (list) => {
    if (!list.length) {
      if (!asrDraft.isNew) {
        asrDraft.id = '';
        asrDraft.name = '';
        asrDraft.base_url = '';
        asrDraft.model = '';
        asrDraft.api_key = '';
        asrDraft.has_api_key = false;
      }
      return;
    }
    const found = list.find((p) => p.id === selectedAsrId.value) ?? list[0];
    if (!asrDraft.id || (!asrDraft.isNew && list.some((p) => p.id === found.id))) {
      loadAsrDraft(found);
    }
  },
  { immediate: true },
);

watch(
  [() => asrDraft.base_url, () => asrDraft.model],
  () => {
    asrTestSeq++;
    testingAsr.value = false;
    if (lastAsrTestFailed.value) {
      lastAsrTestFailed.value = false;
      asrTestError.value = null;
    }
    asrTestSuccess.value = null;
  },
);

async function testAsrConnection(): Promise<void> {
  const seq = ++asrTestSeq;
  testingAsr.value = true;
  asrTestError.value = null;
  asrTestSuccess.value = null;
  lastAsrTestFailed.value = false;
  try {
    const res = await configStore.testProviderConnection({
      kind: 'asr',
      provider_id: asrDraft.isNew ? null : asrDraft.id,
      base_url: asrDraft.base_url.trim(),
      model: asrDraft.model.trim(),
      api_key: asrDraft.api_key.trim() ? asrDraft.api_key.trim() : null,
      supports_thinking: null,
    });
    if (seq !== asrTestSeq) {
      return;
    }
    lastAsrTestFailed.value = false;
    asrTestSuccess.value = `${t('models.testSuccess')} (${res.timestamp_granularity ?? 'segment'})`;
  } catch (err) {
    if (seq !== asrTestSeq) {
      return;
    }
    lastAsrTestFailed.value = true;
    asrTestError.value =
      err instanceof CoreClientError
        ? translateCoreError(err.payload)
        : translateCoreError({ error_code: 'other', params: { detail: String(err) } });
  } finally {
    if (seq === asrTestSeq) {
      testingAsr.value = false;
    }
  }
}

const canSaveAsr = computed(
  () =>
    !lastAsrTestFailed.value &&
    !testingAsr.value &&
    !savingAsr.value &&
    asrDraft.name.trim().length > 0 &&
    asrDraft.base_url.trim().length > 0 &&
    asrDraft.model.trim().length > 0,
);

async function saveAsrProvider(): Promise<void> {
  if (lastAsrTestFailed.value || !canSaveAsr.value) {
    return;
  }
  savingAsr.value = true;
  asrSaveNotice.value = null;
  appStore.clearError();
  try {
    const parsedPrice = asrDraft.price_per_minute.trim()
      ? Number.parseFloat(asrDraft.price_per_minute)
      : null;
    const savedId = asrDraft.id.trim();
    await configStore.saveProvider({
      provider: {
        kind: 'asr',
        id: savedId,
        name: asrDraft.name.trim(),
        base_url: asrDraft.base_url.trim(),
        model: asrDraft.model.trim(),
        max_file_size_bytes: Math.max(1, asrDraft.max_file_size_mb) * 1024 * 1024,
        price_per_minute: parsedPrice !== null && Number.isFinite(parsedPrice) ? parsedPrice : null,
        currency: asrDraft.currency,
        enabled: asrDraft.enabled,
      },
      api_key: asrDraft.api_key.trim() ? asrDraft.api_key.trim() : null,
    });
    const persisted = configStore.asrProviders.find((p) => p.id === savedId);
    if (persisted) {
      loadAsrDraft(persisted);
    } else {
      asrDraft.isNew = false;
      asrDraft.api_key = '';
    }
    asrSaveNotice.value = t('models.providerSaved');
  } catch (err) {
    appStore.setError(err);
  } finally {
    savingAsr.value = false;
  }
}

async function setActiveCloudAsr(id: string): Promise<void> {
  if (!id.trim()) {
    return;
  }
  try {
    await configStore.saveSettings({
      ...cloneData(configStore.settings),
      active_asr_mode: 'cloud',
      active_cloud_asr_id: id,
    });
  } catch (err) {
    appStore.setError(err);
  }
}

// ---------------- Local Whisper & Engines / Mirrors ----------------
const activeAsrMode = ref<AsrMode>(configStore.settings.active_asr_mode);
const localModelName = ref<string>(configStore.settings.local_asr.model_name);
const localBackend = ref<LocalAsrBackend>(configStore.settings.local_asr.backend);
const localThreads = ref<number>(configStore.settings.local_asr.threads);
const githubMirrorPrefix = ref<string>(configStore.settings.github_mirror_prefix ?? '');
const hfMirrorBase = ref<string>(configStore.settings.hf_mirror_base ?? '');
const proxyUrl = ref<string>(configStore.settings.proxy_url ?? '');
const localSavedNotice = ref<string | null>(null);
const mirrorsSavedNotice = ref<string | null>(null);

const WHISPER_MODEL_FILES: Record<string, string> = {
  tiny: 'ggml-tiny-q5_1.bin',
  base: 'ggml-base-q5_1.bin',
  small: 'ggml-small-q5_1.bin',
  medium: 'ggml-medium-q5_0.bin',
  'large-v3': 'ggml-large-v3-q5_0.bin',
  'large-v3-turbo': 'ggml-large-v3-turbo-q8_0.bin',
};

const WHISPER_MODEL_OPTIONS: Array<{ value: string; label: string }> = [
  { value: 'tiny', label: 'tiny (q5_1)' },
  { value: 'base', label: 'base (q5_1)' },
  { value: 'small', label: 'small (q5_1)' },
  { value: 'medium', label: 'medium (q5_0)' },
  { value: 'large-v3', label: 'large-v3 (q5_0)' },
  { value: 'large-v3-turbo', label: 'large-v3-turbo (q8_0)' },
];

// Keep an imported/custom model name selectable instead of rendering an empty dropdown.
const localModelOptions = computed(() => {
  const options = [...WHISPER_MODEL_OPTIONS];
  const current = localModelName.value;
  if (current && !options.some((o) => o.value === current)) {
    options.push({ value: current, label: current });
  }
  return options;
});

function whisperModelFileName(modelName: string): string {
  return WHISPER_MODEL_FILES[modelName] ?? `ggml-${modelName}.bin`;
}

const SHA256_RE = /^[0-9a-fA-F]{64}$/;

const localAssetKind = ref<string>('ffmpeg');
const localAssetPath = ref<string>('');
const expectedSha256 = ref<string>('');
const sha256Error = ref<string | null>(null);
const sha256Expanded = ref(false);
const downloading = ref(false);
const assetNotice = ref<string | null>(null);
const activeDownloadId = ref<string | null>(null);

/** Raise the one-click permission fix only on macOS/Linux permission or quarantine failures. */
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

watch(
  () => configStore.settings,
  (s) => {
    activeAsrMode.value = s.active_asr_mode;
    localModelName.value = s.local_asr.model_name;
    localBackend.value = s.local_asr.backend;
    localThreads.value = s.local_asr.threads;
    githubMirrorPrefix.value = s.github_mirror_prefix ?? '';
    hfMirrorBase.value = s.hf_mirror_base ?? '';
    proxyUrl.value = s.proxy_url ?? '';
  },
  { deep: true, immediate: true },
);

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
    // The backend reconciles the chosen model name with files already on disk,
    // so reload settings + status to show the resolved binary/model paths.
    await Promise.all([configStore.loadSettings(), configStore.refreshEngineStatus()]);
    localSavedNotice.value = t('models.localWhisperSaved');
  } catch (err) {
    appStore.setError(err);
  }
}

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

// Only complain about what is actually missing — the model is often already configured.
const localWhisperMissingHint = computed(() => {
  if (whisperBinaryAvailable.value && !whisperModelAvailable.value) {
    return t('models.modelMissingHint');
  }
  if (!whisperBinaryAvailable.value && whisperModelAvailable.value) {
    return t('models.binaryMissingHint');
  }
  return t('models.whisperMissingHint');
});

/** Registers a local whisper-cli binary or `ggml-*.bin` model from the file picker. */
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

const activeDownloadProgress = computed(() => {
  if (!activeDownloadId.value) {
    return null;
  }
  return appStore.downloadJobs[activeDownloadId.value] ?? null;
});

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
</script>

<template>
  <div>
    <WorkspaceHeader :title="t('models.title')" :subtitle="t('models.subtitle')" />

    <div class="max-w-5xl mx-auto p-6 space-y-5">
      <!-- Tabs -->
      <div
        role="tablist"
        :aria-label="t('models.title')"
        class="inline-flex flex-wrap gap-1 p-1 rounded-[12px] bg-surface-muted border border-hairline"
      >
        <button
          v-for="tab in modelTabs"
          :key="tab.id"
          type="button"
          role="tab"
          :data-testid="tab.testId"
          :aria-selected="activeTab === tab.id"
          class="px-3.5 py-1.5 rounded-[9px] text-[13px] transition-[background-color,color,box-shadow] duration-fast ease-out-expo focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
          :class="
            activeTab === tab.id
              ? 'bg-surface text-ink shadow-tab font-semibold'
              : 'text-ink-secondary hover:text-ink font-medium'
          "
          @click="activeTab = tab.id"
        >
          {{ t(tab.labelKey) }}
        </button>
      </div>

      <!-- Tab 1: LLM Providers -->
      <div v-if="activeTab === 'llm'" class="grid grid-cols-1 lg:grid-cols-12 gap-5">
        <div class="lg:col-span-4 space-y-2">
          <button
            type="button"
            data-testid="add-llm-provider-btn"
            class="w-full inline-flex items-center justify-center gap-1.5 px-3 py-2 rounded-[10px] border border-dashed border-hairline-strong text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="startNewLlmProvider"
          >
            <Plus class="w-3.5 h-3.5" />
            <span>{{ t('models.addProvider') }}</span>
          </button>

          <button
            v-for="p in configStore.llmProviders"
            :key="p.id"
            type="button"
            class="w-full rounded-[12px] border p-3.5 text-left space-y-1 transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            :class="
              llmDraft.id === p.id && !llmDraft.isNew
                ? 'bg-active-bg text-active-fg border-accent/30'
                : 'bg-surface border-hairline text-ink hover:bg-hover-bg shadow-clarity'
            "
            @click="loadLlmDraft(p)"
          >
            <div class="flex items-center justify-between gap-2">
              <span class="text-sm font-semibold truncate">{{ p.name }}</span>
              <span
                v-if="configStore.settings.default_llm_provider_id === p.id"
                class="text-xs px-2 py-0.5 rounded-full bg-surface text-ink border border-hairline shrink-0"
              >
                {{ t('models.activeDefaultBadge') }}
              </span>
            </div>
            <div
              class="text-xs truncate"
              :class="llmDraft.id === p.id && !llmDraft.isNew ? 'opacity-90' : 'text-ink-secondary'"
            >
              {{ p.base_url }}
            </div>
          </button>
        </div>

        <div class="lg:col-span-8 clarity-card p-5 space-y-4">
          <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <label class="block space-y-1">
              <span class="text-xs font-medium text-ink-secondary">{{ t('models.providerName') }}</span>
              <input
                v-model="llmDraft.name"
                data-testid="llm-provider-name"
                type="text"
                class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              />
            </label>

            <label class="block space-y-1">
              <span class="text-xs font-medium text-ink-secondary">{{ t('models.baseUrl') }}</span>
              <input
                v-model="llmDraft.base_url"
                data-testid="llm-provider-base-url"
                type="text"
                class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              />
            </label>

            <label class="block space-y-1">
              <span class="text-xs font-medium text-ink-secondary">{{ t('models.apiKey') }}</span>
              <input
                v-model="llmDraft.api_key"
                data-testid="llm-provider-api-key"
                type="password"
                :placeholder="llmDraft.has_api_key ? t('models.apiKeySavedHint') : ''"
                class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              />
            </label>

            <label class="block space-y-1">
              <span class="text-xs font-medium text-ink-secondary">{{ t('models.defaultModel') }}</span>
              <select
                v-model="llmDraft.default_model_id"
                class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              >
                <option v-for="m in llmDraft.models" :key="m.id" :value="m.id">
                  {{ m.display_name || m.id }}
                </option>
              </select>
            </label>
          </div>

          <div class="space-y-2.5 pt-2 border-t border-border-soft">
            <div class="flex items-center justify-between">
              <span class="text-xs font-semibold text-ink">{{ t('models.tabs.llm') }}</span>
              <button
                type="button"
                class="inline-flex items-center gap-1 text-xs font-medium text-accent-text hover:underline rounded-[6px] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click="addLlmModelRow"
              >
                <Plus class="w-3.5 h-3.5" />
                <span>{{ t('models.addModel') }}</span>
              </button>
            </div>

            <div
              v-for="(m, idx) in llmDraft.models"
              :key="idx"
              class="rounded-[10px] border border-border-soft bg-surface-muted/40 p-3 space-y-3"
            >
              <div class="grid grid-cols-1 sm:grid-cols-12 gap-2.5 items-end">
                <label class="block space-y-1 sm:col-span-4">
                  <span class="text-xs text-ink-muted">{{ t('models.modelId') }}</span>
                  <input
                    v-model="m.id"
                    type="text"
                    class="w-full rounded-[10px] border border-hairline bg-input-bg px-2.5 py-1.5 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  />
                </label>

                <label class="block space-y-1 sm:col-span-4">
                  <span class="text-xs text-ink-muted">{{ t('models.modelDisplayName') }}</span>
                  <input
                    v-model="m.display_name"
                    type="text"
                    class="w-full rounded-[10px] border border-hairline bg-input-bg px-2.5 py-1.5 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  />
                </label>

                <div class="sm:col-span-4 flex items-center justify-between gap-2 pb-1">
                  <div class="flex flex-wrap items-center gap-x-3 gap-y-1">
                    <label class="inline-flex items-center gap-1.5 text-xs text-ink cursor-pointer">
                      <input
                        v-model="m.supports_thinking"
                        type="checkbox"
                        class="h-6 w-6 shrink-0 rounded accent-[var(--accent)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                      />
                      <span>{{ t('models.supportsThinking') }}</span>
                    </label>
                    <label class="inline-flex items-center gap-1.5 text-xs text-ink cursor-pointer">
                      <input
                        v-model="m.is_local_free"
                        type="checkbox"
                        class="h-6 w-6 shrink-0 rounded accent-[var(--accent)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                      />
                      <span>{{ t('models.isLocalFree') }}</span>
                    </label>
                  </div>
                  <button
                    type="button"
                    :aria-label="t('models.removeModel')"
                    class="p-1.5 rounded-[8px] text-rose-600 dark:text-rose-400 hover:bg-rose-500/10 shrink-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                    @click="removeLlmModelRow(idx)"
                  >
                    <Trash2 class="w-3.5 h-3.5" />
                  </button>
                </div>
              </div>

              <div v-if="!m.is_local_free" class="grid grid-cols-2 sm:grid-cols-4 gap-3">
                <label class="block space-y-1">
                  <span class="text-xs text-ink-muted">{{ t('models.currency') }}</span>
                  <select
                    v-model="m.currency"
                    class="w-full rounded-[8px] border border-hairline bg-input-bg px-2.5 py-1.5 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  >
                    <option value="usd">USD</option>
                    <option value="cny">CNY</option>
                  </select>
                </label>

                <label class="block space-y-1">
                  <span class="text-xs text-ink-muted">{{ t('models.inputPrice') }}</span>
                  <input
                    v-model="m.input_per_million"
                    type="text"
                    class="w-full rounded-[8px] border border-hairline bg-input-bg px-2.5 py-1.5 text-xs tabular-nums text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  />
                </label>

                <label class="block space-y-1">
                  <span class="text-xs text-ink-muted">{{ t('models.cachedInputPrice') }}</span>
                  <input
                    v-model="m.cached_input_per_million"
                    type="text"
                    class="w-full rounded-[8px] border border-hairline bg-input-bg px-2.5 py-1.5 text-xs tabular-nums text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  />
                </label>

                <label class="block space-y-1">
                  <span class="text-xs text-ink-muted">{{ t('models.outputPrice') }}</span>
                  <input
                    v-model="m.output_per_million"
                    type="text"
                    class="w-full rounded-[8px] border border-hairline bg-input-bg px-2.5 py-1.5 text-xs tabular-nums text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  />
                </label>
              </div>
            </div>
          </div>

          <div
            v-if="llmTestMsg"
            class="px-3 py-2 rounded-[10px] bg-emerald-500/15 text-xs text-emerald-700 dark:text-emerald-300"
          >
            {{ llmTestMsg }}
          </div>
          <div
            v-if="llmTestError"
            class="px-3 py-2 rounded-[10px] bg-rose-500/15 text-xs text-rose-700 dark:text-rose-300"
          >
            {{ llmTestError }}
          </div>
          <ToastBanner
            data-testid="llm-save-notice"
            :message="llmSaveNotice"
            tone="success"
            @close="llmSaveNotice = null"
          />

          <div class="flex flex-wrap items-center justify-between gap-2 pt-2">
            <button
              v-if="!llmDraft.isNew && llmDraft.id"
              type="button"
              data-testid="set-default-llm-btn"
              class="px-3 py-2 rounded-[10px] border border-hairline text-xs font-medium text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="setGlobalDefaultLlm"
            >
              {{ t('models.useAsDefault') }}
            </button>

            <div class="flex items-center gap-2 ml-auto">
              <button
                type="button"
                data-testid="test-llm-btn"
                :disabled="llmTesting"
                class="px-3.5 py-2 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click="testLlmConnection"
              >
                {{ llmTesting ? t('models.testing') : t('models.testConnection') }}
              </button>

              <button
                type="button"
                data-testid="save-llm-btn"
                :disabled="llmSaving"
                class="btn-accent inline-flex items-center gap-1.5 px-4 py-2 text-xs font-semibold focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click="saveLlmProvider"
              >
                <Save class="w-3.5 h-3.5" />
                <span>{{ t('models.saveProvider') }}</span>
              </button>
            </div>
          </div>
        </div>
      </div>

      <!-- Tab 2: Cloud ASR -->
      <div v-else-if="activeTab === 'cloud_asr'" class="grid grid-cols-1 lg:grid-cols-12 gap-5">
        <div class="lg:col-span-4 space-y-2">
          <button
            type="button"
            data-testid="add-asr-provider-btn"
            class="w-full inline-flex items-center justify-center gap-1.5 px-3 py-2 rounded-[10px] border border-dashed border-hairline-strong text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            @click="startNewAsrProvider"
          >
            <Plus class="w-3.5 h-3.5" />
            <span>{{ t('models.addProvider') }}</span>
          </button>

          <button
            v-for="p in configStore.asrProviders"
            :key="p.id"
            type="button"
            class="w-full rounded-[12px] border p-3.5 text-left space-y-1 transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            :class="
              asrDraft.id === p.id && !asrDraft.isNew
                ? 'bg-active-bg text-active-fg border-accent/30'
                : 'bg-surface border-hairline text-ink hover:bg-hover-bg shadow-clarity'
            "
            @click="loadAsrDraft(p)"
          >
            <div class="flex items-center justify-between gap-2">
              <span class="text-sm font-semibold truncate">{{ p.name }}</span>
              <span
                v-if="configStore.settings.active_cloud_asr_id === p.id"
                class="text-xs px-2 py-0.5 rounded-full bg-surface text-ink border border-hairline shrink-0"
              >
                {{ t('models.activeCloudAsr') }}
              </span>
            </div>
            <div
              class="text-xs truncate"
              :class="asrDraft.id === p.id && !asrDraft.isNew ? 'opacity-90' : 'text-ink-secondary'"
            >
              {{ p.model }}
            </div>
          </button>
        </div>

        <div
          v-if="configStore.asrProviders.length === 0 && !asrDraft.isNew"
          data-testid="empty-asr-providers"
          class="lg:col-span-8 clarity-card p-8 flex flex-col items-center justify-center text-center space-y-2"
        >
          <p class="text-sm text-ink-secondary">
            {{ t('models.emptyAsrProviders') }}
          </p>
        </div>

        <div v-else class="lg:col-span-8 clarity-card p-5 space-y-4">
          <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <label class="block space-y-1">
              <span class="text-xs font-medium text-ink-secondary">{{ t('models.providerName') }}</span>
              <input
                v-model="asrDraft.name"
                data-testid="asr-provider-name"
                type="text"
                class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              />
            </label>

            <label class="block space-y-1">
              <span class="text-xs font-medium text-ink-secondary">{{ t('models.baseUrl') }}</span>
              <input
                v-model="asrDraft.base_url"
                data-testid="asr-provider-base-url"
                type="text"
                class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              />
            </label>

            <label class="block space-y-1">
              <span class="text-xs font-medium text-ink-secondary">{{ t('models.modelId') }}</span>
              <input
                v-model="asrDraft.model"
                data-testid="asr-provider-model"
                type="text"
                class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              />
            </label>

            <label class="block space-y-1">
              <span class="text-xs font-medium text-ink-secondary">{{ t('models.apiKey') }}</span>
              <input
                v-model="asrDraft.api_key"
                data-testid="asr-provider-api-key"
                type="password"
                :placeholder="asrDraft.has_api_key ? t('models.apiKeySavedHint') : ''"
                class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              />
            </label>

            <label class="block space-y-1">
              <span class="text-xs font-medium text-ink-secondary">{{ t('models.maxFileSizeMb') }}</span>
              <input
                v-model.number="asrDraft.max_file_size_mb"
                data-testid="asr-max-file-mb"
                type="number"
                min="1"
                class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm tabular-nums text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              />
            </label>

            <div class="grid grid-cols-2 gap-2">
              <label class="block space-y-1">
                <span class="text-xs font-medium text-ink-secondary">{{ t('models.pricePerMinute') }}</span>
                <input
                  v-model="asrDraft.price_per_minute"
                  data-testid="asr-price-per-minute"
                  type="text"
                  class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm tabular-nums text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                />
              </label>

              <label class="block space-y-1">
                <span class="text-xs font-medium text-ink-secondary">{{ t('models.currency') }}</span>
                <select
                  v-model="asrDraft.currency"
                  data-testid="asr-currency"
                  class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                >
                  <option value="usd">USD</option>
                  <option value="cny">CNY</option>
                </select>
              </label>
            </div>
          </div>

          <div
            v-if="asrTestError"
            data-testid="asr-test-error"
            role="alert"
            class="flex items-start gap-2 px-3.5 py-2.5 rounded-[10px] bg-rose-500/15 border border-rose-500/30 text-xs text-rose-700 dark:text-rose-300"
          >
            <AlertCircle class="w-4 h-4 shrink-0 mt-0.5" />
            <span>{{ asrTestError }}</span>
          </div>

          <div
            v-if="asrTestSuccess"
            data-testid="asr-test-success"
            class="flex items-center gap-2 px-3.5 py-2.5 rounded-[10px] bg-emerald-500/15 text-xs text-emerald-700 dark:text-emerald-300"
          >
            <CheckCircle2 class="w-4 h-4 shrink-0" />
            <span>{{ asrTestSuccess }}</span>
          </div>

          <ToastBanner
            data-testid="asr-save-notice"
            :message="asrSaveNotice"
            tone="success"
            @close="asrSaveNotice = null"
          />

          <div class="flex flex-wrap items-center justify-between gap-2 pt-2">
            <button
              v-if="!asrDraft.isNew && asrDraft.id"
              type="button"
              data-testid="set-active-asr-btn"
              class="px-3 py-2 rounded-[10px] border border-hairline text-xs font-medium text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="setActiveCloudAsr(asrDraft.id)"
            >
              {{ t('models.setActive') }}
            </button>

            <div class="flex items-center gap-2 ml-auto">
              <button
                type="button"
                data-testid="test-asr-btn"
                :disabled="testingAsr"
                class="px-3.5 py-2 rounded-[10px] border border-hairline bg-surface-muted text-xs font-medium text-ink hover:border-hairline-strong hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click="testAsrConnection"
              >
                {{ testingAsr ? t('models.testing') : t('models.testConnection') }}
              </button>

              <button
                type="button"
                data-testid="save-asr-btn"
                :disabled="!canSaveAsr"
                class="btn-accent inline-flex items-center gap-1.5 px-4 py-2 text-xs font-semibold focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                @click="saveAsrProvider"
              >
                <Save class="w-3.5 h-3.5" />
                <span>{{ t('models.saveProvider') }}</span>
              </button>
            </div>
          </div>
        </div>
      </div>

      <!-- Tab 3: Local Whisper -->
      <div v-else-if="activeTab === 'local_asr'" class="clarity-card p-5 space-y-4">
        <div class="grid grid-cols-1 sm:grid-cols-2 gap-4">
          <label class="block space-y-1.5">
            <span class="text-xs font-medium text-ink-secondary">{{ t('models.asrMode') }}</span>
            <select
              v-model="activeAsrMode"
              data-testid="active-asr-mode-select"
              class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            >
              <option value="local">{{ t('models.asrModes.local') }}</option>
              <option value="cloud">{{ t('models.asrModes.cloud') }}</option>
            </select>
          </label>

          <label class="block space-y-1.5">
            <span class="text-xs font-medium text-ink-secondary">{{ t('models.localModel') }}</span>
            <select
              v-model="localModelName"
              data-testid="local-whisper-model-select"
              class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            >
              <option v-for="opt in localModelOptions" :key="opt.value" :value="opt.value">
                {{ opt.label }}
              </option>
            </select>
          </label>

          <label class="block space-y-1.5">
            <span class="text-xs font-medium text-ink-secondary">{{ t('models.backend') }}</span>
            <select
              v-model="localBackend"
              class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            >
              <option value="auto">{{ t('models.backends.auto') }}</option>
              <option value="cpu_only">{{ t('models.backends.cpu_only') }}</option>
            </select>
          </label>

          <label class="block space-y-1.5">
            <span class="text-xs font-medium text-ink-secondary">{{ t('models.threads') }}</span>
            <input
              v-model.number="localThreads"
              type="number"
              min="1"
              max="64"
              class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-sm tabular-nums text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            />
          </label>
        </div>

        <div class="grid grid-cols-1 sm:grid-cols-2 gap-3 text-xs">
          <div class="p-3 rounded-[10px] bg-surface-muted/60 border border-hairline space-y-1.5">
            <div class="flex items-center justify-between">
              <span class="font-medium text-ink">{{ t('models.whisperStatus') }}</span>
              <span
                data-testid="local-whisper-binary-badge"
                class="px-2 py-0.5 rounded-full font-medium"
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

          <div class="p-3 rounded-[10px] bg-surface-muted/60 border border-hairline space-y-1.5">
            <div class="flex items-center justify-between">
              <span class="font-medium text-ink">{{ t('models.whisperModelStatus') }}</span>
              <span
                data-testid="local-whisper-model-badge"
                class="px-2 py-0.5 rounded-full font-medium"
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
            @click="activeTab = 'engines'"
          >
            {{ t('models.goToEngines') }}
          </button>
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
      </div>

      <!-- Tab 4: Engines & Mirrors -->
      <div v-else class="space-y-4">
        <section class="clarity-card p-5 space-y-3">
          <div class="flex items-center justify-between">
            <h2 class="text-sm font-semibold text-ink flex items-center gap-2">
              <Cpu class="w-4 h-4 text-ink-secondary" />
              <span>{{ t('models.tabs.engines') }}</span>
            </h2>
            <button
              type="button"
              class="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-[10px] border border-hairline text-xs text-ink-secondary hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="configStore.refreshEngineStatus()"
            >
              <RefreshCw class="w-3.5 h-3.5" />
              <span>{{ t('models.refreshStatus') }}</span>
            </button>
          </div>

          <div
            v-if="configStore.engineStatus"
            class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-3 text-xs"
          >
            <div class="p-3 rounded-[10px] bg-surface-muted/60 border border-hairline space-y-1">
              <div class="flex items-center justify-between">
                <span class="font-medium text-ink">{{ t('models.ffmpegStatus') }}</span>
                <span
                  class="px-2 py-0.5 rounded-full font-medium"
                  :class="
                    configStore.engineStatus.ffmpeg_available
                      ? 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300'
                      : 'bg-amber-500/15 text-amber-700 dark:text-amber-300'
                  "
                >
                  {{
                    configStore.engineStatus.ffmpeg_available
                      ? t('models.available')
                      : t('models.missing')
                  }}
                </span>
              </div>
              <div
                class="text-ink-muted truncate"
                :title="configStore.engineStatus.ffmpeg_path ?? ''"
              >
                {{ configStore.engineStatus.ffmpeg_path || '—' }}
              </div>
            </div>

            <div class="p-3 rounded-[10px] bg-surface-muted/60 border border-hairline space-y-1">
              <div class="flex items-center justify-between">
                <span class="font-medium text-ink">{{ t('models.ffprobeStatus') }}</span>
                <span
                  class="px-2 py-0.5 rounded-full font-medium"
                  :class="
                    configStore.engineStatus.ffprobe_available
                      ? 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300'
                      : 'bg-amber-500/15 text-amber-700 dark:text-amber-300'
                  "
                >
                  {{
                    configStore.engineStatus.ffprobe_available
                      ? t('models.available')
                      : t('models.missing')
                  }}
                </span>
              </div>
              <div
                class="text-ink-muted truncate"
                :title="configStore.engineStatus.ffprobe_path ?? ''"
              >
                {{ configStore.engineStatus.ffprobe_path || '—' }}
              </div>
            </div>

            <div class="p-3 rounded-[10px] bg-surface-muted/60 border border-hairline space-y-1">
              <div class="flex items-center justify-between">
                <span class="font-medium text-ink">{{ t('models.whisperStatus') }}</span>
                <span
                  class="px-2 py-0.5 rounded-full font-medium"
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
            </div>

            <div class="p-3 rounded-[10px] bg-surface-muted/60 border border-hairline space-y-1">
              <div class="flex items-center justify-between">
                <span class="font-medium text-ink">{{ t('models.whisperModelStatus') }}</span>
                <span
                  class="px-2 py-0.5 rounded-full font-medium"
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
            </div>
          </div>

          <div v-if="configStore.engineStatus" class="pt-1 flex flex-wrap items-center gap-2 text-xs">
            <span class="text-ink-secondary font-medium">{{ t('models.hardwareEncoders') }}:</span>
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
          </div>

          <div class="space-y-3 pt-2 border-t border-border-soft">
            <details
              class="rounded-[10px] border border-border-soft bg-surface-muted/40 px-3 py-2"
              :open="sha256Expanded"
              @toggle="sha256Expanded = ($event.target as HTMLDetailsElement).open"
            >
              <summary
                data-testid="advanced-sha256-toggle"
                class="cursor-pointer select-none text-xs font-medium text-ink-secondary hover:text-ink rounded-[6px] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              >
                {{ t('models.advancedSha256') }}
              </summary>
              <div class="pt-2.5">
                <label class="block space-y-1">
                  <span class="text-xs font-medium text-ink-secondary">{{ t('models.expectedSha256') }}</span>
                  <input
                    v-model="expectedSha256"
                    data-testid="asset-sha256-input"
                    type="text"
                    :placeholder="t('models.sha256Placeholder')"
                    class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-1.5 text-xs font-mono text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                  />
                </label>
              </div>
            </details>

            <div
              v-if="sha256Error"
              data-testid="sha256-validation-error"
              class="px-3 py-2 rounded-[10px] bg-rose-500/15 text-xs text-rose-700 dark:text-rose-300"
            >
              {{ sha256Error }}
            </div>

            <div class="flex flex-wrap items-center gap-2">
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
          </div>

          <p
            data-testid="engine-archive-guide"
            class="text-xs leading-relaxed text-ink-muted"
          >
            {{ t('models.archiveGuide') }}
          </p>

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
                class="inline-flex items-center gap-1 px-2 py-1 rounded-[8px] border border-hairline bg-surface text-xs font-medium text-ink hover:bg-hover-bg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] shrink-0"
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
        </section>

        <!-- Mirrors & Proxy -->
        <section class="clarity-card p-5 space-y-4">
          <h2 class="text-sm font-semibold text-ink">{{ t('models.mirrorsAndProxy') }}</h2>

          <div class="grid grid-cols-1 sm:grid-cols-3 gap-3">
            <label class="block space-y-1">
              <span class="h-5 flex items-center justify-between text-xs font-medium text-ink-secondary">
                {{ t('models.githubMirror') }}
              </span>
              <input
                v-model="githubMirrorPrefix"
                type="text"
                placeholder="https://ghfast.top/"
                class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              />
            </label>

            <div class="space-y-1">
              <div class="h-5 flex items-center justify-between gap-2">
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
                class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              />
            </div>

            <label class="block space-y-1">
              <span class="h-5 flex items-center justify-between text-xs font-medium text-ink-secondary">
                {{ t('models.proxyUrl') }}
              </span>
              <input
                v-model="proxyUrl"
                type="text"
                placeholder="http://127.0.0.1:7890"
                class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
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
              class="btn-accent inline-flex items-center gap-1.5 px-4 py-2 text-xs font-semibold focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              @click="saveMirrorsConfig"
            >
              <Save class="w-3.5 h-3.5" />
              <span>{{ t('models.saveMirrors') }}</span>
            </button>
          </div>
        </section>

        <!-- Manual local asset import -->
        <section class="clarity-card p-5 space-y-3">
          <h2 class="text-sm font-semibold text-ink">{{ t('models.importLocal') }}</h2>

          <div class="flex flex-wrap items-end gap-3">
            <label class="block space-y-1 w-44">
              <span class="text-xs font-medium text-ink-secondary">{{ t('models.localAssetKind') }}</span>
              <select
                v-model="localAssetKind"
                class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
              >
                <option value="ffmpeg">ffmpeg</option>
                <option value="ffprobe">ffprobe</option>
                <option value="whisper_cli">whisper-cli</option>
                <option value="whisper_cpu_cli">whisper-cli (CPU)</option>
                <option value="whisper_model">Whisper Model (.bin)</option>
              </select>
            </label>

            <label class="block space-y-1 flex-1 min-w-[200px]">
              <span class="text-xs font-medium text-ink-secondary">{{ t('models.localAssetPath') }}</span>
              <input
                v-model="localAssetPath"
                data-testid="local-asset-path-input"
                type="text"
                class="w-full rounded-[10px] border border-hairline bg-input-bg px-3 py-2 text-xs text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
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
        </section>
      </div>
    </div>
  </div>
</template>
