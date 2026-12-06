use crate::models::AppSettings;
use serde::{Deserialize, Serialize};

const GITHUB_WEB_PREFIX: &str = "https://github.com/";
const GITHUB_OBJECTS_PREFIX: &str = "https://objects.githubusercontent.com/";
const HUGGINGFACE_PREFIX: &str = "https://huggingface.co/";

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

#[cfg(test)]
mod tests {
    use super::*;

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
                AssetEntry {
                    id: "ffmpeg-win-x64".to_string(),
                    kind: AssetKind::Ffmpeg,
                    platform: "windows".to_string(),
                    arch: "x64".to_string(),
                    backend: "static".to_string(),
                    url: "https://github.com/org/repo/releases/download/v1/ffmpeg-win.zip"
                        .to_string(),
                    sha256: "a".repeat(64),
                    size_bytes: 42_000_000,
                },
                AssetEntry {
                    id: "whisper-win-x64-vulkan".to_string(),
                    kind: AssetKind::WhisperCli,
                    platform: "windows".to_string(),
                    arch: "x64".to_string(),
                    backend: "vulkan".to_string(),
                    url: "https://github.com/org/repo/releases/download/v1/whisper-vulkan.zip"
                        .to_string(),
                    sha256: "b".repeat(64),
                    size_bytes: 12_000_000,
                },
                AssetEntry {
                    id: "ggml-base-q5_0".to_string(),
                    kind: AssetKind::WhisperModel,
                    platform: "all".to_string(),
                    arch: "all".to_string(),
                    backend: "all".to_string(),
                    url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_0.bin"
                        .to_string(),
                    sha256: "c".repeat(64),
                    size_bytes: 60_000_000,
                },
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
}
