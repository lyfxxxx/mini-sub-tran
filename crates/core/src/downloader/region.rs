//! Silent network-region detection used to preselect download mirrors.
//!
//! The probe is intentionally cheap and bounded (<= 2s total): it never blocks cold start and
//! never surfaces "IP detection" wording in the UI. Any failure degrades to a locale/timezone
//! heuristic instead of an error.

use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// Coarse network region that decides which mirror presets are suggested.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum NetworkRegion {
    #[default]
    Global,
    Cn,
}

/// Detected region plus the mirror presets that go with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct NetworkRegionDto {
    pub region: NetworkRegion,
    pub suggested_github_mirror: Option<String>,
    pub suggested_hf_mirror: Option<String>,
}

/// Fast GitHub proxy preset offered when the probe reports a mainland-China network.
pub const CN_GITHUB_MIRROR: &str = "https://ghfast.top/";
/// Hugging Face mirror preset offered when the probe reports a mainland-China network.
pub const CN_HF_MIRROR: &str = "https://hf-mirror.com";

const PROBE_BUDGET: Duration = Duration::from_millis(2000);
const REQUEST_TIMEOUT: Duration = Duration::from_millis(1200);
const GLOBAL_PROBE_URL: &str = "https://huggingface.co";
const CN_PROBE_URL: &str = "https://www.baidu.com";

impl NetworkRegionDto {
    /// Builds the DTO for a region, attaching the matching mirror suggestions.
    pub fn for_region(region: NetworkRegion) -> Self {
        match region {
            NetworkRegion::Cn => Self {
                region,
                suggested_github_mirror: Some(CN_GITHUB_MIRROR.to_string()),
                suggested_hf_mirror: Some(CN_HF_MIRROR.to_string()),
            },
            NetworkRegion::Global => Self {
                region,
                suggested_github_mirror: None,
                suggested_hf_mirror: None,
            },
        }
    }
}

/// Probes the network once and returns the region plus mirror suggestions.
///
/// Order: `huggingface.co` reachable -> global; otherwise `baidu.com` reachable -> China;
/// otherwise fall back to the locale/timezone heuristic.
pub async fn probe_network_region() -> NetworkRegionDto {
    let started = Instant::now();
    let client = match reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .user_agent("mini-sub-tran/asset-probe")
        .build()
    {
        Ok(client) => client,
        Err(_) => return NetworkRegionDto::for_region(region_from_signals(false, false)),
    };

    let global_reachable = probe_http(&client, GLOBAL_PROBE_URL).await;
    let global_reachable = global_reachable && started.elapsed() < PROBE_BUDGET;

    let cn_reachable = if global_reachable {
        false
    } else if started.elapsed() < PROBE_BUDGET {
        probe_http(&client, CN_PROBE_URL).await
    } else {
        false
    };

    NetworkRegionDto::for_region(region_from_signals(global_reachable, cn_reachable))
}

/// Combines probe results with the locale/timezone heuristic.
///
/// A reachable global host always wins (a working Hugging Face means no mirror is needed), then a
/// reachable China-only host, then the local environment.
pub fn region_from_signals(global_reachable: bool, cn_reachable: bool) -> NetworkRegion {
    if global_reachable {
        return NetworkRegion::Global;
    }
    if cn_reachable {
        return apply_locale_hint(NetworkRegion::Cn);
    }
    locale_region()
}

/// Uses `LANG` / `LC_ALL` and the local UTC offset as a best-effort offline hint.
fn locale_region() -> NetworkRegion {
    if locale_hints_china() {
        NetworkRegion::Cn
    } else {
        NetworkRegion::Global
    }
}

fn apply_locale_hint(fallback: NetworkRegion) -> NetworkRegion {
    if locale_hints_china() {
        NetworkRegion::Cn
    } else {
        fallback
    }
}

fn locale_hints_china() -> bool {
    for key in ["LANG", "LC_ALL", "LC_CTYPE"] {
        if let Ok(raw) = std::env::var(key) {
            let lower = raw.to_ascii_lowercase().replace('-', "_");
            if lower.starts_with("zh_cn") || lower.starts_with("zh_hans") {
                return true;
            }
        }
    }
    // Windows usually ships without LANG: fall back to the local timezone offset (UTC+8).
    let offset_hours = chrono::Local::now().offset().local_minus_utc() / 3600;
    offset_hours == 8
}

async fn probe_http(client: &reqwest::Client, url: &str) -> bool {
    match client.head(url).send().await {
        Ok(response) => {
            let status = response.status();
            status.is_success() || status.is_redirection()
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reachable_global_host_wins_regardless_of_locale() {
        assert_eq!(
            region_from_signals(true, true),
            NetworkRegion::Global,
            "a working global host needs no mirror"
        );
        assert_eq!(region_from_signals(true, false), NetworkRegion::Global);
    }

    #[test]
    fn cn_suggestions_are_attached_only_for_cn_region() {
        let cn = NetworkRegionDto::for_region(NetworkRegion::Cn);
        assert_eq!(cn.region, NetworkRegion::Cn);
        assert_eq!(
            cn.suggested_github_mirror.as_deref(),
            Some(CN_GITHUB_MIRROR)
        );
        assert_eq!(cn.suggested_hf_mirror.as_deref(), Some(CN_HF_MIRROR));

        let global = NetworkRegionDto::for_region(NetworkRegion::Global);
        assert_eq!(global.region, NetworkRegion::Global);
        assert!(global.suggested_github_mirror.is_none());
        assert!(global.suggested_hf_mirror.is_none());
    }

    #[test]
    fn region_dto_roundtrips_over_json_with_snake_case_region() {
        let dto = NetworkRegionDto::for_region(NetworkRegion::Cn);
        let json = serde_json::to_string(&dto).unwrap();
        assert!(json.contains("\"cn\""), "got {json}");
        let decoded: NetworkRegionDto = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, dto);
    }

    #[test]
    fn no_signal_falls_back_to_locale_without_panicking() {
        // Environment-dependent, but must never panic and must always be one of the two regions.
        let region = region_from_signals(false, false);
        assert!(matches!(region, NetworkRegion::Cn | NetworkRegion::Global));
    }
}
