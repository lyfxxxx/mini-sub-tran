import type {
  AppSettings,
  CostEstimateStage,
  Currency,
  CurrencyAmount,
  ExchangeRatesSnapshot,
} from '@/bindings';
import { currencySymbol, formatCurrency } from '@/utils/format';

export interface CurrencyMeta {
  code: Currency;
  iso: string;
  symbol: string;
  zeroDecimal: boolean;
}

export const ALL_CURRENCIES: readonly CurrencyMeta[] = [
  { code: 'usd', iso: 'USD', symbol: '$', zeroDecimal: false },
  { code: 'cny', iso: 'CNY', symbol: '¥', zeroDecimal: false },
  { code: 'eur', iso: 'EUR', symbol: '€', zeroDecimal: false },
  { code: 'jpy', iso: 'JPY', symbol: '¥', zeroDecimal: true },
  { code: 'gbp', iso: 'GBP', symbol: '£', zeroDecimal: false },
  { code: 'hkd', iso: 'HKD', symbol: 'HK$', zeroDecimal: false },
  { code: 'twd', iso: 'TWD', symbol: 'NT$', zeroDecimal: false },
  { code: 'krw', iso: 'KRW', symbol: '₩', zeroDecimal: true },
  { code: 'cad', iso: 'CAD', symbol: 'CA$', zeroDecimal: false },
  { code: 'aud', iso: 'AUD', symbol: 'A$', zeroDecimal: false },
  { code: 'sgd', iso: 'SGD', symbol: 'S$', zeroDecimal: false },
] as const;

export const MANUAL_RATE_CURRENCIES: readonly CurrencyMeta[] = ALL_CURRENCIES.filter(
  (c) => c.code !== 'usd',
);

export const BUILTIN_FALLBACK_RATES: Readonly<Record<string, number>> = {
  USD: 1.0,
  CNY: 7.25,
  EUR: 0.92,
  JPY: 154.0,
  GBP: 0.79,
  HKD: 7.78,
  TWD: 32.5,
  KRW: 1380.0,
  CAD: 1.39,
  AUD: 1.54,
  SGD: 1.34,
};

const CURRENCY_META_MAP: Readonly<Record<Currency, CurrencyMeta>> = Object.fromEntries(
  ALL_CURRENCIES.map((meta) => [meta.code, meta]),
) as Readonly<Record<Currency, CurrencyMeta>>;

export function currencyIso(currency: Currency): string {
  return currency.toUpperCase();
}

export function currencyMeta(currency: Currency): CurrencyMeta {
  return CURRENCY_META_MAP[currency] ?? CURRENCY_META_MAP.usd;
}

/**
 * Infers the default display currency when `AppSettings.display_currency` is unset (`null`).
 */
export function defaultDisplayCurrencyForLocale(locale: string): Currency {
  const norm = locale.trim().toLowerCase().replace(/_/g, '-');
  if (norm === 'zh-cn' || norm === 'zh-hans' || norm.startsWith('zh-hans-')) {
    return 'cny';
  }
  if (
    norm === 'zh-tw' ||
    norm === 'zh-hk' ||
    norm === 'zh-mo' ||
    norm === 'zh-hant' ||
    norm.startsWith('zh-hant-')
  ) {
    return 'twd';
  }
  if (norm === 'ja' || norm.startsWith('ja-')) {
    return 'jpy';
  }
  return 'usd';
}

function isPositiveFinite(val: unknown): val is number {
  return typeof val === 'number' && Number.isFinite(val) && val > 0;
}

/**
 * Resolves effective USD-based exchange rates from builtin fallback, remote snapshot,
 * and optional user manual overrides (preserving legacy `usd_to_cny_rate` fallback).
 */
export function resolveEffectiveRates(
  settings: Pick<
    AppSettings,
    'exchange_rates' | 'manual_exchange_rates' | 'use_manual_exchange_rates' | 'usd_to_cny_rate'
  >,
  liveSnapshot?: ExchangeRatesSnapshot | null,
): ExchangeRatesSnapshot {
  const rates: Record<string, number> = { ...BUILTIN_FALLBACK_RATES };
  const remote = liveSnapshot ?? settings.exchange_rates ?? null;

  let source = remote?.source ?? 'builtin';
  let updatedAt = remote?.updated_at ?? null;
  let isFallback = remote ? remote.is_fallback : true;

  if (remote?.rates) {
    const baseIso = currencyIso(remote.base);
    const rawEntries = Object.entries(remote.rates);
    const normalizedRemote: Record<string, number> = {};
    for (const [key, val] of rawEntries) {
      const code = key.trim().toUpperCase();
      if (code && isPositiveFinite(val)) {
        normalizedRemote[code] = val;
      }
    }
    if (baseIso === 'USD') {
      Object.assign(rates, normalizedRemote);
    } else {
      normalizedRemote[baseIso] = normalizedRemote[baseIso] ?? 1;
      const baseRate = normalizedRemote[baseIso];
      const usdPerBase = normalizedRemote.USD;
      if (isPositiveFinite(baseRate) && isPositiveFinite(usdPerBase) && usdPerBase > 0) {
        const scaleToUsdBase = baseRate / usdPerBase;
        for (const [code, val] of Object.entries(normalizedRemote)) {
          if (code !== 'USD') {
            rates[code] = val * scaleToUsdBase;
          }
        }
      }
    }
  }

  if (settings.use_manual_exchange_rates) {
    let hasManualCny = false;
    if (settings.manual_exchange_rates) {
      for (const [key, val] of Object.entries(settings.manual_exchange_rates)) {
        const code = key.trim().toUpperCase();
        if (!code || code === 'USD' || !isPositiveFinite(val)) {
          continue;
        }
        rates[code] = val;
        if (code === 'CNY') {
          hasManualCny = true;
        }
      }
    }
    if (!hasManualCny && isPositiveFinite(settings.usd_to_cny_rate)) {
      rates.CNY = settings.usd_to_cny_rate;
    }
    source = 'manual';
    isFallback = false;
  }

  rates.USD = 1.0;

  return {
    base: 'usd',
    rates,
    updated_at: updatedAt,
    source,
    is_fallback: isFallback,
  };
}

function lookupRate(rates: ExchangeRatesSnapshot | null | undefined, currency: Currency): number | null {
  if (!rates?.rates) {
    return null;
  }
  const iso = currencyIso(currency);
  const direct = rates.rates[iso];
  if (isPositiveFinite(direct)) {
    return direct;
  }
  if (iso === currencyIso(rates.base)) {
    return 1.0;
  }
  return null;
}

export function convertCurrencyAmount(
  amount: number,
  from: Currency,
  to: Currency,
  rates: ExchangeRatesSnapshot | null | undefined,
): number | null {
  if (!Number.isFinite(amount)) {
    return null;
  }
  if (from === to) {
    return amount;
  }
  const fromRate = lookupRate(rates, from);
  const toRate = lookupRate(rates, to);
  if (!isPositiveFinite(fromRate) || !isPositiveFinite(toRate)) {
    return null;
  }
  return (amount / fromRate) * toRate;
}

export function formatAmountForDisplay(
  amount: number,
  currency: Currency,
  qualifySymbol = false,
): string {
  const safe = Number.isFinite(amount) ? amount : 0;
  const meta = currencyMeta(currency);
  const sym = currencySymbol(currency);
  let body: string;

  if (meta.zeroDecimal && (safe === 0 || Math.abs(safe) >= 1)) {
    const rounded = Math.round(safe);
    body = `${sym}${Object.is(rounded, -0) ? 0 : rounded}`;
  } else {
    body = formatCurrency(safe, currency);
  }

  return qualifySymbol ? `${meta.iso} ${body}` : body;
}

function hasSymbolCollision(source: Currency, display: Currency): boolean {
  return source !== display && currencySymbol(source) === currencySymbol(display);
}

export function formatDualCurrency(
  amount: number,
  sourceCurrency: Currency,
  displayCurrency: Currency,
  rates: ExchangeRatesSnapshot | null | undefined,
): string {
  if (sourceCurrency === displayCurrency) {
    return formatAmountForDisplay(amount, sourceCurrency);
  }
  const converted = convertCurrencyAmount(amount, sourceCurrency, displayCurrency, rates);
  if (converted === null) {
    return formatAmountForDisplay(amount, sourceCurrency);
  }
  const ambiguous = hasSymbolCollision(sourceCurrency, displayCurrency);
  return `≈ ${formatAmountForDisplay(converted, displayCurrency, ambiguous)} (${formatAmountForDisplay(amount, sourceCurrency, ambiguous)})`;
}

export function formatDualCurrencyRange(
  min: number,
  max: number,
  sourceCurrency: Currency,
  displayCurrency: Currency,
  rates: ExchangeRatesSnapshot | null | undefined,
): string {
  if (sourceCurrency === displayCurrency) {
    return `${formatAmountForDisplay(min, sourceCurrency)}–${formatAmountForDisplay(max, sourceCurrency)}`;
  }
  const cMin = convertCurrencyAmount(min, sourceCurrency, displayCurrency, rates);
  const cMax = convertCurrencyAmount(max, sourceCurrency, displayCurrency, rates);
  if (cMin === null || cMax === null) {
    return `${formatAmountForDisplay(min, sourceCurrency)}–${formatAmountForDisplay(max, sourceCurrency)}`;
  }
  const ambiguous = hasSymbolCollision(sourceCurrency, displayCurrency);
  return `≈ ${formatAmountForDisplay(cMin, displayCurrency, ambiguous)}–${formatAmountForDisplay(cMax, displayCurrency, ambiguous)} (${formatAmountForDisplay(min, sourceCurrency, ambiguous)}–${formatAmountForDisplay(max, sourceCurrency, ambiguous)})`;
}

export type MixedTotalsMode = CostEstimateStage | 'actual_only' | 'estimated_only';

function formatActualTotalsSlice(
  entries: readonly CurrencyAmount[],
  displayCurrency: Currency,
  rates: ExchangeRatesSnapshot | null | undefined,
): string {
  const hasForeign = entries.some((a) => a.currency !== displayCurrency);
  const anyAmbiguous = entries.some((a) => hasSymbolCollision(a.currency, displayCurrency));

  let sumConverted = 0;
  let allConvertible = true;
  const nativeParts: string[] = [];

  for (const amt of entries) {
    const ambiguousNative = hasSymbolCollision(amt.currency, displayCurrency);
    nativeParts.push(formatAmountForDisplay(amt.actual_spent, amt.currency, ambiguousNative));
    const converted = convertCurrencyAmount(amt.actual_spent, amt.currency, displayCurrency, rates);
    if (converted === null) {
      allConvertible = false;
    } else {
      sumConverted += converted;
    }
  }

  if (!hasForeign) {
    return formatAmountForDisplay(sumConverted, displayCurrency);
  }
  if (allConvertible) {
    return `≈ ${formatAmountForDisplay(sumConverted, displayCurrency, anyAmbiguous)} (${nativeParts.join(' + ')})`;
  }
  return nativeParts.join(' + ');
}

function formatEstimatedTotalsSlice(
  entries: readonly CurrencyAmount[],
  displayCurrency: Currency,
  rates: ExchangeRatesSnapshot | null | undefined,
): string {
  const hasForeign = entries.some((a) => a.currency !== displayCurrency);
  const anyAmbiguous = entries.some((a) => hasSymbolCollision(a.currency, displayCurrency));

  let sumMin = 0;
  let sumMax = 0;
  let allConvertible = true;
  const nativeParts: string[] = [];

  for (const amt of entries) {
    const ambiguousNative = hasSymbolCollision(amt.currency, displayCurrency);
    nativeParts.push(
      `${formatAmountForDisplay(amt.estimated_min, amt.currency, ambiguousNative)}–${formatAmountForDisplay(amt.estimated_max, amt.currency, ambiguousNative)}`,
    );
    const cMin = convertCurrencyAmount(amt.estimated_min, amt.currency, displayCurrency, rates);
    const cMax = convertCurrencyAmount(amt.estimated_max, amt.currency, displayCurrency, rates);
    if (cMin === null || cMax === null) {
      allConvertible = false;
    } else {
      sumMin += cMin;
      sumMax += cMax;
    }
  }

  if (!hasForeign) {
    return `${formatAmountForDisplay(sumMin, displayCurrency)}–${formatAmountForDisplay(sumMax, displayCurrency)}`;
  }
  if (allConvertible) {
    return `≈ ${formatAmountForDisplay(sumMin, displayCurrency, anyAmbiguous)}–${formatAmountForDisplay(sumMax, displayCurrency, anyAmbiguous)} (${nativeParts.join(' + ')})`;
  }
  return nativeParts.join(' + ');
}

/**
 * Formats an aggregated `CurrencyAmount[]` array across possibly heterogeneous currencies,
 * rendering a converted display-currency primary total with native currency breakdown when needed.
 */
export function formatMixedTotals(
  totals: readonly CurrencyAmount[],
  mode: MixedTotalsMode,
  displayCurrency: Currency,
  rates: ExchangeRatesSnapshot | null | undefined,
): string {
  if (totals.length === 0) {
    return '';
  }
  if (mode === 'actual_only') {
    return formatActualTotalsSlice(totals, displayCurrency, rates);
  }
  if (mode === 'estimated_only') {
    return formatEstimatedTotalsSlice(totals, displayCurrency, rates);
  }

  const positiveActual = totals.filter((a) => a.actual_spent > 0);
  const positiveRemaining = totals.filter((a) => a.estimated_max > 0);

  if (mode === 'final' && positiveRemaining.length === 0) {
    const slice = positiveActual.length > 0 ? positiveActual : totals;
    return formatActualTotalsSlice(slice, displayCurrency, rates);
  }

  if (positiveActual.length === 0) {
    const slice = positiveRemaining.length > 0 ? positiveRemaining : totals;
    return formatEstimatedTotalsSlice(slice, displayCurrency, rates);
  }

  if (positiveRemaining.length === 0) {
    return formatActualTotalsSlice(positiveActual, displayCurrency, rates);
  }

  return `${formatActualTotalsSlice(positiveActual, displayCurrency, rates)} + ${formatEstimatedTotalsSlice(positiveRemaining, displayCurrency, rates)}`;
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
