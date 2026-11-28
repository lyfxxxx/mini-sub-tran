use super::style::ExportFormat;
use serde::{Deserialize, Serialize};

/// Built-in major subtitle target languages used by quality gates and settings presets.
pub const SUPPORTED_MAJOR_LANGUAGES: [&str; 8] =
    ["zh-CN", "zh-TW", "en", "ja", "ko", "fr", "de", "es"];

/// Billing currency for model and ASR unit prices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum Currency {
    #[default]
    Usd,
    Cny,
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
}
