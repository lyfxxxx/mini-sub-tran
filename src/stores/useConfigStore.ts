import { computed, ref } from 'vue';
import { defineStore } from 'pinia';
import { apiClient, CoreClientError, type UnsubscribeFn } from '@/api/client';
import type {
  AppSettings,
  AsrProviderDto,
  CacheStatsDto,
  ConfiguredLocalModel,
  Currency,
  DirCheckDto,
  DownloadableAssetDto,
  DownloadPhase,
  DownloadProgressEvent,
  EngineStatusDto,
  ExchangeRatesSnapshot,
  GgmlHeaderInfo,
  HardwareProfileDto,
  ImportAssetResultDto,
  NetworkConnectivityRequest,
  NetworkConnectivityResultDto,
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
  fallbackModelRef,
  languageRoutes,
  localModels,
  normalizeBaseUrl,
  normalizeProxyUrl,
  parseModelRef,
  providerFingerprintKey,
  type ReadinessSnapshot,
} from '@/utils/readiness';
import { cloneData } from '@/utils/workflow';
import { defaultDisplayCurrencyForLocale, resolveEffectiveRates } from '@/utils/currency';

/** Per-asset download progress mirrored from `download-progress-event`. */
/** Result of a connectivity probe: the raw result plus whether it describes the saved provider. */
export interface ProviderProbeOutcome {
  result: ProviderTestResult;
  /** `false` means the probe covered an unsaved draft and nothing was persisted. */
  persisted: boolean;
}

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
    display_currency: null,
    exchange_rates: null,
    manual_exchange_rates: {},
    use_manual_exchange_rates: false,
    minimize_to_tray_on_close: true,
    onboarding_completed: false,
    llm_skip_mode: false,
    verified_provider_fingerprints: {},
    asr_routing_migrated: true,
    whisper_cli_download_dir: null,
    model_download_dir: null,
    dedicated_probe_model_path: null,
    configured_local_models: [],
    asr_fallback_model_ref: null,
    asr_auto_pre_detect: true,
    asr_language_routes: {},
  };
}

export interface ActiveWhisperModelDownload {
  assetId: string;
  phase: DownloadPhase;
  downloadedBytes: number;
  totalBytes: number;
  percent: number;
  catalogEntry: DownloadableAssetDto | null;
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
  const cancelledDownloadIds = new Set<string>();
  const networkRegion = ref<NetworkRegionDto | null>(null);
  const hardwareProfile = ref<HardwareProfileDto | null>(null);
  const testingProviderIds = ref<Record<string, boolean>>({});
  const providerTestErrors = ref<Record<string, string>>({});
  const exchangeRates = ref<ExchangeRatesSnapshot | null>(null);
  const loadingExchangeRates = ref(false);
  const loading = ref(false);
  const bootstrapped = ref(false);

  const { applyTheme } = useTheme();
  const { setUiLanguage, currentLocale } = useI18n();

  const effectiveDisplayCurrency = computed<Currency>(
    () => settings.value.display_currency ?? defaultDisplayCurrencyForLocale(currentLocale.value),
  );
  const effectiveExchangeRates = computed<ExchangeRatesSnapshot>(() =>
    resolveEffectiveRates(settings.value, exchangeRates.value),
  );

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

  /** Deletes a provider and reloads settings (its fallback/route references are cleaned backend-side). */
  async function deleteProvider(kind: 'llm' | 'asr', providerId: string): Promise<void> {
    await apiClient.deleteProvider(kind, providerId);
    await Promise.all([loadProviders(), loadSettings()]);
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

  async function reprobeMediaEngines(): Promise<EngineStatusDto> {
    engineStatus.value = await apiClient.reprobeMediaEngines();
    return engineStatus.value;
  }

  async function resetMediaEnginePaths(): Promise<EngineStatusDto> {
    await patchSettings({ ffmpeg_path: null, ffprobe_path: null });
    const status = await reprobeMediaEngines();
    await loadDownloadCatalog();
    return status;
  }

  /** Loads (and caches) the CPU/RAM/GPU probe used for model recommendations. */
  async function loadHardwareProfile(): Promise<HardwareProfileDto> {
    if (hardwareProfile.value) {
      return hardwareProfile.value;
    }
    hardwareProfile.value = await apiClient.getHardwareProfile();
    return hardwareProfile.value;
  }

  /** Silently refreshes the remote manifest and returns the updated download catalog. */
  async function refreshRemoteManifest(force = false): Promise<DownloadableAssetDto[]> {
    downloadCatalog.value = await apiClient.refreshRemoteManifest(force);
    return downloadCatalog.value;
  }

  async function validateStorageDir(dirPath: string): Promise<DirCheckDto> {
    return apiClient.validateStorageDir(dirPath);
  }

  async function updateStorageDir(
    target: 'model' | 'cli' | 'probe',
    newDir: string,
    migrateExisting: boolean,
  ): Promise<EngineStatusDto> {
    engineStatus.value = await apiClient.updateStorageDir(target, newDir, migrateExisting);
    await loadSettings();
    return engineStatus.value;
  }

  async function inspectGgmlModel(filePath: string): Promise<GgmlHeaderInfo> {
    return apiClient.inspectGgmlModel(filePath);
  }

  /** Imports a `.bin` into the pool and refreshes settings + engine status. */
  async function importLocalWhisperModel(
    filePath: string,
    displayName: string | null = null,
  ): Promise<ConfiguredLocalModel> {
    const model = await apiClient.importLocalWhisperModel(filePath, displayName);
    await Promise.all([loadSettings(), refreshEngineStatus()]);
    return model;
  }

  async function downloadCustomWhisperUrl(
    url: string,
    displayName: string | null = null,
  ): Promise<ConfiguredLocalModel> {
    const model = await apiClient.downloadCustomWhisperUrl(url, displayName);
    await Promise.all([loadSettings(), refreshEngineStatus()]);
    return model;
  }

  async function deleteConfiguredLocalModel(
    modelId: string,
    deleteSourceFile: boolean,
  ): Promise<EngineStatusDto> {
    engineStatus.value = await apiClient.deleteConfiguredLocalModel(modelId, deleteSourceFile);
    await loadSettings();
    return engineStatus.value;
  }

  async function downloadDedicatedProbe(): Promise<EngineStatusDto> {
    const candidate = downloadCatalog.value
      .filter((item) => item.kind === 'whisper_model' && item.probe_candidate)
      .sort((a, b) => a.size_bytes - b.size_bytes)[0];
    const probeKey = candidate ? `probe:${candidate.id}` : 'probe:default';
    activeDownloads.value = {
      ...activeDownloads.value,
      [probeKey]: {
        assetId: probeKey,
        phase: 'downloading',
        downloadedBytes: 0,
        totalBytes: candidate?.size_bytes ?? 0,
        error: null,
      },
    };
    try {
      engineStatus.value = await apiClient.downloadDedicatedProbe();
      await Promise.all([loadSettings(), loadDownloadCatalog()]);
      const next = { ...activeDownloads.value };
      delete next[probeKey];
      activeDownloads.value = next;
      return engineStatus.value;
    } catch (err) {
      const code = err instanceof CoreClientError ? err.errorCode : 'other';
      const next = { ...activeDownloads.value };
      if (code === 'cancelled') {
        if (next[probeKey]?.phase !== 'paused') {
          delete next[probeKey];
        }
      } else {
        next[probeKey] = {
          assetId: probeKey,
          phase: 'failed',
          downloadedBytes: 0,
          totalBytes: candidate?.size_bytes ?? 0,
          error: code,
        };
      }
      activeDownloads.value = next;
      throw err;
    }
  }

  async function deleteDedicatedProbe(): Promise<EngineStatusDto> {
    engineStatus.value = await apiClient.deleteDedicatedProbe();
    await loadSettings();
    return engineStatus.value;
  }

  async function revealInFileManager(path: string): Promise<void> {
    await apiClient.revealInFileManager(path);
  }

  /** Sets/clears the mandatory fallback model reference. */
  async function setAsrFallbackModelRef(modelRef: string | null): Promise<void> {
    await patchSettings({ asr_fallback_model_ref: modelRef });
  }

  /** Creates/updates one language route (key is already normalized to `zh`/`ja`/…). */
  async function upsertAsrLanguageRoute(
    lang: string,
    patch: Partial<{ model_ref: string; lock_detected_language: boolean; enabled: boolean }>,
  ): Promise<void> {
    const routes = { ...languageRoutes(settings.value) };
    const current = routes[lang] ?? {
      model_ref: '',
      lock_detected_language: true,
      enabled: true,
    };
    routes[lang] = { ...current, ...patch };
    await patchSettings({ asr_language_routes: routes });
  }

  async function removeAsrLanguageRoute(lang: string): Promise<void> {
    const routes = { ...languageRoutes(settings.value) };
    delete routes[lang];
    await patchSettings({ asr_language_routes: routes });
  }

  async function setAsrAutoPreDetect(enabled: boolean): Promise<void> {
    await patchSettings({ asr_auto_pre_detect: enabled });
  }

  /** Clears the stored verification of one provider (used after editing credentials). */
  async function clearProviderVerification(kind: 'asr' | 'llm', providerId: string): Promise<void> {
    const key = providerFingerprintKey(kind, providerId);
    const fingerprints = { ...(settings.value.verified_provider_fingerprints ?? {}) };
    if (!fingerprints[key]) {
      return;
    }
    delete fingerprints[key];
    await patchSettings({ verified_provider_fingerprints: fingerprints });
  }

  async function loadDownloadCatalog(): Promise<DownloadableAssetDto[]> {
    downloadCatalog.value = await apiClient.listDownloadableAssets();
    return downloadCatalog.value;
  }

  async function loadSystemFonts(): Promise<SystemFont[]> {
    systemFonts.value = await apiClient.listSystemFonts();
    return systemFonts.value;
  }

  async function loadExchangeRates(): Promise<ExchangeRatesSnapshot> {
    const snap = await apiClient.getExchangeRates();
    exchangeRates.value = snap;
    return snap;
  }

  async function refreshExchangeRates(): Promise<ExchangeRatesSnapshot> {
    loadingExchangeRates.value = true;
    try {
      const snap = await apiClient.refreshExchangeRates();
      exchangeRates.value = snap;
      return snap;
    } finally {
      loadingExchangeRates.value = false;
    }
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
    if (ev.phase === 'cancelled') {
      const next = { ...activeDownloads.value };
      delete next[ev.asset_id];
      activeDownloads.value = next;
      void loadDownloadCatalog().catch(() => undefined);
      return;
    }

    if (ev.phase === 'completed') {
      const next = { ...activeDownloads.value };
      delete next[ev.asset_id];
      activeDownloads.value = next;
      void Promise.all([refreshEngineStatus(), loadSettings(), loadDownloadCatalog()]).catch(
        () => undefined,
      );
      return;
    }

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
  }

  function clearFailedDownloads(): void {
    const next: Record<string, DownloadState> = {};
    for (const [id, entry] of Object.entries(activeDownloads.value)) {
      if (entry.phase !== 'failed') {
        next[id] = entry;
      }
    }
    activeDownloads.value = next;
  }

  async function testNetworkConnectivity(
    request: NetworkConnectivityRequest,
  ): Promise<NetworkConnectivityResultDto> {
    return apiClient.testNetworkConnectivity(request);
  }

  const activeWhisperModelDownloads = computed<ActiveWhisperModelDownload[]>(() => {
    const out: ActiveWhisperModelDownload[] = [];
    for (const [assetId, entry] of Object.entries(activeDownloads.value)) {
      if (assetId.startsWith('probe:')) {
        continue;
      }
      if (
        entry.phase !== 'downloading' &&
        entry.phase !== 'verifying' &&
        entry.phase !== 'extracting' &&
        entry.phase !== 'paused'
      ) {
        continue;
      }
      const catalogEntry =
        downloadCatalog.value.find((item) => item.id === assetId) ?? null;
      const isWhisperModel = catalogEntry
        ? catalogEntry.kind === 'whisper_model' && !catalogEntry.probe_candidate
        : assetId.startsWith('ggml-');
      if (!isWhisperModel) {
        continue;
      }
      const totalBytes = entry.totalBytes > 0 ? entry.totalBytes : (catalogEntry?.size_bytes ?? 0);
      const percent =
        totalBytes > 0
          ? Math.min(100, Math.round((entry.downloadedBytes / totalBytes) * 100))
          : 0;
      out.push({
        assetId,
        phase: entry.phase,
        downloadedBytes: entry.downloadedBytes,
        totalBytes,
        percent,
        catalogEntry,
      });
    }
    return out;
  });

  /** Starts (or resumes) one catalog asset download and tracks its phases. */
  async function startAssetDownload(assetId: string): Promise<void> {
    cancelledDownloadIds.delete(assetId);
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
      if (code === 'cancelled' && cancelledDownloadIds.delete(assetId)) {
        const next = { ...activeDownloads.value };
        delete next[assetId];
        activeDownloads.value = next;
        return;
      }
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

  async function cancelAssetDownload(assetId: string): Promise<void> {
    cancelledDownloadIds.add(assetId);
    await apiClient.cancelAssetDownload(assetId);
    const next = { ...activeDownloads.value };
    delete next[assetId];
    activeDownloads.value = next;
    await loadDownloadCatalog().catch(() => undefined);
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

  /** The saved model id that identifies a provider's active model for fingerprinting. */
  function savedModelFor(kind: 'asr' | 'llm', providerId: string): string {
    if (kind === 'asr') {
      return asrProviders.value.find((p) => p.id === providerId)?.model ?? '';
    }
    const provider = llmProviders.value.find((p) => p.id === providerId);
    if (!provider) {
      return '';
    }
    return (
      settings.value.default_llm_model_id ??
      provider.default_model_id ??
      (provider.models.length === 1 ? provider.models[0].id : '')
    );
  }

  /**
   * True when the probe request describes exactly the persisted configuration (same endpoint,
   * model, stored key and already-saved proxy). Only then may the result be recorded as the
   * verification of the saved provider.
   */
  function probeMatchesSaved(request: TestProviderRequest, kind: 'asr' | 'llm'): boolean {
    const providerId = request.provider_id?.trim() ?? '';
    if (!providerId) {
      return false;
    }
    const saved =
      kind === 'asr'
        ? asrProviders.value.find((p) => p.id === providerId)
        : llmProviders.value.find((p) => p.id === providerId);
    if (!saved) {
      return false;
    }
    if (request.api_key?.trim()) {
      // A freshly typed key only becomes comparable once the backend stores its fingerprint.
      return false;
    }
    const draftProxy = normalizeProxyUrl(
      request.proxy_url === undefined ? settings.value.proxy_url : request.proxy_url,
    );
    return (
      normalizeBaseUrl(request.base_url) === normalizeBaseUrl(saved.base_url) &&
      request.model.trim() === savedModelFor(kind, providerId).trim() &&
      draftProxy === normalizeProxyUrl(settings.value.proxy_url)
    );
  }

  /**
   * Runs a connectivity probe.
   *
   * The verification fingerprint is written **only** when the probe describes the persisted
   * provider; an unsaved draft must never mark the stored config as verified. Callers get
   * `persisted: false` in that case and are expected to remember the draft result locally, then
   * call [`confirmProviderVerified`] right after they save the very same draft.
   */
  async function testAndPersistProvider(request: TestProviderRequest): Promise<ProviderProbeOutcome> {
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
      const persisted = Boolean(storageKey) && probeMatchesSaved(request, kind);
      if (persisted) {
        const fingerprint = computeProviderFingerprint({
          kind,
          providerId,
          baseUrl: savedBaseUrl(kind, providerId) || request.base_url,
          model: savedModelFor(kind, providerId) || request.model,
          apiKeyFingerprint: savedKeyFingerprint(kind, providerId),
          draftApiKey: '',
          proxyUrl: settings.value.proxy_url,
        });
        await saveSettings({
          ...settings.value,
          verified_provider_fingerprints: {
            ...settings.value.verified_provider_fingerprints,
            [storageKey]: {
              fingerprint,
              verified_at: new Date().toISOString(),
              timestamp_granularity: result.timestamp_granularity ?? null,
            },
          },
        });
      }
      return { result, persisted };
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

  /**
   * Records a successful probe of a draft **after** that draft was saved.
   *
   * Uses the freshly persisted `api_key_fingerprint` returned by the backend, so the user never has
   * to re-test just because the key was new. Components must call this only when the draft is
   * unchanged since the probe.
   */
  async function confirmProviderVerified(
    kind: 'asr' | 'llm',
    providerId: string,
    timestampGranularity: ProviderTestResult['timestamp_granularity'] = null,
  ): Promise<void> {
    const id = providerId.trim();
    if (!id) {
      return;
    }
    const baseUrl = savedBaseUrl(kind, id);
    if (!baseUrl) {
      return;
    }
    const storageKey = providerFingerprintKey(kind, id);
    const fingerprint = computeProviderFingerprint({
      kind,
      providerId: id,
      baseUrl,
      model: savedModelFor(kind, id),
      apiKeyFingerprint: savedKeyFingerprint(kind, id),
      draftApiKey: '',
      proxyUrl: settings.value.proxy_url,
    });
    await saveSettings({
      ...settings.value,
      verified_provider_fingerprints: {
        ...settings.value.verified_provider_fingerprints,
        [storageKey]: {
          fingerprint,
          verified_at: new Date().toISOString(),
          timestamp_granularity: timestampGranularity,
        },
      },
    });
  }

  function savedBaseUrl(kind: 'asr' | 'llm', providerId: string): string {
    const saved =
      kind === 'asr'
        ? asrProviders.value.find((p) => p.id === providerId)
        : llmProviders.value.find((p) => p.id === providerId);
    return saved?.base_url ?? '';
  }

  function savedKeyFingerprint(kind: 'asr' | 'llm', providerId: string): string | null {
    if (kind === 'asr') {
      return asrProviders.value.find((p) => p.id === providerId)?.api_key_fingerprint ?? null;
    }
    return llmProviders.value.find((p) => p.id === providerId)?.api_key_fingerprint ?? null;
  }

  /** Re-probes every cloud ASR target the routing layer can actually reach. */
  async function verifyAllConfiguredCloud(): Promise<void> {
    const probes: Promise<unknown>[] = [];

    // The fallback model plus every enabled language route: both can be billed.
    const cloudIds = new Set<string>();
    const fallback = parseModelRef(fallbackModelRef(settings.value));
    if (fallback?.kind === 'cloud') {
      cloudIds.add(fallback.id);
    }
    for (const route of Object.values(languageRoutes(settings.value))) {
      const parsed = parseModelRef(route?.model_ref);
      if (parsed?.kind === 'cloud') {
        cloudIds.add(parsed.id);
      }
    }

    for (const id of cloudIds) {
      const provider = asrProviders.value.find((p) => p.id === id && p.enabled);
      if (!provider?.has_api_key) {
        continue;
      }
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
      if (loadedSettings.exchange_rates) {
        exchangeRates.value = loadedSettings.exchange_rates;
      }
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
      void loadHardwareProfile().catch(() => undefined);
      void loadExchangeRates().catch(() => undefined);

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
      const [loadedSettings, presets, styles, providersDto, engines, cache, catalog, loadedRates] =
        await Promise.all([
          apiClient.getSettings(),
          apiClient.listWorkflowPresets(),
          apiClient.listStyleTemplates(),
          apiClient.listProviders(),
          apiClient.getEngineStatus(),
          apiClient.getCacheStats(),
          apiClient.listDownloadableAssets(),
          apiClient.getExchangeRates().catch(() => null),
        ]);

      settings.value = loadedSettings;
      exchangeRates.value = loadedRates ?? loadedSettings.exchange_rates ?? null;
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
    activeWhisperModelDownloads,
    networkRegion,
    hardwareProfile,
    testingProviderIds,
    providerTestErrors,
    exchangeRates,
    loadingExchangeRates,
    effectiveDisplayCurrency,
    effectiveExchangeRates,
    loading,
    bootstrapped,
    readiness,
    loadAll,
    loadSettings,
    saveSettings,
    patchSettings,
    loadExchangeRates,
    refreshExchangeRates,
    loadWorkflowPresets,
    saveWorkflowPreset,
    deleteWorkflowPreset,
    loadStyleTemplates,
    saveStyleTemplate,
    loadProviders,
    saveProvider,
    deleteProvider,
    testProviderConnection,
    testAndPersistProvider,
    confirmProviderVerified,
    verifyAllConfiguredCloud,
    refreshEngineStatus,
    reprobeMediaEngines,
    resetMediaEnginePaths,
    loadHardwareProfile,
    refreshRemoteManifest,
    validateStorageDir,
    updateStorageDir,
    inspectGgmlModel,
    importLocalWhisperModel,
    downloadCustomWhisperUrl,
    deleteConfiguredLocalModel,
    downloadDedicatedProbe,
    deleteDedicatedProbe,
    revealInFileManager,
    setAsrFallbackModelRef,
    upsertAsrLanguageRoute,
    removeAsrLanguageRoute,
    setAsrAutoPreDetect,
    clearProviderVerification,
    loadDownloadCatalog,
    startAssetDownload,
    pauseAssetDownload,
    cancelAssetDownload,
    clearFailedDownloads,
    testNetworkConnectivity,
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
