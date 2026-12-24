import { describe, expect, it } from 'vitest';
import type {
  AppSettings,
  EngineStatusDto,
  ProvidersDto,
  VerifiedProviderRecord,
} from '@/bindings';
import { defaultSettingsFallback } from '@/stores/useConfigStore';
import {
  computeProviderFingerprint,
  evaluateReadiness,
  getProbeStatus,
  getRuleHealth,
  isCloudAsrProviderVerified,
  providerFingerprintKey,
  resolvePreviewAsrRoute,
  type ReadinessInput,
} from '@/utils/readiness';

const LOCAL_MEDIUM = {
  id: 'local-medium',
  display_name: 'medium',
  file_name: 'ggml-medium-q5_0.bin',
  path: '/models/ggml-medium-q5_0.bin',
  size_bytes: 539_201_632,
  source: 'managed' as const,
  quantization: 'Q5_0',
  arch: 'multilingual' as const,
  official_tier: 'medium',
};

const LOCAL_BASE = {
  id: 'local-base',
  display_name: 'base',
  file_name: 'ggml-base-q5_1.bin',
  path: '/models/ggml-base-q5_1.bin',
  size_bytes: 59_746_816,
  source: 'managed' as const,
  quantization: 'Q5_1',
  arch: 'multilingual' as const,
  official_tier: 'base',
};

/**
 * Default fixture is the fully-ready local workspace: the fallback model alone decides
 * `readiness.asr`, so every other test only has to override the one thing it exercises.
 */
function settings(overrides: Partial<AppSettings> = {}): AppSettings {
  const base = defaultSettingsFallback();
  return {
    ...base,
    local_asr: {
      ...base.local_asr,
      model_path: LOCAL_MEDIUM.path,
      model_name: 'medium',
    },
    configured_local_models: [LOCAL_MEDIUM, LOCAL_BASE],
    asr_fallback_model_ref: 'local:local-medium',
    asr_language_routes: {},
    ...overrides,
  };
}

function engines(overrides: Partial<EngineStatusDto> = {}): EngineStatusDto {
  return {
    ffmpeg_available: true,
    ffmpeg_path: '/bin/ffmpeg',
    ffmpeg_source: 'system',
    ffmpeg_version: '7.1',
    ffprobe_available: true,
    ffprobe_path: '/bin/ffprobe',
    ffprobe_source: 'system',
    ffprobe_version: '7.1',
    ffmpeg_supports_libass: true,
    encoder_probes: [
      {
        encoder: 'software_libx264',
        codec_name: 'libx264',
        status: 'fallback',
        probe_duration_ms: 19,
        reason: null,
      },
    ],
    whisper_bin_available: true,
    whisper_bin_path: '/bin/whisper-cli',
    cpu_whisper_bin_available: true,
    cpu_whisper_bin_path: '/bin/whisper-cli-cpu',
    whisper_model_available: true,
    whisper_model_path: '/models/ggml-medium-q5_0.bin',
    whisper_model_name: 'medium',
    available_encoders: ['software_libx264'],
    local_model_file_exists: { 'local-medium': true, 'local-base': true },
    dedicated_probe_available: true,
    dedicated_probe_path: '/assets/probe/ggml-base-q5_1.bin',
    effective_whisper_cli_dir: '/assets/whisper',
    effective_model_download_dir: '/assets/models',
    effective_probe_download_dir: '/assets/models/probe',
    whisper_cli_version: '1.7.4',
    ...overrides,
  } as EngineStatusDto;
}

function providers(overrides: Partial<ProvidersDto> = {}): ProvidersDto {
  return {
    llm_providers: [
      {
        id: 'openai',
        name: 'OpenAI',
        base_url: 'https://api.openai.com/v1',
        has_api_key: true,
        api_key_fingerprint: 'a1b2c3d4',
        default_model_id: 'gpt-4o-mini',
        enabled: true,
        models: [],
      },
    ],
    asr_providers: [
      {
        id: 'groq',
        name: 'Groq',
        base_url: 'https://api.groq.com/openai/v1',
        model: 'whisper-large-v3',
        has_api_key: true,
        api_key_fingerprint: '5e6f7a8b',
        max_file_size_bytes: 25 * 1024 * 1024,
        price_per_minute: 0.001,
        currency: 'usd',
        enabled: true,
      },
    ],
    ...overrides,
  };
}

/** Builds settings whose LLM fingerprint record matches the default OpenAI provider. */
function verifiedLlmSettings(base: AppSettings, dto: ProvidersDto): AppSettings {
  const llm = dto.llm_providers[0];
  return {
    ...base,
    default_llm_provider_id: llm.id,
    default_llm_model_id: 'gpt-4o-mini',
    verified_provider_fingerprints: {
      [providerFingerprintKey('llm', llm.id)]: {
        fingerprint: computeProviderFingerprint({
          kind: 'llm',
          providerId: llm.id,
          baseUrl: llm.base_url,
          model: 'gpt-4o-mini',
          apiKeyFingerprint: llm.api_key_fingerprint,
          draftApiKey: '',
          proxyUrl: base.proxy_url,
        }),
        verified_at: '2026-12-06T00:00:00Z',
        timestamp_granularity: null,
      },
    },
  };
}

function input(overrides: Partial<ReadinessInput> = {}): ReadinessInput {
  const dto = providers();
  return {
    settings: verifiedLlmSettings(settings(), dto),
    engineStatus: engines(),
    providers: dto,
    testingIds: {},
    failedErrors: {},
    ...overrides,
  };
}

describe('readiness state machine (5+1)', () => {
  it('marks a fully configured local setup as ready with a green badge', () => {
    const snapshot = evaluateReadiness(input());
    expect(snapshot.engines.status).toBe('ready');
    expect(snapshot.asr.status).toBe('ready');
    expect(snapshot.llm.status).toBe('ready');
    expect(snapshot.allReady).toBe(true);
    expect(snapshot.badgeTone).toBe('ready');
    expect(snapshot.pendingCount).toBe(0);
    expect(snapshot.failedCount).toBe(0);
  });

  it('reports missing engines and starts in checking until the first probe returns', () => {
    expect(
      evaluateReadiness(input({ engineStatus: null })).engines.status,
    ).toBe('checking');

    const snapshot = evaluateReadiness(
      input({ engineStatus: engines({ ffmpeg_available: false, ffmpeg_path: null }) }),
    );
    expect(snapshot.engines.status).toBe('missing');
    expect(snapshot.engines.reason).toBe('enginesMissing');
    expect(snapshot.engines.params?.items).toContain('ffmpeg');
    expect(snapshot.allReady).toBe(false);
    expect(snapshot.badgeTone).toBe('pending');
    expect(snapshot.pendingCount).toBe(1);

    const limitedLibass = evaluateReadiness(
      input({ engineStatus: engines({ ffmpeg_supports_libass: false }) }),
    );
    expect(limitedLibass.engines.status).toBe('missing');
    expect(limitedLibass.engines.reason).toBe('enginesLimitedLibass');
  });

  it('reports a missing local engine or fallback file without touching other pools', () => {
    const noBin = evaluateReadiness(
      input({ engineStatus: engines({ whisper_bin_available: false, whisper_bin_path: null }) }),
    );
    expect(noBin.asr.status).toBe('missing');
    expect(noBin.asr.reason).toBe('asrMissingCli');
    expect(noBin.asr.params?.model).toBe('medium');

    const noFile = evaluateReadiness(
      input({
        engineStatus: engines({
          local_model_file_exists: { 'local-medium': false, 'local-base': true },
        }),
      }),
    );
    expect(noFile.asr.status).toBe('missing');
    expect(noFile.asr.reason).toBe('asrModelFileMissing');
    expect(noFile.asr.params?.model).toBe('medium');
  });

  it('requires a fallback model and rejects malformed or unbound references', () => {
    expect(
      evaluateReadiness(input({ settings: settings({ asr_fallback_model_ref: null }) })).asr,
    ).toMatchObject({ status: 'missing', reason: 'asrNoFallback' });

    expect(
      evaluateReadiness(input({ settings: settings({ asr_fallback_model_ref: 'medium' }) })).asr,
    ).toMatchObject({ status: 'missing', reason: 'asrInvalidRef' });

    // The pool entry was deleted but the reference survived: readiness must stay red.
    expect(
      evaluateReadiness(input({ settings: settings({ configured_local_models: [] }) })).asr,
    ).toMatchObject({ status: 'missing', reason: 'asrFallbackUnavailable' });
  });

  it('never lets a broken language rule block global readiness', () => {
    const degraded = settings({
      asr_language_routes: {
        ja: { model_ref: 'local:ghost-model', lock_detected_language: true, enabled: true },
      },
    });
    const snapshot = evaluateReadiness(
      input({ settings: verifiedLlmSettings(degraded, providers()) }),
    );
    expect(snapshot.asr.status).toBe('ready');
    expect(snapshot.allReady).toBe(true);

    expect(getRuleHealth(degraded, providers(), engines())[0]).toMatchObject({
      lang: 'ja',
      status: 'degraded',
      reason: 'modelMissing',
    });
    // A local rule also degrades when the engine is missing.
    expect(
      getRuleHealth(
        settings({
          asr_language_routes: {
            ja: { model_ref: 'local:local-base', lock_detected_language: true, enabled: true },
          },
        }),
        providers(),
        engines({ whisper_bin_available: false }),
      )[0],
    ).toMatchObject({ status: 'degraded', reason: 'cliMissing' });
  });

  it('locks the AUTO probe strictly to the dedicated probe model', () => {
    const withPoolBase = getProbeStatus(
      settings(),
      engines({ dedicated_probe_available: false, dedicated_probe_path: null }),
    );
    expect(withPoolBase).toMatchObject({
      available: false,
      reuseModelId: null,
      dedicatedPath: null,
    });

    const withDedicated = getProbeStatus(settings({ configured_local_models: [LOCAL_MEDIUM] }), engines());
    expect(withDedicated).toMatchObject({
      available: true,
      reuseModelId: null,
      dedicatedPath: '/assets/probe/ggml-base-q5_1.bin',
    });

    expect(
      getProbeStatus(settings({ configured_local_models: [LOCAL_MEDIUM] }), engines({ dedicated_probe_available: false })),
    ).toMatchObject({ available: false, reuseModelId: null });

    expect(getProbeStatus(settings(), engines({ whisper_bin_available: false }))).toMatchObject({
      available: false,
      blockedByMissingCli: true,
    });
  });

  it('previews the three routing layers without running anything', () => {
    const routed = settings({
      asr_language_routes: {
        ja: { model_ref: 'local:local-base', lock_detected_language: true, enabled: true },
      },
    });
    const preview = resolvePreviewAsrRoute(routed, providers(), engines(), 'ja-JP');
    expect(preview).toMatchObject({
      decision: 'languageRoute',
      modelRef: 'local:local-base',
      langParam: 'ja',
    });

    const degraded = resolvePreviewAsrRoute(
      settings({
        asr_language_routes: {
          ja: { model_ref: 'local:ghost', lock_detected_language: true, enabled: true },
        },
      }),
      providers(),
      engines(),
      'ja',
    );
    expect(degraded.decision).toBe('degradedFallback');
    expect(degraded.modelRef).toBe('local:local-medium');

    const fallback = resolvePreviewAsrRoute(settings(), providers(), engines(), null);
    expect(fallback).toMatchObject({ decision: 'defaultFallback', langParam: null });

    const override = resolvePreviewAsrRoute(
      settings(),
      providers(),
      engines(),
      'ja',
      'cloud:groq',
    );
    expect(override).toMatchObject({ decision: 'nodeOverride', modelRef: 'cloud:groq' });
  });

  it('treats an untested cloud provider as unverified and a probed one as ready', () => {
    const dto = providers();
    const base = settings({
      asr_fallback_model_ref: 'cloud:groq',
      default_llm_provider_id: 'openai',
    });
    const withLlm = verifiedLlmSettings(base, dto);

    const unverified = evaluateReadiness(
      input({ settings: withLlm, providers: dto, engineStatus: engines() }),
    );
    expect(unverified.asr.status).toBe('unverified');
    expect(unverified.badgeTone).toBe('pending');

    const verified = evaluateReadiness(
      input({
        settings: {
          ...withLlm,
          verified_provider_fingerprints: {
            ...withLlm.verified_provider_fingerprints,
            [providerFingerprintKey('asr', 'groq')]: {
              fingerprint: computeProviderFingerprint({
                kind: 'asr',
                providerId: 'groq',
                baseUrl: dto.asr_providers[0].base_url,
                model: dto.asr_providers[0].model,
                apiKeyFingerprint: dto.asr_providers[0].api_key_fingerprint,
                draftApiKey: '',
                proxyUrl: null,
              }),
              verified_at: '2026-12-06T00:00:00Z',
              timestamp_granularity: 'word',
            } satisfies VerifiedProviderRecord,
          },
        },
        providers: dto,
      }),
    );
    expect(verified.asr.status).toBe('ready');
    expect(verified.allReady).toBe(true);
  });

  it('invalidates a saved verification as soon as the endpoint, model, key or proxy changes', () => {
    const dto = providers();
    const base = verifiedLlmSettings(
      settings({ asr_fallback_model_ref: 'cloud:groq' }),
      dto,
    );
    const verifiedAsr = {
      ...base,
      verified_provider_fingerprints: {
        ...base.verified_provider_fingerprints,
        [providerFingerprintKey('asr', 'groq')]: {
          fingerprint: computeProviderFingerprint({
            kind: 'asr',
            providerId: 'groq',
            baseUrl: dto.asr_providers[0].base_url,
            model: dto.asr_providers[0].model,
            apiKeyFingerprint: dto.asr_providers[0].api_key_fingerprint,
            draftApiKey: '',
            proxyUrl: null,
          }),
          verified_at: '2026-12-06T00:00:00Z',
          timestamp_granularity: null,
        } satisfies VerifiedProviderRecord,
      },
    };

    expect(evaluateReadiness(input({ settings: verifiedAsr, providers: dto })).asr.status).toBe(
      'ready',
    );

    // A new shared proxy alone must invalidate the previous probe.
    expect(
      evaluateReadiness(
        input({
          settings: { ...verifiedAsr, proxy_url: 'http://127.0.0.1:7890' },
          providers: dto,
        }),
      ).asr.status,
    ).toBe('unverified');

    // Editing the endpoint has the same effect.
    const editedProviders = providers({
      asr_providers: [{ ...dto.asr_providers[0], base_url: 'https://api.groq.com/v2' }],
    });
    expect(
      evaluateReadiness(input({ settings: verifiedAsr, providers: editedProviders })).asr.status,
    ).toBe('unverified');
  });

  it('surfaces failed probes and checking state with the amber/rose tones', () => {
    const dto = providers();
    const base = verifiedLlmSettings(
      settings({ asr_fallback_model_ref: 'cloud:groq' }),
      dto,
    );
    const key = providerFingerprintKey('asr', 'groq');

    const failed = evaluateReadiness(
      input({ settings: base, providers: dto, failedErrors: { [key]: 'other' } }),
    );
    expect(failed.asr.status).toBe('failed');
    expect(failed.failedCount).toBe(1);
    expect(failed.badgeTone).toBe('failed');

    const checking = evaluateReadiness(
      input({ settings: base, providers: dto, testingIds: { [key]: true } }),
    );
    expect(checking.asr.status).toBe('checking');
    expect(checking.badgeTone).toBe('pending');
  });

  it('marks missing required cloud fields and missing providers as missing', () => {
    const dto = providers();
    const base = settings({ asr_fallback_model_ref: 'cloud:groq' });

    const noKey = evaluateReadiness(
      input({ settings: base, providers: providers({ asr_providers: [] }) }),
    );
    expect(noKey.asr.status).toBe('missing');
    expect(noKey.asr.reason).toBe('asrNoProvider');

    const incomplete = evaluateReadiness(
      input({
        settings: base,
        providers: providers({
          asr_providers: [{ ...dto.asr_providers[0], has_api_key: false }],
        }),
      }),
    );
    expect(incomplete.asr.status).toBe('missing');
    expect(incomplete.asr.reason).toBe('asrIncomplete');
    expect(incomplete.asr.params?.fields).toContain('apiKey');
  });

  it('accepts a locally hosted LLM without an API key', () => {
    const dto = providers({
      llm_providers: [
        {
          id: 'ollama',
          name: 'Ollama (Local)',
          base_url: 'http://127.0.0.1:11434/v1',
          has_api_key: false,
          api_key_fingerprint: null,
          default_model_id: 'qwen2.5:14b',
          enabled: true,
          models: [
            {
              id: 'qwen2.5:14b',
              display_name: 'Qwen 2.5 14B',
              supports_thinking: false,
              is_local_free: true,
              pricing: null,
            },
          ],
        },
      ],
    });
    const base = settings({
      default_llm_provider_id: 'ollama',
      default_llm_model_id: 'qwen2.5:14b',
    });

    const unverified = evaluateReadiness(input({ settings: base, providers: dto }));
    expect(unverified.llm.status).toBe('unverified');
    expect(unverified.llm.reason).not.toBe('llmIncomplete');

    const verified = evaluateReadiness(
      input({
        settings: {
          ...base,
          verified_provider_fingerprints: {
            [providerFingerprintKey('llm', 'ollama')]: {
              fingerprint: computeProviderFingerprint({
                kind: 'llm',
                providerId: 'ollama',
                baseUrl: 'http://127.0.0.1:11434/v1',
                model: 'qwen2.5:14b',
                apiKeyFingerprint: null,
                draftApiKey: '',
                proxyUrl: null,
              }),
              verified_at: '2026-12-06T00:00:00Z',
              timestamp_granularity: null,
            } satisfies VerifiedProviderRecord,
          },
        },
        providers: dto,
      }),
    );
    expect(verified.llm.status).toBe('ready');
    expect(verified.allReady).toBe(true);
  });

  it('downgrades the LLM dimension to optional when source-only subtitles are enabled', () => {
    const dto = providers();
    const base = verifiedLlmSettings(settings(), dto);
    const snapshot = evaluateReadiness(
      input({
        settings: { ...base, llm_skip_mode: true, verified_provider_fingerprints: {} },
        providers: providers({ llm_providers: [] }),
      }),
    );
    expect(snapshot.llm.status).toBe('optional');
    expect(snapshot.llm.reason).toBe('llmSkipped');
    expect(snapshot.allReady).toBe(true);
    expect(snapshot.pendingCount).toBe(0);
  });

  it('isCloudAsrProviderVerified judges each provider by its own fingerprint', () => {
    const dto = providers();
    const groq = dto.asr_providers[0];
    // Fallback is the LOCAL model, yet the cloud provider used by a route can be verified.
    const routed = verifiedLlmSettings(settings(), dto);
    expect(isCloudAsrProviderVerified(routed, groq)).toBe(false);

    const verified = {
      ...routed,
      verified_provider_fingerprints: {
        ...routed.verified_provider_fingerprints,
        [providerFingerprintKey('asr', groq.id)]: {
          fingerprint: computeProviderFingerprint({
            kind: 'asr',
            providerId: groq.id,
            baseUrl: groq.base_url,
            model: groq.model,
            apiKeyFingerprint: groq.api_key_fingerprint,
            draftApiKey: '',
            proxyUrl: null,
          }),
          verified_at: '2026-12-12T00:00:00Z',
          timestamp_granularity: null,
        } satisfies VerifiedProviderRecord,
      },
    };
    expect(isCloudAsrProviderVerified(verified, groq)).toBe(true);

    // Editing the proxy invalidates this provider only, without touching readiness.asr.
    expect(
      isCloudAsrProviderVerified({ ...verified, proxy_url: 'http://127.0.0.1:7890' }, groq),
    ).toBe(false);
  });

  it('fingerprints are stable across whitespace/trailing slashes and change on drafts', () => {
    const base = {
      kind: 'llm' as const,
      providerId: 'openai',
      baseUrl: 'https://api.openai.com/v1/',
      model: 'gpt-4o-mini',
      apiKeyFingerprint: 'a1b2c3d4',
      draftApiKey: '',
      proxyUrl: null,
    };
    expect(computeProviderFingerprint(base)).toBe(
      computeProviderFingerprint({
        ...base,
        providerId: ' openai ',
        baseUrl: 'https://api.openai.com/v1',
      }),
    );
    expect(computeProviderFingerprint({ ...base, draftApiKey: 'sk-new-key' })).not.toBe(
      computeProviderFingerprint(base),
    );
    expect(computeProviderFingerprint({ ...base, proxyUrl: 'http://127.0.0.1:7890' })).not.toBe(
      computeProviderFingerprint(base),
    );
  });
});
