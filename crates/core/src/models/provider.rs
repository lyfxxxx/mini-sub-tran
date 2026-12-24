use super::style::ExportFormat;
use crate::asr::trait_def::TimestampGranularity;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Built-in major subtitle target languages used by quality gates and settings presets.
pub const SUPPORTED_MAJOR_LANGUAGES: [&str; 8] =
    ["zh-CN", "zh-TW", "en", "ja", "ko", "fr", "de", "es"];

/// Billing currency for model and ASR unit prices.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum Currency {
    #[default]
    Usd,
    Cny,
    Eur,
    Jpy,
    Gbp,
    Hkd,
    Twd,
    Krw,
    Cad,
    Aud,
    Sgd,
}

/// Cached USD-based exchange rates used for display conversion.
///
/// Keys in `rates` are canonical uppercase ISO 4217 codes and mean `1 USD = rates[CODE]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct ExchangeRatesSnapshot {
    pub base: Currency,
    pub rates: BTreeMap<String, f64>,
    pub updated_at: Option<String>,
    pub source: String,
    pub is_fallback: bool,
}

/// Optional unit prices per 1M tokens for an LLM model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct ModelPricing {
    pub input_per_million: f64,
    pub cached_input_per_million: Option<f64>,
    pub output_per_million: f64,
    pub currency: Currency,
}

/// Configuration for a single LLM model entry under a provider.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct LlmModelConfig {
    pub id: String,
    pub display_name: String,
    pub supports_thinking: bool,
    pub pricing: Option<ModelPricing>,
    pub is_local_free: bool,
}

/// OpenAI Chat Completions compatible provider configuration.
/// Note: API keys are stored separately via `SecretStore` referenced by `api_key_secret_ref`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct LlmProviderConfig {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub api_key_secret_ref: String,
    pub models: Vec<LlmModelConfig>,
    pub default_model_id: Option<String>,
    pub enabled: bool,
}

/// OpenAI Audio Transcriptions compatible cloud ASR provider configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct AsrProviderConfig {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub model: String,
    pub api_key_secret_ref: String,
    pub max_file_size_bytes: u64,
    pub price_per_minute: Option<f64>,
    pub currency: Currency,
    pub enabled: bool,
}

/// Backend selection for local `whisper-cli` execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum LocalAsrBackend {
    #[default]
    Auto,
    CpuOnly,
}

/// Active ASR mode for new tasks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum AsrMode {
    #[default]
    Local,
    Cloud,
}

/// Local `whisper.cpp` binary and model configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct LocalAsrConfig {
    pub whisper_bin_path: Option<String>,
    pub cpu_whisper_bin_path: Option<String>,
    pub model_path: Option<String>,
    pub model_name: String,
    pub backend: LocalAsrBackend,
    pub threads: u32,
}

impl Default for LocalAsrConfig {
    fn default() -> Self {
        Self {
            whisper_bin_path: None,
            cpu_whisper_bin_path: None,
            model_path: None,
            model_name: "small".to_string(),
            backend: LocalAsrBackend::Auto,
            threads: 4,
        }
    }
}

/// Application appearance mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

/// Where an explicitly configured local GGML model came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum LocalModelSource {
    /// Downloaded from the built-in manifest.
    Managed,
    /// Imported from a local `.bin` file or a direct URL.
    Imported,
}

/// Language coverage of a GGML Whisper model, derived from the 48-byte header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum WhisperModelArch {
    Multilingual,
    EnglishOnly,
    #[default]
    Unknown,
}

/// A local GGML model the user explicitly added to the model pool.
///
/// This list is the single source of truth for local models: directories are never scanned to
/// resurrect a deleted entry, so removing a row here really removes it from the UI and from every
/// fallback/route reference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct ConfiguredLocalModel {
    pub id: String,
    pub display_name: String,
    pub file_name: String,
    pub path: String,
    pub size_bytes: u64,
    pub source: LocalModelSource,
    pub quantization: String,
    pub arch: WhisperModelArch,
    #[serde(default)]
    pub official_tier: Option<String>,
}

/// One per-language ASR route pointing at a local model or a cloud provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct AsrLanguageRoute {
    /// `"local:<configured_model_id>"` or `"cloud:<provider_id>"`.
    pub model_ref: String,
    #[serde(default = "default_true")]
    pub lock_detected_language: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

/// Cloud connectivity verification record keyed by `"asr:<id>"` / `"llm:<id>"`.
///
/// The `fingerprint` covers provider id, base URL, model, API-key fingerprint and the shared
/// proxy URL, so editing any of them silently invalidates a previous successful probe.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct VerifiedProviderRecord {
    pub fingerprint: String,
    pub verified_at: String,
    #[serde(default)]
    pub timestamp_granularity: Option<TimestampGranularity>,
}

/// Persisted non-sensitive application preferences.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct AppSettings {
    pub ui_language: String,
    pub default_target_language: String,
    pub theme_mode: ThemeMode,
    pub accent_color: String,
    pub default_export_dir: Option<String>,
    pub default_export_format: ExportFormat,
    pub default_llm_provider_id: Option<String>,
    pub default_llm_model_id: Option<String>,
    pub active_asr_mode: AsrMode,
    pub active_cloud_asr_id: Option<String>,
    pub local_asr: LocalAsrConfig,
    pub ffmpeg_path: Option<String>,
    pub ffprobe_path: Option<String>,
    pub cloud_concurrency: u32,
    pub github_mirror_prefix: Option<String>,
    pub hf_mirror_base: Option<String>,
    pub proxy_url: Option<String>,
    pub usd_to_cny_rate: Option<f64>,
    pub minimize_to_tray_on_close: bool,
    /// `false` until the first-run wizard is finished or explicitly skipped.
    #[serde(default)]
    pub onboarding_completed: bool,
    /// `true` keeps task pipelines on source-only subtitles and skips every LLM step.
    #[serde(default)]
    pub llm_skip_mode: bool,
    /// Successful cloud connectivity probes keyed by `"asr:<id>"` / `"llm:<id>"`.
    #[serde(default)]
    pub verified_provider_fingerprints: BTreeMap<String, VerifiedProviderRecord>,
    /// `true` once the legacy `active_asr_mode` settings were folded into the routing model.
    #[serde(default)]
    pub asr_routing_migrated: bool,
    /// Optional download directory for `whisper-cli`; empty means `{assets_dir}/whisper`.
    #[serde(default)]
    pub whisper_cli_download_dir: Option<String>,
    /// Optional download directory for GGML models; empty means `{assets_dir}/models`.
    #[serde(default)]
    pub model_download_dir: Option<String>,
    /// Optional download directory for the dedicated AUTO probe; empty means `{effective_models_dir}/probe`.
    #[serde(default)]
    pub probe_download_dir: Option<String>,
    /// Dedicated AUTO language-probe model. Never mirrored into `configured_local_models`.
    #[serde(default)]
    pub dedicated_probe_model_path: Option<String>,
    /// Explicit local model pool; the only source for `local:<id>` references.
    #[serde(default)]
    pub configured_local_models: Vec<ConfiguredLocalModel>,
    /// Mandatory fallback model (`"local:<id>"` | `"cloud:<provider_id>"`).
    #[serde(default)]
    pub asr_fallback_model_ref: Option<String>,
    /// Enables the 3-point AUTO pre-LID probe when enabled language routes exist.
    #[serde(default = "default_true")]
    pub asr_auto_pre_detect: bool,
    /// Optional per-language routes keyed by the normalized language key (`zh`, `ja`, …).
    #[serde(default)]
    pub asr_language_routes: BTreeMap<String, AsrLanguageRoute>,
    /// Preferred cost display currency; `None` lets the frontend infer it from the UI locale.
    #[serde(default)]
    pub display_currency: Option<Currency>,
    /// Last successfully fetched live exchange rates (USD-based).
    #[serde(default)]
    pub exchange_rates: Option<ExchangeRatesSnapshot>,
    /// Manual per-currency overrides keyed by uppercase ISO code (`"CNY"`, `"EUR"`, …).
    #[serde(default)]
    pub manual_exchange_rates: BTreeMap<String, f64>,
    /// When `true`, `manual_exchange_rates` is layered over the live/fallback snapshot.
    #[serde(default)]
    pub use_manual_exchange_rates: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            ui_language: "system".to_string(),
            default_target_language: "zh-CN".to_string(),
            theme_mode: ThemeMode::System,
            accent_color: "#007AFF".to_string(),
            default_export_dir: None,
            default_export_format: ExportFormat::Ass,
            default_llm_provider_id: None,
            default_llm_model_id: None,
            active_asr_mode: AsrMode::Local,
            active_cloud_asr_id: None,
            local_asr: LocalAsrConfig::default(),
            ffmpeg_path: None,
            ffprobe_path: None,
            cloud_concurrency: 3,
            github_mirror_prefix: None,
            hf_mirror_base: None,
            proxy_url: None,
            usd_to_cny_rate: None,
            minimize_to_tray_on_close: true,
            onboarding_completed: false,
            llm_skip_mode: false,
            verified_provider_fingerprints: BTreeMap::new(),
            asr_routing_migrated: false,
            whisper_cli_download_dir: None,
            model_download_dir: None,
            probe_download_dir: None,
            dedicated_probe_model_path: None,
            configured_local_models: Vec::new(),
            asr_fallback_model_ref: None,
            asr_auto_pre_detect: true,
            asr_language_routes: BTreeMap::new(),
            display_currency: None,
            exchange_rates: None,
            manual_exchange_rates: BTreeMap::new(),
            use_manual_exchange_rates: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_settings_defaults_target_language_to_zh_cn_and_exposes_major_languages() {
        let settings = AppSettings::default();
        assert_eq!(settings.default_target_language, "zh-CN");
        assert_eq!(SUPPORTED_MAJOR_LANGUAGES.len(), 8);
        assert!(SUPPORTED_MAJOR_LANGUAGES.contains(&"zh-CN"));
        assert!(SUPPORTED_MAJOR_LANGUAGES.contains(&"zh-TW"));
        assert!(SUPPORTED_MAJOR_LANGUAGES.contains(&"en"));
        assert!(SUPPORTED_MAJOR_LANGUAGES.contains(&"ja"));
        assert!(SUPPORTED_MAJOR_LANGUAGES.contains(&"ko"));
        assert!(SUPPORTED_MAJOR_LANGUAGES.contains(&"fr"));
        assert!(SUPPORTED_MAJOR_LANGUAGES.contains(&"de"));
        assert!(SUPPORTED_MAJOR_LANGUAGES.contains(&"es"));
    }

    #[test]
    fn legacy_app_settings_json_without_onboarding_fields_deserializes_with_defaults() {
        // Shape written by releases predating readiness/onboarding support.
        let legacy = r##"{
            "ui_language": "zh-CN",
            "default_target_language": "zh-TW",
            "theme_mode": "dark",
            "accent_color": "#FF3B30",
            "default_export_dir": null,
            "default_export_format": "srt",
            "default_llm_provider_id": "openai",
            "default_llm_model_id": "gpt-4o-mini",
            "active_asr_mode": "cloud",
            "active_cloud_asr_id": "groq",
            "local_asr": {
                "whisper_bin_path": null,
                "cpu_whisper_bin_path": null,
                "model_path": null,
                "model_name": "medium",
                "backend": "cpu_only",
                "threads": 8
            },
            "ffmpeg_path": "/usr/bin/ffmpeg",
            "ffprobe_path": null,
            "cloud_concurrency": 5,
            "github_mirror_prefix": null,
            "hf_mirror_base": "https://hf-mirror.com",
            "proxy_url": "http://127.0.0.1:7890",
            "usd_to_cny_rate": 7.2,
            "minimize_to_tray_on_close": false
        }"##;

        let settings: AppSettings = serde_json::from_str(legacy).expect("legacy JSON must load");
        assert_eq!(settings.ui_language, "zh-CN");
        assert_eq!(settings.active_asr_mode, AsrMode::Cloud);
        assert_eq!(settings.cloud_concurrency, 5);
        assert_eq!(settings.usd_to_cny_rate, Some(7.2));
        assert!(!settings.onboarding_completed);
        assert!(!settings.llm_skip_mode);
        assert!(settings.verified_provider_fingerprints.is_empty());
        assert_eq!(settings.display_currency, None);
        assert_eq!(settings.exchange_rates, None);
        assert!(settings.manual_exchange_rates.is_empty());
        assert!(!settings.use_manual_exchange_rates);
    }

    #[test]
    fn currency_enum_exposes_eleven_snake_case_iso_variants() {
        let all = [
            (Currency::Usd, "usd"),
            (Currency::Cny, "cny"),
            (Currency::Eur, "eur"),
            (Currency::Jpy, "jpy"),
            (Currency::Gbp, "gbp"),
            (Currency::Hkd, "hkd"),
            (Currency::Twd, "twd"),
            (Currency::Krw, "krw"),
            (Currency::Cad, "cad"),
            (Currency::Aud, "aud"),
            (Currency::Sgd, "sgd"),
        ];
        for (currency, expected) in all {
            let json = serde_json::to_string(&currency).unwrap();
            assert_eq!(json, format!("\"{expected}\""));
            let decoded: Currency = serde_json::from_str(&json).unwrap();
            assert_eq!(decoded, currency);
        }
        assert_eq!(Currency::default(), Currency::Usd);
        // `PartialOrd`/`Ord` keep declaration order stable for `BTreeMap` keys.
        assert!(Currency::Usd < Currency::Cny);
    }

    #[test]
    fn verified_provider_record_roundtrips_and_defaults_timestamp_granularity() {
        let legacy_record = r#"{"fingerprint":"abc","verified_at":"2026-12-06T10:00:00Z"}"#;
        let record: VerifiedProviderRecord = serde_json::from_str(legacy_record).unwrap();
        assert_eq!(record.fingerprint, "abc");
        assert_eq!(record.timestamp_granularity, None);

        let full = VerifiedProviderRecord {
            fingerprint: "abc".to_string(),
            verified_at: "2026-12-06T10:00:00Z".to_string(),
            timestamp_granularity: Some(crate::asr::trait_def::TimestampGranularity::Word),
        };
        let json = serde_json::to_string(&full).unwrap();
        let decoded: VerifiedProviderRecord = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, full);
    }
}
