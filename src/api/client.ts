import { convertFileSrc } from '@tauri-apps/api/core';
import {
  commands,
  events,
  type AppSettings,
  type CacheStatsDto,
  type CoreErrorPayload,
  type CostUpdatedEvent,
  type CreateTaskRequest,
  type CreateTasksResponse,
  type DownloadableAssetDto,
  type DownloadAssetRequest,
  type DownloadProgressEvent,
  type EngineStatusDto,
  type ImportAssetResultDto,
  type NetworkRegionDto,
  type ExportFormat,
  type ExportProgressEvent,
  type MediaProbe,
  type NodeStatusEvent,
  type ProofreadDocDto,
  type ProviderTestResult,
  type ProvidersDto,
  type QueueExportJobRequest,
  type Result,
  type SaveProviderRequest,
  type StepDetailView,
  type SubtitleDocument,
  type SubtitleQualityReport,
  type SubtitleStyleTemplate,
  type SystemFont,
  type TaskCostSummary,
  type TaskDetailDto,
  type TaskHistoryItem,
  type TaskProgressEvent,
  type TaskRecord,
  type TestProviderRequest,
  type UpdateTaskSnapshotRequest,
  type WorkflowPreset,
  type WorkflowSnapshot,
} from '@/bindings';
import { createMockApiClient } from '@/mocks/tauriMock';

export type UnsubscribeFn = () => void;

/**
 * Typed frontend error preserving Rust `CoreErrorPayload` for i18n rendering.
 */
export class CoreClientError extends Error {
  readonly payload: CoreErrorPayload;
  readonly errorCode: string;
  readonly params: Partial<Record<string, string>>;

  constructor(payload: CoreErrorPayload) {
    const detail = payload.params?.detail;
    super(detail ? `${payload.error_code}: ${detail}` : payload.error_code);
    this.name = 'CoreClientError';
    this.payload = payload;
    this.errorCode = payload.error_code;
    this.params = payload.params ?? {};
  }
}

export function unwrapResult<T>(res: Result<T, CoreErrorPayload>): T {
  if (res.status === 'ok') {
    return res.data;
  }
  throw new CoreClientError(res.error);
}

/**
 * Unified IPC interface covering all 31 Tauri commands, 5 real-time events, and preview URL resolution.
 */
export interface ApiClient {
  probeFiles(paths: string[]): Promise<MediaProbe[]>;
  estimateTaskCost(durationMs: number, snapshot: WorkflowSnapshot): Promise<TaskCostSummary>;
  createTasks(
    requests: CreateTaskRequest[],
    batchName: string | null,
    autoStart: boolean,
  ): Promise<CreateTasksResponse>;
  listHistory(): Promise<TaskHistoryItem[]>;
  getTaskDetail(taskId: string): Promise<TaskDetailDto>;
  getStepDetail(taskId: string, nodeId: string): Promise<StepDetailView>;
  updateTaskSnapshot(request: UpdateTaskSnapshotRequest): Promise<TaskRecord>;
  pauseTask(taskId: string): Promise<boolean>;
  rerunFromStep(
    taskId: string,
    stepIndex: number | null,
    allowOverwriteProofread: boolean,
  ): Promise<null>;
  getProofread(taskId: string): Promise<ProofreadDocDto>;
  saveProofread(taskId: string, doc: SubtitleDocument, isManual: boolean): Promise<null>;
  /** Read-only `quality.rs` evaluation for the proofreading workspace (never mutates the task). */
  evaluateProofreadQuality(
    taskId: string,
    doc: SubtitleDocument | null,
  ): Promise<SubtitleQualityReport>;
  extractPreviewFrame(taskId: string, timestampMs: number): Promise<string>;
  renderPrecisePreview(
    taskId: string,
    cueId: number | null,
    timestampMs: number,
    style: SubtitleStyleTemplate,
  ): Promise<string>;
  exportSubtitles(
    taskId: string,
    format: ExportFormat,
    outputPath: string | null,
    style: SubtitleStyleTemplate | null,
  ): Promise<string>;
  queueExportJobs(requests: QueueExportJobRequest[]): Promise<string[]>;
  listWorkflowPresets(): Promise<WorkflowPreset[]>;
  saveWorkflowPreset(preset: WorkflowPreset): Promise<null>;
  deleteWorkflowPreset(presetId: string): Promise<null>;
  listStyleTemplates(): Promise<SubtitleStyleTemplate[]>;
  saveStyleTemplate(template: SubtitleStyleTemplate): Promise<null>;
  listProviders(): Promise<ProvidersDto>;
  saveProvider(request: SaveProviderRequest): Promise<null>;
  testProviderConnection(request: TestProviderRequest): Promise<ProviderTestResult>;
  getSettings(): Promise<AppSettings>;
  saveSettings(settings: AppSettings): Promise<null>;
  getEngineStatus(): Promise<EngineStatusDto>;
  listDownloadableAssets(): Promise<DownloadableAssetDto[]>;
  downloadAsset(request: DownloadAssetRequest): Promise<string>;
  pauseAssetDownload(assetId: string): Promise<boolean>;
  detectNetworkRegion(): Promise<NetworkRegionDto>;
  importLocalAsset(assetKind: string, sourcePath: string): Promise<ImportAssetResultDto>;
  listSystemFonts(): Promise<SystemFont[]>;
  getCacheStats(): Promise<CacheStatsDto>;
  clearCache(taskId: string | null): Promise<CacheStatsDto>;

  onTaskProgress(handler: (payload: TaskProgressEvent) => void): Promise<UnsubscribeFn>;
  onNodeStatus(handler: (payload: NodeStatusEvent) => void): Promise<UnsubscribeFn>;
  onCostUpdated(handler: (payload: CostUpdatedEvent) => void): Promise<UnsubscribeFn>;
  onExportProgress(handler: (payload: ExportProgressEvent) => void): Promise<UnsubscribeFn>;
  onDownloadProgress(handler: (payload: DownloadProgressEvent) => void): Promise<UnsubscribeFn>;

  resolvePreviewUrl(pathOrUrl: string): string;
}

export function isMockRuntime(): boolean {
  if (import.meta.env.VITE_MOCK_TAURI === '1') {
    return true;
  }
  if (typeof window === 'undefined') {
    return true;
  }
  const win = window as unknown as Record<string, unknown>;
  return !('__TAURI_INTERNALS__' in win) && !('__TAURI__' in win);
}

export function createTauriApiClient(): ApiClient {
  return {
    probeFiles: async (paths) => unwrapResult(await commands.probeFiles(paths)),
    estimateTaskCost: async (durationMs, snapshot) =>
      unwrapResult(await commands.estimateTaskCost(durationMs, snapshot)),
    createTasks: async (requests, batchName, autoStart) =>
      unwrapResult(await commands.createTasks(requests, batchName, autoStart)),
    listHistory: async () => unwrapResult(await commands.listHistory()),
    getTaskDetail: async (taskId) => unwrapResult(await commands.getTaskDetail(taskId)),
    getStepDetail: async (taskId, nodeId) =>
      unwrapResult(await commands.getStepDetail(taskId, nodeId)),
    updateTaskSnapshot: async (request) =>
      unwrapResult(await commands.updateTaskSnapshot(request)),
    pauseTask: async (taskId) => unwrapResult(await commands.pauseTask(taskId)),
    rerunFromStep: async (taskId, stepIndex, allowOverwriteProofread) =>
      unwrapResult(await commands.rerunFromStep(taskId, stepIndex, allowOverwriteProofread)),
    getProofread: async (taskId) => unwrapResult(await commands.getProofread(taskId)),
    saveProofread: async (taskId, doc, isManual) =>
      unwrapResult(await commands.saveProofread(taskId, doc, isManual)),
    evaluateProofreadQuality: async (taskId, doc) =>
      unwrapResult(await commands.evaluateProofreadQuality(taskId, doc)),
    extractPreviewFrame: async (taskId, timestampMs) =>
      unwrapResult(await commands.extractPreviewFrame(taskId, timestampMs)),
    renderPrecisePreview: async (taskId, cueId, timestampMs, style) =>
      unwrapResult(await commands.renderPrecisePreview(taskId, cueId, timestampMs, style)),
    exportSubtitles: async (taskId, format, outputPath, style) =>
      unwrapResult(await commands.exportSubtitles(taskId, format, outputPath, style)),
    queueExportJobs: async (requests) =>
      unwrapResult(await commands.queueExportJobs(requests)),
    listWorkflowPresets: async () => unwrapResult(await commands.listWorkflowPresets()),
    saveWorkflowPreset: async (preset) =>
      unwrapResult(await commands.saveWorkflowPreset(preset)),
    deleteWorkflowPreset: async (presetId) =>
      unwrapResult(await commands.deleteWorkflowPreset(presetId)),
    listStyleTemplates: async () => unwrapResult(await commands.listStyleTemplates()),
    saveStyleTemplate: async (template) =>
      unwrapResult(await commands.saveStyleTemplate(template)),
    listProviders: async () => unwrapResult(await commands.listProviders()),
    saveProvider: async (request) => unwrapResult(await commands.saveProvider(request)),
    testProviderConnection: async (request) =>
      unwrapResult(await commands.testProviderConnection(request)),
    getSettings: async () => unwrapResult(await commands.getSettings()),
    saveSettings: async (settings) => unwrapResult(await commands.saveSettings(settings)),
    getEngineStatus: async () => unwrapResult(await commands.getEngineStatus()),
    listDownloadableAssets: async () => unwrapResult(await commands.listDownloadableAssets()),
    downloadAsset: async (request) => unwrapResult(await commands.downloadAsset(request)),
    pauseAssetDownload: async (assetId) => unwrapResult(await commands.pauseAssetDownload(assetId)),
    detectNetworkRegion: async () => unwrapResult(await commands.detectNetworkRegion()),
    importLocalAsset: async (assetKind, sourcePath) =>
      unwrapResult(await commands.importLocalAsset(assetKind, sourcePath)),
    listSystemFonts: async () => unwrapResult(await commands.listSystemFonts()),
    getCacheStats: async () => unwrapResult(await commands.getCacheStats()),
    clearCache: async (taskId) => unwrapResult(await commands.clearCache(taskId)),

    onTaskProgress: (handler) => events.taskProgressEvent.listen((ev) => handler(ev.payload)),
    onNodeStatus: (handler) => events.nodeStatusEvent.listen((ev) => handler(ev.payload)),
    onCostUpdated: (handler) => events.costUpdatedEvent.listen((ev) => handler(ev.payload)),
    onExportProgress: (handler) => events.exportProgressEvent.listen((ev) => handler(ev.payload)),
    onDownloadProgress: (handler) =>
      events.downloadProgressEvent.listen((ev) => handler(ev.payload)),

    resolvePreviewUrl: (pathOrUrl) => {
      if (/^(data:|blob:|https?:|asset:)/i.test(pathOrUrl)) {
        return pathOrUrl;
      }
      return convertFileSrc(pathOrUrl);
    },
  };
}

let activeClient: ApiClient | null = null;

function ensureClient(): ApiClient {
  if (!activeClient) {
    activeClient = isMockRuntime() ? createMockApiClient() : createTauriApiClient();
  }
  return activeClient;
}

export function setApiClient(client: ApiClient): void {
  activeClient = client;
}

export function resetApiClient(): ApiClient {
  activeClient = isMockRuntime() ? createMockApiClient() : createTauriApiClient();
  return activeClient;
}

export const apiClient: ApiClient = {
  probeFiles: (paths) => ensureClient().probeFiles(paths),
  estimateTaskCost: (durationMs, snapshot) => ensureClient().estimateTaskCost(durationMs, snapshot),
  createTasks: (requests, batchName, autoStart) =>
    ensureClient().createTasks(requests, batchName, autoStart),
  listHistory: () => ensureClient().listHistory(),
  getTaskDetail: (taskId) => ensureClient().getTaskDetail(taskId),
  getStepDetail: (taskId, nodeId) => ensureClient().getStepDetail(taskId, nodeId),
  updateTaskSnapshot: (request) => ensureClient().updateTaskSnapshot(request),
  pauseTask: (taskId) => ensureClient().pauseTask(taskId),
  rerunFromStep: (taskId, stepIndex, allowOverwriteProofread) =>
    ensureClient().rerunFromStep(taskId, stepIndex, allowOverwriteProofread),
  getProofread: (taskId) => ensureClient().getProofread(taskId),
  saveProofread: (taskId, doc, isManual) =>
    ensureClient().saveProofread(taskId, doc, isManual),
  evaluateProofreadQuality: (taskId, doc) =>
    ensureClient().evaluateProofreadQuality(taskId, doc),
  extractPreviewFrame: (taskId, timestampMs) =>
    ensureClient().extractPreviewFrame(taskId, timestampMs),
  renderPrecisePreview: (taskId, cueId, timestampMs, style) =>
    ensureClient().renderPrecisePreview(taskId, cueId, timestampMs, style),
  exportSubtitles: (taskId, format, outputPath, style) =>
    ensureClient().exportSubtitles(taskId, format, outputPath, style),
  queueExportJobs: (requests) => ensureClient().queueExportJobs(requests),
  listWorkflowPresets: () => ensureClient().listWorkflowPresets(),
  saveWorkflowPreset: (preset) => ensureClient().saveWorkflowPreset(preset),
  deleteWorkflowPreset: (presetId) => ensureClient().deleteWorkflowPreset(presetId),
  listStyleTemplates: () => ensureClient().listStyleTemplates(),
  saveStyleTemplate: (template) => ensureClient().saveStyleTemplate(template),
  listProviders: () => ensureClient().listProviders(),
  saveProvider: (request) => ensureClient().saveProvider(request),
  testProviderConnection: (request) => ensureClient().testProviderConnection(request),
  getSettings: () => ensureClient().getSettings(),
  saveSettings: (settings) => ensureClient().saveSettings(settings),
  getEngineStatus: () => ensureClient().getEngineStatus(),
  listDownloadableAssets: () => ensureClient().listDownloadableAssets(),
  downloadAsset: (request) => ensureClient().downloadAsset(request),
  pauseAssetDownload: (assetId) => ensureClient().pauseAssetDownload(assetId),
  detectNetworkRegion: () => ensureClient().detectNetworkRegion(),
  importLocalAsset: (assetKind, sourcePath) =>
    ensureClient().importLocalAsset(assetKind, sourcePath),
  listSystemFonts: () => ensureClient().listSystemFonts(),
  getCacheStats: () => ensureClient().getCacheStats(),
  clearCache: (taskId) => ensureClient().clearCache(taskId),
  onTaskProgress: (handler) => ensureClient().onTaskProgress(handler),
  onNodeStatus: (handler) => ensureClient().onNodeStatus(handler),
  onCostUpdated: (handler) => ensureClient().onCostUpdated(handler),
  onExportProgress: (handler) => ensureClient().onExportProgress(handler),
  onDownloadProgress: (handler) => ensureClient().onDownloadProgress(handler),
  resolvePreviewUrl: (pathOrUrl) => ensureClient().resolvePreviewUrl(pathOrUrl),
};
