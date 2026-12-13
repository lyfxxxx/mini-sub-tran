import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import type { CurrencyAmount, ExchangeRatesSnapshot } from '@/bindings';
import {
  ALL_CURRENCIES,
  BUILTIN_FALLBACK_RATES,
  convertCurrencyAmount,
  defaultDisplayCurrencyForLocale,
  formatDualCurrency,
  formatDualCurrencyRange,
  formatDurationRange,
  formatMixedTotals,
  resolveEffectiveRates,
} from '@/utils/currency';

describe('currency utilities & duration formatter', () => {
  it('exposes all 11 supported currencies in deterministic order', () => {
    expect(ALL_CURRENCIES).toHaveLength(11);
    expect(ALL_CURRENCIES.map((c) => c.code)).toEqual([
      'usd',
      'cny',
      'eur',
      'jpy',
      'gbp',
      'hkd',
      'twd',
      'krw',
      'cad',
      'aud',
      'sgd',
    ]);
    for (const meta of ALL_CURRENCIES) {
      expect(BUILTIN_FALLBACK_RATES[meta.iso]).toBeGreaterThan(0);
    }
  });

  it('mirrors the Rust builtin fallback table rate-for-rate', () => {
    // P2-7: parse the Rust source so a one-sided rate change can never drift silently.
    const rustSource = readFileSync(
      resolve(process.cwd(), 'crates/core/src/cost/exchange.rs'),
      'utf8',
    );
    const ratesStart = rustSource.indexOf('let rates: BTreeMap<String, f64> = [');
    const fallbackBody = rustSource.slice(
      ratesStart,
      rustSource.indexOf('].into_iter()', ratesStart),
    );
    const rustRates: Record<string, number> = {};
    for (const match of fallbackBody.matchAll(/\("([A-Z]{3})",\s*([\d.]+)\)/g)) {
      rustRates[match[1]] = Number(match[2]);
    }

    expect(Object.keys(rustRates)).toHaveLength(11);
    expect(BUILTIN_FALLBACK_RATES).toEqual(rustRates);
  });

  it('infers default display currency from locale cleanly', () => {
    expect(defaultDisplayCurrencyForLocale('zh-CN')).toBe('cny');
    expect(defaultDisplayCurrencyForLocale('zh_TW')).toBe('twd');
    expect(defaultDisplayCurrencyForLocale('zh-HK')).toBe('twd');
    expect(defaultDisplayCurrencyForLocale('ja-JP')).toBe('jpy');
    expect(defaultDisplayCurrencyForLocale('en-US')).toBe('usd');
    expect(defaultDisplayCurrencyForLocale('fr')).toBe('usd');
  });

  it('resolves live rates, normalizes non-USD base, and honors manual + legacy overrides', () => {
    const eurBaseSnapshot: ExchangeRatesSnapshot = {
      base: 'eur',
      rates: {
        EUR: 1,
        USD: 1.1,
        CNY: 7.7,
      },
      updated_at: '2026-01-01T00:00:00Z',
      source: 'frankfurter',
      is_fallback: false,
    };

    const resolvedLive = resolveEffectiveRates(
      {
        exchange_rates: eurBaseSnapshot,
        manual_exchange_rates: {},
        use_manual_exchange_rates: false,
        usd_to_cny_rate: null,
      },
      eurBaseSnapshot,
    );
    expect(resolvedLive.base).toBe('usd');
    expect(resolvedLive.is_fallback).toBe(false);
    expect(resolvedLive.rates.USD).toBe(1);
    expect(resolvedLive.rates.CNY).toBeCloseTo(7.0, 5);
    expect(resolvedLive.rates.EUR).toBeCloseTo(1 / 1.1, 5);

    const eurOmittedBase = resolveEffectiveRates(
      {
        exchange_rates: null,
        manual_exchange_rates: {},
        use_manual_exchange_rates: false,
        usd_to_cny_rate: null,
      },
      {
        base: 'eur',
        rates: { USD: 1.1, CNY: 7.7 },
        updated_at: '2026-01-01T00:00:00Z',
        source: 'frankfurter',
        is_fallback: false,
      },
    );
    expect(eurOmittedBase.rates.EUR).toBeCloseTo(1 / 1.1, 5);
    expect(eurOmittedBase.rates.CNY).toBeCloseTo(7.0, 5);

    const legacyManual = resolveEffectiveRates(
      {
        exchange_rates: eurBaseSnapshot,
        manual_exchange_rates: { EUR: 0.9 },
        use_manual_exchange_rates: true,
        usd_to_cny_rate: 7.15,
      },
      eurBaseSnapshot,
    );
    expect(legacyManual.source).toBe('manual');
    expect(legacyManual.is_fallback).toBe(false);
    expect(legacyManual.rates.EUR).toBe(0.9);
    expect(legacyManual.rates.CNY).toBe(7.15);

    const explicitManual = resolveEffectiveRates(
      {
        exchange_rates: eurBaseSnapshot,
        manual_exchange_rates: { CNY: 7.33 },
        use_manual_exchange_rates: true,
        usd_to_cny_rate: 7.15,
      },
      eurBaseSnapshot,
    );
    expect(explicitManual.rates.CNY).toBe(7.33);
  });

  it('converts cross-currency amounts safely and rejects invalid inputs', () => {
    const snap: ExchangeRatesSnapshot = {
      base: 'usd',
      rates: { ...BUILTIN_FALLBACK_RATES },
      updated_at: null,
      source: 'builtin',
      is_fallback: true,
    };
    expect(convertCurrencyAmount(10, 'eur', 'eur', snap)).toBe(10);
    expect(convertCurrencyAmount(0.92, 'eur', 'jpy', snap)).toBeCloseTo(154, 5);
    expect(convertCurrencyAmount(Number.NaN, 'usd', 'cny', snap)).toBeNull();
    expect(convertCurrencyAmount(1, 'usd', 'eur', null)).toBeNull();
  });

  it('formats dual currency single & range values cleanly with CNY/JPY disambiguation', () => {
    const snap: ExchangeRatesSnapshot = {
      base: 'usd',
      rates: { ...BUILTIN_FALLBACK_RATES },
      updated_at: null,
      source: 'builtin',
      is_fallback: true,
    };

    expect(formatDualCurrency(1.25, 'usd', 'usd', snap)).toBe('$1.25');
    expect(formatDualCurrency(0.01, 'usd', 'cny', snap)).toBe('≈ ¥0.0725 ($0.0100)');
    expect(formatDualCurrencyRange(0.01, 0.02, 'usd', 'cny', snap)).toBe(
      '≈ ¥0.0725–¥0.1450 ($0.0100–$0.0200)',
    );

    const jpyToCny = formatDualCurrency(154, 'jpy', 'cny', snap);
    expect(jpyToCny).toContain('CNY ¥');
    expect(jpyToCny).toContain('JPY ¥154');
  });

  it('formats heterogeneous TotalsByCurrency across pre_run, post_asr, final, and actual_only', () => {
    const snap: ExchangeRatesSnapshot = {
      base: 'usd',
      rates: { USD: 1, CNY: 7.2, EUR: 0.9 },
      updated_at: null,
      source: 'builtin',
      is_fallback: true,
    };

    const usdPreRun: CurrencyAmount[] = [
      { currency: 'usd', estimated_min: 0.01, estimated_max: 0.02, actual_spent: 0, cache_savings: 0 },
    ];
    const usdInCny = formatMixedTotals(usdPreRun, 'pre_run', 'cny', snap);
    expect(usdInCny).toBe('≈ ¥0.0720–¥0.1440 ($0.0100–$0.0200)');
    expect(usdInCny).toMatch(/\$\d+\.\d+/);

    const mixedInProgress: CurrencyAmount[] = [
      { currency: 'eur', estimated_min: 0, estimated_max: 0, actual_spent: 0.9, cache_savings: 0 },
      { currency: 'usd', estimated_min: 0.01, estimated_max: 0.02, actual_spent: 0, cache_savings: 0 },
    ];
    const postAsr = formatMixedTotals(mixedInProgress, 'post_asr', 'cny', snap);
    expect(postAsr).toBe('≈ ¥7.20 (€0.9000) + ≈ ¥0.0720–¥0.1440 ($0.0100–$0.0200)');

    expect(formatMixedTotals(mixedInProgress, 'actual_only', 'cny', snap)).toBe(
      '≈ ¥7.20 (€0.9000 + $0.00)',
    );
    expect(formatMixedTotals([], 'final', 'usd', snap)).toBe('');
  });

  it('formats duration intervals compactly', () => {
    expect(formatDurationRange(null, null)).toBeNull();
    expect(formatDurationRange(0, 0)).toBeNull();
    expect(formatDurationRange(200, 400)).toBe('< 1s');
    expect(formatDurationRange(12_000, 28_000)).toBe('12–28s');
    expect(formatDurationRange(45_000, 45_000)).toBe('45s');
    expect(formatDurationRange(90_000, 180_000)).toBe('1m 30s–3m');
    expect(formatDurationRange(3_600_000, 5_400_000)).toBe('1h–1h 30m');
  });
});
