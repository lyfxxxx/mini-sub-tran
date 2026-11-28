import { ref } from 'vue';
import { defineStore } from 'pinia';
import { apiClient } from '@/api/client';
import type {
  AppSettings,
  AsrProviderDto,
  CacheStatsDto,
  EngineStatusDto,
  LlmProviderDto,
  ProviderTestResult,
  SaveProviderRequest,
  SubtitleStyleTemplate,
  SystemFont,
  TestProviderRequest,
  WorkflowPreset,
} from '@/bindings';
import { useI18n } from '@/composables/useI18n';
import { useTheme } from '@/composables/useTheme';
import { cloneData } from '@/utils/workflow';

function defaultSettingsFallback(): AppSettings {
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
  const loading = ref(false);

  const { applyTheme } = useTheme();
  const { setUiLanguage } = useI18n();

  let settingsSaveChain: Promise<void> = Promise.resolve();
  let settingsSaveSeq = 0;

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

  async function loadAll(): Promise<void> {
    loading.value = true;
    try {
      const [
        loadedSettings,
        presets,
        styles,
        providersDto,
        engines,
        cache,
      ] = await Promise.all([
        apiClient.getSettings(),
        apiClient.listWorkflowPresets(),
        apiClient.listStyleTemplates(),
        apiClient.listProviders(),
        apiClient.getEngineStatus(),
        apiClient.getCacheStats(),
      ]);

      settings.value = loadedSettings;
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
    loading,
    loadAll,
    loadSettings,
    saveSettings,
    loadWorkflowPresets,
    saveWorkflowPreset,
    deleteWorkflowPreset,
    loadStyleTemplates,
    saveStyleTemplate,
    loadProviders,
    saveProvider,
    testProviderConnection,
    refreshEngineStatus,
    loadSystemFonts,
    refreshCacheStats,
    clearCache,
  };
});
