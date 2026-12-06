import { computed, ref } from 'vue';
import { defineStore } from 'pinia';
import { apiClient, CoreClientError, type UnsubscribeFn } from '@/api/client';
import type {
  AppSettings,
  AsrProviderDto,
  CacheStatsDto,
  DownloadableAssetDto,
  DownloadPhase,
  DownloadProgressEvent,
  EngineStatusDto,
  ImportAssetResultDto,
  LlmProviderDto,
  NetworkRegionDto,
  ProviderTestResult,
  SaveProviderRequest,
  SubtitleStyleTemplate,
  SystemFont,
  TestProviderRequest,
  VerifiedProviderRecord,
  WorkflowPreset,
} from '@/bindings';
import { useI18n } from '@/composables/useI18n';
import { useTheme } from '@/composables/useTheme';
import { useAppStore } from '@/stores/useAppStore';
import {
  computeProviderFingerprint,
  evaluateReadiness,
  providerFingerprintKey,
  type ReadinessSnapshot,
} from '@/utils/readiness';
import { cloneData } from '@/utils/workflow';

/** Per-asset download progress mirrored from `download-progress-event`. */
export interface DownloadState {
  assetId: string;
  phase: DownloadPhase;
  downloadedBytes: number;
  totalBytes: number;
  error: string | null;
}

export function defaultSettingsFallback(): AppSettings {
  return {
    ui_language: 'system',
    default_target_language: 'zh-CN',
    theme_mode: 'system',
    accent_color: '#007AFF',
    default_export_dir: null,
    default_export_format: 'ass',
    default_llm_provider_id: null,
    default_llm_model_id: null,
    active_asr_mode: 'local',
    active_cloud_asr_id: null,
    local_asr: {
      whisper_bin_path: null,
      cpu_whisper_bin_path: null,
      model_path: null,
      model_name: 'small',
      backend: 'auto',
      threads: 4,
    },
    ffmpeg_path: null,
    ffprobe_path: null,
    cloud_concurrency: 3,
    github_mirror_prefix: null,
    hf_mirror_base: null,
    proxy_url: null,
    usd_to_cny_rate: null,
    minimize_to_tray_on_close: true,
    onboarding_completed: false,
    llm_skip_mode: false,
    verified_provider_fingerprints: {},
  };
}

export const useConfigStore = defineStore('config', () => {
  const settings = ref<AppSettings>(defaultSettingsFallback());
  const workflowPresets = ref<WorkflowPreset[]>([]);
  const styleTemplates = ref<SubtitleStyleTemplate[]>([]);
  const llmProviders = ref<LlmProviderDto[]>([]);
  const asrProviders = ref<AsrProviderDto[]>([]);
  const engineStatus = ref<EngineStatusDto | null>(null);
  const systemFonts = ref<SystemFont[]>([]);
  const cacheStats = ref<CacheStatsDto | null>(null);
  const downloadCatalog = ref<DownloadableAssetDto[]>([]);
  const activeDownloads = ref<Record<string, DownloadState>>({});
  const networkRegion = ref<NetworkRegionDto | null>(null);
  const testingProviderIds = ref<Record<string, boolean>>({});
  const providerTestErrors = ref<Record<string, string>>({});
  const loading = ref(false);
  const bootstrapped = ref(false);

  const { applyTheme } = useTheme();
  const { setUiLanguage } = useI18n();

  let settingsSaveChain: Promise<void> = Promise.resolve();
  let settingsSaveSeq = 0;
  let downloadUnsubscribe: UnsubscribeFn | null = null;

  const readiness = computed<ReadinessSnapshot>(() =>
    evaluateReadiness({
      settings: settings.value,
      engineStatus: engineStatus.value,
      providers: {
        llm_providers: llmProviders.value,
        asr_providers: asrProviders.value,
      },
      testingIds: testingProviderIds.value,
      failedErrors: providerTestErrors.value,
    }),
  );

  function syncThemeAndLocale(target: AppSettings): void {
    applyTheme(target.theme_mode, target.accent_color);
    setUiLanguage(target.ui_language);
  }

  async function loadSettings(): Promise<AppSettings> {
    const loaded = await apiClient.getSettings();
    settings.value = loaded;
    syncThemeAndLocale(loaded);
    return loaded;
  }

  async function saveSettings(next: AppSettings): Promise<void> {
    const seq = ++settingsSaveSeq;
    const payload = cloneData(next);
    const op = settingsSaveChain
      .catch(() => undefined)
      .then(async () => {
        await apiClient.saveSettings(payload);
        if (seq === settingsSaveSeq) {
          settings.value = cloneData(payload);
          syncThemeAndLocale(settings.value);
        }
      });
    settingsSaveChain = op;
    return op;
  }

  /** Persists a partial settings patch on top of the current snapshot. */
  async function patchSettings(patch: Partial<AppSettings>): Promise<void> {
    await saveSettings({ ...settings.value, ...patch });
  }

  async function loadWorkflowPresets(): Promise<WorkflowPreset[]> {
    workflowPresets.value = await apiClient.listWorkflowPresets();
    return workflowPresets.value;
  }

  async function saveWorkflowPreset(preset: WorkflowPreset): Promise<void> {
    await apiClient.saveWorkflowPreset(preset);
    await loadWorkflowPresets();
  }

  async function deleteWorkflowPreset(presetId: string): Promise<void> {
    await apiClient.deleteWorkflowPreset(presetId);
    await loadWorkflowPresets();
  }

  async function loadStyleTemplates(): Promise<SubtitleStyleTemplate[]> {
    styleTemplates.value = await apiClient.listStyleTemplates();
    return styleTemplates.value;
  }

  async function saveStyleTemplate(template: SubtitleStyleTemplate): Promise<void> {
    await apiClient.saveStyleTemplate(template);
    await loadStyleTemplates();
  }

  async function loadProviders(): Promise<void> {
    const dto = await apiClient.listProviders();
    llmProviders.value = dto.llm_providers;
    asrProviders.value = dto.asr_providers;
  }

  async function saveProvider(request: SaveProviderRequest): Promise<void> {
    await apiClient.saveProvider(request);
    await loadProviders();
  }

  async function testProviderConnection(
    request: TestProviderRequest,
  ): Promise<ProviderTestResult> {
    return apiClient.testProviderConnection(request);
  }

  async function refreshEngineStatus(): Promise<EngineStatusDto> {
    engineStatus.value = await apiClient.getEngineStatus();
    return engineStatus.value;
  }

  async function loadDownloadCatalog(): Promise<DownloadableAssetDto[]> {
    downloadCatalog.value = await apiClient.listDownloadableAssets();
    return downloadCatalog.value;
  }

  async function loadSystemFonts(): Promise<SystemFont[]> {
    systemFonts.value = await apiClient.listSystemFonts();
    return systemFonts.value;
  }

  async function refreshCacheStats(): Promise<CacheStatsDto> {
    cacheStats.value = await apiClient.getCacheStats();
    return cacheStats.value;
  }

  async function clearCache(taskId: string | null = null): Promise<CacheStatsDto> {
    cacheStats.value = await apiClient.clearCache(taskId);
    return cacheStats.value;
  }

  function handleDownloadProgress(ev: DownloadProgressEvent): void {
    activeDownloads.value = {
      ...activeDownloads.value,
      [ev.asset_id]: {
        assetId: ev.asset_id,
        phase: ev.phase,
        downloadedBytes: ev.downloaded_bytes,
        totalBytes: ev.total_bytes,
        error: ev.error?.error_code ?? null,
      },
    };

    if (ev.phase === 'completed') {
      void Promise.all([refreshEngineStatus(), loadSettings(), loadDownloadCatalog()]).catch(
        () => undefined,
      );
    }
  }

  /** Starts (or resumes) one catalog asset download and tracks its phases. */
  async function startAssetDownload(assetId: string): Promise<void> {
    const entry = downloadCatalog.value.find((item) => item.id === assetId);
    activeDownloads.value = {
      ...activeDownloads.value,
      [assetId]: {
        assetId,
        phase: 'downloading',
        downloadedBytes: entry?.partial_bytes ?? 0,
        totalBytes: entry?.size_bytes ?? 0,
        error: null,
      },
    };
    try {
      await apiClient.downloadAsset({ asset_id: assetId });
    } catch (err) {
      const code = err instanceof CoreClientError ? err.errorCode : 'other';
      const existing = activeDownloads.value[assetId];
      activeDownloads.value = {
        ...activeDownloads.value,
        [assetId]: {
          assetId,
          phase: code === 'cancelled' ? 'paused' : 'failed',
          downloadedBytes: existing?.downloadedBytes ?? 0,
          totalBytes: existing?.totalBytes ?? 0,
          error: code === 'cancelled' ? null : code,
        },
      };
      if (code !== 'cancelled') {
        throw err;
      }
    }
  }

  async function pauseAssetDownload(assetId: string): Promise<void> {
    await apiClient.pauseAssetDownload(assetId);
  }

  async function importLocalAssetWithStatus(
    assetKind: string,
    sourcePath: string,
  ): Promise<ImportAssetResultDto> {
    const result = await apiClient.importLocalAsset(assetKind, sourcePath);
    engineStatus.value = result.engine_status;
    await loadSettings();
    return result;
  }

  /** Runs a connectivity probe with the draft proxy and persists the new fingerprint on success. */
  async function testAndPersistProvider(
    request: TestProviderRequest,
  ): Promise<ProviderTestResult> {
    const kind = request.kind;
    const providerId = request.provider_id?.trim() ?? '';
    const storageKey = providerId ? providerFingerprintKey(kind, providerId) : '';

    if (storageKey) {
      testingProviderIds.value = { ...testingProviderIds.value, [storageKey]: true };
      const clearedErrors = { ...providerTestErrors.value };
      delete clearedErrors[storageKey];
      providerTestErrors.value = clearedErrors;
    }

    try {
      const result = await apiClient.testProviderConnection(request);
      if (storageKey) {
        // The draft proxy that produced this result is adopted immediately: otherwise the saved
        // fingerprint would never match `settings.proxy_url` and the state would stay unverified.
        const draftProxy = request.proxy_url?.trim() ?? '';
        const proxyUrl = request.proxy_url === undefined
          ? settings.value.proxy_url
          : draftProxy
            ? draftProxy
            : null;
        // The persisted provider is authoritative: a probe of an unsaved URL/model draft must not
        // mark the stored config ready. Only the shared proxy is adopted from the request.
        const savedAsr = asrProviders.value.find((p) => p.id === providerId);
        const savedLlm = llmProviders.value.find((p) => p.id === providerId);
        const persistedBaseUrl = (kind === 'asr' ? savedAsr?.base_url : savedLlm?.base_url) ?? '';
        const persistedModel =
          (kind === 'asr'
            ? savedAsr?.model
            : savedLlm
              ? (settings.value.default_llm_model_id ?? savedLlm.default_model_id ?? '')
              : '') ?? '';
        const fingerprint = computeProviderFingerprint({
          kind,
          providerId,
          baseUrl: persistedBaseUrl || request.base_url,
          model: persistedModel || request.model,
          // A key typed in the form is hashed by the backend on save; until then the draft marker
          // keeps the fingerprint distinct so the result cannot be reused after editing.
          apiKeyFingerprint: request.api_key?.trim() ? null : savedKeyFingerprint(kind, providerId),
          draftApiKey: request.api_key ?? '',
          proxyUrl,
        });
        const record: VerifiedProviderRecord = {
          fingerprint,
          verified_at: new Date().toISOString(),
          timestamp_granularity: result.timestamp_granularity ?? null,
        };
        await saveSettings({
          ...settings.value,
          proxy_url: proxyUrl,
          verified_provider_fingerprints: {
            ...settings.value.verified_provider_fingerprints,
            [storageKey]: record,
          },
        });
      }
      return result;
    } catch (err) {
      if (storageKey) {
        providerTestErrors.value = {
          ...providerTestErrors.value,
          [storageKey]: err instanceof CoreClientError ? err.errorCode : 'other',
        };
      }
      throw err;
    } finally {
      if (storageKey) {
        const next = { ...testingProviderIds.value };
        delete next[storageKey];
        testingProviderIds.value = next;
      }
    }
  }

  function savedKeyFingerprint(kind: 'asr' | 'llm', providerId: string): string | null {
    if (kind === 'asr') {
      return asrProviders.value.find((p) => p.id === providerId)?.api_key_fingerprint ?? null;
    }
    return llmProviders.value.find((p) => p.id === providerId)?.api_key_fingerprint ?? null;
  }

  /** Re-probes every configured cloud provider (gate card / summary "re-check all"). */
  async function verifyAllConfiguredCloud(): Promise<void> {
    const probes: Promise<unknown>[] = [];

    if (settings.value.active_asr_mode === 'cloud' && settings.value.active_cloud_asr_id) {
      const provider = asrProviders.value.find(
        (p) => p.id === settings.value.active_cloud_asr_id,
      );
      if (provider?.has_api_key) {
        probes.push(
          testAndPersistProvider({
            kind: 'asr',
            provider_id: provider.id,
            base_url: provider.base_url,
            model: provider.model,
            api_key: null,
            supports_thinking: null,
          }).catch(() => undefined),
        );
      }
    }

    if (!settings.value.llm_skip_mode) {
      const enabled = llmProviders.value.filter((p) => p.enabled && p.has_api_key);
      const chosen =
        enabled.find((p) => p.id === settings.value.default_llm_provider_id) ??
        (enabled.length === 1 ? enabled[0] : null);
      if (chosen) {
        const model =
          settings.value.default_llm_model_id ??
          chosen.default_model_id ??
          (chosen.models.length === 1 ? chosen.models[0].id : '');
        probes.push(
          testAndPersistProvider({
            kind: 'llm',
            provider_id: chosen.id,
            base_url: chosen.base_url,
            model,
            api_key: null,
            supports_thinking: null,
          }).catch(() => undefined),
        );
      }
    }

    await Promise.all(probes);
  }

  /**
   * Applies a detected China mirror preset only when the user never set one by hand.
   */
  async function applyDetectedMirrors(): Promise<void> {
    const region = networkRegion.value;
    if (!region || region.region !== 'cn') {
      return;
    }
    const patch: Partial<AppSettings> = {};
    if (!settings.value.github_mirror_prefix?.trim() && region.suggested_github_mirror) {
      patch.github_mirror_prefix = region.suggested_github_mirror;
    }
    if (!settings.value.hf_mirror_base?.trim() && region.suggested_hf_mirror) {
      patch.hf_mirror_base = region.suggested_hf_mirror;
    }
    if (Object.keys(patch).length > 0) {
      await patchSettings(patch);
    }
  }

  /**
   * Bootstraps settings, engines, providers and the download catalog, then decides whether the
   * first-run wizard is needed (returning users are never interrupted).
   */
  async function bootstrapConfig(): Promise<void> {
    loading.value = true;
    try {
      const [loadedSettings, presetsDto, stylesDto, providersDto, engines, catalog] =
        await Promise.all([
          apiClient.getSettings(),
          apiClient.listWorkflowPresets(),
          apiClient.listStyleTemplates(),
          apiClient.listProviders(),
          apiClient.getEngineStatus(),
          apiClient.listDownloadableAssets(),
        ]);

      settings.value = loadedSettings;
      workflowPresets.value = presetsDto;
      styleTemplates.value = stylesDto;
      llmProviders.value = providersDto.llm_providers;
      asrProviders.value = providersDto.asr_providers;
      engineStatus.value = engines;
      downloadCatalog.value = catalog;
      syncThemeAndLocale(loadedSettings);
      bootstrapped.value = true;

      if (!downloadUnsubscribe) {
        downloadUnsubscribe = await apiClient.onDownloadProgress(handleDownloadProgress);
      }

      void detectRegion();

      const appStore = useAppStore();
      const state = readiness.value;
      if (loadedSettings.onboarding_completed) {
        return;
      }
      // Returning users (already-ready environment or existing history) must never see the wizard.
      if (state.allReady || appStore.history.length > 0) {
        await saveSettings({ ...loadedSettings, onboarding_completed: true });
        return;
      }
      appStore.openOnboardingWizard();
    } finally {
      loading.value = false;
    }
  }

  async function detectRegion(): Promise<void> {
    try {
      networkRegion.value = await apiClient.detectNetworkRegion();
      await applyDetectedMirrors();
    } catch {
      // Silent by design: a failed probe must never surface an error banner on startup.
    }
  }

  function disposeDownloadListener(): void {
    downloadUnsubscribe?.();
    downloadUnsubscribe = null;
  }

  async function loadAll(): Promise<void> {
    loading.value = true;
    try {
      const [loadedSettings, presets, styles, providersDto, engines, cache, catalog] =
        await Promise.all([
          apiClient.getSettings(),
          apiClient.listWorkflowPresets(),
          apiClient.listStyleTemplates(),
          apiClient.listProviders(),
          apiClient.getEngineStatus(),
          apiClient.getCacheStats(),
          apiClient.listDownloadableAssets(),
        ]);

      settings.value = loadedSettings;
      downloadCatalog.value = catalog;
      workflowPresets.value = presets;
      styleTemplates.value = styles;
      llmProviders.value = providersDto.llm_providers;
      asrProviders.value = providersDto.asr_providers;
      engineStatus.value = engines;
      cacheStats.value = cache;
      syncThemeAndLocale(loadedSettings);
    } finally {
      loading.value = false;
    }
  }

  return {
    settings,
    workflowPresets,
    styleTemplates,
    llmProviders,
    asrProviders,
    engineStatus,
    systemFonts,
    cacheStats,
    downloadCatalog,
    activeDownloads,
    networkRegion,
    testingProviderIds,
    providerTestErrors,
    loading,
    bootstrapped,
    readiness,
    loadAll,
    loadSettings,
    saveSettings,
    patchSettings,
    loadWorkflowPresets,
    saveWorkflowPreset,
    deleteWorkflowPreset,
    loadStyleTemplates,
    saveStyleTemplate,
    loadProviders,
    saveProvider,
    testProviderConnection,
    testAndPersistProvider,
    verifyAllConfiguredCloud,
    refreshEngineStatus,
    loadDownloadCatalog,
    startAssetDownload,
    pauseAssetDownload,
    importLocalAssetWithStatus,
    loadSystemFonts,
    refreshCacheStats,
    clearCache,
    bootstrapConfig,
    detectRegion,
    applyDetectedMirrors,
    disposeDownloadListener,
  };
});
