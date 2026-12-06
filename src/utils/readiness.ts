import type {
  AppSettings,
  AsrProviderDto,
  EngineStatusDto,
  LlmProviderDto,
  ProvidersDto,
} from '@/bindings';

/** The 5+1 readiness states shared by the sidebar badge, gate card and wizard summary. */
export type ReadinessStatus =
  | 'ready'
  | 'checking'
  | 'unverified'
  | 'failed'
  | 'missing'
  | 'optional';

/** Configuration dimension that owns a readiness item. */
export type ReadinessDimension = 'engines' | 'asr' | 'llm';

export interface ReadinessItem {
  dimension: ReadinessDimension;
  status: ReadinessStatus;
  /** Short machine-readable reason, mapped to `readiness.reasons.*` for display. */
  reason: string;
  /** i18n params interpolated into the localized summary. */
  params?: Record<string, string | number>;
  /** `models` tab to open from the gate card. */
  targetTab: ReadinessDimension;
}

export interface ReadinessSnapshot {
  engines: ReadinessItem;
  asr: ReadinessItem;
  llm: ReadinessItem;
  allReady: boolean;
  pendingCount: number;
  failedCount: number;
  badgeTone: 'ready' | 'pending' | 'failed';
}

export interface ProviderFingerprintInput {
  kind: 'asr' | 'llm';
  providerId: string;
  baseUrl: string;
  model: string;
  /** `api_key_fingerprint` from the saved DTO, `null` when no key is stored. */
  apiKeyFingerprint: string | null;
  /** Draft key typed in the form but not saved yet; forces a re-test when non-empty. */
  draftApiKey: string;
  proxyUrl: string | null;
}

export interface ReadinessInput {
  settings: AppSettings;
  engineStatus: EngineStatusDto | null;
  providers: ProvidersDto;
  /** Provider ids currently being probed (`kind:id`). */
  testingIds?: Record<string, boolean>;
  /** Last probe error per provider (`kind:id`). */
  failedErrors?: Record<string, string>;
}

/** Marker used when the user typed a key that has not been persisted yet. */
const DRAFT_KEY_MARKER = '__draft_unsaved__';

export function normalizeBaseUrl(baseUrl: string | null | undefined): string {
  return (baseUrl ?? '').trim().replace(/\/+$/, '');
}

export function normalizeProxyUrl(proxyUrl: string | null | undefined): string {
  return (proxyUrl ?? '').trim();
}

/**
 * Builds the cache key that decides whether a saved verification is still valid.
 *
 * The key covers provider id, endpoint, model, key fingerprint and the shared proxy, so editing
 * any of them silently degrades the provider back to `unverified` until it is probed again.
 */
export function computeProviderFingerprint(input: ProviderFingerprintInput): string {
  const trimmedDraft = input.draftApiKey.trim();
  const keyPart =
    trimmedDraft.length > 0
      ? DRAFT_KEY_MARKER
      : (input.apiKeyFingerprint ?? '').trim();

  return [
    input.kind,
    input.providerId.trim(),
    normalizeBaseUrl(input.baseUrl),
    input.model.trim(),
    keyPart,
    normalizeProxyUrl(input.proxyUrl),
  ].join('|');
}

/** Storage key for a verified provider record. */
export function providerFingerprintKey(kind: 'asr' | 'llm', providerId: string): string {
  return `${kind}:${providerId.trim()}`;
}

function isDimSatisfied(item: ReadinessItem): boolean {
  return item.status === 'ready' || item.status === 'optional';
}

function evaluateEngines(engineStatus: EngineStatusDto | null): ReadinessItem {
  if (!engineStatus) {
    return {
      dimension: 'engines',
      status: 'checking',
      reason: 'detecting',
      targetTab: 'engines',
    };
  }
  const ffmpegReady = engineStatus.ffmpeg_available;
  const ffprobeReady = engineStatus.ffprobe_available;
  if (ffmpegReady && ffprobeReady) {
    return {
      dimension: 'engines',
      status: 'ready',
      reason: 'enginesReady',
      targetTab: 'engines',
    };
  }
  const missing: string[] = [];
  if (!ffmpegReady) {
    missing.push('ffmpeg');
  }
  if (!ffprobeReady) {
    missing.push('ffprobe');
  }
  return {
    dimension: 'engines',
    status: 'missing',
    reason: 'enginesMissing',
    params: { items: missing.join(', ') },
    targetTab: 'engines',
  };
}

function activeAsrProvider(
  settings: AppSettings,
  asrProviders: AsrProviderDto[],
): AsrProviderDto | null {
  const enabled = asrProviders.filter((provider) => provider.enabled);
  const activeId = settings.active_cloud_asr_id?.trim();
  if (activeId) {
    return enabled.find((provider) => provider.id === activeId) ?? null;
  }
  return enabled.length === 1 ? enabled[0] : null;
}

function activeLlmProvider(
  settings: AppSettings,
  llmProviders: LlmProviderDto[],
): LlmProviderDto | null {
  const enabled = llmProviders.filter((provider) => provider.enabled);
  const activeId = settings.default_llm_provider_id?.trim();
  if (activeId) {
    return enabled.find((provider) => provider.id === activeId) ?? null;
  }
  return enabled.length === 1 ? enabled[0] : null;
}

function resolveLlmModel(settings: AppSettings, provider: LlmProviderDto): string {
  const explicit = settings.default_llm_model_id?.trim();
  if (explicit) {
    return explicit;
  }
  const providerDefault = provider.default_model_id?.trim();
  if (providerDefault) {
    return providerDefault;
  }
  return provider.models.length === 1 ? provider.models[0].id : '';
}

/**
 * A locally hosted model (Ollama, LM Studio, llama.cpp, …) needs no API key: the endpoint is on the
 * user's own machine, so the key check must not block it behind `missing / apiKey`.
 */
export function isLocallyFreeModel(provider: LlmProviderDto, modelId: string): boolean {
  const wanted = modelId.trim();
  if (!wanted) {
    return false;
  }
  return provider.models.some((model) => model.id === wanted && model.is_local_free);
}

interface CloudReadinessParams {
  dimension: 'asr' | 'llm';
  kind: 'asr' | 'llm';
  provider: { id: string; base_url: string; api_key_fingerprint: string | null } | null;
  model: string;
  hasKey: boolean;
  settings: AppSettings;
  testingIds: Record<string, boolean>;
  failedErrors: Record<string, string>;
  labelKey: string;
}

function evaluateCloudProvider(params: CloudReadinessParams): ReadinessItem {
  const { dimension, kind, provider, model, hasKey } = params;
  const targetTab = dimension;
  const missingLabel = params.labelKey;

  if (!provider) {
    return {
      dimension,
      status: 'missing',
      reason: `${kind}NoProvider`,
      params: { label: missingLabel },
      targetTab,
    };
  }

  const baseUrl = normalizeBaseUrl(provider.base_url);
  if (!baseUrl || !model.trim() || !hasKey) {
    const fields: string[] = [];
    if (!baseUrl) {
      fields.push('baseUrl');
    }
    if (!model.trim()) {
      fields.push('model');
    }
    if (!hasKey) {
      fields.push('apiKey');
    }
    return {
      dimension,
      status: 'missing',
      reason: `${kind}Incomplete`,
      params: { fields: fields.join(', ') },
      targetTab,
    };
  }

  const storageKey = providerFingerprintKey(kind, provider.id);
  if (params.testingIds[storageKey]) {
    return {
      dimension,
      status: 'checking',
      reason: `${kind}Testing`,
      targetTab,
    };
  }

  const fingerprint = computeProviderFingerprint({
    kind,
    providerId: provider.id,
    baseUrl,
    model,
    apiKeyFingerprint: provider.api_key_fingerprint,
    draftApiKey: '',
    proxyUrl: params.settings.proxy_url,
  });
  const verified = params.settings.verified_provider_fingerprints?.[storageKey];
  if (verified && verified.fingerprint === fingerprint) {
    return {
      dimension,
      status: 'ready',
      reason: `${kind}Ready`,
      params: { model: model.trim() },
      targetTab,
    };
  }

  if (params.failedErrors[storageKey]) {
    return {
      dimension,
      status: 'failed',
      reason: `${kind}Failed`,
      targetTab,
    };
  }

  return {
    dimension,
    status: 'unverified',
    reason: `${kind}Unverified`,
    params: { model: model.trim() },
    targetTab,
  };
}

/**
 * Evaluates the 5+1 readiness state machine from settings, engine probes and provider DTOs.
 *
 * Pure on purpose: the store re-runs it on every state change and the unit tests drive it
 * directly without mounting components.
 */
export function evaluateReadiness(input: ReadinessInput): ReadinessSnapshot {
  const { settings, engineStatus, providers } = input;
  const testingIds = input.testingIds ?? {};
  const failedErrors = input.failedErrors ?? {};

  const engines = evaluateEngines(engineStatus);

  let asr: ReadinessItem;
  if (settings.active_asr_mode === 'local') {
    const whisperReady = Boolean(engineStatus?.whisper_bin_available);
    const modelReady = Boolean(engineStatus?.whisper_model_available);
    asr =
      whisperReady && modelReady
        ? {
            dimension: 'asr',
            status: 'ready',
            reason: 'asrLocalReady',
            params: { model: engineStatus?.whisper_model_name ?? settings.local_asr.model_name },
            targetTab: 'asr',
          }
        : {
            dimension: 'asr',
            status: 'missing',
            reason: 'asrLocalMissing',
            params: {
              items: [!whisperReady ? 'whisper-cli' : null, !modelReady ? 'model' : null]
                .filter(Boolean)
                .join(', '),
            },
            targetTab: 'asr',
          };
  } else {
    const provider = activeAsrProvider(settings, providers.asr_providers);
    asr = evaluateCloudProvider({
      dimension: 'asr',
      kind: 'asr',
      provider,
      model: provider?.model ?? '',
      hasKey: Boolean(provider?.has_api_key),
      settings,
      testingIds,
      failedErrors,
      labelKey: 'asr',
    });
  }

  let llm: ReadinessItem;
  if (settings.llm_skip_mode) {
    llm = {
      dimension: 'llm',
      status: 'optional',
      reason: 'llmSkipped',
      targetTab: 'llm',
    };
  } else {
    const provider = activeLlmProvider(settings, providers.llm_providers);
    llm = evaluateCloudProvider({
      dimension: 'llm',
      kind: 'llm',
      provider,
      model: provider ? resolveLlmModel(settings, provider) : '',
      hasKey:
        Boolean(provider?.has_api_key) ||
        (provider ? isLocallyFreeModel(provider, resolveLlmModel(settings, provider)) : false),
      settings,
      testingIds,
      failedErrors,
      labelKey: 'llm',
    });
  }

  const items = [engines, asr, llm];
  const allReady = items.every(isDimSatisfied);
  const failedCount = items.filter((item) => item.status === 'failed').length;
  const pendingCount = items.filter(
    (item) => item.status === 'missing' || item.status === 'unverified' || item.status === 'checking',
  ).length;

  const badgeTone: ReadinessSnapshot['badgeTone'] = allReady
    ? 'ready'
    : failedCount > 0
      ? 'failed'
      : 'pending';

  return {
    engines,
    asr,
    llm,
    allReady,
    pendingCount,
    failedCount,
    badgeTone,
  };
}

export const READINESS_STATUS_TONE: Record<ReadinessStatus, string> = {
  ready: 'text-emerald-700 dark:text-emerald-300 bg-emerald-500/12 border-emerald-500/30',
  checking: 'text-sky-700 dark:text-sky-300 bg-sky-500/12 border-sky-500/30',
  unverified: 'text-amber-700 dark:text-amber-300 bg-amber-500/12 border-amber-500/30',
  failed: 'text-rose-700 dark:text-rose-300 bg-rose-500/12 border-rose-500/30',
  missing: 'text-amber-700 dark:text-amber-300 bg-amber-500/12 border-amber-500/30',
  optional: 'text-ink-muted bg-surface-muted border-hairline',
};
