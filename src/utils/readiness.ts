import type {
  AppSettings,
  AsrLanguageRoute,
  AsrProviderDto,
  ConfiguredLocalModel,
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
    if (engineStatus.ffmpeg_supports_libass === false) {
      return {
        dimension: 'engines',
        status: 'missing',
        reason: 'enginesLimitedLibass',
        targetTab: 'engines',
      };
    }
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

/** Explicit local model pool (`configured_local_models` is serde-defaulted, hence optional). */
export function localModels(settings: AppSettings): ConfiguredLocalModel[] {
  return settings.configured_local_models ?? [];
}

/** Enabled/disabled per-language routes keyed by the normalized language key. */
export function languageRoutes(settings: AppSettings): Record<string, AsrLanguageRoute> {
  return (settings.asr_language_routes ?? {}) as Record<string, AsrLanguageRoute>;
}

/** Stored verification fingerprints (serde-defaulted). */
export function verifiedFingerprints(
  settings: AppSettings,
): NonNullable<AppSettings['verified_provider_fingerprints']> {
  return settings.verified_provider_fingerprints ?? {};
}

/** Mandatory fallback model reference (`local:<id>` | `cloud:<provider>`), or `null`. */
export function fallbackModelRef(settings: AppSettings): string | null {
  const raw = settings.asr_fallback_model_ref?.trim();
  return raw ? raw : null;
}

export function autoPreDetectEnabled(settings: AppSettings): boolean {
  return settings.asr_auto_pre_detect ?? true;
}

/** Parsed `"local:<id>"` / `"cloud:<provider_id>"` reference. */
export interface ModelRef {
  kind: 'local' | 'cloud';
  id: string;
}

export function parseModelRef(ref: string | null | undefined): ModelRef | null {
  const raw = (ref ?? '').trim();
  if (!raw) {
    return null;
  }
  const separator = raw.indexOf(':');
  if (separator <= 0) {
    return null;
  }
  const kind = raw.slice(0, separator);
  const id = raw.slice(separator + 1).trim();
  if (!id || (kind !== 'local' && kind !== 'cloud')) {
    return null;
  }
  return { kind, id };
}

/** Normalizes `zh-CN` → `zh`, `auto` → `null`, matching the Rust route keys. */
export function normalizeRouteLangKey(raw: string | null | undefined): string | null {
  const trimmed = (raw ?? '').trim();
  if (!trimmed || trimmed.toLowerCase() === 'auto') {
    return null;
  }
  const base = trimmed.replace(/_/g, '-').split('-')[0].toLowerCase();
  return base || null;
}

/** AUTO probe status for the "language probe" row. */
export interface ProbeStatus {
  /** `true` when an official lightweight multilingual model can act as the probe. */
  available: boolean;
  /** Reused official model id when the probe shares the model pool. */
  reuseModelId: string | null;
  /** Dedicated probe download path when no pool model qualifies. */
  dedicatedPath: string | null;
  /** `true` when `whisper-cli` is missing, so the probe cannot run at all. */
  blockedByMissingCli: boolean;
}

export function getProbeStatus(
  settings: AppSettings,
  engineStatus: EngineStatusDto | null,
): ProbeStatus {
  const candidates = localModels(settings)
    .filter(
      (model) =>
        model.arch === 'multilingual' &&
        (model.official_tier === 'base' || model.official_tier === 'small') &&
        (engineStatus?.local_model_file_exists?.[model.id] ?? true),
    )
    .sort((a, b) => a.size_bytes - b.size_bytes);
  const blockedByMissingCli = !engineStatus?.whisper_bin_available;
  if (blockedByMissingCli) {
    return { available: false, reuseModelId: null, dedicatedPath: null, blockedByMissingCli };
  }
  if (candidates.length > 0) {
    return {
      available: true,
      reuseModelId: candidates[0].id,
      dedicatedPath: null,
      blockedByMissingCli: false,
    };
  }
  return {
    available: Boolean(engineStatus?.dedicated_probe_available),
    reuseModelId: null,
    dedicatedPath: engineStatus?.dedicated_probe_path ?? null,
    blockedByMissingCli: false,
  };
}

/** Everything the model pool binds to a reference, used for delete warnings and row badges. */
export interface ModelBindings {
  fallbackModelRef: string | null;
  routeLanguages: string[];
}

export function getModelBindings(settings: AppSettings, modelRef: string): ModelBindings {
  const routeLanguages = Object.entries(languageRoutes(settings))
    .filter(([, route]) => route?.model_ref === modelRef)
    .map(([lang]) => lang);
  return {
    fallbackModelRef: fallbackModelRef(settings) === modelRef ? modelRef : null,
    routeLanguages,
  };
}

/** Minimal provider fields needed to (re)compute a Cloud ASR fingerprint. */
export interface CloudAsrFingerprintInput {
  id: string;
  base_url: string;
  model: string;
  api_key_fingerprint: string | null;
}

/**
 * `true` when the stored verification fingerprint still matches the saved provider config.
 *
 * Per-provider on purpose: a provider used only by a language route (not the fallback) must
 * still be able to show its own verified state.
 */
export function isCloudAsrProviderVerified(
  settings: AppSettings,
  provider: CloudAsrFingerprintInput,
): boolean {
  const record = verifiedFingerprints(settings)[providerFingerprintKey('asr', provider.id)];
  if (!record) {
    return false;
  }
  return (
    record.fingerprint ===
    computeProviderFingerprint({
      kind: 'asr',
      providerId: provider.id,
      baseUrl: provider.base_url,
      model: provider.model,
      apiKeyFingerprint: provider.api_key_fingerprint,
      draftApiKey: '',
      proxyUrl: settings.proxy_url,
    })
  );
}

/** Health of one language rule: non-blocking, degrades to the fallback model at runtime. */
export interface RuleHealth {
  lang: string;
  status: 'ok' | 'degraded';
  reason?: string;
}

export function getRuleHealth(
  settings: AppSettings,
  providers: ProvidersDto,
  engineStatus: EngineStatusDto | null,
): RuleHealth[] {
  const out: RuleHealth[] = [];
  for (const [lang, route] of Object.entries(languageRoutes(settings))) {
    if (!route || !route.enabled) {
      continue;
    }
    const parsed = parseModelRef(route.model_ref);
    if (!parsed) {
      out.push({ lang, status: 'degraded', reason: 'invalidRef' });
      continue;
    }
    if (parsed.kind === 'local') {
      const model = localModels(settings).find((item) => item.id === parsed.id);
      if (!model) {
        out.push({ lang, status: 'degraded', reason: 'modelMissing' });
        continue;
      }
      if (!engineStatus?.whisper_bin_available) {
        out.push({ lang, status: 'degraded', reason: 'cliMissing' });
        continue;
      }
      if (engineStatus?.local_model_file_exists?.[model.id] === false) {
        out.push({ lang, status: 'degraded', reason: 'fileMissing' });
        continue;
      }
      out.push({ lang, status: 'ok' });
      continue;
    }
    const provider = providers.asr_providers.find((item) => item.id === parsed.id);
    if (!provider || !provider.enabled) {
      out.push({ lang, status: 'degraded', reason: 'providerMissing' });
      continue;
    }
    out.push({ lang, status: 'ok' });
  }
  return out;
}

/** Three-layer routing preview for the ASR step subtitle and the routing card. */
export interface AsrRoutePreview {
  decision: 'nodeOverride' | 'languageRoute' | 'mixedFallback' | 'degradedFallback' | 'defaultFallback';
  modelRef: string | null;
  /** Forwarded `-l` value; `null` means AUTO. */
  langParam: string | null;
  engineLabel: string;
  degradedReason?: string;
}

function modelLabel(
  modelRef: ModelRef | null,
  settings: AppSettings,
  providers: ProvidersDto,
): string {
  if (!modelRef) {
    return '';
  }
  if (modelRef.kind === 'local') {
    const model = localModels(settings).find((item) => item.id === modelRef.id);
    return model ? `whisper.cpp (${model.display_name})` : `whisper.cpp (${modelRef.id})`;
  }
  const provider = providers.asr_providers.find((item) => item.id === modelRef.id);
  return provider ? `${provider.name} (${provider.model})` : modelRef.id;
}

/**
 * Previews which engine an ASR step will use without running it.
 *
 * Mirrors the Rust resolver: a node override wins, an explicit language may hit a route, AUTO is
 * shown as "probe pending" unless the caller already knows the detected language, and everything
 * else falls back to the mandatory model.
 */
export function resolvePreviewAsrRoute(
  settings: AppSettings,
  providers: ProvidersDto,
  engineStatus: EngineStatusDto | null,
  sourceLanguage: string | null | undefined,
  nodeOverrideRef?: string | null,
): AsrRoutePreview {
  const fallback = fallbackModelRef(settings);
  const fallbackParsed = parseModelRef(fallback);

  if (nodeOverrideRef?.trim()) {
    const parsed = parseModelRef(nodeOverrideRef);
    return {
      decision: 'nodeOverride',
      modelRef: nodeOverrideRef.trim(),
      langParam: normalizeRouteLangKey(sourceLanguage),
      engineLabel: modelLabel(parsed, settings, providers),
    };
  }

  const lang = normalizeRouteLangKey(sourceLanguage);
  if (lang) {
    const route = languageRoutes(settings)[lang];
    if (route && route.enabled) {
      const parsed = parseModelRef(route.model_ref);
      const health = getRuleHealth(settings, providers, engineStatus).find(
        (item) => item.lang === lang,
      );
      if (health?.status === 'degraded') {
        return {
          decision: 'degradedFallback',
          modelRef: fallback,
          langParam: lang,
          engineLabel: modelLabel(fallbackParsed, settings, providers),
          degradedReason: health.reason,
        };
      }
      return {
        decision: 'languageRoute',
        modelRef: route.model_ref,
        // Mirror the Rust resolver: `lock_detected_language` only governs the AUTO Pre-LID
        // lane, an explicitly declared language is always forwarded.
        langParam: lang,
        engineLabel: modelLabel(parsed, settings, providers),
      };
    }
    return {
      decision: 'defaultFallback',
      modelRef: fallback,
      langParam: lang,
      engineLabel: modelLabel(fallbackParsed, settings, providers),
    };
  }

  const probe = getProbeStatus(settings, engineStatus);
  const hasRoutes = Object.values(languageRoutes(settings)).some((route) => route?.enabled);
  if (autoPreDetectEnabled(settings) && hasRoutes && probe.available) {
    return {
      decision: 'mixedFallback',
      modelRef: fallback,
      langParam: null,
      engineLabel: modelLabel(fallbackParsed, settings, providers),
    };
  }
  return {
    decision: 'defaultFallback',
    modelRef: fallback,
    langParam: null,
    engineLabel: modelLabel(fallbackParsed, settings, providers),
  };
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
  const verified = verifiedFingerprints(params.settings)[storageKey];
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

  // `readiness.asr` is decided by the mandatory fallback model alone: a broken per-language rule
  // must never block the whole workspace (it degrades at runtime instead).
  const asrRef = fallbackModelRef(settings);
  const asrParsed = parseModelRef(asrRef);
  let asr: ReadinessItem;
  if (!asrRef) {
    asr = {
      dimension: 'asr',
      status: 'missing',
      reason: 'asrNoFallback',
      targetTab: 'asr',
    };
  } else if (!asrParsed) {
    asr = {
      dimension: 'asr',
      status: 'missing',
      reason: 'asrInvalidRef',
      params: { ref: asrRef },
      targetTab: 'asr',
    };
  } else if (asrParsed.kind === 'local') {
    const model = localModels(settings).find((item) => item.id === asrParsed.id);
    if (!engineStatus) {
      asr = {
        dimension: 'asr',
        status: 'checking',
        reason: 'detecting',
        targetTab: 'asr',
      };
    } else if (!model) {
      asr = {
        dimension: 'asr',
        status: 'missing',
        reason: 'asrFallbackUnavailable',
        params: { ref: asrRef },
        targetTab: 'asr',
      };
    } else if (!engineStatus.whisper_bin_available) {
      asr = {
        dimension: 'asr',
        status: 'missing',
        reason: 'asrMissingCli',
        params: { model: model.display_name },
        targetTab: 'asr',
      };
    } else if (engineStatus.local_model_file_exists?.[model.id] === false) {
      asr = {
        dimension: 'asr',
        status: 'missing',
        reason: 'asrModelFileMissing',
        params: { model: model.display_name },
        targetTab: 'asr',
      };
    } else {
      asr = {
        dimension: 'asr',
        status: 'ready',
        reason: 'asrLocalReady',
        params: { model: model.display_name },
        targetTab: 'asr',
      };
    }
  } else {
    const provider =
      providers.asr_providers.find(
        (item) => item.id === asrParsed.id && item.enabled,
      ) ?? null;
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
