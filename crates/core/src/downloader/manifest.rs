use crate::error::{CoreError, CoreResult};
use crate::models::AppSettings;
use crate::storage::atomic_write_bytes;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, SystemTime};

const GITHUB_WEB_PREFIX: &str = "https://github.com/";
const GITHUB_OBJECTS_PREFIX: &str = "https://objects.githubusercontent.com/";
const HUGGINGFACE_PREFIX: &str = "https://huggingface.co/";

/// Remote manifest cache file kept next to the managed assets.
pub const MANIFEST_CACHE_FILE: &str = "manifest_cache.json";
/// The cache is considered fresh for one day before a background refresh is attempted.
pub const MANIFEST_CACHE_TTL: Duration = Duration::from_secs(24 * 60 * 60);
/// Hard timeout for the silent remote refresh so app startup never hangs.
pub const MANIFEST_REFRESH_TIMEOUT: Duration = Duration::from_secs(3);
/// Release-hosted manifest polled by the silent background refresh.
pub const DEFAULT_REMOTE_MANIFEST_URL: &str =
    "https://github.com/mini-sub-tran/mini-sub-tran/releases/latest/download/manifest.json";

/// Category of downloadable external binary or model asset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    Ffmpeg,
    WhisperCli,
    WhisperModel,
}

/// Metadata entry for a single downloadable asset in `manifest.json`.
///
/// Fields below `size_bytes` describe manifest v2 recommendations. They are all optional so a v1
/// manifest, or a remote entry that has not been upgraded yet, still deserializes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct AssetEntry {
    pub id: String,
    pub kind: AssetKind,
    pub platform: String,
    pub arch: String,
    pub backend: String,
    pub url: String,
    pub sha256: String,
    pub size_bytes: u64,
    /// Recommendation bucket: `fast` / `balanced` / `flagship`.
    #[serde(default)]
    pub slot: Option<String>,
    #[serde(default)]
    pub featured: bool,
    #[serde(default)]
    pub recommended: bool,
    #[serde(default)]
    pub quantization: Option<String>,
    /// Short parameter/size label for the download card (`244M params`, `1.1 GB`).
    #[serde(default)]
    pub params_label: Option<String>,
    /// Minimum `whisper-cli` version required to run this model.
    #[serde(default)]
    pub min_whisper_cli_version: Option<String>,
    /// `true` when the entry can be downloaded as the dedicated AUTO language probe.
    #[serde(default)]
    pub probe_candidate: bool,
    /// Functional category for model entries: `general` | `language_specific`.
    #[serde(default)]
    pub category: Option<String>,
    /// Languages this model is recommended for (`zh`, `en`, `ja`, `other`, …).
    #[serde(default)]
    pub recommended_languages: Vec<String>,
    /// Localized display titles keyed by locale (`zh-CN`, `en-US`, …).
    #[serde(default)]
    pub display_titles: BTreeMap<String, String>,
    #[serde(default)]
    pub descriptions: BTreeMap<String, String>,
}

impl AssetEntry {
    /// Best available display title for `locale`, falling back to English and then the id.
    pub fn display_title(&self, locale: &str) -> String {
        self.display_titles
            .get(locale)
            .or_else(|| self.display_titles.get("en-US"))
            .or_else(|| self.display_titles.values().next())
            .cloned()
            .unwrap_or_else(|| self.id.clone())
    }

    /// Localized description matching [`AssetEntry::display_title`].
    pub fn description(&self, locale: &str) -> Option<String> {
        self.descriptions
            .get(locale)
            .or_else(|| self.descriptions.get("en-US"))
            .or_else(|| self.descriptions.values().next())
            .cloned()
    }
}

/// Versioned manifest describing downloadable external binaries and models.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct AssetManifest {
    pub version: String,
    pub assets: Vec<AssetEntry>,
}

impl AssetManifest {
    /// Finds the first asset entry matching the specified kind, platform, architecture, and backend.
    pub fn find_asset(
        &self,
        kind: AssetKind,
        platform: &str,
        arch: &str,
        backend: &str,
    ) -> Option<&AssetEntry> {
        self.assets.iter().find(|entry| {
            entry.kind == kind
                && entry.platform.eq_ignore_ascii_case(platform)
                && entry.arch.eq_ignore_ascii_case(arch)
                && entry.backend.eq_ignore_ascii_case(backend)
        })
    }
}

/// Mirror prefix and proxy settings used to accelerate asset downloads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct MirrorConfig {
    pub github_mirror_prefix: Option<String>,
    pub hf_mirror_base: Option<String>,
    pub proxy_url: Option<String>,
}

impl MirrorConfig {
    /// Returns a preset configured with `https://hf-mirror.com` for Hugging Face downloads.
    pub fn china_hf_mirror() -> Self {
        Self {
            github_mirror_prefix: None,
            hf_mirror_base: Some("https://hf-mirror.com".to_string()),
            proxy_url: None,
        }
    }

    /// Builds a `MirrorConfig` from persisted application settings.
    pub fn from_settings(settings: &AppSettings) -> Self {
        Self {
            github_mirror_prefix: settings.github_mirror_prefix.clone(),
            hf_mirror_base: settings.hf_mirror_base.clone(),
            proxy_url: settings.proxy_url.clone(),
        }
    }
}

/// Resolves an original asset download URL using configured GitHub or Hugging Face mirrors.
pub fn resolve_asset_url(original_url: &str, mirrors: &MirrorConfig) -> String {
    let trimmed_url = original_url.trim();
    if trimmed_url.starts_with(GITHUB_WEB_PREFIX) || trimmed_url.starts_with(GITHUB_OBJECTS_PREFIX)
    {
        if let Some(prefix) = non_empty_trimmed(mirrors.github_mirror_prefix.as_deref()) {
            let clean_prefix = prefix.trim_end_matches('/');
            return format!("{clean_prefix}/{trimmed_url}");
        }
        return original_url.to_string();
    }

    if let Some(rest) = trimmed_url.strip_prefix(HUGGINGFACE_PREFIX) {
        if let Some(base) = non_empty_trimmed(mirrors.hf_mirror_base.as_deref()) {
            let clean_base = base.trim_end_matches('/');
            let clean_rest = rest.trim_start_matches('/');
            if clean_rest.is_empty() {
                return clean_base.to_string();
            }
            return format!("{clean_base}/{clean_rest}");
        }
        return original_url.to_string();
    }

    original_url.to_string()
}

fn non_empty_trimmed(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|s| !s.is_empty())
}

/// Built-in asset catalog compiled into the binary, so first-run downloads work without shipping
/// a sidecar manifest next to the executable.
pub fn builtin_manifest() -> AssetManifest {
    serde_json::from_str(include_str!("../../../../assets/manifest.example.json")).unwrap_or_else(
        |_| AssetManifest {
            version: "0".to_string(),
            assets: Vec::new(),
        },
    )
}

/// Validates every entry of a manifest before it may reach the UI or the cache file.
///
/// Rejects duplicate ids, non-HTTPS URLs, non-64-character lowercase hex `sha256` values, and
/// zero-byte assets: the remote manifest is untrusted input, so nothing is persisted before it
/// passes these checks.
pub fn validate_manifest_entries(assets: &[AssetEntry]) -> CoreResult<()> {
    let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for entry in assets {
        if entry.id.trim().is_empty() {
            return Err(CoreError::Storage(
                "manifest asset id must not be empty".into(),
            ));
        }
        if !seen.insert(entry.id.as_str()) {
            return Err(CoreError::Storage(format!(
                "duplicate manifest asset id '{}'",
                entry.id
            )));
        }
        if !entry.url.trim().starts_with("https://") {
            return Err(CoreError::Storage(format!(
                "manifest asset '{}' must use an https:// url",
                entry.id
            )));
        }
        let sha = entry.sha256.trim();
        if sha.len() != 64 || !sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(CoreError::Storage(format!(
                "manifest asset '{}' must carry a 64-char lowercase hex sha256",
                entry.id
            )));
        }
        if entry.size_bytes == 0 {
            return Err(CoreError::Storage(format!(
                "manifest asset '{}' must declare a positive size",
                entry.id
            )));
        }
        if let Some(min) = entry.min_whisper_cli_version.as_deref() {
            if parse_version_triplet(min).is_none() {
                return Err(CoreError::Storage(format!(
                    "manifest asset '{}' has an unparsable min_whisper_cli_version '{min}'",
                    entry.id
                )));
            }
        }
        if let Some(category) = entry.category.as_deref() {
            if !matches!(category, "general" | "language_specific") {
                return Err(CoreError::Storage(format!(
                    "manifest asset '{}' has invalid category '{category}' (expected 'general' or 'language_specific')",
                    entry.id
                )));
            }
        }
    }
    Ok(())
}

/// Reads the cached remote manifest, falling back to the compiled-in catalog.
///
/// This is the first-frame path: it never performs network I/O, so the download modal renders
/// instantly even when the user is offline.
pub fn load_effective_manifest(assets_dir: &Path) -> AssetManifest {
    let cache_path = assets_dir.join(MANIFEST_CACHE_FILE);
    if let Ok(bytes) = std::fs::read(&cache_path) {
        if let Ok(manifest) = serde_json::from_slice::<AssetManifest>(&bytes) {
            if validate_manifest_entries(&manifest.assets).is_ok() && !manifest.assets.is_empty() {
                return manifest;
            }
        }
    }
    builtin_manifest()
}

/// `true` when the cached manifest is missing or older than [`MANIFEST_CACHE_TTL`].
pub fn manifest_cache_is_stale(assets_dir: &Path) -> bool {
    let cache_path = assets_dir.join(MANIFEST_CACHE_FILE);
    let Ok(meta) = std::fs::metadata(&cache_path) else {
        return true;
    };
    let Ok(modified) = meta.modified() else {
        return true;
    };
    SystemTime::now()
        .duration_since(modified)
        .map(|age| age >= MANIFEST_CACHE_TTL)
        .unwrap_or(true)
}

/// Silently refreshes the remote manifest and atomically writes it back to the cache.
///
/// Every failure (offline, timeout, malformed JSON, invalid entry) is returned as an error for the
/// caller to ignore: a manifest refresh must never surface in the UI or block startup.
pub async fn refresh_remote_manifest(
    assets_dir: &Path,
    mirrors: &MirrorConfig,
    remote_url: Option<&str>,
    force: bool,
) -> CoreResult<AssetManifest> {
    if !force && !manifest_cache_is_stale(assets_dir) {
        return Ok(load_effective_manifest(assets_dir));
    }
    let Some(url) = non_empty_trimmed(remote_url) else {
        return Err(CoreError::Other("no remote manifest url configured".into()));
    };
    let resolved = resolve_asset_url(url, mirrors);

    let mut builder = reqwest::Client::builder().timeout(MANIFEST_REFRESH_TIMEOUT);
    if let Some(proxy) = non_empty_trimmed(mirrors.proxy_url.as_deref()) {
        let parsed = reqwest::Proxy::all(proxy)
            .map_err(|err| CoreError::Other(format!("invalid proxy url: {err}")))?;
        builder = builder.proxy(parsed);
    }
    let client = builder
        .build()
        .map_err(|err| CoreError::Other(format!("manifest client build failed: {err}")))?;

    let response = client
        .get(&resolved)
        .send()
        .await
        .map_err(|err| CoreError::Other(format!("manifest request failed: {err}")))?;
    if !response.status().is_success() {
        return Err(CoreError::Other(format!(
            "manifest request returned HTTP {}",
            response.status()
        )));
    }
    let text = response
        .text()
        .await
        .map_err(|err| CoreError::Other(format!("manifest body read failed: {err}")))?;

    let manifest: AssetManifest = serde_json::from_str(&text)
        .map_err(|err| CoreError::Storage(format!("manifest JSON invalid: {err}")))?;
    validate_manifest_entries(&manifest.assets)?;
    if manifest.assets.is_empty() {
        return Err(CoreError::Storage("remote manifest has no assets".into()));
    }

    tokio::fs::create_dir_all(assets_dir).await?;
    let cache_path = assets_dir.join(MANIFEST_CACHE_FILE);
    let bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|err| CoreError::Storage(format!("manifest serialize failed: {err}")))?;
    tokio::task::spawn_blocking(move || atomic_write_bytes(&cache_path, &bytes, false))
        .await
        .map_err(|err| CoreError::Storage(format!("manifest cache write failed: {err}")))??;

    Ok(manifest)
}

/// Drops entries that require a newer `whisper-cli` than `cli_version`.
///
/// An unparsable version keeps the whole manifest: filtering on unknown data would hide models the
/// user can actually run.
pub fn filter_manifest_for_whisper_version(
    manifest: &AssetManifest,
    cli_version: Option<&str>,
) -> AssetManifest {
    let Some(current) = cli_version.and_then(parse_version_triplet) else {
        return manifest.clone();
    };
    let assets = manifest
        .assets
        .iter()
        .filter(|entry| match entry.min_whisper_cli_version.as_deref() {
            Some(raw) => match parse_version_triplet(raw) {
                Some(min) => min <= current,
                None => true,
            },
            None => true,
        })
        .cloned()
        .collect();
    AssetManifest {
        version: manifest.version.clone(),
        assets,
    }
}

/// Parses `major.minor.patch` (tolerating a leading `v` and trailing pre-release tags).
pub fn parse_version_triplet(raw: &str) -> Option<(u32, u32, u32)> {
    let cleaned = raw.trim().trim_start_matches(['v', 'V']);
    let core = cleaned.split(['-', '+']).next().unwrap_or(cleaned).trim();
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(clippy::too_many_arguments)]
    fn test_entry(
        id: &str,
        kind: AssetKind,
        platform: &str,
        arch: &str,
        backend: &str,
        url: &str,
        sha_seed: &str,
        size_bytes: u64,
    ) -> AssetEntry {
        AssetEntry {
            id: id.to_string(),
            kind,
            platform: platform.to_string(),
            arch: arch.to_string(),
            backend: backend.to_string(),
            url: url.to_string(),
            sha256: sha_seed.repeat(64),
            size_bytes,
            slot: None,
            featured: false,
            recommended: false,
            quantization: None,
            params_label: None,
            min_whisper_cli_version: None,
            probe_candidate: false,
            category: None,
            recommended_languages: Vec::new(),
            display_titles: BTreeMap::new(),
            descriptions: BTreeMap::new(),
        }
    }

    #[test]
    fn resolve_asset_url_rewrites_github_and_huggingface_mirrors_cleanly() {
        let github_url = "https://github.com/org/repo/releases/download/v1/ffmpeg.zip";
        let gh_objects_url =
            "https://objects.githubusercontent.com/github-production-release-asset/123/ffmpeg.zip";
        let hf_url = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_0.bin";
        let other_url = "https://cdn.example.com/releases/ffmpeg.zip";

        let mirrors = MirrorConfig {
            github_mirror_prefix: Some("https://ghproxy.example/".to_string()),
            hf_mirror_base: Some("https://hf-mirror.com/".to_string()),
            proxy_url: None,
        };

        assert_eq!(
            resolve_asset_url(github_url, &mirrors),
            "https://ghproxy.example/https://github.com/org/repo/releases/download/v1/ffmpeg.zip"
        );
        assert_eq!(
            resolve_asset_url(gh_objects_url, &mirrors),
            "https://ghproxy.example/https://objects.githubusercontent.com/github-production-release-asset/123/ffmpeg.zip"
        );
        assert_eq!(
            resolve_asset_url(hf_url, &mirrors),
            "https://hf-mirror.com/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_0.bin"
        );
        assert_eq!(resolve_asset_url(other_url, &mirrors), other_url);

        let no_trailing = MirrorConfig {
            github_mirror_prefix: Some("https://ghproxy.example".to_string()),
            hf_mirror_base: Some("https://hf-mirror.com".to_string()),
            proxy_url: None,
        };
        assert_eq!(
            resolve_asset_url(github_url, &no_trailing),
            "https://ghproxy.example/https://github.com/org/repo/releases/download/v1/ffmpeg.zip"
        );
        assert_eq!(
            resolve_asset_url(hf_url, &no_trailing),
            "https://hf-mirror.com/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_0.bin"
        );

        let preset = MirrorConfig::china_hf_mirror();
        assert_eq!(
            preset.hf_mirror_base.as_deref(),
            Some("https://hf-mirror.com")
        );
        assert_eq!(
            resolve_asset_url(hf_url, &preset),
            "https://hf-mirror.com/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_0.bin"
        );
        assert_eq!(resolve_asset_url(github_url, &preset), github_url);

        // Blank mirror prefixes should be ignored, and lookalike domains should not match.
        let blank = MirrorConfig {
            github_mirror_prefix: Some("   ".to_string()),
            hf_mirror_base: Some("".to_string()),
            proxy_url: None,
        };
        assert_eq!(resolve_asset_url(github_url, &blank), github_url);
        assert_eq!(resolve_asset_url(hf_url, &blank), hf_url);
        assert_eq!(
            resolve_asset_url("https://huggingface.co.evil.com/model.bin", &mirrors),
            "https://huggingface.co.evil.com/model.bin"
        );
        assert_eq!(
            resolve_asset_url("https://github.com.evil.com/org/repo", &mirrors),
            "https://github.com.evil.com/org/repo"
        );
    }

    #[test]
    fn manifest_roundtrips_json_and_finds_matching_asset() {
        let manifest = AssetManifest {
            version: "1.0.0".to_string(),
            assets: vec![
                test_entry(
                    "ffmpeg-win-x64",
                    AssetKind::Ffmpeg,
                    "windows",
                    "x64",
                    "static",
                    "https://github.com/org/repo/releases/download/v1/ffmpeg-win.zip",
                    "a",
                    42_000_000,
                ),
                test_entry(
                    "whisper-win-x64-vulkan",
                    AssetKind::WhisperCli,
                    "windows",
                    "x64",
                    "vulkan",
                    "https://github.com/org/repo/releases/download/v1/whisper-vulkan.zip",
                    "b",
                    12_000_000,
                ),
                test_entry(
                    "ggml-base-q5_0",
                    AssetKind::WhisperModel,
                    "all",
                    "all",
                    "all",
                    "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_0.bin",
                    "c",
                    60_000_000,
                ),
            ],
        };

        let json = serde_json::to_string(&manifest).unwrap();
        let decoded: AssetManifest = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, manifest);

        let found = decoded
            .find_asset(AssetKind::WhisperCli, "windows", "x64", "vulkan")
            .expect("should find vulkan whisper-cli");
        assert_eq!(found.id, "whisper-win-x64-vulkan");
        assert!(decoded
            .find_asset(AssetKind::WhisperCli, "windows", "x64", "metal")
            .is_none());
    }

    #[test]
    fn example_manifest_deserializes_and_covers_all_required_targets() {
        let raw = include_str!("../../../../assets/manifest.example.json");
        let manifest: AssetManifest =
            serde_json::from_str(raw).expect("assets/manifest.example.json should deserialize");

        assert!(!manifest.version.trim().is_empty());
        assert!(!manifest.assets.is_empty());

        let mut seen_ids = std::collections::HashSet::new();
        for entry in &manifest.assets {
            assert!(!entry.id.trim().is_empty());
            assert!(
                seen_ids.insert(entry.id.as_str()),
                "duplicate asset id {}",
                entry.id
            );
            assert!(
                entry.url.starts_with("https://"),
                "asset {} url must start with https://",
                entry.id
            );
            assert_eq!(
                entry.sha256.len(),
                64,
                "invalid sha256 len for {}",
                entry.id
            );
            assert!(
                entry
                    .sha256
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
                "sha256 must be lowercase hex for {}",
                entry.id
            );
            assert!(
                entry.size_bytes > 0,
                "size_bytes must be > 0 for {}",
                entry.id
            );
        }

        for (platform, arch, backend) in [
            ("darwin", "arm64", "metal"),
            ("darwin", "x64", "cpu"),
            ("windows", "x64", "vulkan"),
            ("windows", "x64", "cpu"),
            ("linux", "x64", "vulkan"),
            ("linux", "x64", "cpu"),
        ] {
            assert!(
                manifest
                    .find_asset(AssetKind::WhisperCli, platform, arch, backend)
                    .is_some(),
                "missing whisper_cli target {platform}-{arch}-{backend}"
            );
        }

        for (platform, arch) in [
            ("darwin", "arm64"),
            ("darwin", "x64"),
            ("windows", "x64"),
            ("linux", "x64"),
        ] {
            assert!(
                manifest
                    .find_asset(AssetKind::Ffmpeg, platform, arch, "static")
                    .is_some(),
                "missing ffmpeg target {platform}-{arch}-static"
            );
        }

        let hf_model = manifest
            .assets
            .iter()
            .find(|entry| {
                entry.kind == AssetKind::WhisperModel
                    && entry.url.starts_with("https://huggingface.co/")
            })
            .expect("expected at least one whisper_model entry hosted on huggingface.co");

        let mirrors = MirrorConfig {
            github_mirror_prefix: Some("https://ghproxy.example/".to_string()),
            hf_mirror_base: Some("https://hf-mirror.com".to_string()),
            proxy_url: None,
        };
        assert!(resolve_asset_url(&hf_model.url, &mirrors).starts_with("https://hf-mirror.com/"));

        let win_vulkan = manifest
            .find_asset(AssetKind::WhisperCli, "windows", "x64", "vulkan")
            .unwrap();
        assert_eq!(
            resolve_asset_url(&win_vulkan.url, &mirrors),
            format!("https://ghproxy.example/{}", win_vulkan.url)
        );
    }

    #[test]
    fn shipped_manifest_declares_v2_slots_recommendations_and_a_probe_candidate() {
        let manifest = builtin_manifest();
        validate_manifest_entries(&manifest.assets).expect("shipped manifest must validate");

        let base = manifest
            .assets
            .iter()
            .find(|e| e.id == "ggml-base-q5_1")
            .expect("dedicated probe base model must stay in the catalog");
        assert_eq!(base.slot.as_deref(), Some("fast"));
        assert!(
            !base.featured,
            "ggml-base-q5_1 is probe-only and hidden from the download list"
        );
        assert!(base.probe_candidate, "ggml-base-q5_1 must stay the probe");

        let small = manifest
            .assets
            .iter()
            .find(|e| e.id == "ggml-small-q5_1")
            .expect("fast tier small model must be in the catalog");
        assert_eq!(small.slot.as_deref(), Some("fast"));
        assert!(
            small.featured,
            "ggml-small-q5_1 must be visible in the download list"
        );
        assert!(
            !small.probe_candidate,
            "ggml-small-q5_1 is a transcription model, not the probe"
        );

        let medium = manifest
            .assets
            .iter()
            .find(|e| e.id == "ggml-medium-q5_0")
            .expect("balanced tier medium model must stay in the catalog");
        assert_eq!(medium.slot.as_deref(), Some("balanced"));
        assert!(medium.featured);
        assert!(medium.recommended);

        let turbo = manifest
            .assets
            .iter()
            .find(|e| e.id == "ggml-large-v3-turbo-q8_0")
            .expect("turbo model must stay in the catalog");
        assert_eq!(turbo.slot.as_deref(), Some("balanced"));
        assert!(
            turbo.featured,
            "turbo is shown directly in the flat general multilingual list"
        );
        assert_eq!(turbo.category.as_deref(), Some("general"));

        for id in ["ggml-large-v3-q5_0", "ggml-large-v3"] {
            let flagship = manifest
                .assets
                .iter()
                .find(|e| e.id == id)
                .unwrap_or_else(|| panic!("{id} must stay in the catalog"));
            assert_eq!(flagship.slot.as_deref(), Some("flagship"));
            assert!(flagship.featured);
            assert!(!flagship.probe_candidate, "{id} is too heavy to probe with");
        }

        for entry in manifest
            .assets
            .iter()
            .filter(|e| e.kind == AssetKind::WhisperModel)
        {
            assert!(
                entry.display_titles.contains_key("zh-CN")
                    && entry.display_titles.contains_key("en-US")
                    && entry.display_titles.contains_key("ja-JP")
                    && entry.display_titles.contains_key("zh-TW"),
                "model {} must ship all four display titles",
                entry.id
            );
            assert!(
                entry.quantization.is_some() && entry.params_label.is_some(),
                "model {} must declare quantization and params label",
                entry.id
            );
        }
    }

    #[test]
    fn validate_manifest_entries_rejects_untrusted_input() {
        let good = test_entry(
            "a",
            AssetKind::WhisperModel,
            "all",
            "all",
            "all",
            "https://example.com/a.bin",
            "a",
            10,
        );
        assert!(validate_manifest_entries(std::slice::from_ref(&good)).is_ok());

        let mut http = good.clone();
        http.url = "http://example.com/a.bin".to_string();
        assert!(validate_manifest_entries(&[http]).is_err());

        let mut short_sha = good.clone();
        short_sha.sha256 = "abc".to_string();
        assert!(validate_manifest_entries(&[short_sha]).is_err());

        let mut upper_sha = good.clone();
        upper_sha.sha256 = "A".repeat(64);
        assert!(validate_manifest_entries(&[upper_sha]).is_err());

        let mut zero_size = good.clone();
        zero_size.size_bytes = 0;
        assert!(validate_manifest_entries(&[zero_size]).is_err());

        let mut blank_id = good.clone();
        blank_id.id = "  ".to_string();
        assert!(validate_manifest_entries(&[blank_id]).is_err());

        let mut bad_min = good.clone();
        bad_min.min_whisper_cli_version = Some("latest".to_string());
        assert!(validate_manifest_entries(&[bad_min]).is_err());

        assert!(validate_manifest_entries(&[good.clone(), good]).is_err());
    }

    #[test]
    fn filter_manifest_for_whisper_version_keeps_unparsable_input_intact() {
        let mut old_cli_only = test_entry(
            "needs-new-cli",
            AssetKind::WhisperModel,
            "all",
            "all",
            "all",
            "https://example.com/new.bin",
            "d",
            10,
        );
        old_cli_only.min_whisper_cli_version = Some("1.7.0".to_string());
        let always = test_entry(
            "any-cli",
            AssetKind::WhisperModel,
            "all",
            "all",
            "all",
            "https://example.com/any.bin",
            "e",
            10,
        );
        let manifest = AssetManifest {
            version: "2.0.0".to_string(),
            assets: vec![old_cli_only.clone(), always.clone()],
        };

        let filtered = filter_manifest_for_whisper_version(&manifest, Some("1.6.2"));
        assert_eq!(filtered.assets.len(), 1);
        assert_eq!(filtered.assets[0].id, "any-cli");

        let kept = filter_manifest_for_whisper_version(&manifest, Some("v1.7.0-rc1"));
        assert_eq!(kept.assets.len(), 2);

        // Unknown CLI versions never hide anything.
        assert_eq!(
            filter_manifest_for_whisper_version(&manifest, None)
                .assets
                .len(),
            2
        );
        assert_eq!(
            filter_manifest_for_whisper_version(&manifest, Some("nightly"))
                .assets
                .len(),
            2
        );
    }

    #[test]
    fn load_effective_manifest_prefers_valid_cache_and_falls_back_to_builtin() {
        let tmp = tempfile::tempdir().unwrap();
        let assets = tmp.path();

        let builtin = load_effective_manifest(assets);
        assert_eq!(builtin.version, builtin_manifest().version);

        let custom = AssetManifest {
            version: "9.9.9".to_string(),
            assets: vec![test_entry(
                "cached",
                AssetKind::WhisperModel,
                "all",
                "all",
                "all",
                "https://example.com/c.bin",
                "f",
                10,
            )],
        };
        std::fs::write(
            assets.join(MANIFEST_CACHE_FILE),
            serde_json::to_vec(&custom).unwrap(),
        )
        .unwrap();
        assert_eq!(load_effective_manifest(assets).version, "9.9.9");
        assert!(!manifest_cache_is_stale(assets));

        // A tampered cache (invalid entry) is ignored instead of trusted.
        let mut broken = custom.clone();
        broken.assets[0].sha256 = "bad".to_string();
        std::fs::write(
            assets.join(MANIFEST_CACHE_FILE),
            serde_json::to_vec(&broken).unwrap(),
        )
        .unwrap();
        assert_eq!(load_effective_manifest(assets).version, builtin.version);

        // Corrupt JSON falls back to the compiled catalog as well.
        std::fs::write(assets.join(MANIFEST_CACHE_FILE), b"{not json").unwrap();
        assert_eq!(load_effective_manifest(assets).version, builtin.version);
    }

    #[test]
    fn manifest_cache_staleness_tracks_the_ttl() {
        let tmp = tempfile::tempdir().unwrap();
        let assets = tmp.path();
        assert!(manifest_cache_is_stale(assets), "missing cache is stale");

        std::fs::write(assets.join(MANIFEST_CACHE_FILE), b"{}").unwrap();
        assert!(!manifest_cache_is_stale(assets), "fresh cache is not stale");

        let old = SystemTime::now() - MANIFEST_CACHE_TTL - Duration::from_secs(60);
        let file = std::fs::File::options()
            .write(true)
            .open(assets.join(MANIFEST_CACHE_FILE))
            .unwrap();
        file.set_modified(old).unwrap();
        assert!(manifest_cache_is_stale(assets), "cache past TTL is stale");
    }

    #[test]
    fn parse_version_triplet_accepts_common_whisper_cli_versions() {
        assert_eq!(parse_version_triplet("1.7.4"), Some((1, 7, 4)));
        assert_eq!(parse_version_triplet("v1.7.4"), Some((1, 7, 4)));
        assert_eq!(parse_version_triplet("1.7.4-rc1"), Some((1, 7, 4)));
        assert_eq!(parse_version_triplet("1.7"), Some((1, 7, 0)));
        assert_eq!(parse_version_triplet("2"), Some((2, 0, 0)));
        assert_eq!(parse_version_triplet("nightly"), None);
        assert_eq!(parse_version_triplet("1.2.3.4"), None);
    }
}
