use super::{clean_opt_str, to_payload};
use crate::state::AppState;
use mini_sub_core::{
    builtin_fallback_rates, fetch_live_exchange_rates, resolve_ffmpeg_bin, AppSettings,
    AsrProviderConfig, CloudAsrClient, CoreError, CoreErrorPayload, Currency,
    ExchangeRatesSnapshot, LlmClient, LlmModelConfig, LlmProviderConfig, SubtitleStyleTemplate,
    TimestampGranularity, WorkflowPreset, WorkflowSnapshot,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tauri::State;
use tokio_util::sync::CancellationToken;

/// Provider category discriminator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Llm,
    Asr,
}

/// Sanitized LLM provider view omitting plaintext secrets and secret file paths.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct LlmProviderDto {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub has_api_key: bool,
    /// First 8 hex chars of `SHA-256(api_key)`; never the plaintext key itself.
    pub api_key_fingerprint: Option<String>,
    pub models: Vec<LlmModelConfig>,
    pub default_model_id: Option<String>,
    pub enabled: bool,
}

/// Sanitized Cloud ASR provider view omitting plaintext secrets and secret file paths.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct AsrProviderDto {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub model: String,
    pub has_api_key: bool,
    /// First 8 hex chars of `SHA-256(api_key)`; never the plaintext key itself.
    pub api_key_fingerprint: Option<String>,
    pub max_file_size_bytes: u64,
    pub price_per_minute: Option<f64>,
    pub currency: Currency,
    pub enabled: bool,
}

/// Combined sanitized LLM and Cloud ASR provider lists.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct ProvidersDto {
    pub llm_providers: Vec<LlmProviderDto>,
    pub asr_providers: Vec<AsrProviderDto>,
}

/// Payload for creating or updating an LLM or Cloud ASR provider configuration.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum SaveProviderPayload {
    Llm {
        id: String,
        name: String,
        base_url: String,
        models: Vec<LlmModelConfig>,
        default_model_id: Option<String>,
        enabled: bool,
    },
    Asr {
        id: String,
        name: String,
        base_url: String,
        model: String,
        max_file_size_bytes: u64,
        price_per_minute: Option<f64>,
        currency: Currency,
        enabled: bool,
    },
}

/// Request to save a provider configuration and optionally update or clear its secret key.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct SaveProviderRequest {
    pub provider: SaveProviderPayload,
    /// `Some(non_empty)` stores a new key; `Some("")` deletes it; `None` keeps existing key untouched.
    pub api_key: Option<String>,
}

/// Request to test connectivity (and timestamp capability for Cloud ASR) of an endpoint.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct TestProviderRequest {
    pub kind: ProviderKind,
    pub provider_id: Option<String>,
    pub base_url: String,
    pub model: String,
    pub api_key: Option<String>,
    pub supports_thinking: Option<bool>,
    /// Draft proxy typed in the form. `Some("")` means direct connection; `None` falls back to
    /// `settings.proxy_url` so an unsaved draft never tests against a stale proxy.
    #[serde(default)]
    pub proxy_url: Option<String>,
}

/// Outcome returned by a successful provider connectivity probe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub struct ProviderTestResult {
    pub ok: bool,
    pub timestamp_granularity: Option<TimestampGranularity>,
    pub message: String,
}

/// Lists all built-in and custom global workflow templates.
#[tauri::command]
#[specta::specta]
pub async fn list_workflow_presets(
    state: State<'_, AppState>,
) -> Result<Vec<WorkflowPreset>, CoreErrorPayload> {
    state.db.list_workflow_presets().map_err(to_payload)
}

/// Validates and saves a global workflow template without mutating existing task snapshots.
#[tauri::command]
#[specta::specta]
pub async fn save_workflow_preset(
    state: State<'_, AppState>,
    preset: WorkflowPreset,
) -> Result<(), CoreErrorPayload> {
    WorkflowSnapshot::with_nodes(preset.nodes.clone())
        .validate()
        .map_err(to_payload)?;
    state.db.upsert_workflow_preset(&preset).map_err(to_payload)
}

/// Deletes a custom global workflow template by ID (built-in templates are protected).
#[tauri::command]
#[specta::specta]
pub async fn delete_workflow_preset(
    state: State<'_, AppState>,
    preset_id: String,
) -> Result<(), CoreErrorPayload> {
    let presets = state.db.list_workflow_presets().map_err(to_payload)?;
    if presets.iter().any(|p| p.id == preset_id && p.is_builtin) {
        return Err(to_payload(CoreError::InvalidWorkflow(
            "cannot delete built-in workflow preset".to_string(),
        )));
    }
    state
        .db
        .delete_workflow_preset(&preset_id)
        .map_err(to_payload)
}

/// Lists all built-in and custom subtitle style templates.
#[tauri::command]
#[specta::specta]
pub async fn list_style_templates(
    state: State<'_, AppState>,
) -> Result<Vec<SubtitleStyleTemplate>, CoreErrorPayload> {
    state.db.list_style_templates().map_err(to_payload)
}

/// Saves or updates a subtitle style template.
#[tauri::command]
#[specta::specta]
pub async fn save_style_template(
    state: State<'_, AppState>,
    template: SubtitleStyleTemplate,
) -> Result<(), CoreErrorPayload> {
    state
        .db
        .upsert_style_template(&template)
        .map_err(to_payload)
}

/// Lists configured LLM and Cloud ASR providers without exposing plaintext API keys.
#[tauri::command]
#[specta::specta]
pub async fn list_providers(state: State<'_, AppState>) -> Result<ProvidersDto, CoreErrorPayload> {
    list_providers_impl(&state).map_err(to_payload)
}

pub(crate) fn list_providers_impl(state: &AppState) -> mini_sub_core::CoreResult<ProvidersDto> {
    let llm_raw = state.db.list_llm_providers()?;
    let asr_raw = state.db.list_asr_providers()?;

    let mut llm_providers = Vec::with_capacity(llm_raw.len());
    for p in llm_raw {
        let secret = load_provider_secret(state, &p.api_key_secret_ref)?;
        let has_api_key = secret.is_some();
        llm_providers.push(LlmProviderDto {
            id: p.id,
            name: p.name,
            base_url: p.base_url,
            has_api_key,
            api_key_fingerprint: secret.as_deref().and_then(api_key_fingerprint),
            models: p.models,
            default_model_id: p.default_model_id,
            enabled: p.enabled,
        });
    }

    let mut asr_providers = Vec::with_capacity(asr_raw.len());
    for p in asr_raw {
        let secret = load_provider_secret(state, &p.api_key_secret_ref)?;
        let has_api_key = secret.is_some();
        asr_providers.push(AsrProviderDto {
            id: p.id,
            name: p.name,
            base_url: p.base_url,
            model: p.model,
            has_api_key,
            api_key_fingerprint: secret.as_deref().and_then(api_key_fingerprint),
            max_file_size_bytes: p.max_file_size_bytes,
            price_per_minute: p.price_per_minute,
            currency: p.currency,
            enabled: p.enabled,
        });
    }

    Ok(ProvidersDto {
        llm_providers,
        asr_providers,
    })
}

/// Loads a stored secret, treating a blank reference or blank value as "no key".
fn load_provider_secret(
    state: &AppState,
    secret_ref: &str,
) -> mini_sub_core::CoreResult<Option<String>> {
    if secret_ref.trim().is_empty() {
        return Ok(None);
    }
    Ok(state
        .secrets
        .get_secret(secret_ref)?
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty()))
}

/// Stable, non-reversible key fingerprint: first 8 lowercase hex chars of `SHA-256(secret)`.
pub(crate) fn api_key_fingerprint(secret: &str) -> Option<String> {
    let trimmed = secret.trim();
    if trimmed.is_empty() {
        return None;
    }
    let hex = mini_sub_core::sha256_hex(trimmed.as_bytes());
    Some(hex[..8].to_string())
}

/// Persists an LLM or Cloud ASR provider and updates its credential in `SecretStore` using `<kind>_<id>`.
#[tauri::command]
#[specta::specta]
pub async fn save_provider(
    state: State<'_, AppState>,
    request: SaveProviderRequest,
) -> Result<(), CoreErrorPayload> {
    save_provider_impl(&state, request).map_err(to_payload)
}

pub(crate) fn save_provider_impl(
    state: &AppState,
    request: SaveProviderRequest,
) -> mini_sub_core::CoreResult<()> {
    let secret_ref = match &request.provider {
        SaveProviderPayload::Llm { id, .. } => build_provider_secret_ref(ProviderKind::Llm, id)?,
        SaveProviderPayload::Asr { id, .. } => build_provider_secret_ref(ProviderKind::Asr, id)?,
    };

    if let Some(raw_key) = request.api_key {
        let trimmed = raw_key.trim();
        if trimmed.is_empty() {
            state.secrets.delete_secret(&secret_ref)?;
        } else {
            state.secrets.set_secret(&secret_ref, trimmed)?;
        }
    }

    match request.provider {
        SaveProviderPayload::Llm {
            id,
            name,
            base_url,
            models,
            default_model_id,
            enabled,
        } => state.db.upsert_llm_provider(&LlmProviderConfig {
            id: id.trim().to_string(),
            name,
            base_url,
            api_key_secret_ref: secret_ref,
            models,
            default_model_id: clean_opt_str(default_model_id),
            enabled,
        }),
        SaveProviderPayload::Asr {
            id,
            name,
            base_url,
            model,
            max_file_size_bytes,
            price_per_minute,
            currency,
            enabled,
        } => state.db.upsert_asr_provider(&AsrProviderConfig {
            id: id.trim().to_string(),
            name,
            base_url,
            model,
            api_key_secret_ref: secret_ref,
            max_file_size_bytes,
            price_per_minute,
            currency,
            enabled,
        }),
    }
}

/// Deletes a provider, its stored credential, its verification fingerprint, and every ASR
/// reference that pointed at it (fallback model and language routes alike).
#[tauri::command]
#[specta::specta]
pub async fn delete_provider(
    state: State<'_, AppState>,
    kind: ProviderKind,
    provider_id: String,
) -> Result<(), CoreErrorPayload> {
    delete_provider_impl(&state, kind, &provider_id).map_err(to_payload)
}

pub(crate) fn delete_provider_impl(
    state: &AppState,
    kind: ProviderKind,
    provider_id: &str,
) -> mini_sub_core::CoreResult<()> {
    let id = provider_id.trim();
    if id.is_empty() {
        return Err(CoreError::Storage(
            "provider_id cannot be empty".to_string(),
        ));
    }
    let secret_ref = build_provider_secret_ref(kind, id)?;
    let fingerprint_key = match kind {
        ProviderKind::Llm => format!("llm:{id}"),
        ProviderKind::Asr => format!("asr:{id}"),
    };

    match kind {
        ProviderKind::Llm => state.db.delete_llm_provider(id)?,
        ProviderKind::Asr => state.db.delete_asr_provider(id)?,
    }
    // The secret may already be gone; deleting it twice is harmless.
    state.secrets.delete_secret(&secret_ref)?;

    let mut settings = state.db.load_settings()?;
    let mut changed = settings
        .verified_provider_fingerprints
        .remove(&fingerprint_key)
        .is_some();

    if matches!(kind, ProviderKind::Asr) {
        let cloud_ref = format!("cloud:{id}");
        if settings.asr_fallback_model_ref.as_deref() == Some(cloud_ref.as_str()) {
            settings.asr_fallback_model_ref = None;
            changed = true;
        }
        let before = settings.asr_language_routes.len();
        settings
            .asr_language_routes
            .retain(|_, route| route.model_ref != cloud_ref);
        changed |= settings.asr_language_routes.len() != before;
    }

    if changed {
        state.db.save_settings(&settings)?;
    }
    Ok(())
}

/// Tests LLM or Cloud ASR connectivity; Cloud ASR endpoints without timestamps fail with `UnsupportedAsrNoTimestamps`.
#[tauri::command]
#[specta::specta]
pub async fn test_provider_connection(
    state: State<'_, AppState>,
    request: TestProviderRequest,
) -> Result<ProviderTestResult, CoreErrorPayload> {
    let settings = state.db.load_settings().map_err(to_payload)?;
    // A proxy typed into the form must win over the persisted one (an empty draft means
    // "direct"), otherwise saving happens after the test and the result looks wrong.
    let effective_proxy = match request.proxy_url.as_deref() {
        Some(draft) => Some(draft.trim().to_string()).filter(|value| !value.is_empty()),
        None => settings.proxy_url.clone(),
    };
    let api_key = match clean_opt_str(request.api_key) {
        Some(key) => key,
        None => {
            if let Some(pid) = clean_opt_str(request.provider_id) {
                let secret_ref =
                    build_provider_secret_ref(request.kind, &pid).map_err(to_payload)?;
                state
                    .secrets
                    .get_secret(&secret_ref)
                    .map_err(to_payload)?
                    .unwrap_or_default()
            } else {
                String::new()
            }
        }
    };

    match request.kind {
        ProviderKind::Llm => {
            let client = LlmClient::new(
                request.base_url,
                api_key,
                request.model,
                request.supports_thinking.unwrap_or(false),
                effective_proxy,
            )
            .map_err(to_payload)?;
            client
                .test_connectivity(CancellationToken::new())
                .await
                .map_err(to_payload)?;
            Ok(ProviderTestResult {
                ok: true,
                timestamp_granularity: None,
                message: "ok".to_string(),
            })
        }
        ProviderKind::Asr => {
            let cfg = AsrProviderConfig {
                id: "connectivity_test".to_string(),
                name: "Connectivity Test".to_string(),
                base_url: request.base_url,
                model: request.model,
                api_key_secret_ref: String::new(),
                max_file_size_bytes: 24 * 1024 * 1024,
                price_per_minute: None,
                currency: Currency::Usd,
                enabled: true,
            };
            let ffmpeg_bin =
                resolve_ffmpeg_bin(&settings).unwrap_or_else(|_| PathBuf::from("ffmpeg"));
            let client = CloudAsrClient::new(cfg, api_key, ffmpeg_bin, effective_proxy)
                .map_err(to_payload)?;
            let granularity = client.test_connectivity().await.map_err(to_payload)?;
            Ok(ProviderTestResult {
                ok: true,
                timestamp_granularity: Some(granularity),
                message: "ok".to_string(),
            })
        }
    }
}

/// Loads persisted non-sensitive application settings.
#[tauri::command]
#[specta::specta]
pub async fn get_settings(state: State<'_, AppState>) -> Result<AppSettings, CoreErrorPayload> {
    state.db.load_settings().map_err(to_payload)
}

/// Saves non-sensitive application settings.
#[tauri::command]
#[specta::specta]
pub async fn save_settings(
    state: State<'_, AppState>,
    mut settings: AppSettings,
) -> Result<(), CoreErrorPayload> {
    settings.cloud_concurrency = settings.cloud_concurrency.max(1);
    // Reconcile the selected Whisper model name with the models actually on disk so
    // switching the dropdown immediately points `model_path` at a real file.
    super::assets::heal_local_asr(&mut settings, &state.assets_dir);
    state.db.save_settings(&settings).map_err(to_payload)
}

/// Returns the effective USD-based rate table without any network call.
#[tauri::command]
#[specta::specta]
pub async fn get_exchange_rates(
    state: State<'_, AppState>,
) -> Result<ExchangeRatesSnapshot, CoreErrorPayload> {
    get_exchange_rates_impl(&state).map_err(to_payload)
}

pub(crate) fn get_exchange_rates_impl(
    state: &AppState,
) -> mini_sub_core::CoreResult<ExchangeRatesSnapshot> {
    let settings = state.db.load_settings()?;
    Ok(match settings.exchange_rates {
        Some(stored) => merge_with_fallback_codes(stored),
        None => builtin_fallback_rates(),
    })
}

/// Fetches live rates, persisting them on success and degrading to stored/builtin rates on failure.
#[tauri::command]
#[specta::specta]
pub async fn refresh_exchange_rates(
    state: State<'_, AppState>,
) -> Result<ExchangeRatesSnapshot, CoreErrorPayload> {
    refresh_exchange_rates_impl(&state)
        .await
        .map_err(to_payload)
}

pub(crate) async fn refresh_exchange_rates_impl(
    state: &AppState,
) -> mini_sub_core::CoreResult<ExchangeRatesSnapshot> {
    let settings = state.db.load_settings()?;
    match fetch_live_exchange_rates(settings.proxy_url.as_deref()).await {
        Ok(snapshot) => {
            let mut updated = settings;
            updated.exchange_rates = Some(snapshot.clone());
            state.db.save_settings(&updated)?;
            Ok(snapshot)
        }
        Err(_) => Ok(degrade_stored_rates(settings.exchange_rates)),
    }
}

/// Offline-refresh degradation: keep the cached rate table (so no code goes missing) but always
/// re-flag the returned snapshot as a fallback, otherwise the UI would claim live rates updated.
fn degrade_stored_rates(stored: Option<ExchangeRatesSnapshot>) -> ExchangeRatesSnapshot {
    match stored {
        Some(stored) => {
            let mut degraded = merge_with_fallback_codes(stored);
            degraded.is_fallback = true;
            degraded
        }
        None => builtin_fallback_rates(),
    }
}

/// Drops invalid rates and refills every missing code from the builtin table, so all 11 currencies
/// are always present regardless of what was cached.
fn merge_with_fallback_codes(mut snapshot: ExchangeRatesSnapshot) -> ExchangeRatesSnapshot {
    snapshot
        .rates
        .retain(|code, rate| !code.trim().is_empty() && rate.is_finite() && *rate > 0.0);
    for (code, rate) in builtin_fallback_rates().rates {
        snapshot.rates.entry(code).or_insert(rate);
    }
    snapshot
}

pub(crate) fn build_provider_secret_ref(
    kind: ProviderKind,
    provider_id: &str,
) -> mini_sub_core::CoreResult<String> {
    let trimmed = provider_id.trim();
    if trimmed.is_empty()
        || trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.chars().any(char::is_control)
    {
        return Err(CoreError::InvalidWorkflow(
            "provider id must be non-empty and contain no path separators".to_string(),
        ));
    }
    let prefix = match kind {
        ProviderKind::Llm => "llm",
        ProviderKind::Asr => "asr",
    };
    Ok(format!("{prefix}_{trimmed}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn live_snapshot(rates: &[(&str, f64)]) -> ExchangeRatesSnapshot {
        ExchangeRatesSnapshot {
            base: Currency::Usd,
            rates: rates
                .iter()
                .map(|(code, rate)| ((*code).to_string(), *rate))
                .collect::<BTreeMap<String, f64>>(),
            updated_at: Some("2026-02-01T00:00:00Z".to_string()),
            source: "frankfurter".to_string(),
            is_fallback: false,
        }
    }

    #[test]
    fn degrade_stored_rates_flags_fallback_but_keeps_and_backfills_rates() {
        // A partial but live snapshot: custom CNY/EUR, one garbage zero rate, rest missing.
        let stored = live_snapshot(&[("USD", 1.0), ("CNY", 7.11), ("EUR", 0.95), ("GBP", 0.0)]);

        let degraded = degrade_stored_rates(Some(stored));

        // The degraded response must never claim to be live.
        assert!(degraded.is_fallback);
        // Stored provenance is preserved verbatim.
        assert_eq!(degraded.source, "frankfurter");
        assert_eq!(degraded.updated_at.as_deref(), Some("2026-02-01T00:00:00Z"));
        // Stored valid rates are kept (not replaced by builtins).
        assert_eq!(degraded.rates["CNY"], 7.11);
        assert_eq!(degraded.rates["EUR"], 0.95);
        // The invalid zero rate is dropped and refilled from the builtin table.
        assert_eq!(degraded.rates["GBP"], 0.79);
        // Every one of the 11 supported codes exists again.
        for (code, rate) in builtin_fallback_rates().rates {
            assert!(
                degraded.rates.contains_key(&code),
                "missing backfilled code {code}"
            );
            assert!(degraded.rates[&code] > 0.0, "non-positive rate for {code}");
            if code != "CNY" && code != "EUR" && code != "USD" {
                assert_eq!(degraded.rates[&code], rate, "backfill drift for {code}");
            }
        }
        assert_eq!(degraded.rates.len(), 11);
    }

    #[test]
    fn degrade_stored_rates_without_cache_returns_builtin_fallback() {
        let degraded = degrade_stored_rates(None);
        assert!(degraded.is_fallback);
        assert_eq!(degraded.source, "builtin");
        assert_eq!(degraded.rates.len(), 11);
        assert_eq!(degraded.rates["HKD"], 7.81);
        assert_eq!(degraded.rates["KRW"], 1390.0);
        assert_eq!(degraded.rates["CAD"], 1.38);
        assert_eq!(degraded.rates["AUD"], 1.52);
    }
}
