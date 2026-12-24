import {
  CoreClientError,
  type ApiClient,
  type UnsubscribeFn,
} from '@/api/client';
import type {
  AppSettings,
  AsrProviderDto,
  CacheStatsDto,
  CostUpdatedEvent,
  Currency,
  CurrencyAmount,
  AsrRouteTrace,
  ConfiguredLocalModel,
  DeleteTaskResult,
  DirCheckDto,
  DownloadableAssetDto,
  DownloadAssetRequest,
  DownloadProgressEvent,
  EngineStatusDto,
  ExchangeRatesSnapshot,
  GgmlHeaderInfo,
  HardwareProfileDto,
  ImportAssetResultDto,
  InvalidationReason,
  NetworkRegionDto,
  ExportProgressEvent,
  LlmNodeConfig,
  LlmProviderDto,
  MediaProbe,
  ModelPricing,
  NodeRunRecord,
  NodeStatusEvent,
  PipelineNode,
  ProofreadDocDto,
  ProvidersDto,
  StepCostSummary,
  StepDetailView,
  SubtitleCue,
  SubtitleDocument,
  SubtitleStyleTemplate,
  SystemFont,
  TaskCostSummary,
  TaskDetailDto,
  TaskHistoryItem,
  TaskProgressEvent,
  TaskRecord,
  TokenUsage,
  WorkflowPreset,
  WorkflowSnapshot,
} from '@/bindings';
import { evaluateSubtitleQualityMock } from '@/mocks/qualityMock';
import {
  computeProviderFingerprint,
  normalizeRouteLangKey,
  parseModelRef,
  providerFingerprintKey,
} from '@/utils/readiness';

export interface MockApiOptions {
  stepDelayMs?: number;
  /** Forces a readiness/onboarding scenario instead of reading `?mockState=` from the URL. */
  scenario?: MockScenario;
  /** Seeds `task-1` with N synthetic cues so E2E virtualisation gates can stress 10k rows. */
  cueCount?: number;
}

/** Readiness/onboarding scenarios selectable with `?mockState=` (Playwright gates). */
export type MockScenario =
  | 'fresh'
  | 'unready'
  | 'cloud-unverified'
  | 'failed'
  | 'missing-cli'
  | 'missing-ja-bin'
  | 'unverified-cloud-ja';

const MOCK_SCENARIOS: readonly MockScenario[] = [
  'fresh',
  'unready',
  'cloud-unverified',
  'failed',
  'missing-cli',
  'missing-ja-bin',
  'unverified-cloud-ja',
];

/** Reads `?mockState=fresh|unready|cloud-unverified|failed`; absent means "fully ready". */
function readMockScenarioFromUrl(): MockScenario | null {
  if (typeof window === 'undefined') {
    return null;
  }
  const raw = new URLSearchParams(window.location.search).get('mockState');
  if (!raw) {
    return null;
  }
  const normalized = raw.trim().toLowerCase();
  return (MOCK_SCENARIOS as readonly string[]).includes(normalized)
    ? (normalized as MockScenario)
    : null;
}

/**
 * Applies a scenario on top of the green default state.
 *
 * The default (no `?mockState=`) is deliberately untouched so the 20+ existing E2E/unit specs keep
 * seeing a fully configured workspace.
 */
function applyMockScenario(
  scenario: MockScenario,
  baseSettings: AppSettings,
  baseProviders: ProvidersDto,
): { settings: AppSettings; providers: ProvidersDto } {
  const settings: AppSettings = clone(baseSettings);
  const providers: ProvidersDto = clone(baseProviders);

  if (scenario === 'missing-cli') {
    // The local engine is gone: the pool stays visible, every local row is flagged missing.
    return {
      settings: {
        ...settings,
        onboarding_completed: true,
        local_asr: {
          ...settings.local_asr,
          whisper_bin_path: null,
          cpu_whisper_bin_path: null,
        },
      },
      providers,
    };
  }
  if (scenario === 'missing-ja-bin') {
    return {
      settings: { ...settings, onboarding_completed: true },
      providers,
    };
  }
  if (scenario === 'unverified-cloud-ja') {
    const withoutAsr: AppSettings['verified_provider_fingerprints'] = {
      ...settings.verified_provider_fingerprints,
    };
    delete withoutAsr[providerFingerprintKey('asr', 'groq-whisper')];
    return {
      settings: {
        ...settings,
        onboarding_completed: true,
        asr_language_routes: {
          ...settings.asr_language_routes,
          ja: { model_ref: 'cloud:groq-whisper', lock_detected_language: true, enabled: true },
        },
        verified_provider_fingerprints: withoutAsr,
      },
      providers,
    };
  }

  switch (scenario) {
    case 'fresh':
      return {
        settings: {
          ...settings,
          onboarding_completed: false,
          ffmpeg_path: null,
          ffprobe_path: null,
          local_asr: {
            ...settings.local_asr,
            whisper_bin_path: null,
            cpu_whisper_bin_path: null,
            model_path: null,
          },
          configured_local_models: [],
          asr_fallback_model_ref: null,
          asr_language_routes: {},
          dedicated_probe_model_path: null,
          verified_provider_fingerprints: {},
        },
        providers,
      };
    case 'unready':
      return {
        settings: {
          ...settings,
          onboarding_completed: true,
          ffmpeg_path: null,
          ffprobe_path: null,
        },
        providers,
      };
    case 'cloud-unverified': {
      const withoutAsr: AppSettings['verified_provider_fingerprints'] = {
        ...settings.verified_provider_fingerprints,
      };
      if (settings.active_cloud_asr_id) {
        delete withoutAsr[providerFingerprintKey('asr', settings.active_cloud_asr_id)];
      }
      return {
        settings: {
          ...settings,
          onboarding_completed: true,
          active_asr_mode: 'cloud',
          asr_fallback_model_ref: 'cloud:groq-whisper',
          verified_provider_fingerprints: withoutAsr,
        },
        providers,
      };
    }
    case 'failed':
      return {
        settings: {
          ...settings,
          onboarding_completed: true,
          active_asr_mode: 'cloud',
          asr_fallback_model_ref: 'cloud:groq-whisper',
          verified_provider_fingerprints: {},
        },
        providers,
      };
    default:
      return { settings, providers };
  }
}

/** Reads `?mockCues=<n>` so Playwright can seed large subtitle documents without custom fixtures. */
function readMockCueCountFromUrl(): number | undefined {
  if (typeof window === 'undefined') {
    return undefined;
  }
  const raw = new URLSearchParams(window.location.search).get('mockCues');
  if (!raw) {
    return undefined;
  }
  const parsed = Number.parseInt(raw, 10);
  if (!Number.isFinite(parsed) || parsed <= 0) {
    return undefined;
  }
  return Math.min(parsed, 20_000);
}

/**
 * Builds deterministic synthetic cues: every 10th cue is time-inverted so the quality
 * warning count is exactly `floor(count / 10)` and knows no other rule fires.
 */
function buildBulkCues(count: number): SubtitleCue[] {
  const cues: SubtitleCue[] = [];
  for (let i = 1; i <= count; i += 1) {
    const start = (i - 1) * 2_500;
    const inverted = i % 10 === 0;
    cues.push({
      id: i,
      start_ms: inverted ? start + 2_000 : start,
      end_ms: inverted ? start + 100 : start + 2_000,
      source_text: `line ${i}`,
      target_text: `第${i}条中文字幕`,
      words: null,
    });
  }
  return cues;
}

interface MockTaskState {
  task: TaskRecord;
  batchName: string | null;
  nodeRuns: NodeRunRecord[];
  stepInputs: Record<string, SubtitleDocument | null>;
  stepOutputs: Record<string, SubtitleDocument | null>;
  proofreadDoc: SubtitleDocument;
  hasManualProofreadEdits: boolean;
  invalidatedFrom: number | null;
  invalidationReason: InvalidationReason | null;
  cancelled: boolean;
  cacheBytes: number;
}

const PRE_RUN_RAW_TOKENS_PER_MIN_MIN = 120;
const PRE_RUN_RAW_TOKENS_PER_MIN_MAX = 240;
const PRE_RUN_CUES_PER_MIN_MIN = 11;
const PRE_RUN_CUES_PER_MIN_MAX = 26;
const PRE_RUN_WORDS_PER_MIN_MIN = 110;
const PRE_RUN_WORDS_PER_MIN_MAX = 210;
const CHAT_MESSAGE_FRAMING_TOKENS = 8;
// Compact protocol: each cue is one `"<n>":"<text>"` pair, so only a short key remains overhead.
const CUE_IN_JSON_TOKENS = 2.6;
const CUE_BILINGUAL_TARGET_JSON_TOKENS = 2.0;
const CUE_DRAFT_JSON_TOKENS = 2.0;
const CUE_OUT_JSON_MIN_TOKENS = 2.2;
const CUE_OUT_JSON_MAX_TOKENS = 3.2;
// Patch answers only list the cues that changed.
const PROOFREAD_PATCH_RATIO_MIN = 0.15;
const PROOFREAD_PATCH_RATIO_MAX = 0.3;
const REFINE_PATCH_RATIO_MIN = 0.2;
const REFINE_PATCH_RATIO_MAX = 0.45;
// Compact protocol envelope: `{"c":{}}` first, `{"prev":[],"c":{}}` afterwards.
const BATCH_ENV_FIRST_TOKENS = 6.0;
const BATCH_ENV_CONT_TOKENS = 10.0;
const BATCH_OUT_ENV_TOKENS = 4.0;
const TRANSFORM_RETRY_MAX_FACTOR = 1.06;
const SPLIT_WORDS_PER_BATCH_UNIT = 6;
const SPLIT_MIN_WORDS_PER_BATCH = 60;
const SPLIT_MAX_WORDS_PER_BATCH = 180;
// Deterministic local pre-segmentation fixes the clean short stretches for free.
const SPLIT_LOCAL_SHARE_MIN = 0.25;
const SPLIT_LOCAL_SHARE_MAX = 0.5;
const SPLIT_BOUNDARY_FILL_RATIO = 0.82;
const SPLIT_STREAM_TOKENS_PER_WORD_MIN = 1.95;
const SPLIT_STREAM_TOKENS_PER_WORD_MAX = 2.15;
const SPLIT_OUT_ENV_TOKENS = 5.0;
const SPLIT_LINE_BREAK_TOKENS_MIN = 1.6;
const SPLIT_LINE_BREAK_TOKENS_MAX = 2.4;
const SPLIT_RETRY_MAX_FACTOR = 1.1;
const THINKING_OUTPUT_MIN_MULTIPLIER = 1.5;
const THINKING_OUTPUT_MAX_MULTIPLIER = 2.8;
const CACHE_MIN_PREFIX_TOKENS = 64.0;
const WARM_CACHE_HIT_RATIO = 0.6;
const WARMUP_MIN_BATCHES = 6;
const TOKENS_PER_MILLION = 1_000_000;
const MS_PER_MINUTE = 60_000;

function clone<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

function nowIso(): string {
  return new Date().toISOString();
}

function fileBasename(filePath: string): string {
  const parts = filePath.split(/[/\\]/).filter(Boolean);
  return parts.at(-1) || filePath;
}

/** Mirrors the backend normalization: `ggml-small-q5_1.bin` -> `small`. */
function normalizeWhisperModelName(fileName: string): string {
  const key = fileName
    .replace(/\.bin$/i, '')
    .trim()
    .toLowerCase()
    .replace(/_/g, '-')
    .replace(/^ggml-/, '');
  return key.replace(/-q\d+(-\d+)?$/, '');
}

function defaultBuiltinNodes(): Record<string, PipelineNode> {
  return {
    extract_audio: {
      id: 'extract_audio',
      name: 'Extract Audio',
      i18n_key: 'workflow.node.extract_audio',
      kind: 'extract_audio',
      enabled: true,
      llm_config: null,
    },
    asr: {
      id: 'asr',
      name: 'Speech Recognition',
      i18n_key: 'workflow.node.asr',
      kind: 'asr',
      enabled: true,
      llm_config: null,
    },
    smart_split: {
      id: 'smart_split',
      name: 'Smart Split',
      i18n_key: 'workflow.node.smart_split',
      kind: 'smart_split',
      enabled: true,
      llm_config: {
        io_mode: 'source_to_source',
        strategy: 'single_pass',
        prompt_template:
          'Split long transcripts into natural, readable subtitle segments along punctuation and semantic boundaries without altering words. {{context}}',
        model_override_id: null,
        temperature: 0.1,
        batch_size: 30,
        concurrency: 3,
        max_line_chars: 42,
        thinking_enabled: false,
      },
    },
    proofread_source: {
      id: 'proofread_source',
      name: 'Source Proofread',
      i18n_key: 'workflow.node.proofread',
      kind: 'llm_transform',
      enabled: true,
      llm_config: {
        io_mode: 'source_to_source',
        strategy: 'single_pass',
        prompt_template:
          'Fix ASR typos, punctuation and capitalization in the source subtitles; keep the exact cue meaning and the original language, and correct real-word homophones that are clearly wrong in context. {{context}}',
        model_override_id: null,
        temperature: 0.1,
        batch_size: 40,
        concurrency: 3,
        max_line_chars: null,
        thinking_enabled: false,
      },
    },
    translate: {
      id: 'translate',
      name: 'Translate',
      i18n_key: 'workflow.node.translate',
      kind: 'llm_transform',
      enabled: true,
      llm_config: {
        io_mode: 'source_to_target',
        strategy: 'single_pass',
        prompt_template:
          'Translate each subtitle cue concisely and naturally into {{target_language}}. {{context}}',
        model_override_id: null,
        temperature: 0.3,
        batch_size: 40,
        concurrency: 3,
        max_line_chars: null,
        thinking_enabled: false,
      },
    },
    reflection_translate: {
      id: 'reflection_translate',
      name: 'Reflection Translate',
      i18n_key: 'workflow.node.reflection_translate',
      kind: 'llm_transform',
      enabled: true,
      llm_config: {
        io_mode: 'source_to_target',
        strategy: 'two_pass_reflection',
        prompt_template:
          'Translate each subtitle cue into {{target_language}} with faithful terminology, then critique and polish phrasing for natural subtitle readability. {{context}}',
        model_override_id: null,
        temperature: 0.3,
        batch_size: 40,
        concurrency: 3,
        max_line_chars: null,
        thinking_enabled: false,
      },
    },
  };
}

function createBuiltinPresets(): WorkflowPreset[] {
  const n = defaultBuiltinNodes();
  const created = '2026-01-01T00:00:00Z';
  return [
    {
      id: 'preset-fast',
      name: '极速直译',
      i18n_key: 'workflow.preset.fast',
      description: 'Extract audio, transcribe, and translate directly in a single pass.',
      is_builtin: true,
      nodes: clone([n.extract_audio, n.asr, n.translate]),
      created_at: created,
    },
    {
      id: 'preset-default',
      name: '默认精翻',
      i18n_key: 'workflow.preset.default',
      description: 'Smart split + source proofreading + single-pass translation.',
      is_builtin: true,
      nodes: clone([n.extract_audio, n.asr, n.smart_split, n.proofread_source, n.translate]),
      created_at: created,
    },
    {
      id: 'preset-reflection',
      name: '高质量反思精翻',
      i18n_key: 'workflow.preset.reflection',
      description: 'Smart split + source proofreading + two-pass reflection translation.',
      is_builtin: true,
      nodes: clone([
        n.extract_audio,
        n.asr,
        n.smart_split,
        n.proofread_source,
        n.reflection_translate,
      ]),
      created_at: created,
    },
  ];
}

function createBuiltinStyles(): SubtitleStyleTemplate[] {
  const font = 'Microsoft YaHei';
  return [
    {
      id: 'style-classic',
      name: '经典白字黑描边',
      i18n_key: 'style.template.classic',
      is_builtin: true,
      bilingual_order: 'target_top',
      margin_bottom: 48,
      line_spacing: 6,
      alignment: 2,
      primary: {
        font_name: font,
        font_size: 52,
        primary_color: '#FFFFFF',
        outline_color: '#000000',
        outline_width: 2.2,
        shadow_depth: 1.0,
        background_color: null,
        background_opacity: 0.0,
        bold: true,
        italic: false,
      },
      secondary: {
        font_name: font,
        font_size: 34,
        primary_color: '#D1D5DB',
        outline_color: '#000000',
        outline_width: 1.6,
        shadow_depth: 1.0,
        background_color: null,
        background_opacity: 0.0,
        bold: false,
        italic: false,
      },
    },
    {
      id: 'style-cinema',
      name: '电影黄白双色',
      i18n_key: 'style.template.cinema',
      is_builtin: true,
      bilingual_order: 'target_top',
      margin_bottom: 56,
      line_spacing: 8,
      alignment: 2,
      primary: {
        font_name: font,
        font_size: 54,
        primary_color: '#FACC15',
        outline_color: '#111827',
        outline_width: 2.4,
        shadow_depth: 2.0,
        background_color: null,
        background_opacity: 0.0,
        bold: true,
        italic: false,
      },
      secondary: {
        font_name: font,
        font_size: 32,
        primary_color: '#F3F4F6',
        outline_color: '#000000',
        outline_width: 1.4,
        shadow_depth: 1.5,
        background_color: null,
        background_opacity: 0.0,
        bold: false,
        italic: true,
      },
    },
    {
      id: 'style-boxed',
      name: '播客暗底框',
      i18n_key: 'style.template.boxed',
      is_builtin: true,
      bilingual_order: 'target_top',
      margin_bottom: 52,
      line_spacing: 12,
      alignment: 2,
      primary: {
        font_name: font,
        font_size: 48,
        primary_color: '#FFFFFF',
        outline_color: '#111827',
        outline_width: 0.0,
        shadow_depth: 0.0,
        background_color: '#111827',
        background_opacity: 0.78,
        bold: true,
        italic: false,
      },
      secondary: {
        font_name: font,
        font_size: 32,
        primary_color: '#CBD5E1',
        outline_color: '#111827',
        outline_width: 0.0,
        shadow_depth: 0.0,
        background_color: '#111827',
        background_opacity: 0.62,
        bold: false,
        italic: false,
      },
    },
    {
      id: 'style-minimal',
      name: '极简清晰',
      i18n_key: 'style.template.minimal',
      is_builtin: true,
      bilingual_order: 'target_top',
      margin_bottom: 54,
      line_spacing: 10,
      alignment: 2,
      primary: {
        font_name: font,
        font_size: 50,
        primary_color: '#F8FAFC',
        outline_color: '#000000',
        outline_width: 0.6,
        shadow_depth: 2.5,
        background_color: null,
        background_opacity: 0.0,
        bold: false,
        italic: false,
      },
      secondary: {
        font_name: font,
        font_size: 34,
        primary_color: '#E2E8F0',
        outline_color: '#000000',
        outline_width: 0.4,
        shadow_depth: 2.0,
        background_color: null,
        background_opacity: 0.0,
        bold: false,
        italic: false,
      },
    },
    {
      id: 'style-broadcast',
      name: '新闻高对比',
      i18n_key: 'style.template.broadcast',
      is_builtin: true,
      bilingual_order: 'target_top',
      margin_bottom: 56,
      line_spacing: 8,
      alignment: 2,
      primary: {
        font_name: font,
        font_size: 48,
        primary_color: '#FDE047',
        outline_color: '#000000',
        outline_width: 1.0,
        shadow_depth: 0.0,
        background_color: '#0F172A',
        background_opacity: 0.85,
        bold: true,
        italic: false,
      },
      secondary: {
        font_name: font,
        font_size: 32,
        primary_color: '#FFFFFF',
        outline_color: '#000000',
        outline_width: 0.8,
        shadow_depth: 0.0,
        background_color: '#0F172A',
        background_opacity: 0.75,
        bold: false,
        italic: false,
      },
    },
    {
      id: 'style-bilingual-study',
      name: '双语学习',
      i18n_key: 'style.template.bilingual_study',
      is_builtin: true,
      bilingual_order: 'source_top',
      margin_bottom: 52,
      line_spacing: 10,
      alignment: 2,
      primary: {
        font_name: font,
        font_size: 38,
        primary_color: '#93C5FD',
        outline_color: '#0F172A',
        outline_width: 0.0,
        shadow_depth: 0.0,
        background_color: '#0F172A',
        background_opacity: 0.64,
        bold: false,
        italic: false,
      },
      secondary: {
        font_name: font,
        font_size: 44,
        primary_color: '#FFFFFF',
        outline_color: '#0F172A',
        outline_width: 0.0,
        shadow_depth: 0.0,
        background_color: '#0F172A',
        background_opacity: 0.76,
        bold: true,
        italic: false,
      },
    },
    {
      id: 'style-vertical-short',
      name: '竖屏短视频',
      i18n_key: 'style.template.vertical_short',
      is_builtin: true,
      bilingual_order: 'target_top',
      margin_bottom: 96,
      line_spacing: 10,
      alignment: 2,
      primary: {
        font_name: font,
        font_size: 56,
        primary_color: '#FFFFFF',
        outline_color: '#000000',
        outline_width: 2.8,
        shadow_depth: 2.0,
        background_color: null,
        background_opacity: 0.0,
        bold: true,
        italic: false,
      },
      secondary: {
        font_name: font,
        font_size: 36,
        primary_color: '#FDE047',
        outline_color: '#000000',
        outline_width: 2.2,
        shadow_depth: 1.5,
        background_color: null,
        background_opacity: 0.0,
        bold: true,
        italic: false,
      },
    },
  ];
}

function createInitialSettings(): AppSettings {
  return {
    ui_language: 'system',
    default_target_language: 'zh-CN',
    theme_mode: 'system',
    accent_color: '#007AFF',
    default_export_dir: null,
    default_export_format: 'ass',
    default_llm_provider_id: 'openai',
    default_llm_model_id: 'gpt-4o-mini',
    active_asr_mode: 'local',
    active_cloud_asr_id: 'groq-whisper',
    local_asr: {
      whisper_bin_path: '/mock/bin/whisper-cli',
      cpu_whisper_bin_path: '/mock/bin/whisper-cli-cpu',
      model_path: '/mock/models/ggml-medium-q5_0.bin',
      model_name: 'medium',
      backend: 'auto',
      threads: 4,
    },
    ffmpeg_path: '/mock/bin/ffmpeg',
    ffprobe_path: '/mock/bin/ffprobe',
    cloud_concurrency: 3,
    github_mirror_prefix: null,
    hf_mirror_base: null,
    proxy_url: null,
    usd_to_cny_rate: null,
    minimize_to_tray_on_close: true,
    onboarding_completed: true,
    llm_skip_mode: false,
    verified_provider_fingerprints: {},
    asr_routing_migrated: true,
    whisper_cli_download_dir: null,
    model_download_dir: null,
    probe_download_dir: null,
    dedicated_probe_model_path: '/mock/assets/probe/ggml-base-q5_1.bin',
    configured_local_models: createInitialLocalModels(),
    asr_fallback_model_ref: 'local:mock-medium',
    asr_auto_pre_detect: true,
    asr_language_routes: {
      ja: { model_ref: 'local:mock-kotoba', lock_detected_language: true, enabled: true },
      en: { model_ref: 'cloud:groq-whisper', lock_detected_language: true, enabled: true },
    },
    display_currency: null,
    exchange_rates: null,
    manual_exchange_rates: {},
    use_manual_exchange_rates: false,
  };
}

function createBuiltinExchangeRates(isFallback = true): ExchangeRatesSnapshot {
  return {
    base: 'usd',
    rates: {
      USD: 1.0,
      CNY: 7.25,
      EUR: 0.92,
      JPY: 154.0,
      GBP: 0.79,
      HKD: 7.81,
      TWD: 32.5,
      KRW: 1390.0,
      CAD: 1.38,
      AUD: 1.52,
      SGD: 1.34,
    },
    updated_at: '2026-12-13T00:00:00Z',
    source: isFallback ? 'builtin' : 'frankfurter+open.er-api',
    is_fallback: isFallback,
  };
}

/** Mock-key fingerprints: stable fake SHAs, never derived from real secrets. */
const MOCK_LLM_KEY_FINGERPRINT = 'a1b2c3d4';
const MOCK_ASR_KEY_FINGERPRINT = '5e6f7a8b';

/**
 * Seeds the "everything already verified" fingerprint records so the default mock state is fully
 * ready — existing E2E and unit tests must keep seeing a green workspace.
 */
function seedVerifiedFingerprints(
  settings: AppSettings,
  providers: ProvidersDto,
): AppSettings {
  const records: Record<string, { fingerprint: string; verified_at: string; timestamp_granularity: null }> = {};
  const llm = providers.llm_providers.find((p) => p.id === settings.default_llm_provider_id);
  if (llm) {
    records[providerFingerprintKey('llm', llm.id)] = {
      fingerprint: computeProviderFingerprint({
        kind: 'llm',
        providerId: llm.id,
        baseUrl: llm.base_url,
        model: settings.default_llm_model_id ?? llm.default_model_id ?? '',
        apiKeyFingerprint: llm.api_key_fingerprint,
        draftApiKey: '',
        proxyUrl: settings.proxy_url,
      }),
      verified_at: '2026-01-01T00:00:00Z',
      timestamp_granularity: null,
    };
  }
  const asr = providers.asr_providers.find((p) => p.id === settings.active_cloud_asr_id);
  if (asr) {
    records[providerFingerprintKey('asr', asr.id)] = {
      fingerprint: computeProviderFingerprint({
        kind: 'asr',
        providerId: asr.id,
        baseUrl: asr.base_url,
        model: asr.model,
        apiKeyFingerprint: asr.api_key_fingerprint,
        draftApiKey: '',
        proxyUrl: settings.proxy_url,
      }),
      verified_at: '2026-01-01T00:00:00Z',
      timestamp_granularity: null,
    };
  }
  return { ...settings, verified_provider_fingerprints: records };
}

function createInitialProviders(): ProvidersDto {
  return {
    llm_providers: [
      {
        id: 'openai',
        name: 'OpenAI',
        base_url: 'https://api.openai.com/v1',
        has_api_key: true,
        api_key_fingerprint: MOCK_LLM_KEY_FINGERPRINT,
        default_model_id: 'gpt-4o-mini',
        enabled: true,
        models: [
          {
            id: 'gpt-4o-mini',
            display_name: 'GPT-4o Mini',
            supports_thinking: false,
            is_local_free: false,
            pricing: {
              input_per_million: 0.15,
              cached_input_per_million: 0.075,
              output_per_million: 0.6,
              currency: 'usd',
            },
          },
          {
            id: 'gpt-4o',
            display_name: 'GPT-4o',
            supports_thinking: false,
            is_local_free: false,
            pricing: {
              input_per_million: 2.5,
              cached_input_per_million: 1.25,
              output_per_million: 10.0,
              currency: 'usd',
            },
          },
        ],
      },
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
    asr_providers: [
      {
        id: 'groq-whisper',
        name: 'Groq Whisper',
        base_url: 'https://api.groq.com/openai/v1',
        model: 'whisper-large-v3-turbo',
        has_api_key: true,
        api_key_fingerprint: MOCK_ASR_KEY_FINGERPRINT,
        max_file_size_bytes: 25 * 1024 * 1024,
        price_per_minute: 0.00067,
        currency: 'usd',
        enabled: true,
      },
    ],
  };
}

/** Mirrors the Rust `EngineStatusDto` snapshot so mock downloads flip readiness immediately. */
/** Default pool for the "fully ready" green workspace: medium fallback + JA route + probe. */
function createInitialLocalModels(): ConfiguredLocalModel[] {
  return [
    {
      id: 'mock-medium',
      display_name: 'medium',
      file_name: 'ggml-medium-q5_0.bin',
      path: '/mock/models/ggml-medium-q5_0.bin',
      size_bytes: 539_201_632,
      source: 'managed',
      quantization: 'Q5_0',
      arch: 'multilingual',
      official_tier: 'medium',
    },
    {
      id: 'mock-kotoba',
      display_name: 'Kotoba JA',
      file_name: 'ggml-kotoba-whisper-bilingual-v1.bin',
      path: '/mock/models/ggml-kotoba-whisper-bilingual-v1.bin',
      size_bytes: 574_041_195,
      source: 'imported',
      quantization: 'Q5_0',
      arch: 'multilingual',
      official_tier: null,
    },
    {
      id: 'mock-base',
      display_name: 'base',
      file_name: 'ggml-base-q5_1.bin',
      path: '/mock/models/ggml-base-q5_1.bin',
      size_bytes: 59_746_816,
      source: 'managed',
      quantization: 'Q5_1',
      arch: 'multilingual',
      official_tier: 'base',
    },
  ];
}

/** Model ids whose files are pretended deleted, driving the "missing file" row state. */
const MOCK_MISSING_MODEL_FILES_BY_SCENARIO: Partial<Record<MockScenario, string[]>> = {
  'missing-ja-bin': ['mock-kotoba'],
};

/** Optional serde-default fields are read through these guards so TS stays strict. */
const mockPool = (settings: AppSettings): ConfiguredLocalModel[] =>
  settings.configured_local_models ?? [];
const mockRoutes = (settings: AppSettings) =>
  settings.asr_language_routes ?? {};
const mockFingerprints = (settings: AppSettings) =>
  settings.verified_provider_fingerprints ?? {};

function buildMockEngineStatus(
  settings: AppSettings,
  missingModelIds: ReadonlySet<string> = new Set(),
): EngineStatusDto {
  const fileExists: Record<string, boolean> = {};
  for (const model of mockPool(settings)) {
    fileExists[model.id] = !missingModelIds.has(model.id);
  }
  const classifySource = (p: string | null | undefined) => {
    if (!p) {
      return null;
    }
    if (p.startsWith('/mock/assets/')) {
      return 'managed' as const;
    }
    if (p === '/mock/bin/ffmpeg' || p === '/mock/bin/ffprobe') {
      return 'system' as const;
    }
    return 'manual' as const;
  };
  return {
    ffmpeg_available: Boolean(settings.ffmpeg_path),
    ffmpeg_path: settings.ffmpeg_path,
    ffmpeg_source: classifySource(settings.ffmpeg_path),
    ffmpeg_version: settings.ffmpeg_path ? '7.1' : null,
    ffprobe_available: Boolean(settings.ffprobe_path),
    ffprobe_path: settings.ffprobe_path,
    ffprobe_source: classifySource(settings.ffprobe_path),
    ffprobe_version: settings.ffprobe_path ? '7.1' : null,
    ffmpeg_supports_libass: Boolean(settings.ffmpeg_path),
    encoder_probes: settings.ffmpeg_path
      ? [
          {
            encoder: 'software_libx264',
            codec_name: 'libx264',
            status: 'fallback',
            probe_duration_ms: 19,
            reason: null,
          },
        ]
      : [],
    whisper_bin_available: Boolean(settings.local_asr.whisper_bin_path),
    whisper_bin_path: settings.local_asr.whisper_bin_path,
    cpu_whisper_bin_available: Boolean(settings.local_asr.cpu_whisper_bin_path),
    cpu_whisper_bin_path: settings.local_asr.cpu_whisper_bin_path,
    whisper_model_available: Boolean(settings.local_asr.model_path),
    whisper_model_path: settings.local_asr.model_path,
    whisper_model_name: settings.local_asr.model_name,
    available_encoders: ['software_libx264'],
    local_model_file_exists: fileExists,
    dedicated_probe_available: Boolean(settings.dedicated_probe_model_path),
    dedicated_probe_path: settings.dedicated_probe_model_path ?? null,
    effective_whisper_cli_dir: settings.whisper_cli_download_dir ?? '/mock/assets/whisper',
    effective_model_download_dir: settings.model_download_dir ?? '/mock/assets/models',
    effective_probe_download_dir:
      settings.probe_download_dir ??
      `${settings.model_download_dir ?? '/mock/assets/models'}/probe`,
    whisper_cli_version: '1.7.4',
  };
}

/**
 * Mirror of the Rust catalog: FFmpeg, whisper-cli and the three main Whisper tiers.
 *
 * Sizes/ids match `assets/manifest.example.json` so E2E assertions stay meaningful.
 */
function buildMockAssetCatalog(settings: AppSettings): DownloadableAssetDto[] {
  const models: DownloadableAssetDto[] = [
    modelRow(
      'ggml-base-q5_1',
      'base',
      'Q5_1',
      59_707_625,
      'fast',
      false,
      false,
      true,
      '74M / 57 MB',
      { 'zh-CN': 'Whisper Base', 'zh-TW': 'Whisper Base', 'en-US': 'Whisper Base', 'ja-JP': 'Whisper Base' },
      settings,
      'general',
      [],
      {
        'zh-CN': 'AUTO 语种预探测专用轻量模型（不出现在转录模型下载列表中）。',
        'zh-TW': 'AUTO 語種預偵測專用輕量模型（不出現在轉錄模型下載清單中）。',
        'en-US': 'Dedicated lightweight model for AUTO language pre-detection.',
        'ja-JP': 'AUTO 言語プリ検出専用の軽量モデルです。',
      },
    ),
    modelRow(
      'ggml-small-q5_1',
      'small',
      'Q5_1',
      190_085_487,
      'fast',
      true,
      false,
      false,
      '244M / 181 MB',
      { 'zh-CN': 'Whisper Small', 'zh-TW': 'Whisper Small', 'en-US': 'Whisper Small', 'ja-JP': 'Whisper Small' },
      settings,
      'general',
      [],
      {
        'zh-CN': '轻量级多语种转录模型，低配或 CPU 设备可用，准确率明显高于 Base。',
        'zh-TW': '輕量級多語種轉錄模型，低配或 CPU 裝置可用，準確率明顯高於 Base。',
        'en-US': 'Compact multilingual transcription model for CPU or entry hardware, clearly better than Base.',
        'ja-JP': 'CPU や軽量環境向けの多言語文字起こしモデル。Base より高精度です。',
      },
    ),
    modelRow(
      'ggml-medium-q5_0',
      'medium',
      'Q5_0',
      539_201_632,
      'balanced',
      true,
      true,
      false,
      '769M / 539 MB',
      { 'zh-CN': 'Whisper Medium', 'zh-TW': 'Whisper Medium', 'en-US': 'Whisper Medium', 'ja-JP': 'Whisper Medium' },
      settings,
      'general',
      ['other'],
      {
        'zh-CN': '支持 99 种语言，4–6 GB 显存或核显设备兼顾速度与精度。',
        'zh-TW': '支援 99 種語言，4–6 GB 顯存或內顯裝置兼顧速度與精度。',
        'en-US': 'Covers 99 languages with a balanced footprint for 4–6 GB GPUs.',
        'ja-JP': '99 言語に対応し、VRAM 4–6 GB 環境で速度と精度を両立します。',
      },
    ),
    modelRow(
      'ggml-large-v3-turbo-q8_0',
      'large-v3-turbo',
      'Q8_0',
      874_188_075,
      'balanced',
      true,
      false,
      false,
      '809M / 834 MB',
      { 'zh-CN': 'Whisper Large v3 Turbo', 'zh-TW': 'Whisper Large v3 Turbo', 'en-US': 'Whisper Large v3 Turbo', 'ja-JP': 'Whisper Large v3 Turbo' },
      settings,
      'general',
      ['zh', 'ko', 'fr', 'es', 'ru', 'pt', 'it', 'yue'],
      {
        'zh-CN': '多语种速度与精度兼顾的主力模型，推理速度约标准 Large v3 的 3 倍。',
        'zh-TW': '多語種速度與精度兼顧的主力模型，推理速度約標準 Large v3 的 3 倍。',
        'en-US': 'Fast multilingual workhorse with roughly 3x the speed of standard Large v3.',
        'ja-JP': '速度と精度のバランスに優れた多言語主力モデル（Large v3 比 約 3 倍高速）。',
      },
    ),
    modelRow(
      'ggml-large-v3-q5_0',
      'large-v3',
      'Q5_0',
      1_081_124_352,
      'flagship',
      true,
      false,
      false,
      '1550M / 1.01 GB',
      { 'zh-CN': 'Whisper Large v3', 'zh-TW': 'Whisper Large v3', 'en-US': 'Whisper Large v3', 'ja-JP': 'Whisper Large v3' },
      settings,
      'general',
      ['en', 'ja', 'ko', 'fr', 'de', 'es', 'ru', 'pt', 'it', 'yue', 'other'],
      {
        'zh-CN': '多语种最高精度模型。Q5_0 量化显著降低显存占用且精度损失极小，推荐优先选择。',
        'zh-TW': '多語種最高精度模型。Q5_0 量化顯著降低顯存佔用且精度損失極小，推薦優先選擇。',
        'en-US': 'Highest multilingual accuracy; Q5_0 quantization saves VRAM with minimal loss.',
        'ja-JP': '最高精度の多言語モデル。Q5_0 量子化で精度を保ちつつ VRAM を節約します。',
      },
    ),
    modelRow(
      'ggml-large-v3',
      'large-v3',
      'FP16',
      3_094_723_852,
      'flagship',
      true,
      false,
      false,
      '1550M / 2.88 GB',
      { 'zh-CN': 'Whisper Large v3', 'zh-TW': 'Whisper Large v3', 'en-US': 'Whisper Large v3', 'ja-JP': 'Whisper Large v3' },
      settings,
      'general',
      [],
      {
        'zh-CN': '全精度无量化版本，理论精度上限最高，体积与显存占用显著大于 Q5_0。',
        'zh-TW': '全精度無量化版本，理論精度上限最高，體積與顯存佔用顯著大於 Q5_0。',
        'en-US': 'Full-precision FP16 build; needs 12 GB+ VRAM and is larger than Q5_0.',
        'ja-JP': '非圧縮 FP16 版。VRAM 12 GB 以上が必要で Q5_0 より大容量です。',
      },
    ),
    modelRow(
      'ggml-belle-whisper-large-v3-zh-q5_0',
      'large-v3',
      'Q5_0',
      1_081_124_352,
      'flagship',
      false,
      false,
      false,
      '1550M / 1.01 GB',
      { 'zh-CN': 'Belle-Whisper-large-v3-zh', 'zh-TW': 'Belle-Whisper-large-v3-zh', 'en-US': 'Belle-Whisper-large-v3-zh', 'ja-JP': 'Belle-Whisper-large-v3-zh' },
      settings,
      'language_specific',
      ['zh'],
      {
        'zh-CN': '强化中文口语、方言口音与标点断句，纯中文场景通常优于通用大模型。',
        'zh-TW': '強化中文口語、方言口音與標點斷句，純中文場景通常優於通用大模型。',
        'en-US': 'Fine-tuned for Mandarin speech, accents, and punctuation segmentation.',
        'ja-JP': '中国語の話し言葉・アクセント・句読点に特化したファインチューニング版。',
      },
    ),
    modelRow(
      'ggml-distil-large-v3',
      'large-v3',
      'FP16',
      524_288_000,
      'balanced',
      false,
      false,
      false,
      '756M / 500 MB',
      { 'zh-CN': 'Distil-Whisper Large v3', 'zh-TW': 'Distil-Whisper Large v3', 'en-US': 'Distil-Whisper Large v3', 'ja-JP': 'Distil-Whisper Large v3' },
      settings,
      'language_specific',
      ['en'],
      {
        'zh-CN': '蒸馏版英文专用模型，速度显著更快且长静音幻觉率更低。',
        'zh-TW': '蒸餾版英文專用模型，速度顯著更快且長靜音幻覺率更低。',
        'en-US': 'Distilled English-only model with faster decoding and fewer hallucinations.',
        'ja-JP': '英語専用の蒸留モデル。高速で無音区間のハルシネーションが少なめです。',
      },
    ),
    modelRow(
      'ggml-kotoba-whisper-v2.0-q5_0',
      'kotoba',
      'Q5_0',
      566_231_040,
      'balanced',
      false,
      false,
      false,
      '756M / 540 MB',
      { 'zh-CN': 'Kotoba-Whisper v2.0', 'zh-TW': 'Kotoba-Whisper v2.0', 'en-US': 'Kotoba-Whisper v2.0', 'ja-JP': 'Kotoba-Whisper v2.0' },
      settings,
      'language_specific',
      ['ja'],
      {
        'zh-CN': '动漫、综艺与日语口语断句通常优于通用 Large v3。',
        'zh-TW': '動漫、綜藝與日語口語斷句通常優於通用 Large v3。',
        'en-US': 'Japanese specialist excelling on anime, variety shows, and conversational speech.',
        'ja-JP': 'アニメ・バラエティ・話し言葉の区切りに強い日本語特化モデル。',
      },
    ),
    modelRow(
      'ggml-whisper-large-v3-turbo-german-q5_0',
      'large-v3-turbo',
      'Q5_0',
      574_041_195,
      'balanced',
      false,
      false,
      false,
      '809M / 547 MB',
      { 'zh-CN': 'whisper-large-v3-turbo-german', 'zh-TW': 'whisper-large-v3-turbo-german', 'en-US': 'whisper-large-v3-turbo-german', 'ja-JP': 'whisper-large-v3-turbo-german' },
      settings,
      'language_specific',
      ['de'],
      {
        'zh-CN': '兼顾速度与德语复合词、专有名词识别率。',
        'zh-TW': '兼顧速度與德語複合詞、專有名詞辨識率。',
        'en-US': 'Fast German fine-tune improving compound words and proper nouns.',
        'ja-JP': 'ドイツ語の複合語と固有名詞の認識率を高めた高速モデル。',
      },
    ),
  ];

  const catalog: DownloadableAssetDto[] = [
    {
      id: 'ffmpeg-windows-x64-static',
      kind: 'ffmpeg',
      display_name: 'ffmpeg-windows-x64-static.zip',
      tier: 'core',
      quantization: null,
      recommended: true,
      url: 'https://github.com/mini-sub-tran/mini-sub-tran/releases/download/assets-v1/ffmpeg-windows-x64-static.zip',
      sha256: 'a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f09',
      size_bytes: 54_100_000,
      already_installed: Boolean(settings.ffmpeg_path),
      partial_bytes: 0,
      slot: null,
      featured: false,
      params_label: null,
      min_whisper_cli_version: null,
      probe_candidate: false,
      display_titles: {},
      descriptions: {},
    },
    {
      id: 'whisper-cli-windows-x64-vulkan',
      kind: 'whisper_cli',
      display_name: 'whisper-cli-windows-x64-vulkan.zip',
      tier: 'core',
      quantization: null,
      recommended: true,
      url: 'https://github.com/mini-sub-tran/mini-sub-tran/releases/download/assets-v1/whisper-cli-windows-x64-vulkan.zip',
      sha256: 'a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f03',
      size_bytes: 21_500_000,
      already_installed: Boolean(settings.local_asr.whisper_bin_path),
      partial_bytes: 0,
      slot: null,
      featured: false,
      params_label: null,
      min_whisper_cli_version: null,
      probe_candidate: false,
      display_titles: {},
      descriptions: {},
    },
  ];

  return catalog.concat(models);
}

/** Builds one manifest v2 model row with the same shape the Rust catalog emits. */
function modelRow(
  id: string,
  tier: string,
  quantization: string,
  sizeBytes: number,
  slot: string,
  featured: boolean,
  recommended: boolean,
  probeCandidate: boolean,
  paramsLabel: string,
  displayTitles: Record<string, string>,
  settings: AppSettings,
  category: 'general' | 'language_specific' = 'general',
  recommendedLanguages: string[] = [],
  descriptions?: Record<string, string>,
): DownloadableAssetDto {
  return {
    id,
    kind: 'whisper_model',
    display_name: `${id}.bin`,
    tier,
    quantization,
    recommended,
    url: `https://huggingface.co/ggerganov/whisper.cpp/resolve/main/${id}.bin`,
    sha256: 'a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f11',
    size_bytes: sizeBytes,
    already_installed:
      settings.local_asr.model_name === id ||
      (settings.local_asr.model_path ?? '').includes(id) ||
      mockPool(settings).some((model) => model.file_name.includes(id)),
    partial_bytes: 0,
    slot,
    featured,
    params_label: paramsLabel,
    min_whisper_cli_version: '1.5.0',
    probe_candidate: probeCandidate,
    category,
    recommended_languages: recommendedLanguages,
    display_titles: displayTitles,
    descriptions: descriptions ?? {
      'zh-CN': `${displayTitles['zh-CN']} 模型`,
      'zh-TW': `${displayTitles['zh-TW']} 模型`,
      'en-US': `${displayTitles['en-US']} model`,
      'ja-JP': `${displayTitles['ja-JP']} モデル`,
    },
  };
}

function invalidWorkflow(detail: string): CoreClientError {
  return new CoreClientError({ error_code: 'invalid_workflow', params: { detail } });
}

function validateSnapshot(snapshot: WorkflowSnapshot): void {
  if (!snapshot.nodes.length) {
    throw invalidWorkflow('workflow must contain at least one node');
  }
  const seenIds = new Set<string>();
  let seenAsr = false;
  let seenSmartSplit = false;
  let seenLlmTransform = false;
  let extractCount = 0;
  let asrCount = 0;
  let smartSplitCount = 0;

  for (const node of snapshot.nodes) {
    if (!node.id.trim()) {
      throw invalidWorkflow('pipeline node id cannot be empty');
    }
    if (seenIds.has(node.id)) {
      throw invalidWorkflow(`duplicate pipeline node id: ${node.id}`);
    }
    seenIds.add(node.id);

    if (node.kind === 'extract_audio') {
      extractCount++;
      if (extractCount > 1 || seenAsr || seenSmartSplit || seenLlmTransform) {
        throw invalidWorkflow('extract_audio must appear once before asr and LLM steps');
      }
      if (node.llm_config !== null) {
        throw invalidWorkflow('extract_audio must not carry llm_config');
      }
    } else if (node.kind === 'asr') {
      asrCount++;
      seenAsr = true;
      if (asrCount > 1 || seenSmartSplit || seenLlmTransform) {
        throw invalidWorkflow('asr must appear once before smart_split and llm_transform steps');
      }
      if (node.llm_config !== null) {
        throw invalidWorkflow('asr must not carry llm_config');
      }
    } else if (node.kind === 'smart_split') {
      smartSplitCount++;
      if (smartSplitCount > 1) {
        throw invalidWorkflow('workflow can contain at most one smart_split node');
      }
      if (seenLlmTransform) {
        throw invalidWorkflow('smart_split must be placed before all llm_transform nodes');
      }
      if (!node.llm_config) {
        throw invalidWorkflow('smart_split node requires llm_config');
      }
      seenSmartSplit = true;
    } else if (node.kind === 'llm_transform') {
      if (!node.llm_config) {
        throw invalidWorkflow(`llm_transform node '${node.id}' requires llm_config`);
      }
      seenLlmTransform = true;
    }
  }
}

function resolveLlmPricing(
  modelOverrideId: string | null,
  settings: AppSettings,
  llmProviders: LlmProviderDto[],
): { modelId: string; pricing: ModelPricing | null; isLocalFree: boolean } {
  const enabledProviders = llmProviders.filter((p) => p.enabled);
  const overrideId = modelOverrideId?.trim() || null;

  if (overrideId) {
    for (const provider of enabledProviders) {
      const found = provider.models.find((m) => m.id === overrideId);
      if (found) {
        return {
          modelId: found.id,
          pricing: found.pricing,
          isLocalFree: found.is_local_free,
        };
      }
    }
    return { modelId: overrideId, pricing: null, isLocalFree: false };
  }

  const defaultProvider = settings.default_llm_provider_id
    ? enabledProviders.find((p) => p.id === settings.default_llm_provider_id)
    : undefined;
  const targetModelId =
    settings.default_llm_model_id?.trim() ||
    defaultProvider?.default_model_id?.trim() ||
    'gpt-4o-mini';

  const fromDefaultProvider = defaultProvider?.models.find((m) => m.id === targetModelId);
  if (fromDefaultProvider) {
    return {
      modelId: fromDefaultProvider.id,
      pricing: fromDefaultProvider.pricing,
      isLocalFree: fromDefaultProvider.is_local_free,
    };
  }

  for (const provider of enabledProviders) {
    const found = provider.models.find((m) => m.id === targetModelId);
    if (found) {
      return {
        modelId: found.id,
        pricing: found.pricing,
        isLocalFree: found.is_local_free,
      };
    }
  }
  return { modelId: targetModelId, pricing: null, isLocalFree: false };
}

function computeMockNodeConfigHash(node: PipelineNode, task: TaskRecord): string {
  const base = {
    id: node.id,
    kind: node.kind,
    enabled: node.enabled,
  };
  if (node.kind === 'extract_audio') {
    return JSON.stringify({ ...base, track: task.selected_audio_track });
  }
  if (node.kind === 'asr') {
    const normSrc = task.source_language?.trim() || '';
    return JSON.stringify({
      ...base,
      source_lang: normSrc.toLowerCase() === 'auto' ? '' : normSrc,
    });
  }
  const cfg = node.llm_config;
  return JSON.stringify({
    ...base,
    target_lang: task.target_language.trim(),
    context: task.global_context?.trim() || '',
    llm: cfg
      ? {
          io_mode: cfg.io_mode,
          strategy: cfg.strategy,
          prompt_template: cfg.prompt_template,
          model_override_id: cfg.model_override_id?.trim() || null,
          temperature: cfg.temperature,
          batch_size: cfg.batch_size,
          concurrency: cfg.concurrency,
          max_line_chars: cfg.max_line_chars,
          thinking_enabled: cfg.thinking_enabled,
        }
      : null,
  });
}

function computeTaskPreflight(state: MockTaskState): {
  invalidated_from: number | null;
  invalidation_reason: InvalidationReason | null;
} {
  const nodes = state.task.workflow_snapshot.nodes;
  const runsById = new Map(state.nodeRuns.map((run) => [run.node_id, run]));
  const nodeIds = new Set(nodes.map((n) => n.id));

  for (let idx = 0; idx < nodes.length; idx++) {
    const node = nodes[idx];
    const run = runsById.get(node.id);
    if (!run) {
      return {
        invalidated_from: idx,
        invalidation_reason:
          state.nodeRuns.length === 0 || state.task.status === 'pending'
            ? 'previous_run_incomplete'
            : 'topology_changed',
      };
    }
    if (run.node_kind !== node.kind) {
      return { invalidated_from: idx, invalidation_reason: 'topology_changed' };
    }
    const expectedHash = computeMockNodeConfigHash(node, state.task);
    if (!node.enabled) {
      if (run.status === 'skipped' && run.config_hash === expectedHash) {
        continue;
      }
      return {
        invalidated_from: idx,
        invalidation_reason:
          run.status === 'completed' || run.status === 'skipped'
            ? 'node_config_changed'
            : 'previous_run_incomplete',
      };
    }
    if (run.status !== 'completed') {
      if (!(node.kind === 'smart_split' && run.status === 'skipped')) {
        return {
          invalidated_from: idx,
          invalidation_reason:
            run.status === 'skipped' ? 'node_config_changed' : 'previous_run_incomplete',
        };
      }
    }
    if (run.config_hash !== expectedHash) {
      return {
        invalidated_from: idx,
        invalidation_reason:
          node.kind === 'extract_audio' ? 'task_params_changed' : 'node_config_changed',
      };
    }
    if (node.kind !== 'extract_audio' && !state.stepOutputs[node.id]) {
      return { invalidated_from: idx, invalidation_reason: 'cache_missing' };
    }
  }
  if (state.nodeRuns.some((r) => !nodeIds.has(r.node_id))) {
    return { invalidated_from: nodes.length, invalidation_reason: 'topology_changed' };
  }
  return { invalidated_from: null, invalidation_reason: null };
}

function aggregateTaskCost(
  stage: TaskCostSummary['stage'],
  steps: StepCostSummary[],
  usdToCnyRate: number | null,
): TaskCostSummary {
  let promptTokens = 0;
  let completionTokens = 0;
  let cachedTokensSum = 0;
  let anyCached = false;
  let reasoningTokensSum = 0;
  let anyReasoning = false;
  let cacheDenom = 0;
  let cacheNum = 0;
  let hasUnconfigured = false;
  let durMinSum = 0;
  let durMaxSum = 0;
  let anyDuration = false;

  const byCurrency = new Map<Currency, CurrencyAmount>();
  const ensureCurr = (currency: Currency): CurrencyAmount => {
    let entry = byCurrency.get(currency);
    if (!entry) {
      entry = {
        currency,
        estimated_min: 0,
        estimated_max: 0,
        actual_spent: 0,
        cache_savings: 0,
      };
      byCurrency.set(currency, entry);
    }
    return entry;
  };

  for (const step of steps) {
    if (step.estimated_duration_ms_min !== null && step.estimated_duration_ms_min !== undefined) {
      anyDuration = true;
      durMinSum += step.estimated_duration_ms_min;
    }
    if (step.estimated_duration_ms_max !== null && step.estimated_duration_ms_max !== undefined) {
      anyDuration = true;
      durMaxSum += step.estimated_duration_ms_max;
    }
    if (step.price_state.kind === 'unconfigured') {
      hasUnconfigured = true;
    }
    if (step.usage) {
      promptTokens += step.usage.prompt_tokens;
      completionTokens += step.usage.completion_tokens;
      if (step.usage.cached_tokens !== null) {
        const clamped = Math.min(step.usage.cached_tokens, step.usage.prompt_tokens);
        anyCached = true;
        cachedTokensSum += clamped;
        if (step.usage.prompt_tokens > 0) {
          cacheDenom += step.usage.prompt_tokens;
          cacheNum += clamped;
        }
      }
      if (step.usage.reasoning_tokens !== null) {
        anyReasoning = true;
        reasoningTokensSum += step.usage.reasoning_tokens;
      }
    }
    if (step.currency) {
      const entry = ensureCurr(step.currency);
      if (step.price_state.kind === 'estimated_range') {
        entry.estimated_min += step.price_state.min;
        entry.estimated_max += step.price_state.max;
      } else if (step.price_state.kind === 'actual') {
        entry.actual_spent += step.actual_cost ?? 0;
        entry.cache_savings += step.cache_savings ?? 0;
      }
    }
  }

  let totals: CurrencyAmount[] = Array.from(byCurrency.values());
  if (usdToCnyRate && usdToCnyRate > 0 && totals.length > 0) {
    const folded = new Map<Currency, CurrencyAmount>();
    for (const item of totals) {
      const targetCurr: Currency = item.currency === 'usd' ? 'cny' : item.currency;
      const mult = item.currency === 'usd' ? usdToCnyRate : 1;
      const existing = folded.get(targetCurr) ?? {
        currency: targetCurr,
        estimated_min: 0,
        estimated_max: 0,
        actual_spent: 0,
        cache_savings: 0,
      };
      existing.estimated_min += item.estimated_min * mult;
      existing.estimated_max += item.estimated_max * mult;
      existing.actual_spent += item.actual_spent * mult;
      existing.cache_savings += item.cache_savings * mult;
      folded.set(targetCurr, existing);
    }
    totals = Array.from(folded.values());
  }

  return {
    stage,
    steps,
    total_usage: {
      prompt_tokens: promptTokens,
      completion_tokens: completionTokens,
      cached_tokens: anyCached ? cachedTokensSum : null,
      reasoning_tokens: anyReasoning ? reasoningTokensSum : null,
    },
    overall_cache_hit_rate: cacheDenom > 0 ? Math.min(1, Math.max(0, cacheNum / cacheDenom)) : null,
    totals_by_currency: totals,
    has_unconfigured_pricing: hasUnconfigured,
    estimated_total_duration_ms_min: anyDuration ? durMinSum : null,
    estimated_total_duration_ms_max: anyDuration ? Math.max(durMinSum, durMaxSum) : null,
  };
}

function computePreRunSummary(
  durationMs: number,
  snapshot: WorkflowSnapshot,
  settings: AppSettings,
  providers: ProvidersDto,
): TaskCostSummary {
  const activeCloudAsr = providers.asr_providers.find(
    (p) => p.id === settings.active_cloud_asr_id && p.enabled,
  );
  const steps: StepCostSummary[] = [];

  for (const node of snapshot.nodes) {
    if (!node.enabled) {
      continue;
    }
    if (node.kind === 'extract_audio') {
      const durMin = durationMs > 0 ? Math.max(500, Math.round(durationMs / 80)) : 0;
      const durMax = durationMs > 0 ? Math.max(1500, Math.round(durationMs / 30)) : 0;
      steps.push({
        node_id: node.id,
        node_name: node.name,
        price_state: { kind: 'local_free' },
        currency: null,
        estimated_tokens_min: null,
        estimated_tokens_max: null,
        usage: null,
        actual_cost: 0,
        cache_hit_rate: null,
        cache_savings: null,
        estimated_duration_ms_min: durMin,
        estimated_duration_ms_max: Math.max(durMin, durMax),
      });
      continue;
    }

    if (node.kind === 'asr') {
      if (settings.active_asr_mode === 'local') {
        const durMin = durationMs > 0 ? Math.max(500, Math.round(durationMs / 18)) : 0;
        const durMax = durationMs > 0 ? Math.max(1500, Math.round(durationMs / 6)) : 0;
        steps.push({
          node_id: node.id,
          node_name: node.name,
          price_state: { kind: 'local_free' },
          currency: null,
          estimated_tokens_min: null,
          estimated_tokens_max: null,
          usage: null,
          actual_cost: 0,
          cache_hit_rate: null,
          cache_savings: null,
          estimated_duration_ms_min: durMin,
          estimated_duration_ms_max: Math.max(durMin, durMax),
        });
      } else if (activeCloudAsr && activeCloudAsr.price_per_minute !== null) {
        const cost = (durationMs / MS_PER_MINUTE) * activeCloudAsr.price_per_minute;
        const durMin = durationMs > 0 ? 1500 + Math.round(durationMs / 40) : 0;
        const durMax = durationMs > 0 ? 4000 + Math.round(durationMs / 15) : 0;
        steps.push({
          node_id: node.id,
          node_name: node.name,
          price_state: { kind: 'estimated_range', min: cost, max: cost },
          currency: activeCloudAsr.currency,
          estimated_tokens_min: null,
          estimated_tokens_max: null,
          usage: null,
          actual_cost: null,
          cache_hit_rate: null,
          cache_savings: null,
          estimated_duration_ms_min: durMin,
          estimated_duration_ms_max: Math.max(durMin, durMax),
        });
      } else {
        const durMin = durationMs > 0 ? 1500 + Math.round(durationMs / 40) : 0;
        const durMax = durationMs > 0 ? 4000 + Math.round(durationMs / 15) : 0;
        steps.push({
          node_id: node.id,
          node_name: node.name,
          price_state: { kind: 'unconfigured' },
          currency: null,
          estimated_tokens_min: null,
          estimated_tokens_max: null,
          usage: null,
          actual_cost: null,
          cache_hit_rate: null,
          cache_savings: null,
          estimated_duration_ms_min: durMin,
          estimated_duration_ms_max: Math.max(durMin, durMax),
        });
      }
      continue;
    }

    const cfg: LlmNodeConfig = node.llm_config ?? {
      io_mode: 'source_to_target',
      strategy: 'single_pass',
      prompt_template: '',
      model_override_id: null,
      temperature: 0.3,
      batch_size: 40,
      concurrency: 3,
      max_line_chars: null,
      thinking_enabled: false,
    };

    const minutes = durationMs > 0 ? durationMs / MS_PER_MINUTE : 0;
    const thinkMin = cfg.thinking_enabled ? THINKING_OUTPUT_MIN_MULTIPLIER : 1.0;
    const thinkMax = cfg.thinking_enabled ? THINKING_OUTPUT_MAX_MULTIPLIER : 1.0;

    let promptMin = 0;
    let promptMax = 0;
    let completionMin = 0;
    let completionMax = 0;
    let warmCacheablePromptMin = 0;

    if (durationMs > 0) {
      if (node.kind === 'smart_split') {
        const sysBase =
          320 + Math.ceil((cfg.prompt_template?.trim().length ?? 0) / 4.6) + CHAT_MESSAGE_FRAMING_TOKENS;
        const sysMin = sysBase * 0.9;
        const sysMax = sysBase * 1.08;
        const maxBatchWords =
          Math.min(
            SPLIT_MAX_WORDS_PER_BATCH,
            Math.max(SPLIT_MIN_WORDS_PER_BATCH, Math.max(1, cfg.batch_size) * SPLIT_WORDS_PER_BATCH_UNIT),
          ) * SPLIT_BOUNDARY_FILL_RATIO;
        const wordsMin = minutes * PRE_RUN_WORDS_PER_MIN_MIN;
        const wordsMax = minutes * PRE_RUN_WORDS_PER_MIN_MAX;
        const batchesMin = Math.max(1, Math.ceil(wordsMin / maxBatchWords));
        const batchesMax = Math.max(1, Math.ceil(wordsMax / maxBatchWords));
        const linesMin = Math.max(1, minutes * PRE_RUN_CUES_PER_MIN_MIN);
        const linesMax = Math.max(linesMin, minutes * PRE_RUN_CUES_PER_MIN_MAX);

        const llmStreamMin = wordsMin * SPLIT_STREAM_TOKENS_PER_WORD_MIN * SPLIT_LOCAL_SHARE_MIN;
        const llmStreamMax = wordsMax * SPLIT_STREAM_TOKENS_PER_WORD_MAX * SPLIT_LOCAL_SHARE_MAX;
        const llmBatchesMin = Math.max(llmStreamMin > 0 ? 1 : 0, batchesMin * SPLIT_LOCAL_SHARE_MIN);
        const llmBatchesMax = Math.max(llmBatchesMin, batchesMax * SPLIT_LOCAL_SHARE_MAX);
        const llmLinesMin = linesMin * SPLIT_LOCAL_SHARE_MIN;
        const llmLinesMax = linesMax * SPLIT_LOCAL_SHARE_MAX;

        promptMin = llmBatchesMin * (sysMin + BATCH_ENV_FIRST_TOKENS) + llmStreamMin;
        promptMax =
          (llmBatchesMax * (sysMax + BATCH_ENV_FIRST_TOKENS) + llmStreamMax) * SPLIT_RETRY_MAX_FACTOR;
        completionMin = (llmBatchesMin * SPLIT_OUT_ENV_TOKENS + llmLinesMin * SPLIT_LINE_BREAK_TOKENS_MIN) * thinkMin;
        completionMax =
          (llmBatchesMax * SPLIT_OUT_ENV_TOKENS + llmLinesMax * SPLIT_LINE_BREAK_TOKENS_MAX) *
          SPLIT_RETRY_MAX_FACTOR *
          thinkMax;
        if (sysMin >= CACHE_MIN_PREFIX_TOKENS && llmBatchesMin >= WARMUP_MIN_BATCHES) {
          warmCacheablePromptMin = Math.max(0, llmBatchesMin - 1) * sysMin * WARM_CACHE_HIT_RATIO;
        }
      } else {
        const templateTokens = Math.ceil((cfg.prompt_template?.trim().length ?? 0) / 4.6);
        const sys1Base = (cfg.io_mode === 'source_to_source' ? 150 : 90) + templateTokens + CHAT_MESSAGE_FRAMING_TOKENS;
        const sys2Base = 125 + templateTokens + CHAT_MESSAGE_FRAMING_TOKENS;
        const sys1Min = sys1Base * 0.9;
        const sys1Max = sys1Base * 1.08;
        const sys2Min = sys2Base * 0.9;
        const sys2Max = sys2Base * 1.08;

        const batchSize = Math.max(1, cfg.batch_size);
        const cuesMin = Math.max(1, minutes * PRE_RUN_CUES_PER_MIN_MIN);
        const cuesMax = Math.max(cuesMin, minutes * PRE_RUN_CUES_PER_MIN_MAX);
        const batchesMin = Math.max(1, Math.ceil(cuesMin / batchSize));
        const batchesMax = Math.max(batchesMin, Math.ceil(cuesMax / batchSize));
        const prevBatchesMin = Math.max(0, batchesMin - 1);
        const prevBatchesMax = Math.max(0, batchesMax - 1);

        // Cues are numbered 1..N inside the batch, so key width does not depend on the cue count.
        const cinMin = CUE_IN_JSON_TOKENS;
        const cinMax = CUE_IN_JSON_TOKENS;
        const coutMin = CUE_OUT_JSON_MIN_TOKENS;
        const coutMax = CUE_OUT_JSON_MAX_TOKENS;

        const srcMin = minutes * PRE_RUN_RAW_TOKENS_PER_MIN_MIN;
        const srcMax = minutes * PRE_RUN_RAW_TOKENS_PER_MIN_MAX;
        const avgSrcMin = srcMin / cuesMin;
        const avgSrcMax = srcMax / cuesMax;
        const prevCuesMin = prevBatchesMin * Math.min(3, batchSize);
        const prevCuesMax = prevBatchesMax * Math.min(3, batchSize);
        const prevPayloadMin = prevCuesMin * (avgSrcMin + cinMin);
        const prevPayloadMax = prevCuesMax * (avgSrcMax + cinMax);

        const biMin = cfg.io_mode === 'bilingual_to_target' ? srcMin * 0.9 + cuesMin * CUE_BILINGUAL_TARGET_JSON_TOKENS : 0;
        const biMax = cfg.io_mode === 'bilingual_to_target' ? srcMax * 1.15 + cuesMax * CUE_BILINGUAL_TARGET_JSON_TOKENS : 0;
        const cuesInMin = srcMin + cuesMin * cinMin + biMin;
        const cuesInMax = srcMax + cuesMax * cinMax + biMax;

        const envInMin = BATCH_ENV_FIRST_TOKENS + prevBatchesMin * BATCH_ENV_CONT_TOKENS;
        const envInMax = BATCH_ENV_FIRST_TOKENS + prevBatchesMax * BATCH_ENV_CONT_TOKENS;

        const ratioMin = cfg.io_mode === 'source_to_source' ? 0.9 : 0.9;
        const ratioMax = cfg.io_mode === 'source_to_source' ? 1.12 : 1.35;
        const tgtMin = srcMin * ratioMin;
        const tgtMax = srcMax * ratioMax;

        const p1PromptMin = batchesMin * sys1Min + envInMin + prevPayloadMin + cuesInMin;
        const p1PromptMax = batchesMax * sys1Max + envInMax + prevPayloadMax + cuesInMax;
        const keepMin = cfg.io_mode === 'source_to_source' ? PROOFREAD_PATCH_RATIO_MIN : 1.0;
        const keepMax = cfg.io_mode === 'source_to_source' ? PROOFREAD_PATCH_RATIO_MAX : 1.0;
        const p1CompMin =
          (batchesMin * BATCH_OUT_ENV_TOKENS + (tgtMin + cuesMin * coutMin) * keepMin) * thinkMin;
        const p1CompMax =
          (batchesMax * BATCH_OUT_ENV_TOKENS + (tgtMax + cuesMax * coutMax) * keepMax) * thinkMax;
        // Warm-up leaves exactly one cold request; every later batch hits the warmed prefix.
        const warmBatchesMin = batchesMin >= WARMUP_MIN_BATCHES ? Math.max(0, batchesMin - 1) : 0;
        const p1Warm = sys1Min >= CACHE_MIN_PREFIX_TOKENS ? warmBatchesMin * sys1Min * WARM_CACHE_HIT_RATIO : 0;

        if (cfg.strategy === 'two_pass_reflection') {
          const p2PromptMin =
            batchesMin * sys2Min + envInMin + prevPayloadMin + cuesInMin + tgtMin + cuesMin * CUE_DRAFT_JSON_TOKENS;
          const p2PromptMax =
            batchesMax * sys2Max + envInMax + prevPayloadMax + cuesInMax + tgtMax + cuesMax * CUE_DRAFT_JSON_TOKENS;
          const p2CompMin =
            (batchesMin * BATCH_OUT_ENV_TOKENS +
              (tgtMin + cuesMin * coutMin) * REFINE_PATCH_RATIO_MIN) *
            thinkMin;
          const p2CompMax =
            (batchesMax * BATCH_OUT_ENV_TOKENS +
              (tgtMax + cuesMax * coutMax) * REFINE_PATCH_RATIO_MAX) *
            thinkMax;
          const p2Warm = sys2Min >= CACHE_MIN_PREFIX_TOKENS ? warmBatchesMin * sys2Min * WARM_CACHE_HIT_RATIO : 0;

          promptMin = p1PromptMin + p2PromptMin;
          promptMax = (p1PromptMax + p2PromptMax) * TRANSFORM_RETRY_MAX_FACTOR;
          completionMin = p1CompMin + p2CompMin;
          completionMax = (p1CompMax + p2CompMax) * TRANSFORM_RETRY_MAX_FACTOR;
          warmCacheablePromptMin = p1Warm + p2Warm;
        } else {
          promptMin = p1PromptMin;
          promptMax = p1PromptMax * TRANSFORM_RETRY_MAX_FACTOR;
          completionMin = p1CompMin;
          completionMax = p1CompMax * TRANSFORM_RETRY_MAX_FACTOR;
          warmCacheablePromptMin = p1Warm;
        }
      }
    }

    const estMin = Math.round(promptMin + completionMin);
    const estMax = Math.max(estMin, Math.round(promptMax + completionMax));
    const llmConc = Math.max(1, cfg.concurrency || 1);
    const durMin = durationMs > 0 ? Math.max(300, Math.round((completionMin / 85 / llmConc) * 1000)) : 0;
    const durMax =
      durationMs > 0 ? Math.max(durMin, Math.round((completionMax / 30 / llmConc) * 1000)) : 0;

    const resolved = resolveLlmPricing(cfg.model_override_id, settings, providers.llm_providers);
    if (resolved.isLocalFree) {
      steps.push({
        node_id: node.id,
        node_name: node.name,
        price_state: { kind: 'local_free' },
        currency: null,
        estimated_tokens_min: estMin,
        estimated_tokens_max: estMax,
        usage: null,
        actual_cost: 0,
        cache_hit_rate: null,
        cache_savings: null,
        estimated_duration_ms_min: durMin,
        estimated_duration_ms_max: durMax,
      });
    } else if (!resolved.pricing) {
      steps.push({
        node_id: node.id,
        node_name: node.name,
        price_state: { kind: 'unconfigured' },
        currency: null,
        estimated_tokens_min: estMin,
        estimated_tokens_max: estMax,
        usage: null,
        actual_cost: null,
        cache_hit_rate: null,
        cache_savings: null,
        estimated_duration_ms_min: durMin,
        estimated_duration_ms_max: durMax,
      });
    } else {
      const inPrice = Math.max(0, resolved.pricing.input_per_million);
      const outPrice = Math.max(0, resolved.pricing.output_per_million);
      const cachedPrice = resolved.pricing.cached_input_per_million;
      let minInputCost = promptMin * inPrice;
      if (cachedPrice !== null && cachedPrice >= 0 && cachedPrice < inPrice) {
        const cachedMin = Math.min(promptMin, Math.max(0, warmCacheablePromptMin));
        const uncachedMin = Math.max(0, promptMin - cachedMin);
        minInputCost = uncachedMin * inPrice + cachedMin * cachedPrice;
      }
      const minCost = (minInputCost + completionMin * outPrice) / TOKENS_PER_MILLION;
      const maxCost = Math.max(
        minCost,
        (promptMax * inPrice + completionMax * outPrice) / TOKENS_PER_MILLION,
      );
      steps.push({
        node_id: node.id,
        node_name: node.name,
        price_state: { kind: 'estimated_range', min: minCost, max: maxCost },
        currency: resolved.pricing.currency,
        estimated_tokens_min: estMin,
        estimated_tokens_max: estMax,
        usage: null,
        actual_cost: null,
        cache_hit_rate: null,
        cache_savings: null,
        estimated_duration_ms_min: durMin,
        estimated_duration_ms_max: durMax,
      });
    }
  }

  return aggregateTaskCost('pre_run', steps, null);
}

function buildSampleProbe(filePath: string): MediaProbe {
  const lower = filePath.toLowerCase();
  if (
    lower.endsWith('.qsv') ||
    lower.endsWith('.qlv') ||
    lower.endsWith('.kux') ||
    lower.includes('encrypted') ||
    lower.includes('drm')
  ) {
    throw new CoreClientError({
      error_code: 'unsupported_encrypted_media',
      params: { detail: filePath },
    });
  }
  if (lower.includes('no_audio')) {
    throw new CoreClientError({
      error_code: 'no_audio_track',
      params: {},
    });
  }
  if (lower.includes('corrupt')) {
    throw new CoreClientError({
      error_code: 'corrupted_media',
      params: { detail: filePath },
    });
  }

  const isJapanese = lower.includes('jp') || lower.includes('ja');
  return {
    path: filePath,
    format_name: lower.endsWith('.mkv') ? 'matroska,webm' : 'mov,mp4,m4a,3gp,3g2,mj2',
    duration_ms: 185_000,
    width: 1920,
    height: 1080,
    size_bytes: 28_400_000,
    video_codec: 'h264',
    audio_tracks: [
      {
        index: 0,
        stream_index: 1,
        codec_name: 'aac',
        language: isJapanese ? 'jpn' : 'eng',
        title: isJapanese ? 'Japanese Main' : 'English Main',
        channels: 2,
        sample_rate: 48_000,
      },
      {
        index: 1,
        stream_index: 2,
        codec_name: 'aac',
        language: 'eng',
        title: 'Commentary',
        channels: 2,
        sample_rate: 48_000,
      },
    ],
  };
}

function buildBaseSourceCues(title: string, sourceLang: string | null): SubtitleCue[] {
  const isJa = sourceLang === 'ja' || title.toLowerCase().includes('jp');
  if (isJa) {
    return [
      {
        id: 1,
        start_ms: 1200,
        end_ms: 4100,
        source_text: 'みなさんこんにちは、本日の新製品発表会へようこそ。',
        target_text: null,
        words: [
          { word: 'みなさん', start_ms: 1200, end_ms: 1800 },
          { word: 'こんにちは、', start_ms: 1800, end_ms: 2500 },
          { word: '本日の', start_ms: 2500, end_ms: 3000 },
          { word: '新製品発表会へようこそ。', start_ms: 3000, end_ms: 4100 },
        ],
      },
      {
        id: 2,
        start_ms: 4500,
        end_ms: 8200,
        source_text: '今日は軽量で高速な字幕ワークフローをご紹介します。',
        target_text: null,
        words: null,
      },
      {
        id: 3,
        start_ms: 8800,
        end_ms: 12400,
        source_text: 'オフライン認識と柔軟な編集をひとつにしました。',
        target_text: null,
        words: null,
      },
    ];
  }

  return [
    {
      id: 1,
      start_ms: 1000,
      end_ms: 3800,
      source_text: 'Welcom everyone to today’s keynote on lightweight tools.',
      target_text: null,
      words: [
        { word: 'Welcom', start_ms: 1000, end_ms: 1500 },
        { word: 'everyone', start_ms: 1500, end_ms: 2100 },
        { word: 'to', start_ms: 2100, end_ms: 2300 },
        { word: 'today’s', start_ms: 2300, end_ms: 2800 },
        { word: 'keynote.', start_ms: 2800, end_ms: 3800 },
      ],
    },
    {
      id: 2,
      start_ms: 4200,
      end_ms: 7600,
      source_text: 'We built mini-sub-tran to keep bilingual subtitling fast and transparent.',
      target_text: null,
      words: null,
    },
    {
      id: 3,
      start_ms: 8100,
      end_ms: 11800,
      source_text: 'Every step preserves clean caches so you can inspect or rerun anytime.',
      target_text: null,
      words: null,
    },
    {
      id: 4,
      start_ms: 12400,
      end_ms: 16200,
      source_text: 'Let us preview the final subtitle style directly on a video frame.',
      target_text: null,
      words: null,
    },
  ];
}

function translateMockCueText(sourceText: string, targetLanguage: string, isReflection: boolean): string {
  const jaMap: Record<string, string> = {
    'みなさんこんにちは、本日の新製品発表会へようこそ。': '大家好，欢迎来到今天的新品发布会。',
    '今日は軽量で高速な字幕ワークフローをご紹介します。': '今天为大家介绍轻量且高效的字幕工作流。',
    'オフライン認識と柔軟な編集をひとつにしました。': '我们将离线语音识别与灵活编排融为一体。',
  };
  const enToZhMap: Record<string, string> = {
    'Welcom everyone to today’s keynote on lightweight tools.': '欢迎各位来到今天关于轻量级工具的主题演讲。',
    'Welcome everyone to today’s keynote on lightweight tools.': '欢迎各位来到今天关于轻量级工具的主题演讲。',
    'We built mini-sub-tran to keep bilingual subtitling fast and transparent.':
      '我们打造了 mini-sub-tran，让双语字幕制作既快速又透明。',
    'Every step preserves clean caches so you can inspect or rerun anytime.':
      '每一步都会保留清晰缓存，方便你随时检查或局部重跑。',
    'Let us preview the final subtitle style directly on a video frame.':
      '让我们直接在视频画面帧上预览最终的字幕样式。',
  };

  if (targetLanguage.startsWith('zh')) {
    const base =
      enToZhMap[sourceText] ?? jaMap[sourceText] ?? `[${targetLanguage}] ${sourceText}`;
    return isReflection ? base.replace('关于', '聚焦').replace('方便你', '让你') : base;
  }
  if (targetLanguage === 'ja') {
    return `[日本語] ${sourceText}`;
  }
  if (targetLanguage === 'en') {
    return sourceText.startsWith('Welcom ')
      ? sourceText.replace('Welcom ', 'Welcome ')
      : `[EN] ${sourceText}`;
  }
  return `[${targetLanguage}] ${sourceText}`;
}

function buildMockSvgPreview(
  title: string,
  timestampMs: number,
  cue: SubtitleCue | null,
  style: SubtitleStyleTemplate | null,
): string {
  const primaryText = cue?.target_text || cue?.source_text || title;
  const secondaryText = cue?.target_text ? cue.source_text : '';
  const primaryColor = style?.primary.primary_color ?? '#FFFFFF';
  const secondaryColor = style?.secondary.primary_color ?? '#E5E7EB';
  const primarySize = Math.max(18, Math.round((style?.primary.font_size ?? 48) * 0.65));
  const secondarySize = Math.max(14, Math.round((style?.secondary.font_size ?? 32) * 0.65));
  const escapeXml = (s: string) =>
    s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');

  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="1280" height="720" viewBox="0 0 1280 720">
    <defs>
      <linearGradient id="bg" x1="0%" y1="0%" x2="100%" y2="100%">
        <stop offset="0%" stop-color="#1e293b"/>
        <stop offset="55%" stop-color="#0f172a"/>
        <stop offset="100%" stop-color="#1e1b4b"/>
      </linearGradient>
    </defs>
    <rect width="1280" height="720" fill="url(#bg)"/>
    <circle cx="960" cy="180" r="140" fill="rgba(56,189,248,0.14)"/>
    <text x="48" y="56" fill="#94a3b8" font-family="sans-serif" font-size="22">${escapeXml(title)} · ${(timestampMs / 1000).toFixed(2)}s</text>
    ${
      style
        ? `<text x="640" y="612" text-anchor="middle" fill="${primaryColor}" font-family="sans-serif" font-size="${primarySize}" font-weight="${style.primary.bold ? '700' : '500'}">${escapeXml(primaryText)}</text>
           <text x="640" y="656" text-anchor="middle" fill="${secondaryColor}" font-family="sans-serif" font-size="${secondarySize}">${escapeXml(secondaryText)}</text>`
        : ''
    }
  </svg>`;

  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
}

/**
 * Stateful offline/browser Tauri IPC mock implementing `ApiClient` for Vitest and Playwright.
 */
export function createMockApiClient(options: MockApiOptions = {}): ApiClient {
  const stepDelayMs = options.stepDelayMs ?? 0;
  const seededCueCount = options.cueCount ?? readMockCueCountFromUrl();

  const scenario = options.scenario ?? readMockScenarioFromUrl();
  const baselineProviders: ProvidersDto = createInitialProviders();
  const baselineSettings: AppSettings = seedVerifiedFingerprints(
    createInitialSettings(),
    baselineProviders,
  );
  const scenarioState = scenario
    ? applyMockScenario(scenario, baselineSettings, baselineProviders)
    : null;
  let settings: AppSettings = scenarioState ? scenarioState.settings : baselineSettings;
  let workflowPresets: WorkflowPreset[] = createBuiltinPresets();
  let styleTemplates: SubtitleStyleTemplate[] = createBuiltinStyles();
  let providers: ProvidersDto = scenarioState ? scenarioState.providers : baselineProviders;
  const shouldFailCloudProbes = scenario === 'failed';

/**
 * Routing provenance attached to every mock ASR run.
 *
 * Mirrors the resolver: node override > explicit language route > AUTO probe verdict > fallback,
 * so the trace inspector exercises the same lanes as production.
 */
  function buildMockAsrTrace(node: PipelineNode, task: TaskRecord): AsrRouteTrace {
    const override = node.asr_config && !(
    node.asr_config.mode_override === null &&
    node.asr_config.cloud_provider_id_override === null &&
    node.asr_config.local_model_override === null
  );
    const fallbackRef = settings.asr_fallback_model_ref ?? null;
    const langKey = normalizeRouteLangKey(task.source_language);
    const route = langKey ? mockRoutes(settings)[langKey] : undefined;
    const langParam = langKey ?? null;

    if (override) {
    const ref = node.asr_config?.local_model_override
      ? `local:${node.asr_config.local_model_override}`
      : node.asr_config?.cloud_provider_id_override
        ? `cloud:${node.asr_config.cloud_provider_id_override}`
        : fallbackRef;
    return {
      decision: 'node_override',
      resolved_model_ref: ref,
      engine_display: ref ?? 'unknown',
      engine_path: '/mock/models/ggml-medium-q5_0.bin',
      lang_param: langParam,
      pre_lid_summary: langKey ? `explicit ${langKey}` : 'auto (no probe)',
      degraded_reason: null,
      samples: [],
    };
  }

    if (route && route.enabled) {
    const parsed = parseModelRef(route.model_ref);
    const targetExists =
      parsed?.kind === 'local'
        ? mockPool(settings).some((model) => model.id === parsed.id)
        : providers.asr_providers.some((provider) => provider.id === parsed?.id);
    if (targetExists) {
      return {
        decision: 'language_route',
        resolved_model_ref: route.model_ref,
        engine_display: route.model_ref,
        engine_path: parsed?.kind === 'local' ? '/mock/models/ggml-kotoba-whisper-bilingual-v1.bin' : 'https://api.groq.com/openai/v1',
        lang_param: route.lock_detected_language ? langParam : null,
        pre_lid_summary: langKey ? `explicit ${langKey}` : 'single ja p=0.96',
        degraded_reason: null,
        samples: langKey
          ? []
          : [
              { position_label: '15%', start_ms: 9000, end_ms: 29000, detected_lang: 'ja', probability: 0.97, rms_dbfs: -18.4, shifted: false },
              { position_label: '50%', start_ms: 30000, end_ms: 50000, detected_lang: 'ja', probability: 0.95, rms_dbfs: -17.9, shifted: false },
              { position_label: '80%', start_ms: 48000, end_ms: 68000, detected_lang: 'ja', probability: 0.96, rms_dbfs: -18.1, shifted: true },
            ],
      };
    }
    return {
      decision: 'degraded_fallback',
      resolved_model_ref: fallbackRef,
      engine_display: fallbackRef ?? 'unknown',
      engine_path: '/mock/models/ggml-medium-q5_0.bin',
      lang_param: langParam,
      pre_lid_summary: langKey ? `explicit ${langKey}` : 'auto (no probe)',
      degraded_reason: `${route.model_ref}: target unavailable`,
      samples: [],
    };
  }

  return {
    decision: 'default_fallback',
    resolved_model_ref: fallbackRef,
    engine_display: fallbackRef ?? 'unknown',
    engine_path: '/mock/models/ggml-medium-q5_0.bin',
    lang_param: langParam,
    pre_lid_summary: langKey ? `explicit ${langKey}` : 'auto (no probe)',
    degraded_reason: null,
    samples: [],
  };
}

  const missingModelIds = new Set(
    scenario ? MOCK_MISSING_MODEL_FILES_BY_SCENARIO[scenario] ?? [] : [],
  );
  const mockDownloads = new Map<string, { cancelled: boolean; downloaded: number }>();
  const tasks = new Map<string, MockTaskState>();
  let nextTaskCounter = 3;
  let nextBatchCounter = 1;
  let nextJobCounter = 1;

  const taskProgressListeners = new Set<(ev: TaskProgressEvent) => void>();
  const nodeStatusListeners = new Set<(ev: NodeStatusEvent) => void>();
  const costUpdatedListeners = new Set<(ev: CostUpdatedEvent) => void>();
  const exportProgressListeners = new Set<(ev: ExportProgressEvent) => void>();
  const downloadProgressListeners = new Set<(ev: DownloadProgressEvent) => void>();

  function emit<T>(listeners: Set<(ev: T) => void>, payload: T): void {
    for (const cb of listeners) {
      cb(clone(payload));
    }
  }

  function applyStepTransform(
    node: PipelineNode,
    inputDoc: SubtitleDocument | null,
    task: TaskRecord,
  ): { outputDoc: SubtitleDocument; modelUsed: string | null; backendUsed: string | null; usage: TokenUsage | null; cost: StepCostSummary } {
    const baseCues = inputDoc
      ? clone(inputDoc.cues)
      : buildBaseSourceCues(task.title, task.source_language);

    if (node.kind === 'extract_audio') {
      const doc: SubtitleDocument = { cues: [], language: task.source_language, has_word_timestamps: false };
      return {
        outputDoc: doc,
        modelUsed: null,
        backendUsed: 'ffmpeg',
        usage: null,
        cost: {
          node_id: node.id,
          node_name: node.name,
          price_state: { kind: 'local_free' },
          currency: null,
          estimated_tokens_min: null,
          estimated_tokens_max: null,
          usage: null,
          actual_cost: 0,
          cache_hit_rate: null,
          cache_savings: null,
          estimated_duration_ms_min: null,
          estimated_duration_ms_max: null,
        },
      };
    }

    if (node.kind === 'asr') {
      const cues = buildBaseSourceCues(task.title, task.source_language);
      const doc: SubtitleDocument = {
        cues,
        language: task.source_language ?? (task.title.toLowerCase().includes('jp') ? 'ja' : 'en'),
        has_word_timestamps: true,
      };
      const isCloud = settings.active_asr_mode === 'cloud';
      const cloudProvider = providers.asr_providers.find(
        (p) => p.id === settings.active_cloud_asr_id && p.enabled,
      );
      const durationMs = task.media_probe?.duration_ms ?? 185_000;
      const cloudCost =
        isCloud && cloudProvider?.price_per_minute !== null && cloudProvider?.price_per_minute !== undefined
          ? (durationMs / MS_PER_MINUTE) * cloudProvider.price_per_minute
          : 0;
      return {
        outputDoc: doc,
        modelUsed: isCloud ? cloudProvider?.model ?? 'whisper-large-v3-turbo' : settings.local_asr.model_name,
        backendUsed: isCloud ? 'cloud_api' : settings.local_asr.backend,
        usage: null,
        cost: {
          node_id: node.id,
          node_name: node.name,
          price_state: isCloud
            ? cloudProvider?.price_per_minute !== null && cloudProvider?.price_per_minute !== undefined
              ? { kind: 'actual' }
              : { kind: 'unconfigured' }
            : { kind: 'local_free' },
          currency: isCloud && cloudProvider ? cloudProvider.currency : null,
          estimated_tokens_min: null,
          estimated_tokens_max: null,
          usage: null,
          actual_cost: isCloud ? cloudCost : 0,
          cache_hit_rate: null,
          cache_savings: null,
          estimated_duration_ms_min: null,
          estimated_duration_ms_max: null,
        },
      };
    }

    const cfg = node.llm_config!;
    const resolved = resolveLlmPricing(cfg.model_override_id, settings, providers.llm_providers);
    let outputCues = clone(baseCues);

    if (node.kind === 'smart_split') {
      outputCues = outputCues.map((c) => ({ ...c }));
    } else if (cfg.io_mode === 'source_to_source') {
      outputCues = outputCues.map((c) => ({
        ...c,
        source_text: c.source_text.replace('Welcom ', 'Welcome '),
      }));
    } else {
      const isReflection = cfg.strategy === 'two_pass_reflection';
      outputCues = outputCues.map((c) => ({
        ...c,
        target_text: translateMockCueText(c.source_text, task.target_language, isReflection),
      }));
    }

    const promptTokens = 620 + outputCues.length * 36;
    const cachedTokens = Math.round(promptTokens * 0.42);
    const completionTokens = 210 + outputCues.length * 28;
    const reasoningTokens = cfg.thinking_enabled ? 128 : null;
    const usage: TokenUsage = {
      prompt_tokens: promptTokens,
      completion_tokens: completionTokens,
      cached_tokens: cachedTokens,
      reasoning_tokens: reasoningTokens,
    };
    const cacheHitRate = cachedTokens / promptTokens;

    let stepCost: StepCostSummary;
    if (resolved.isLocalFree) {
      stepCost = {
        node_id: node.id,
        node_name: node.name,
        price_state: { kind: 'local_free' },
        currency: null,
        estimated_tokens_min: null,
        estimated_tokens_max: null,
        usage,
        actual_cost: 0,
        cache_hit_rate: cacheHitRate,
        cache_savings: null,
        estimated_duration_ms_min: null,
        estimated_duration_ms_max: null,
      };
    } else if (!resolved.pricing) {
      stepCost = {
        node_id: node.id,
        node_name: node.name,
        price_state: { kind: 'unconfigured' },
        currency: null,
        estimated_tokens_min: null,
        estimated_tokens_max: null,
        usage,
        actual_cost: null,
        cache_hit_rate: cacheHitRate,
        cache_savings: null,
        estimated_duration_ms_min: null,
        estimated_duration_ms_max: null,
      };
    } else {
      const inPrice = resolved.pricing.input_per_million;
      const cachedPrice = resolved.pricing.cached_input_per_million ?? inPrice;
      const outPrice = resolved.pricing.output_per_million;
      const uncachedPrompt = promptTokens - cachedTokens;
      const actualCost =
        (uncachedPrompt * inPrice + cachedTokens * cachedPrice + completionTokens * outPrice) /
        TOKENS_PER_MILLION;
      const cacheSavings = (cachedTokens * Math.max(0, inPrice - cachedPrice)) / TOKENS_PER_MILLION;
      stepCost = {
        node_id: node.id,
        node_name: node.name,
        price_state: { kind: 'actual' },
        currency: resolved.pricing.currency,
        estimated_tokens_min: null,
        estimated_tokens_max: null,
        usage,
        actual_cost: actualCost,
        cache_hit_rate: cacheHitRate,
        cache_savings: cacheSavings,
        estimated_duration_ms_min: null,
        estimated_duration_ms_max: null,
      };
    }

    return {
      outputDoc: {
        cues: outputCues,
        language: inputDoc?.language ?? task.source_language,
        has_word_timestamps: inputDoc?.has_word_timestamps ?? false,
      },
      modelUsed: resolved.modelId,
      backendUsed: 'openai_compatible',
      usage,
      cost: stepCost,
    };
  }

  async function runPipelineFrom(taskState: MockTaskState, startIndex: number): Promise<void> {
    const { task } = taskState;
    taskState.cancelled = false;
    taskState.hasManualProofreadEdits = false;
    taskState.invalidatedFrom = null;
    taskState.invalidationReason = null;
    task.status = 'running';
    task.updated_at = nowIso();
    emit(taskProgressListeners, {
      task_id: task.id,
      status: 'running',
      awaiting_review: false,
    });

    const nodes = task.workflow_snapshot.nodes;
    const preservedIds = new Set(nodes.slice(0, startIndex).map((n) => n.id));
    for (const key of Object.keys(taskState.stepInputs)) {
      if (!preservedIds.has(key)) {
        delete taskState.stepInputs[key];
      }
    }
    for (const key of Object.keys(taskState.stepOutputs)) {
      if (!preservedIds.has(key)) {
        delete taskState.stepOutputs[key];
      }
    }

    // Preserve upstream step records strictly before startIndex matching by node_id
    const runsById = new Map(taskState.nodeRuns.map((r) => [r.node_id, r]));
    const preservedRuns: NodeRunRecord[] = [];
    for (let idx = 0; idx < Math.min(startIndex, nodes.length); idx++) {
      const existing = runsById.get(nodes[idx].id);
      if (existing) {
        preservedRuns.push(existing);
      }
    }
    taskState.nodeRuns = preservedRuns;

    let currentDoc: SubtitleDocument | null = null;
    for (let i = Math.min(startIndex, nodes.length) - 1; i >= 0; i--) {
      const prevNode = nodes[i];
      if (prevNode.enabled && taskState.stepOutputs[prevNode.id]) {
        currentDoc = clone(taskState.stepOutputs[prevNode.id]);
        break;
      }
    }

    const completedStepCosts: StepCostSummary[] = taskState.nodeRuns
      .map((r) => r.cost_summary)
      .filter((c): c is StepCostSummary => c !== null);

    let lastEmittedFinal = false;

    const markCancelled = () => {
      task.status = 'cancelled';
      task.updated_at = nowIso();
      emit(taskProgressListeners, {
        task_id: task.id,
        status: 'cancelled',
        awaiting_review: false,
      });
    };

    for (let i = startIndex; i < nodes.length; i++) {
      if (taskState.cancelled) {
        markCancelled();
        return;
      }

      const node = nodes[i];
      delete taskState.stepInputs[node.id];
      delete taskState.stepOutputs[node.id];

      if (!node.enabled) {
        const skippedRun: NodeRunRecord = {
          task_id: task.id,
          node_id: node.id,
          node_name: node.name,
          node_kind: node.kind,
          status: 'skipped',
          model_used: null,
          backend_used: null,
          config_hash: computeMockNodeConfigHash(node, task),
          duration_ms: 0,
          batches: 0,
          retries: 0,
          usage: null,
          cost_summary: null,
          input_cache_path: null,
          output_cache_path: null,
          log_summary: 'Skipped (disabled)',
          sanitized_error: null,
          started_at: null,
          updated_at: nowIso(),
        };
        taskState.nodeRuns.push(skippedRun);
        lastEmittedFinal = false;
        emit(nodeStatusListeners, {
          task_id: task.id,
          node_id: node.id,
          step_index: i,
          status: 'skipped',
          progress: 1,
          completed_batches: null,
          total_batches: null,
          partial_usage: null,
          record: skippedRun,
          error: null,
        });
        continue;
      }

      const startedAt = nowIso();
      emit(nodeStatusListeners, {
        task_id: task.id,
        node_id: node.id,
        step_index: i,
        status: 'running',
        progress: 0.25,
        completed_batches: null,
        total_batches: null,
        partial_usage: null,
        record: null,
        error: null,
      });

      if (stepDelayMs > 0) {
        await new Promise((resolve) => setTimeout(resolve, stepDelayMs));
      } else {
        await Promise.resolve();
      }

      if (taskState.cancelled) {
        markCancelled();
        return;
      }

      const inputSnapshot = currentDoc ? clone(currentDoc) : null;
      const result = applyStepTransform(node, inputSnapshot, task);
      if (node.kind === 'smart_split' || node.kind === 'llm_transform') {
        const partialUsage: TokenUsage | null = result.usage
          ? {
              prompt_tokens: Math.round(result.usage.prompt_tokens / 2),
              completion_tokens: Math.round(result.usage.completion_tokens / 2),
              cached_tokens:
                result.usage.cached_tokens !== null
                  ? Math.round(result.usage.cached_tokens / 2)
                  : null,
              reasoning_tokens:
                result.usage.reasoning_tokens !== null
                  ? Math.round(result.usage.reasoning_tokens / 2)
                  : null,
            }
          : null;
        emit(nodeStatusListeners, {
          task_id: task.id,
          node_id: node.id,
          step_index: i,
          status: 'running',
          progress: 0.5,
          completed_batches: 1,
          total_batches: 2,
          partial_usage: partialUsage,
          record: null,
          error: null,
        });
      }
      if (node.kind !== 'extract_audio') {
        currentDoc = clone(result.outputDoc);
      }

      taskState.stepInputs[node.id] = inputSnapshot;
      taskState.stepOutputs[node.id] = clone(result.outputDoc);
      taskState.cacheBytes += 48_000;

      const record: NodeRunRecord = {
        task_id: task.id,
        node_id: node.id,
        node_name: node.name,
        node_kind: node.kind,
        status: 'completed',
        model_used: result.modelUsed,
        backend_used: result.backendUsed,
        config_hash: computeMockNodeConfigHash(node, task),
        duration_ms: node.kind === 'extract_audio' ? 420 : node.kind === 'asr' ? 2150 : 880,
        batches: node.kind === 'extract_audio' || node.kind === 'asr' ? 1 : 2,
        retries: 0,
        usage: result.usage,
        cost_summary: result.cost,
        input_cache_path: `/mock/cache/${task.id}/step_${i}_in.json`,
        output_cache_path: `/mock/cache/${task.id}/step_${i}_out.json`,
        log_summary: `Completed ${node.name}`,
        sanitized_error: null,
        asr_trace: node.kind === 'asr' ? buildMockAsrTrace(node, task) : null,
        started_at: startedAt,
        updated_at: nowIso(),
      };
      taskState.nodeRuns.push(record);
      completedStepCosts.push(result.cost);

      const isFinalStep = i === nodes.length - 1;
      const costSummary = aggregateTaskCost(
        isFinalStep ? 'final' : 'post_asr',
        clone(completedStepCosts),
        null,
      );
      lastEmittedFinal = isFinalStep;
      task.cost_summary = costSummary;
      task.updated_at = nowIso();

      emit(nodeStatusListeners, {
        task_id: task.id,
        node_id: node.id,
        step_index: i,
        status: 'completed',
        progress: 1,
        completed_batches: null,
        total_batches: null,
        partial_usage: null,
        record,
        error: null,
      });
      emit(costUpdatedListeners, {
        task_id: task.id,
        cost_summary: costSummary,
      });
    }

    if (taskState.cancelled) {
      markCancelled();
      return;
    }

    if (!lastEmittedFinal) {
      const finalSummary = aggregateTaskCost(
        'final',
        clone(completedStepCosts),
        null,
      );
      task.cost_summary = finalSummary;
      emit(costUpdatedListeners, {
        task_id: task.id,
        cost_summary: finalSummary,
      });
    }

    taskState.proofreadDoc = currentDoc
      ? clone(currentDoc)
      : { cues: [], language: task.source_language, has_word_timestamps: false };
    task.status = 'awaiting_review';
    task.updated_at = nowIso();
    emit(taskProgressListeners, {
      task_id: task.id,
      status: 'awaiting_review',
      awaiting_review: true,
    });
  }

  function seedTask(
    id: string,
    mediaPath: string,
    preset: WorkflowPreset,
    sourceLang: string | null,
    targetLang: string,
    updatedAt: string,
  ): void {
    const probe = buildSampleProbe(mediaPath);
    const snapshot = {
      preset_id: preset.id,
      preset_name: preset.name,
      nodes: clone(preset.nodes),
    };
    const task: TaskRecord = {
      id,
      batch_id: null,
      title: fileBasename(mediaPath),
      source_media_path: mediaPath,
      media_probe: probe,
      selected_audio_track: 0,
      source_language: sourceLang,
      target_language: targetLang,
      global_context: null,
      workflow_snapshot: snapshot,
      style_template_id: 'style-classic',
      status: 'pending',
      cost_summary: computePreRunSummary(probe.duration_ms, snapshot, settings, providers),
      error_summary: null,
      created_at: updatedAt,
      updated_at: updatedAt,
    };

    const state: MockTaskState = {
      task,
      batchName: null,
      nodeRuns: [],
      stepInputs: {},
      stepOutputs: {},
      proofreadDoc: { cues: [], language: sourceLang, has_word_timestamps: false },
      hasManualProofreadEdits: false,
      invalidatedFrom: null,
      invalidationReason: null,
      cancelled: false,
      cacheBytes: 128_000,
    };

    let currentDoc: SubtitleDocument | null = null;
    const stepCosts: StepCostSummary[] = [];
    snapshot.nodes.forEach((node, idx) => {
      const inputSnap = currentDoc ? clone(currentDoc) : null;
      const res = applyStepTransform(node, inputSnap, task);
      if (node.kind !== 'extract_audio') {
        currentDoc = clone(res.outputDoc);
      }
      state.stepInputs[node.id] = inputSnap;
      state.stepOutputs[node.id] = clone(res.outputDoc);
      stepCosts.push(res.cost);
      state.nodeRuns.push({
        task_id: id,
        node_id: node.id,
        node_name: node.name,
        node_kind: node.kind,
        status: 'completed',
        model_used: res.modelUsed,
        backend_used: res.backendUsed,
        config_hash: computeMockNodeConfigHash(node, task),
        duration_ms: node.kind === 'extract_audio' ? 400 : 1200,
        batches: 1,
        retries: 0,
        usage: res.usage,
        cost_summary: res.cost,
        input_cache_path: `/mock/cache/${id}/step_${idx}_in.json`,
        output_cache_path: `/mock/cache/${id}/step_${idx}_out.json`,
        log_summary: `Completed ${node.name}`,
        sanitized_error: null,
        asr_trace: node.kind === 'asr' ? buildMockAsrTrace(node, task) : null,
        started_at: updatedAt,
        updated_at: updatedAt,
      });
    });

    if (currentDoc) {
      state.proofreadDoc = clone(currentDoc);
    }
    if (seededCueCount && id === 'task-1') {
      state.proofreadDoc = {
        cues: buildBulkCues(seededCueCount),
        language: sourceLang,
        has_word_timestamps: false,
      };
    }
    task.status = 'awaiting_review';
    task.cost_summary = aggregateTaskCost('final', stepCosts, null);
    tasks.set(id, state);
  }

  // Pre-seed two realistic tasks so history & task switching work out of the box
  seedTask(
    'task-1',
    '/mock/media/TED_Talk_Demo.mp4',
    workflowPresets[1],
    'en',
    'zh-CN',
    '2026-11-28T09:00:00.000Z',
  );
  seedTask(
    'task-2',
    '/mock/media/Product_Launch_JP.mp4',
    workflowPresets[0],
    'ja',
    'zh-CN',
    '2026-11-28T09:05:00.000Z',
  );

  function getTaskStateOrThrow(taskId: string): MockTaskState {
    const found = tasks.get(taskId);
    if (!found) {
      throw new CoreClientError({
        error_code: 'storage',
        params: { detail: `task not found: ${taskId}` },
      });
    }
    return found;
  }

  function computeMockCacheStats(): CacheStatsDto {
    let totalBytes = 0;
    let taskCount = 0;
    for (const state of tasks.values()) {
      if (state.cacheBytes > 0) {
        totalBytes += state.cacheBytes;
        taskCount++;
      }
    }
    return {
      total_bytes: totalBytes,
      cache_dir: '/mock/cache/tasks',
      task_count: taskCount,
    };
  }

  function subscribe<T>(set: Set<(ev: T) => void>, handler: (ev: T) => void): Promise<UnsubscribeFn> {
    set.add(handler);
    return Promise.resolve(() => {
      set.delete(handler);
    });
  }

  return {
    async probeFiles(paths) {
      return paths.map((p) => buildSampleProbe(p));
    },

    async estimateTaskCost(durationMs, snapshot, sourceLanguage) {
      validateSnapshot(snapshot);
      const scoped: AppSettings = {
        ...settings,
        // AUTO estimates against the fallback model; an explicit language may hit a route.
        asr_language_routes: sourceLanguage
          ? settings.asr_language_routes
          : settings.asr_language_routes,
      };
      return computePreRunSummary(durationMs, snapshot, scoped, providers);
    },

    async createTasks(requests, batchName, autoStart) {
      if (!requests.length) {
        throw invalidWorkflow('create_tasks requires at least one task request');
      }
      for (const req of requests) {
        validateSnapshot(req.workflow_snapshot);
      }

      const cleanBatchName = batchName?.trim() || null;
      const isBatch = requests.length > 1 || cleanBatchName !== null;
      const batchId = isBatch ? `batch-${nextBatchCounter++}` : null;
      const effectiveBatchName = isBatch
        ? cleanBatchName || `Batch (${requests.length})`
        : null;

      const createdIds: string[] = [];
      const createdRecords: TaskRecord[] = [];
      const createdStates: MockTaskState[] = [];

      for (const req of requests) {
        const id = `task-${nextTaskCounter++}`;
        const timestamp = nowIso();
        const probe = req.media_probe ? clone(req.media_probe) : buildSampleProbe(req.source_media_path);
        const snapshot = clone(req.workflow_snapshot);
        const targetLanguage = req.target_language.trim() || settings.default_target_language;

        const task: TaskRecord = {
          id,
          batch_id: batchId,
          title: req.title?.trim() || fileBasename(req.source_media_path),
          source_media_path: req.source_media_path,
          media_probe: probe,
          selected_audio_track: req.selected_audio_track,
          source_language: req.source_language?.trim() || null,
          target_language: targetLanguage,
          global_context: req.global_context?.trim() || null,
          workflow_snapshot: snapshot,
          style_template_id: req.style_template_id?.trim() || 'style-classic',
          status: 'pending',
          cost_summary: computePreRunSummary(probe.duration_ms, snapshot, settings, providers),
          error_summary: null,
          created_at: timestamp,
          updated_at: timestamp,
        };

        const state: MockTaskState = {
          task,
          batchName: effectiveBatchName,
          nodeRuns: [],
          stepInputs: {},
          stepOutputs: {},
          proofreadDoc: { cues: [], language: task.source_language, has_word_timestamps: false },
          hasManualProofreadEdits: false,
          invalidatedFrom: null,
          invalidationReason: null,
          cancelled: false,
          cacheBytes: 64_000,
        };
        tasks.set(id, state);
        createdIds.push(id);
        createdRecords.push(task);
        createdStates.push(state);
      }

      if (autoStart) {
        for (const state of createdStates) {
          await runPipelineFrom(state, 0);
        }
      }

      return clone({
        batch_id: batchId,
        task_ids: createdIds,
        tasks: createdRecords,
      });
    },

    async listHistory() {
      // A brand-new install genuinely has no task history: the wizard must be reachable.
      if (scenario === 'fresh') {
        return [];
      }
      const items: TaskHistoryItem[] = Array.from(tasks.values())
        .sort((a, b) => b.task.updated_at.localeCompare(a.task.updated_at))
        .map((s) => ({
          id: s.task.id,
          batch_id: s.task.batch_id,
          batch_name: s.batchName,
          title: s.task.title,
          source_media_path: s.task.source_media_path,
          source_language: s.task.source_language,
          target_language: s.task.target_language,
          status: s.task.status,
          created_at: s.task.created_at,
          updated_at: s.task.updated_at,
        }));
      return clone(items);
    },

    async getTaskDetail(taskId) {
      const state = getTaskStateOrThrow(taskId);
      const dto: TaskDetailDto = {
        task: state.task,
        node_runs: state.nodeRuns,
        has_manual_proofread_edits: state.hasManualProofreadEdits,
        invalidated_from: state.invalidatedFrom,
        invalidation_reason: state.invalidationReason,
      };
      return clone(dto);
    },

    async getStepDetail(taskId, nodeId) {
      const state = getTaskStateOrThrow(taskId);
      const node = state.task.workflow_snapshot.nodes.find((n) => n.id === nodeId);
      const record = state.nodeRuns.find((r) => r.node_id === nodeId) ?? null;
      if (!node && !record) {
        throw new CoreClientError({
          error_code: 'storage',
          params: { detail: `node '${nodeId}' not found in task '${taskId}'` },
        });
      }
      const detail: StepDetailView = {
        node_id: nodeId,
        status: record?.status ?? 'pending',
        record,
        input_doc: state.stepInputs[nodeId] ?? null,
        output_doc: state.stepOutputs[nodeId] ?? null,
        cache_path: record?.output_cache_path ?? null,
      };
      return clone(detail);
    },

    async updateTaskSnapshot(request) {
      const state = getTaskStateOrThrow(request.task_id);
      if (state.task.status === 'running') {
        throw invalidWorkflow('cannot update task snapshot while task is running');
      }
      validateSnapshot(request.workflow_snapshot);
      state.task.workflow_snapshot = clone(request.workflow_snapshot);
      if (request.source_language !== null) {
        state.task.source_language = request.source_language.trim() || null;
      }
      if (request.target_language !== null && request.target_language.trim()) {
        state.task.target_language = request.target_language.trim();
      }
      if (request.global_context !== null) {
        state.task.global_context = request.global_context.trim() || null;
      }
      if (request.selected_audio_track !== null) {
        state.task.selected_audio_track = request.selected_audio_track;
      }
      if (request.style_template_id !== null) {
        state.task.style_template_id = request.style_template_id.trim() || null;
      }
      if (state.task.status === 'pending' && state.task.media_probe) {
        state.task.cost_summary = computePreRunSummary(
          state.task.media_probe.duration_ms,
          state.task.workflow_snapshot,
          settings,
          providers,
        );
      }
      if (state.task.status === 'pending') {
        state.invalidatedFrom = null;
        state.invalidationReason = null;
      } else {
        const preflight = computeTaskPreflight(state);
        state.invalidatedFrom = preflight.invalidated_from;
        state.invalidationReason = preflight.invalidation_reason;
      }
      state.task.updated_at = nowIso();
      return clone(state.task);
    },

    async pauseTask(taskId) {
      const state = getTaskStateOrThrow(taskId);
      if (state.task.status !== 'running') {
        return false;
      }
      state.cancelled = true;
      state.task.status = 'cancelled';
      state.task.updated_at = nowIso();
      return true;
    },

    async rerunFromStep(taskId, stepIndex, allowOverwriteProofread) {
      const state = getTaskStateOrThrow(taskId);
      const nodesLen = state.task.workflow_snapshot.nodes.length;
      if (stepIndex !== null && (stepIndex < 0 || stepIndex >= nodesLen)) {
        throw invalidWorkflow(`rerun step index ${stepIndex} out of bounds (len=${nodesLen})`);
      }
      if (state.hasManualProofreadEdits && !allowOverwriteProofread) {
        throw new CoreClientError({
          error_code: 'proofread_overwrite_requires_confirmation',
          params: {},
        });
      }
      const startIndex = stepIndex ?? state.invalidatedFrom ?? 0;
      await runPipelineFrom(state, startIndex);
      return null;
    },

    async deleteTask(taskId) {
      return this.deleteTasksBatch([taskId]);
    },

    async deleteTasksBatch(taskIds) {
      const uniqueIds: string[] = [];
      for (const raw of taskIds) {
        const trimmed = raw.trim();
        if (trimmed && !uniqueIds.includes(trimmed)) {
          uniqueIds.push(trimmed);
        }
      }
      const deletedIds: string[] = [];
      let freedBytes = 0;
      for (const id of uniqueIds) {
        const state = tasks.get(id);
        if (!state) {
          continue;
        }
        state.cancelled = true;
        freedBytes += state.cacheBytes;
        tasks.delete(id);
        deletedIds.push(id);
      }
      const result: DeleteTaskResult = {
        deleted_ids: deletedIds,
        freed_bytes: freedBytes,
      };
      return clone(result);
    },

    async getProofread(taskId) {
      const state = getTaskStateOrThrow(taskId);
      const dto: ProofreadDocDto = {
        task_id: taskId,
        doc: state.proofreadDoc,
        is_manual: state.hasManualProofreadEdits,
      };
      return clone(dto);
    },

    async saveProofread(taskId, doc, isManual) {
      const state = getTaskStateOrThrow(taskId);
      state.proofreadDoc = clone(doc);
      state.hasManualProofreadEdits = isManual;
      state.task.updated_at = nowIso();
      return null;
    },

    async evaluateProofreadQuality(taskId, doc) {
      const state = getTaskStateOrThrow(taskId);
      const docToEvaluate = doc ?? state.proofreadDoc;
      return evaluateSubtitleQualityMock(clone(docToEvaluate), state.task.target_language);
    },

    async extractPreviewFrame(taskId, timestampMs) {
      const state = getTaskStateOrThrow(taskId);
      return buildMockSvgPreview(state.task.title, timestampMs, null, null);
    },

    async renderPrecisePreview(taskId, cueId, timestampMs, style) {
      const state = getTaskStateOrThrow(taskId);
      const cue =
        (cueId !== null
          ? state.proofreadDoc.cues.find((c) => c.id === cueId)
          : undefined) ??
        state.proofreadDoc.cues[0] ??
        null;
      const effectiveTs =
        timestampMs > 0
          ? timestampMs
          : cue
            ? Math.round((cue.start_ms + cue.end_ms) / 2)
            : 1500;
      return buildMockSvgPreview(state.task.title, effectiveTs, cue, style);
    },

    async exportSubtitles(taskId, format, outputPath) {
      const state = getTaskStateOrThrow(taskId);
      const resolvedPath =
        outputPath?.trim() ||
        `${settings.default_export_dir || '/mock/exports'}/${state.task.title}.${format}`;
      if (state.task.status === 'awaiting_review') {
        state.task.status = 'completed';
        state.task.updated_at = nowIso();
        emit(taskProgressListeners, {
          task_id: taskId,
          status: 'completed',
          awaiting_review: false,
        });
      }
      return resolvedPath;
    },

    async queueExportJobs(requests) {
      const jobIds: string[] = [];
      for (const req of requests) {
        const state = getTaskStateOrThrow(req.task_id);
        const jobId = `export-job-${nextJobCounter++}`;
        jobIds.push(jobId);

        const suffix =
          req.target.kind === 'subtitle_file'
            ? req.target.format
            : req.target.mode === 'soft_sub_mkv'
              ? 'softsub.mkv'
              : req.target.mode === 'soft_sub_mp4'
                ? 'softsub.mp4'
                : 'hardsub.mp4';
        const outputPath =
          req.output_path?.trim() ||
          `${settings.default_export_dir || '/mock/exports'}/${state.task.title}.${suffix}`;

        emit(exportProgressListeners, {
          job_id: jobId,
          task_id: req.task_id,
          progress: 0.5,
          encoder: req.target.kind === 'video_synthesis' ? 'software_libx264' : null,
          completed: false,
          output_path: null,
          error: null,
        });

        if (state.task.status === 'awaiting_review') {
          state.task.status = 'completed';
          state.task.updated_at = nowIso();
          emit(taskProgressListeners, {
            task_id: req.task_id,
            status: 'completed',
            awaiting_review: false,
          });
        }

        emit(exportProgressListeners, {
          job_id: jobId,
          task_id: req.task_id,
          progress: 1.0,
          encoder: req.target.kind === 'video_synthesis' ? 'software_libx264' : null,
          completed: true,
          output_path: outputPath,
          error: null,
        });
      }
      return jobIds;
    },

    async listWorkflowPresets() {
      return clone(workflowPresets);
    },

    async saveWorkflowPreset(preset) {
      validateSnapshot({ preset_id: preset.id, preset_name: preset.name, nodes: preset.nodes });
      const idx = workflowPresets.findIndex((p) => p.id === preset.id);
      if (idx >= 0) {
        workflowPresets[idx] = clone(preset);
      } else {
        workflowPresets.push(clone(preset));
      }
      return null;
    },

    async deleteWorkflowPreset(presetId) {
      const target = workflowPresets.find((p) => p.id === presetId);
      if (target?.is_builtin) {
        throw invalidWorkflow('cannot delete built-in workflow preset');
      }
      workflowPresets = workflowPresets.filter((p) => p.id !== presetId);
      return null;
    },

    async listStyleTemplates() {
      return clone(styleTemplates);
    },

    async saveStyleTemplate(template) {
      const idx = styleTemplates.findIndex((s) => s.id === template.id);
      if (idx >= 0) {
        styleTemplates[idx] = clone(template);
      } else {
        styleTemplates.push(clone(template));
      }
      return null;
    },

    async listProviders() {
      return clone(providers);
    },

    async saveProvider(request) {
      const p = request.provider;
      const updatedHasKey =
        request.api_key === null
          ? undefined
          : request.api_key.trim().length > 0;

      if (p.kind === 'llm') {
        const idx = providers.llm_providers.findIndex((item) => item.id === p.id);
        const existingKey = idx >= 0 ? providers.llm_providers[idx].has_api_key : false;
        const dto: LlmProviderDto = {
          id: p.id.trim(),
          name: p.name,
          base_url: p.base_url,
          models: clone(p.models),
          default_model_id: p.default_model_id,
          enabled: p.enabled,
          has_api_key: updatedHasKey ?? existingKey,
          api_key_fingerprint: updatedHasKey === false
            ? null
            : (idx >= 0 ? providers.llm_providers[idx].api_key_fingerprint : MOCK_LLM_KEY_FINGERPRINT),
        };
        if (idx >= 0) {
          providers.llm_providers[idx] = dto;
        } else {
          providers.llm_providers.push(dto);
        }
      } else {
        const idx = providers.asr_providers.findIndex((item) => item.id === p.id);
        const existingKey = idx >= 0 ? providers.asr_providers[idx].has_api_key : false;
        const dto: AsrProviderDto = {
          id: p.id.trim(),
          name: p.name,
          base_url: p.base_url,
          model: p.model,
          max_file_size_bytes: p.max_file_size_bytes,
          price_per_minute: p.price_per_minute,
          currency: p.currency,
          enabled: p.enabled,
          has_api_key: updatedHasKey ?? existingKey,
          api_key_fingerprint: updatedHasKey === false
            ? null
            : (idx >= 0 ? providers.asr_providers[idx].api_key_fingerprint : MOCK_ASR_KEY_FINGERPRINT),
        };
        if (idx >= 0) {
          providers.asr_providers[idx] = dto;
        } else {
          providers.asr_providers.push(dto);
        }
      }
      return null;
    },

    async testProviderConnection(request) {
      if (shouldFailCloudProbes && request.kind === 'asr') {
        throw new CoreClientError({ error_code: 'other', params: { detail: 'connection timed out' } });
      }
      if (request.kind === 'asr') {
        const signature = `${request.model} ${request.base_url}`.toLowerCase();
        if (
          signature.includes('sensevoice') ||
          signature.includes('gpt-4o-transcribe') ||
          signature.includes('no-timestamps')
        ) {
          throw new CoreClientError({
            error_code: 'unsupported_asr_no_timestamps',
            params: {},
          });
        }
        return {
          ok: true,
          timestamp_granularity: 'word',
          message: 'ok',
        };
      }
      return {
        ok: true,
        timestamp_granularity: null,
        message: 'ok',
      };
    },

    async getSettings() {
      return clone(settings);
    },

    async saveSettings(next) {
      settings = {
        ...clone(next),
        cloud_concurrency: Math.max(1, next.cloud_concurrency),
      };
      return null;
    },

    async getExchangeRates() {
      const base = createBuiltinExchangeRates(true);
      if (settings.exchange_rates) {
        return clone({
          ...settings.exchange_rates,
          rates: { ...base.rates, ...settings.exchange_rates.rates },
        });
      }
      return base;
    },

    async refreshExchangeRates() {
      const snapshot = createBuiltinExchangeRates(false);
      snapshot.updated_at = nowIso();
      settings.exchange_rates = clone(snapshot);
      return clone(snapshot);
    },

    async getEngineStatus(): Promise<EngineStatusDto> {
      return buildMockEngineStatus(settings, missingModelIds);
    },

    async reprobeMediaEngines(): Promise<EngineStatusDto> {
      return buildMockEngineStatus(settings, missingModelIds);
    },

    async listDownloadableAssets(): Promise<DownloadableAssetDto[]> {
      return buildMockAssetCatalog(settings);
    },

    async downloadAsset(request: DownloadAssetRequest): Promise<string> {
      const catalog = buildMockAssetCatalog(settings);
      const entry = catalog.find((item) => item.id === request.asset_id);
      const kind = request.kind ?? entry?.kind ?? 'whisper_model';
      const fileName = request.file_name || entry?.display_name || request.asset_id;
      const total = entry?.size_bytes ?? 1_024_000;
      const dest = `/mock/assets/${kind}/${fileName}`;
      const tracker = { cancelled: false, downloaded: 0 };
      mockDownloads.set(request.asset_id, tracker);

      const emitProgress = (downloaded: number, phase: DownloadProgressEvent['phase']) => {
        emit(downloadProgressListeners, {
          asset_id: request.asset_id,
          downloaded_bytes: downloaded,
          total_bytes: total,
          completed: phase === 'completed',
          phase,
          error: null,
        });
      };

      const awaitStep = async () => {
        if (stepDelayMs > 0) {
          await new Promise((resolve) => setTimeout(resolve, stepDelayMs));
        }
      };

      emitProgress(0, 'downloading');
      for (const ratio of [0.35, 0.7]) {
        await awaitStep();
        if (tracker.cancelled) {
          emitProgress(tracker.downloaded, 'paused');
          throw new CoreClientError({ error_code: 'cancelled', params: {} });
        }
        tracker.downloaded = Math.round(total * ratio);
        emitProgress(tracker.downloaded, 'downloading');
      }
      await awaitStep();
      tracker.downloaded = total;
      emitProgress(total, 'verifying');
      await awaitStep();
      if (kind === 'ffmpeg' || kind === 'whisper_cli') {
        emitProgress(total, 'extracting');
        await awaitStep();
      }

      if (kind === 'whisper_model') {
        settings.local_asr.model_path = dest;
        const officialTier = /^ggml-(base|small|medium|large-v3-turbo|large-v3)/.exec(
          request.asset_id,
        )?.[1];
        settings.local_asr.model_name = officialTier ?? request.asset_id;
        const poolId = `managed-${request.asset_id}`;
        if (!mockPool(settings).some((model) => model.id === poolId)) {
          settings.configured_local_models = [...mockPool(settings), {
            id: poolId,
            display_name: officialTier ?? request.asset_id,
            file_name: `${request.asset_id}.bin`,
            path: dest,
            size_bytes: total,
            source: 'managed',
            quantization: /-q(\d+_\d+)$/.exec(request.asset_id)?.[1]?.toUpperCase() ?? 'GGML',
            arch: 'multilingual',
            official_tier: officialTier ?? null,
          }];
        }
        if (!settings.asr_fallback_model_ref) {
          settings.asr_fallback_model_ref = `local:${poolId}`;
        }
      } else if (kind === 'ffmpeg') {
        settings.ffmpeg_path = '/mock/assets/ffmpeg/ffmpeg';
        settings.ffprobe_path = '/mock/assets/ffmpeg/ffprobe';
      } else if (request.asset_id.toLowerCase().includes('cpu')) {
        settings.local_asr.cpu_whisper_bin_path = dest;
      } else {
        settings.local_asr.whisper_bin_path = dest;
      }

      emitProgress(total, 'completed');
      mockDownloads.delete(request.asset_id);
      return dest;
    },

    async pauseAssetDownload(assetId: string): Promise<boolean> {
      const tracker = mockDownloads.get(assetId);
      if (!tracker) {
        emit(downloadProgressListeners, {
          asset_id: assetId,
          downloaded_bytes: 0,
          total_bytes: 0,
          completed: false,
          phase: 'paused',
          error: null,
        });
        return false;
      }
      tracker.cancelled = true;
      emit(downloadProgressListeners, {
        asset_id: assetId,
        downloaded_bytes: tracker.downloaded,
        total_bytes: 0,
        completed: false,
        phase: 'paused',
        error: null,
      });
      return true;
    },

    async cancelAssetDownload(assetId: string): Promise<boolean> {
      const tracker = mockDownloads.get(assetId);
      if (tracker) {
        tracker.cancelled = true;
        mockDownloads.delete(assetId);
      }
      emit(downloadProgressListeners, {
        asset_id: assetId,
        downloaded_bytes: 0,
        total_bytes: 0,
        completed: false,
        phase: 'cancelled',
        error: null,
      });
      return true;
    },

    async testNetworkConnectivity(request): Promise<{
      results: Array<{
        target: string;
        host: string;
        reachable: boolean;
        latency_ms: number | null;
        status_code: number | null;
        error: string | null;
      }>;
    }> {
      const hostOf = (raw: string | null | undefined, fallback: string) => {
        const trimmed = (raw ?? '').trim();
        if (!trimmed) return fallback;
        try {
          return new URL(trimmed).host;
        } catch {
          return trimmed;
        }
      };
      const results = [
        {
          target: 'huggingface',
          host: hostOf(request.hf_mirror_base, 'huggingface.co'),
          reachable: true,
          latency_ms: request.hf_mirror_base?.trim() ? 118 : 286,
          status_code: 200,
          error: null,
        },
      ];
      if (request.include_github) {
        results.push({
          target: 'github',
          host: hostOf(request.github_mirror_prefix, 'github.com'),
          reachable: true,
          latency_ms: request.github_mirror_prefix?.trim() ? 142 : 312,
          status_code: 200,
          error: null,
        });
      }
      return { results };
    },

    async detectNetworkRegion(): Promise<NetworkRegionDto> {
      return { region: 'global', suggested_github_mirror: null, suggested_hf_mirror: null };
    },

    async importLocalAsset(
      assetKind: string,
      sourcePath: string,
    ): Promise<ImportAssetResultDto> {
      const trimmed = sourcePath.trim();
      if (!trimmed) {
        throw new CoreClientError({
          error_code: 'storage',
          params: { detail: 'source_path cannot be empty' },
        });
      }
      const normalized = assetKind.trim().toLowerCase();
      let autoLinkedFfprobe = false;
      if (normalized === 'ffmpeg') {
        settings.ffmpeg_path = trimmed;
        if (!settings.ffprobe_path) {
          settings.ffprobe_path = trimmed.replace(/ffmpeg(\.exe)?$/, 'ffprobe$1');
          autoLinkedFfprobe = true;
        }
      } else if (normalized === 'ffprobe') {
        settings.ffprobe_path = trimmed;
      } else if (normalized === 'whisper_cli' || normalized === 'whisper-cli') {
        settings.local_asr.whisper_bin_path = trimmed;
      } else if (normalized.includes('cpu')) {
        settings.local_asr.cpu_whisper_bin_path = trimmed;
      } else if (normalized.includes('model')) {
        settings.local_asr.model_path = trimmed;
        settings.local_asr.model_name = normalizeWhisperModelName(fileBasename(trimmed));
      } else {
        throw invalidWorkflow(`unknown asset_kind: ${assetKind}`);
      }
      return { engine_status: await buildMockEngineStatus(settings), auto_linked_ffprobe: autoLinkedFfprobe };
    },

    async listSystemFonts(): Promise<SystemFont[]> {
      return [
        { family: 'Microsoft YaHei', path: 'C:/Windows/Fonts/msyh.ttc', supports_cjk_hint: true },
        { family: 'PingFang SC', path: '/System/Library/Fonts/PingFang.ttc', supports_cjk_hint: true },
        { family: 'Noto Sans CJK SC', path: '/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc', supports_cjk_hint: true },
        { family: 'Inter', path: '/mock/fonts/Inter-Regular.ttf', supports_cjk_hint: false },
      ];
    },

    async getCacheStats(): Promise<CacheStatsDto> {
      return computeMockCacheStats();
    },

    async deleteProvider(kind, providerId) {
      if (kind === 'llm') {
        providers.llm_providers = providers.llm_providers.filter((p) => p.id !== providerId);
      } else {
        providers.asr_providers = providers.asr_providers.filter((p) => p.id !== providerId);
        const cloudRef = `cloud:${providerId}`;
        if (settings.asr_fallback_model_ref === cloudRef) {
          settings.asr_fallback_model_ref = null;
        }
        settings.asr_language_routes = Object.fromEntries(
          Object.entries(mockRoutes(settings)).filter(
            ([, route]) => route?.model_ref !== cloudRef,
          ),
        );
      }
      const key = providerFingerprintKey(kind, providerId);
      if (mockFingerprints(settings)[key]) {
        const next = { ...mockFingerprints(settings) };
        delete next[key];
        settings.verified_provider_fingerprints = next;
      }
      return null;
    },

    async getHardwareProfile() {
      return {
        detected: true,
        tier_label: 'Apple M2 Pro · 16 GB RAM · Apple Silicon GPU (9 GB unified)',
        cpu_model: 'Apple M2 Pro',
        cpu_cores: 10,
        gpu_summary: 'Apple Silicon GPU (9 GB unified)',
        vram_mb: 9_830,
        has_gpu_accel: true,
        total_ram_mb: 16_384,
        recommended_slot: 'balanced',
      } satisfies HardwareProfileDto;
    },

    async refreshRemoteManifest() {
      return buildMockAssetCatalog(settings);
    },

    async validateStorageDir(dirPath) {
      const trimmed = dirPath.trim();
      if (!trimmed.startsWith('/')) {
        throw new CoreClientError({
          error_code: 'storage_error',
          params: { detail: 'storage directory must be an absolute path' },
        });
      }
      return {
        dir_path: trimmed,
        exists: false,
        writable: true,
        free_bytes: 268_435_456_000,
      } satisfies DirCheckDto;
    },

    async updateStorageDir(target, newDir) {
      if (target === 'model') {
        settings.model_download_dir = newDir;
        settings.configured_local_models = mockPool(settings).map((model) => ({
          ...model,
          path: `${newDir}/${model.file_name}`,
        }));
        if (settings.local_asr.model_path) {
          settings.local_asr.model_path = `${newDir}/${settings.local_asr.model_path.split('/').pop()}`;
        }
      } else if (target === 'cli') {
        settings.whisper_cli_download_dir = newDir;
      } else if (target === 'probe') {
        settings.probe_download_dir = newDir;
        if (settings.dedicated_probe_model_path) {
          const name = settings.dedicated_probe_model_path.split(/[/\\]/).pop();
          if (name) {
            settings.dedicated_probe_model_path = `${newDir}/${name}`;
          }
        }
      } else {
        throw new CoreClientError({
          error_code: 'invalid_workflow',
          params: { detail: `unknown storage target '${target}'` },
        });
      }
      return buildMockEngineStatus(settings, missingModelIds);
    },

    async inspectGgmlModel(filePath) {
      if (!filePath.trim().toLowerCase().endsWith('.bin')) {
        throw new CoreClientError({
          error_code: 'invalid_workflow',
          params: { detail: 'invalid GGML model header' },
        });
      }
      const fileName = filePath.split('/').pop() ?? 'model.bin';
      return {
        magic: 1_734_838_636,
        n_vocab: 51_865,
        ftype: 8,
        arch: 'multilingual',
        quantization: 'Q5_0',
        size_bytes: fileName.includes('medium') ? 539_201_632 : 59_746_816,
      } satisfies GgmlHeaderInfo;
    },

    async importLocalWhisperModel(filePath, displayName) {
      const fileName = filePath.split('/').pop() ?? 'model.bin';
      const officialTier = /^ggml-(base|small|medium|large-v3-turbo|large-v3)/.exec(fileName)?.[1] ?? null;
      const model: ConfiguredLocalModel = {
        id: `imported-${fileName.replace(/\.bin$/, '')}`,
        display_name: displayName?.trim() || officialTier || fileName.replace(/\.bin$/, ''),
        file_name: fileName,
        path: filePath,
        size_bytes: 539_201_632,
        source: 'imported',
        quantization: 'Q5_0',
        arch: 'multilingual',
        official_tier: officialTier,
      };
      settings.configured_local_models = [
        ...mockPool(settings).filter((existing) => existing.path !== filePath),
        model,
      ];
      settings.local_asr.model_path = filePath;
      settings.local_asr.model_name = officialTier ?? model.display_name;
      if (!settings.asr_fallback_model_ref) {
        settings.asr_fallback_model_ref = `local:${model.id}`;
      }
      return clone(model);
    },

    async downloadCustomWhisperUrl(url, displayName) {
      if (!url.trim().toLowerCase().startsWith('https://')) {
        throw new CoreClientError({
          error_code: 'storage_error',
          params: { detail: 'model url must use https://' },
        });
      }
      const fileName = url.split('/').pop() ?? 'custom.bin';
      return this.importLocalWhisperModel(`/mock/models/${fileName}`, displayName);
    },

    async deleteConfiguredLocalModel(modelId, deleteSourceFile) {
      const index = mockPool(settings).findIndex((model) => model.id === modelId);
      if (index < 0) {
        throw new CoreClientError({
          error_code: 'storage_error',
          params: { detail: `configured model '${modelId}' was not found` },
        });
      }
      settings.configured_local_models = mockPool(settings).filter(
        (model) => model.id !== modelId,
      );
      const ref = `local:${modelId}`;
      if (settings.asr_fallback_model_ref === ref) {
        settings.asr_fallback_model_ref = null;
      }
      settings.asr_language_routes = Object.fromEntries(
        Object.entries(mockRoutes(settings)).filter(([, route]) => route?.model_ref !== ref),
      );
      if (deleteSourceFile) {
        missingModelIds.delete(modelId);
      }
      return buildMockEngineStatus(settings, missingModelIds);
    },

    async downloadDedicatedProbe() {
      settings.dedicated_probe_model_path = '/mock/assets/probe/ggml-base-q5_1.bin';
      return buildMockEngineStatus(settings, missingModelIds);
    },

    async deleteDedicatedProbe() {
      settings.dedicated_probe_model_path = null;
      return buildMockEngineStatus(settings, missingModelIds);
    },

    async revealInFileManager(path) {
      const trimmed = path.trim();
      const matchesTaskMedia = Array.from(tasks.values()).some(
        (s) => s.task.source_media_path.trim() === trimmed,
      );
      if (!trimmed.startsWith('/mock/') && !matchesTaskMedia) {
        throw new CoreClientError({
          error_code: 'invalid_workflow',
          params: { detail: `path '${path}' is outside the managed assets directories` },
        });
      }
      return null;
    },

    async clearCache(taskId) {
      if (taskId) {
        const state = tasks.get(taskId);
        if (state) {
          state.cacheBytes = 0;
        }
      } else {
        for (const state of tasks.values()) {
          state.cacheBytes = 0;
        }
      }
      return computeMockCacheStats();
    },

    onTaskProgress: (handler) => subscribe(taskProgressListeners, handler),
    onNodeStatus: (handler) => subscribe(nodeStatusListeners, handler),
    onCostUpdated: (handler) => subscribe(costUpdatedListeners, handler),
    onExportProgress: (handler) => subscribe(exportProgressListeners, handler),
    onDownloadProgress: (handler) => subscribe(downloadProgressListeners, handler),

    resolvePreviewUrl: (pathOrUrl) => pathOrUrl,
  };
}
