//! Live USD-based exchange rate fetching, response parsing, and amount conversion.
//!
//! Two free providers are queried: Frankfurter (primary, ECB reference rates) and
//! `open.er-api.com` (supplement / fallback, also the only source for `TWD`). Whatever remains
//! missing is filled from [`builtin_fallback_rates`] so a snapshot always carries all 11
//! supported ISO codes and display conversion never breaks while offline.

use crate::error::{CoreError, CoreResult};
use crate::models::provider::{Currency, ExchangeRatesSnapshot};
use chrono::Utc;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::time::Duration;

/// Canonical uppercase ISO 4217 code for a billing currency.
pub fn currency_code(currency: Currency) -> &'static str {
    match currency {
        Currency::Usd => "USD",
        Currency::Cny => "CNY",
        Currency::Eur => "EUR",
        Currency::Jpy => "JPY",
        Currency::Gbp => "GBP",
        Currency::Hkd => "HKD",
        Currency::Twd => "TWD",
        Currency::Krw => "KRW",
        Currency::Cad => "CAD",
        Currency::Aud => "AUD",
        Currency::Sgd => "SGD",
    }
}

/// Every currency code a rates snapshot is guaranteed to populate.
const SUPPORTED_CODES: [&str; 11] = [
    "USD", "CNY", "EUR", "JPY", "GBP", "HKD", "TWD", "KRW", "CAD", "AUD", "SGD",
];

const FRANKFURTER_URL: &str =
    "https://api.frankfurter.app/latest?from=USD&to=CNY,EUR,JPY,GBP,HKD,KRW,CAD,AUD,SGD";
const ER_API_URL: &str = "https://open.er-api.com/v6/latest/USD";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

/// Offline USD-based rates used when no live provider can be reached.
pub fn builtin_fallback_rates() -> ExchangeRatesSnapshot {
    let rates: BTreeMap<String, f64> = [
        ("USD", 1.0),
        ("CNY", 7.25),
        ("EUR", 0.92),
        ("JPY", 154.0),
        ("GBP", 0.79),
        ("HKD", 7.81),
        ("TWD", 32.5),
        ("KRW", 1390.0),
        ("CAD", 1.38),
        ("AUD", 1.52),
        ("SGD", 1.34),
    ]
    .into_iter()
    .map(|(code, rate)| (code.to_string(), rate))
    .collect();

    ExchangeRatesSnapshot {
        base: Currency::Usd,
        rates,
        updated_at: None,
        source: "builtin".to_string(),
        is_fallback: true,
    }
}

#[derive(Deserialize)]
struct FrankfurterPayload {
    rates: Option<BTreeMap<String, f64>>,
}

#[derive(Deserialize)]
struct ErApiPayload {
    result: Option<String>,
    rates: Option<BTreeMap<String, f64>>,
}

/// Parses a Frankfurter `/latest` payload (`{ "rates": { "CNY": 7.24 } }`).
pub fn parse_frankfurter_response(raw: &str) -> CoreResult<BTreeMap<String, f64>> {
    let payload: FrankfurterPayload = serde_json::from_str(raw)
        .map_err(|err| CoreError::Other(format!("invalid Frankfurter response: {err}")))?;
    normalize_rates(payload.rates.unwrap_or_default(), "Frankfurter")
}

/// Parses an `open.er-api.com` payload (`{ "result": "success", "rates": { … } }`).
pub fn parse_er_api_response(raw: &str) -> CoreResult<BTreeMap<String, f64>> {
    let payload: ErApiPayload = serde_json::from_str(raw)
        .map_err(|err| CoreError::Other(format!("invalid er-api response: {err}")))?;
    if let Some(result) = payload.result.as_deref() {
        if !result.eq_ignore_ascii_case("success") {
            return Err(CoreError::Other(format!(
                "er-api reported result `{result}`"
            )));
        }
    }
    normalize_rates(payload.rates.unwrap_or_default(), "er-api")
}

fn normalize_rates(raw: BTreeMap<String, f64>, source: &str) -> CoreResult<BTreeMap<String, f64>> {
    let mut normalized = BTreeMap::new();
    for (code, rate) in raw {
        let code = code.trim().to_ascii_uppercase();
        if code.is_empty() || !rate.is_finite() || rate <= 0.0 {
            continue;
        }
        normalized.insert(code, rate);
    }
    if normalized.is_empty() {
        return Err(CoreError::Other(format!(
            "{source} response contained no usable exchange rates"
        )));
    }
    Ok(normalized)
}

/// Fetches live USD-based rates, falling back to built-in values for any missing code.
///
/// Returns an error only when **both** remote providers fail; a partially successful fetch still
/// yields `is_fallback: false` with the remaining codes filled from the builtin table.
pub async fn fetch_live_exchange_rates(
    proxy_url: Option<&str>,
) -> CoreResult<ExchangeRatesSnapshot> {
    let client = build_client(proxy_url)?;
    let mut rates = BTreeMap::new();
    let mut used_sources: Vec<&str> = Vec::new();
    let mut first_error: Option<CoreError> = None;

    match fetch_remote(&client, FRANKFURTER_URL, parse_frankfurter_response).await {
        Ok(map) => {
            used_sources.push("frankfurter");
            merge_rates(&mut rates, map);
        }
        Err(err) => first_error = Some(err),
    }

    // TWD is not published by Frankfurter, so the supplement source is queried whenever any
    // supported code is still missing (including the full-fallback case).
    if SUPPORTED_CODES
        .iter()
        .any(|code| !rates.contains_key(*code))
    {
        match fetch_remote(&client, ER_API_URL, parse_er_api_response).await {
            Ok(map) => {
                used_sources.push("er-api");
                merge_rates(&mut rates, map);
            }
            Err(err) => {
                if first_error.is_none() {
                    first_error = Some(err);
                }
            }
        }
    }

    if used_sources.is_empty() {
        return Err(first_error.unwrap_or_else(|| {
            CoreError::Other("no exchange rate provider responded".to_string())
        }));
    }

    rates.entry("USD".to_string()).or_insert(1.0);
    for (code, rate) in builtin_fallback_rates().rates {
        rates.entry(code).or_insert(rate);
    }

    Ok(ExchangeRatesSnapshot {
        base: Currency::Usd,
        rates,
        updated_at: Some(Utc::now().to_rfc3339()),
        source: used_sources.join("+"),
        is_fallback: false,
    })
}

fn build_client(proxy_url: Option<&str>) -> CoreResult<reqwest::Client> {
    let mut builder = reqwest::Client::builder().timeout(REQUEST_TIMEOUT);
    if let Some(proxy) = proxy_url.map(str::trim).filter(|proxy| !proxy.is_empty()) {
        let parsed = reqwest::Proxy::all(proxy)
            .map_err(|err| CoreError::Other(format!("invalid proxy url: {err}")))?;
        builder = builder.proxy(parsed);
    }
    builder
        .build()
        .map_err(|err| CoreError::Other(format!("exchange rate client build failed: {err}")))
}

async fn fetch_remote(
    client: &reqwest::Client,
    url: &str,
    parse: fn(&str) -> CoreResult<BTreeMap<String, f64>>,
) -> CoreResult<BTreeMap<String, f64>> {
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|err| CoreError::Other(format!("exchange rate request failed: {err}")))?;
    if !response.status().is_success() {
        return Err(CoreError::Other(format!(
            "exchange rate request returned HTTP {}",
            response.status()
        )));
    }
    let text = response
        .text()
        .await
        .map_err(|err| CoreError::Other(format!("exchange rate body read failed: {err}")))?;
    parse(&text)
}

fn merge_rates(target: &mut BTreeMap<String, f64>, incoming: BTreeMap<String, f64>) {
    for (code, rate) in incoming {
        target.entry(code).or_insert(rate);
    }
}

/// Converts `amount` between two currencies using a base-normalized rates snapshot.
///
/// Returns `None` when `amount` is not finite or when either currency has no usable
/// (finite, strictly positive) rate.
pub fn convert_amount(
    amount: f64,
    from: Currency,
    to: Currency,
    snapshot: &ExchangeRatesSnapshot,
) -> Option<f64> {
    if !amount.is_finite() {
        return None;
    }
    if from == to {
        return Some(amount);
    }
    let from_rate = rate_relative_to_base(snapshot, from)?;
    let to_rate = rate_relative_to_base(snapshot, to)?;
    let converted = (amount / from_rate) * to_rate;
    converted.is_finite().then_some(converted)
}

/// Rate of `currency` expressed in `snapshot.base` units (the snapshot base itself is `1.0`).
fn rate_relative_to_base(snapshot: &ExchangeRatesSnapshot, currency: Currency) -> Option<f64> {
    let code = currency_code(currency);
    if let Some(rate) = lookup_rate(&snapshot.rates, code) {
        return Some(rate);
    }
    if currency_code(snapshot.base) == code {
        return Some(1.0);
    }
    None
}

fn lookup_rate(rates: &BTreeMap<String, f64>, code: &str) -> Option<f64> {
    let rate = rates.get(code).copied().or_else(|| {
        rates
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(code))
            .map(|(_, rate)| *rate)
    })?;
    (rate.is_finite() && rate > 0.0).then_some(rate)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(rates: &[(&str, f64)]) -> ExchangeRatesSnapshot {
        ExchangeRatesSnapshot {
            base: Currency::Usd,
            rates: rates
                .iter()
                .map(|(code, rate)| (code.to_string(), *rate))
                .collect(),
            updated_at: None,
            source: "test".to_string(),
            is_fallback: false,
        }
    }

    fn assert_close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-9,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn currency_code_covers_all_eleven_currencies() {
        let codes = [
            Currency::Usd,
            Currency::Cny,
            Currency::Eur,
            Currency::Jpy,
            Currency::Gbp,
            Currency::Hkd,
            Currency::Twd,
            Currency::Krw,
            Currency::Cad,
            Currency::Aud,
            Currency::Sgd,
        ]
        .map(currency_code);
        assert_eq!(codes, SUPPORTED_CODES);
    }

    #[test]
    fn builtin_fallback_rates_cover_all_eleven_codes() {
        let fallback = builtin_fallback_rates();
        assert_eq!(fallback.base, Currency::Usd);
        assert!(fallback.is_fallback);
        assert_eq!(fallback.source, "builtin");
        assert_eq!(fallback.updated_at, None);
        assert_eq!(fallback.rates.len(), SUPPORTED_CODES.len());
        assert_eq!(fallback.rates.get("USD"), Some(&1.0));
        for code in SUPPORTED_CODES {
            let rate = fallback
                .rates
                .get(code)
                .unwrap_or_else(|| panic!("missing fallback rate for {code}"));
            assert!(rate.is_finite() && *rate > 0.0, "invalid rate for {code}");
        }
    }

    #[test]
    fn parse_frankfurter_response_accepts_valid_payload_and_normalizes_keys() {
        let raw = r#"{
            "amount": 1.0,
            "base": "USD",
            "date": "2026-12-11",
            "rates": { "CNY": 7.24, "eur": 0.93, "TWD": 32.4 }
        }"#;
        let rates = parse_frankfurter_response(raw).unwrap();
        assert_eq!(rates.len(), 3);
        assert_eq!(rates.get("CNY"), Some(&7.24));
        assert_eq!(rates.get("EUR"), Some(&0.93));
        assert_eq!(rates.get("TWD"), Some(&32.4));
    }

    #[test]
    fn parse_frankfurter_response_rejects_malformed_or_empty_payloads() {
        assert!(parse_frankfurter_response("not-json").is_err());
        assert!(parse_frankfurter_response(r#"{"amount": 1.0}"#).is_err());
        assert!(parse_frankfurter_response(r#"{"rates": {}}"#).is_err());
        // Non-finite / non-positive rates are dropped, which leaves nothing usable.
        assert!(parse_frankfurter_response(r#"{"rates": { "CNY": 0.0, "EUR": -1.0 }}"#).is_err());
    }

    #[test]
    fn parse_er_api_response_accepts_success_and_rejects_error_results() {
        let raw = r#"{
            "result": "success",
            "provider": "https://www.exchangerate-api.com",
            "base_code": "USD",
            "rates": { "USD": 1.0, "TWD": 32.51, "CNY": 7.25 }
        }"#;
        let rates = parse_er_api_response(raw).unwrap();
        assert_eq!(rates.len(), 3);
        assert_eq!(rates.get("TWD"), Some(&32.51));

        let error = r#"{"result": "error", "error-type": "unsupported-code"}"#;
        assert!(parse_er_api_response(error).is_err());
        assert!(parse_er_api_response("}{").is_err());
        assert!(parse_er_api_response(r#"{"result": "success", "rates": {}}"#).is_err());
    }

    #[test]
    fn convert_amount_handles_cross_currency_math() {
        let rates = snapshot(&[("USD", 1.0), ("CNY", 7.25), ("EUR", 0.92), ("TWD", 32.5)]);

        assert_close(
            convert_amount(10.0, Currency::Usd, Currency::Cny, &rates).unwrap(),
            72.5,
        );
        assert_close(
            convert_amount(72.5, Currency::Cny, Currency::Usd, &rates).unwrap(),
            10.0,
        );
        // 7.25 CNY -> 1 USD -> 0.92 EUR.
        assert_close(
            convert_amount(7.25, Currency::Cny, Currency::Eur, &rates).unwrap(),
            0.92,
        );
        assert_close(
            convert_amount(0.92, Currency::Eur, Currency::Twd, &rates).unwrap(),
            32.5,
        );
    }

    #[test]
    fn convert_amount_is_identity_for_same_currency_and_case_insensitive() {
        let empty = snapshot(&[]);
        assert_close(
            convert_amount(42.5, Currency::Jpy, Currency::Jpy, &empty).unwrap(),
            42.5,
        );

        let lowercase = snapshot(&[("usd", 1.0), ("cny", 7.2)]);
        assert_close(
            convert_amount(7.2, Currency::Cny, Currency::Usd, &lowercase).unwrap(),
            1.0,
        );
    }

    #[test]
    fn convert_amount_normalizes_against_snapshot_base() {
        let eur_based = ExchangeRatesSnapshot {
            base: Currency::Eur,
            rates: [("CNY".to_string(), 7.88_f64)].into_iter().collect(),
            updated_at: None,
            source: "test".to_string(),
            is_fallback: false,
        };
        assert_close(
            convert_amount(7.88, Currency::Cny, Currency::Eur, &eur_based).unwrap(),
            1.0,
        );
    }

    #[test]
    fn convert_amount_rejects_non_finite_amounts_and_unusable_rates() {
        let rates = snapshot(&[("USD", 1.0), ("CNY", 7.25), ("EUR", 0.0), ("JPY", -3.0)]);

        assert_eq!(
            convert_amount(f64::NAN, Currency::Usd, Currency::Cny, &rates),
            None
        );
        assert_eq!(
            convert_amount(f64::INFINITY, Currency::Usd, Currency::Cny, &rates),
            None
        );
        // Missing rate.
        assert_eq!(
            convert_amount(1.0, Currency::Usd, Currency::Sgd, &rates),
            None
        );
        // Zero / negative rates.
        assert_eq!(
            convert_amount(1.0, Currency::Usd, Currency::Eur, &rates),
            None
        );
        assert_eq!(
            convert_amount(1.0, Currency::Jpy, Currency::Usd, &rates),
            None
        );
    }
}
