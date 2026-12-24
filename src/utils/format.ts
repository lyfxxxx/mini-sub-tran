import type {
  ConfiguredLocalModel,
  Currency,
  CurrencyAmount,
  HardwareEncoder,
  NodeStatus,
  PipelineNode,
  TaskCostSummary,
  TaskRecord,
  TaskStatus,
} from '@/bindings';

export function fileBasename(filePath: string): string {
  const parts = filePath.split(/[/\\]/).filter(Boolean);
  return parts.at(-1) || filePath;
}

const MIDDLE_ELLIPSIS = '…';

/**
 * Truncates a long filename in the middle so that the extension and trailing
 * episode/version suffix stay visible (e.g. `2026_Conference_…_EP12.mp4`).
 * Returns the original string untouched when it already fits within `maxChars`.
 */
export function truncateMiddleFilename(name: string, maxChars = 36): string {
  const trimmed = name.trim();
  if (trimmed.length <= maxChars) {
    return trimmed;
  }
  if (maxChars <= 1) {
    return MIDDLE_ELLIPSIS.slice(0, Math.max(0, maxChars));
  }
  if (maxChars <= 4) {
    return `${trimmed.slice(0, maxChars - 1)}${MIDDLE_ELLIPSIS}`;
  }

  const lastDot = trimmed.lastIndexOf('.');
  const hasExtension =
    lastDot > 0 && lastDot < trimmed.length - 1 && trimmed.length - lastDot <= 12;
  const extension = hasExtension ? trimmed.slice(lastDot) : '';
  const stem = hasExtension ? trimmed.slice(0, lastDot) : trimmed;
  const budget = maxChars - extension.length - MIDDLE_ELLIPSIS.length;

  if (budget < 2 || stem.length <= budget) {
    return `${trimmed.slice(0, maxChars - MIDDLE_ELLIPSIS.length)}${MIDDLE_ELLIPSIS}`;
  }

  const head = Math.ceil(budget * 0.6);
  const tail = budget - head;
  return `${stem.slice(0, head)}${MIDDLE_ELLIPSIS}${stem.slice(stem.length - tail)}${extension}`;
}

const CURRENCY_SYMBOLS: Record<Currency, string> = {
  usd: '$',
  cny: '¥',
  eur: '€',
  jpy: '¥',
  gbp: '£',
  hkd: 'HK$',
  twd: 'NT$',
  krw: '₩',
  cad: 'CA$',
  aud: 'A$',
  sgd: 'S$',
};

export function currencySymbol(currency: Currency): string {
  return CURRENCY_SYMBOLS[currency] ?? '$';
}

/**
 * Formats currency values while preserving precision for sub-cent LLM / ASR estimates.
 */
export function formatCurrency(amount: number, currency: Currency): string {
  const sym = currencySymbol(currency);
  const abs = Math.abs(amount);
  if (abs === 0) {
    return `${sym}0.00`;
  }
  if (abs < 0.01) {
    return `${sym}${amount.toFixed(5)}`;
  }
  if (abs < 1) {
    return `${sym}${amount.toFixed(4)}`;
  }
  return `${sym}${amount.toFixed(2)}`;
}

/**
 * Formats media duration in `MM:SS` or `HH:MM:SS` for tabular display.
 */
export function formatMediaDuration(ms: number): string {
  const totalSeconds = Math.max(0, Math.round(ms / 1000));
  const hours = Math.floor(totalSeconds / 3600);
  const minutes = Math.floor((totalSeconds % 3600) / 60);
  const seconds = totalSeconds % 60;
  const pad = (n: number) => String(n).padStart(2, '0');
  if (hours > 0) {
    return `${pad(hours)}:${pad(minutes)}:${pad(seconds)}`;
  }
  return `${pad(minutes)}:${pad(seconds)}`;
}

export function formatStepDuration(ms: number): string {
  if (ms < 1000) {
    return `${Math.round(ms)} ms`;
  }
  return `${(ms / 1000).toFixed(2)} s`;
}

function formatCompactSeconds(totalSeconds: number): string {
  if (totalSeconds < 1) {
    return '< 1s';
  }
  if (totalSeconds < 60) {
    return `${totalSeconds}s`;
  }
  const hours = Math.floor(totalSeconds / 3600);
  const minutes = Math.floor((totalSeconds % 3600) / 60);
  const seconds = totalSeconds % 60;
  if (hours > 0) {
    return minutes > 0 ? `${hours}h ${minutes}m` : `${hours}h`;
  }
  return seconds > 0 ? `${minutes}m ${seconds}s` : `${minutes}m`;
}

/**
 * Formats an estimated wall-clock duration interval (`[minMs, maxMs]`) compactly (`"12–28s"`, `"2m 10s–4m"`).
 */
export function formatDurationRange(
  minMs: number | null | undefined,
  maxMs: number | null | undefined,
): string | null {
  const maxRaw = maxMs ?? minMs ?? 0;
  const minRaw = minMs ?? maxMs ?? 0;
  if (!Number.isFinite(maxRaw) || maxRaw <= 0) {
    return null;
  }
  const safeMin = Math.max(0, Number.isFinite(minRaw) ? minRaw : 0);
  const lo = Math.round(safeMin / 1000);
  const hi = Math.max(lo, Math.round(maxRaw / 1000));

  if (lo === 0 && hi === 0) {
    return '< 1s';
  }
  if (lo === hi) {
    return formatCompactSeconds(lo);
  }
  if (lo >= 1 && hi < 60) {
    return `${lo}–${hi}s`;
  }
  return `${formatCompactSeconds(lo)}–${formatCompactSeconds(hi)}`;
}

/**
 * Formats a subtitle cue timestamp in `MM:SS.mmm` (or `HH:MM:SS.mmm` for >= 1h).
 */
export function formatCueTimestamp(ms: number): string {
  const safeMs = Math.max(0, Math.round(ms));
  const millis = safeMs % 1000;
  const totalSeconds = Math.floor(safeMs / 1000);
  const seconds = totalSeconds % 60;
  const totalMinutes = Math.floor(totalSeconds / 60);
  const minutes = totalMinutes % 60;
  const hours = Math.floor(totalMinutes / 60);
  const pad2 = (n: number) => String(n).padStart(2, '0');
  const pad3 = (n: number) => String(n).padStart(3, '0');
  if (hours > 0) {
    return `${pad2(hours)}:${pad2(minutes)}:${pad2(seconds)}.${pad3(millis)}`;
  }
  return `${pad2(totalMinutes)}:${pad2(seconds)}.${pad3(millis)}`;
}

/**
 * Parses `MM:SS.mmm` or `HH:MM:SS.mmm` (`.` or `,` decimal separator) into milliseconds.
 */
export function parseCueTimestamp(raw: string): number | null {
  const trimmed = raw.trim();
  if (!trimmed) {
    return null;
  }
  const match = trimmed.match(/^(?:(\d+):)?(\d{1,2}):(\d{1,2})(?:[.,](\d{1,3}))?$/);
  if (!match) {
    return null;
  }
  const hours = match[1] !== undefined ? Number.parseInt(match[1], 10) : 0;
  const minutes = Number.parseInt(match[2], 10);
  const seconds = Number.parseInt(match[3], 10);
  const fracRaw = match[4] ?? '0';
  const millis = Number.parseInt(fracRaw.padEnd(3, '0'), 10);
  if (
    !Number.isFinite(hours) ||
    !Number.isFinite(minutes) ||
    !Number.isFinite(seconds) ||
    !Number.isFinite(millis) ||
    seconds >= 60 ||
    (match[1] !== undefined && minutes >= 60)
  ) {
    return null;
  }
  return ((hours * 60 + minutes) * 60 + seconds) * 1000 + millis;
}

const GGML_FTYPE_LABELS: Record<number, string> = {
  0: 'FP32',
  1: 'FP16',
  2: 'Q4_0',
  3: 'Q4_1',
  7: 'Q8_0',
  8: 'Q5_0',
  9: 'Q5_1',
  10: 'Q2_K',
  11: 'Q3_K',
  12: 'Q4_K',
  13: 'Q5_K',
  14: 'Q6_K',
};

/**
 * Normalizes GGML quantization strings, converting legacy version-encoded values
 * like `GGML (ftype 2008)` into `Q5_0`.
 */
export function formatQuantizationLabel(raw: string | null | undefined): string {
  const trimmed = (raw ?? '').trim();
  if (!trimmed) {
    return '';
  }
  const match = /^GGML\s*\(ftype\s+(\d+)\)$/i.exec(trimmed);
  if (!match) {
    return trimmed;
  }
  const parsed = Number.parseInt(match[1], 10);
  const normalized = parsed >= 1000 ? parsed % 1000 : parsed;
  return GGML_FTYPE_LABELS[normalized] ?? trimmed;
}

/** Returns `true` only when `official_tier` adds new info beyond `display_name`. */
export function shouldShowOfficialTier(model: Pick<ConfiguredLocalModel, 'display_name' | 'official_tier'>): boolean {
  const tier = (model.official_tier ?? '').trim();
  if (!tier) {
    return false;
  }
  return tier.toLowerCase() !== model.display_name.trim().toLowerCase();
}

/** Builds a deduplicated dropdown option label for a configured local model. */
export function formatLocalModelOptionLabel(
  model: Pick<ConfiguredLocalModel, 'display_name' | 'quantization' | 'size_bytes'>,
  localLabel: string,
): string {
  const details = [localLabel];
  const quant = formatQuantizationLabel(model.quantization);
  if (quant) {
    details.push(quant);
  }
  if (model.size_bytes > 0) {
    details.push(formatBytes(model.size_bytes));
  }
  return `${model.display_name}（${details.join(' · ')}）`;
}

export function formatBytes(bytes: number): string {
  if (bytes <= 0) {
    return '0 B';
  }
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  let val = bytes;
  let idx = 0;
  while (val >= 1024 && idx < units.length - 1) {
    val /= 1024;
    idx++;
  }
  return `${val < 10 && idx > 0 ? val.toFixed(1) : Math.round(val)} ${units[idx]}`;
}

export function formatTokenCount(tokens: number): string {
  return Math.max(0, Math.round(tokens)).toLocaleString('en-US');
}

export function formatPercent(ratio: number): string {
  const pct = Math.min(100, Math.max(0, ratio * 100));
  return Number.isInteger(pct) ? String(pct) : pct.toFixed(1);
}

const STATUS_TONE_CLASSES: Record<TaskStatus | NodeStatus, string> = {
  pending: 'bg-surface-muted text-ink-secondary border-hairline',
  running: 'bg-accent-soft text-ink border-transparent',
  paused: 'bg-amber-500/15 text-amber-700 dark:text-amber-300 border-amber-500/25',
  awaiting_review: 'bg-sky-500/15 text-sky-700 dark:text-sky-300 border-sky-500/25',
  completed: 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300 border-emerald-500/25',
  failed: 'bg-rose-500/15 text-rose-700 dark:text-rose-300 border-rose-500/25',
  cancelled: 'bg-surface-muted text-ink-muted border-hairline',
  skipped: 'bg-surface-muted text-ink-muted border-hairline',
  invalidated: 'bg-amber-500/15 text-amber-700 dark:text-amber-300 border-amber-500/25',
};

export function statusBadgeClass(status: TaskStatus | NodeStatus): string {
  return STATUS_TONE_CLASSES[status] ?? STATUS_TONE_CLASSES.pending;
}

const KNOWN_ENCODER_KEYS = new Set([
  'nvenc',
  'qsv',
  'amf',
  'videotoolbox',
  'video_toolbox',
  'vaapi',
  'software_libx264',
]);

/**
 * Formats a hardware or software H.264 encoder value into a localized label.
 */
export function formatEncoderLabel(
  t: (key: string) => string,
  enc: HardwareEncoder,
): string {
  const raw = typeof enc === 'string' ? enc : enc.custom;
  const normalized = raw.trim().toLowerCase();
  if (KNOWN_ENCODER_KEYS.has(normalized)) {
    return t(`models.encoders.${normalized}`);
  }
  return raw;
}

const BUILTIN_NODE_I18N_KEYS: Record<string, string> = {
  extract_audio: 'workflow.node.extract_audio',
  asr: 'workflow.node.asr',
  smart_split: 'workflow.node.smart_split',
  proofread_source: 'workflow.node.proofread',
  translate: 'workflow.node.translate',
  reflection_translate: 'workflow.node.reflection_translate',
};

export function resolveStepI18nKey(
  nodeId: string,
  nodes?: PipelineNode[],
): string | null {
  const matched = nodes?.find((n) => n.id === nodeId);
  if (matched?.i18n_key) {
    return matched.i18n_key;
  }
  return BUILTIN_NODE_I18N_KEYS[nodeId] ?? null;
}

export function sumEstimatedTokens(summary: TaskCostSummary): { min: number; max: number } {
  let min = 0;
  let max = 0;
  for (const step of summary.steps) {
    min += step.estimated_tokens_min ?? 0;
    max += step.estimated_tokens_max ?? 0;
  }
  return { min, max };
}

export interface BatchAggregateStats {
  totalsByCurrency: CurrencyAmount[];
  totalPromptTokens: number;
  totalCompletionTokens: number;
  totalEstimatedTokensMax: number;
  hasActualSpend: boolean;
}

/**
 * Aggregates estimated/actual currency amounts and token counts across all tasks in a batch.
 */
export function aggregateBatchStats(
  tasks: TaskRecord[],
  usdToCnyRate: number | null,
): BatchAggregateStats {
  const byCurr = new Map<Currency, CurrencyAmount>();
  const ensureCurr = (currency: Currency): CurrencyAmount => {
    let entry = byCurr.get(currency);
    if (!entry) {
      entry = {
        currency,
        estimated_min: 0,
        estimated_max: 0,
        actual_spent: 0,
        cache_savings: 0,
      };
      byCurr.set(currency, entry);
    }
    return entry;
  };

  let totalPromptTokens = 0;
  let totalCompletionTokens = 0;
  let totalEstimatedTokensMax = 0;
  let hasActualSpend = false;

  for (const task of tasks) {
    const summary = task.cost_summary;
    if (!summary) {
      continue;
    }
    totalPromptTokens += summary.total_usage.prompt_tokens;
    totalCompletionTokens += summary.total_usage.completion_tokens;
    for (const step of summary.steps) {
      totalEstimatedTokensMax += step.estimated_tokens_max ?? 0;
    }
    for (const amt of summary.totals_by_currency) {
      const target = ensureCurr(amt.currency);
      target.estimated_min += amt.estimated_min;
      target.estimated_max += amt.estimated_max;
      target.actual_spent += amt.actual_spent;
      target.cache_savings += amt.cache_savings;
      if (amt.actual_spent > 0) {
        hasActualSpend = true;
      }
    }
  }

  let totalsByCurrency = Array.from(byCurr.values());
  if (usdToCnyRate && usdToCnyRate > 0 && totalsByCurrency.length > 0) {
    const converted: CurrencyAmount = {
      currency: 'cny',
      estimated_min: 0,
      estimated_max: 0,
      actual_spent: 0,
      cache_savings: 0,
    };
    for (const item of totalsByCurrency) {
      const mult = item.currency === 'usd' ? usdToCnyRate : 1;
      converted.estimated_min += item.estimated_min * mult;
      converted.estimated_max += item.estimated_max * mult;
      converted.actual_spent += item.actual_spent * mult;
      converted.cache_savings += item.cache_savings * mult;
    }
    totalsByCurrency = [converted];
  }

  return {
    totalsByCurrency,
    totalPromptTokens,
    totalCompletionTokens,
    totalEstimatedTokensMax,
    hasActualSpend,
  };
}
