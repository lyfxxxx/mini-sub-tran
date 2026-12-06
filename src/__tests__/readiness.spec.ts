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
  providerFingerprintKey,
  type ReadinessInput,
} from '@/utils/readiness';

function settings(overrides: Partial<AppSettings> = {}): AppSettings {
  return { ...defaultSettingsFallback(), ...overrides };
}

function engines(overrides: Partial<EngineStatusDto> = {}): EngineStatusDto {
  return {
    ffmpeg_available: true,
    ffmpeg_path: '/bin/ffmpeg',
    ffprobe_available: true,
    ffprobe_path: '/bin/ffprobe',
    whisper_bin_available: true,
    whisper_bin_path: '/bin/whisper-cli',
    cpu_whisper_bin_available: true,
    cpu_whisper_bin_path: '/bin/whisper-cli-cpu',
    whisper_model_available: true,
    whisper_model_path: '/models/ggml-medium-q5_0.bin',
    whisper_model_name: 'medium',
    available_encoders: ['software_libx264'],
    ...overrides,
  };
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
  });

  it('reports missing local whisper binary or model under local ASR mode', () => {
    const noBin = evaluateReadiness(
      input({ engineStatus: engines({ whisper_bin_available: false, whisper_bin_path: null }) }),
    );
    expect(noBin.asr.status).toBe('missing');
    expect(noBin.asr.params?.items).toContain('whisper-cli');

    const noModel = evaluateReadiness(
      input({
        engineStatus: engines({ whisper_model_available: false, whisper_model_path: null }),
      }),
    );
    expect(noModel.asr.status).toBe('missing');
    expect(noModel.asr.params?.items).toContain('model');
  });

  it('treats an untested cloud provider as unverified and a probed one as ready', () => {
    const dto = providers();
    const base = settings({
      active_asr_mode: 'cloud',
      active_cloud_asr_id: 'groq',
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
      settings({ active_asr_mode: 'cloud', active_cloud_asr_id: 'groq' }),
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
      settings({ active_asr_mode: 'cloud', active_cloud_asr_id: 'groq' }),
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
    const base = settings({ active_asr_mode: 'cloud', active_cloud_asr_id: 'groq' });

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
