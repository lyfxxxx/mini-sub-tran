pub mod extract;
pub mod manifest;
pub mod region;
pub mod transfer;

pub use extract::{extract_archive_safely, ExtractedAssetPaths};
pub use manifest::{
    builtin_manifest, filter_manifest_for_whisper_version, load_effective_manifest,
    manifest_cache_is_stale, parse_version_triplet, refresh_remote_manifest, resolve_asset_url,
    validate_manifest_entries, AssetEntry, AssetKind, AssetManifest, MirrorConfig,
    DEFAULT_REMOTE_MANIFEST_URL, MANIFEST_CACHE_FILE, MANIFEST_CACHE_TTL,
};
pub use region::{
    probe_network_region, region_from_signals, NetworkRegion, NetworkRegionDto, CN_GITHUB_MIRROR,
    CN_HF_MIRROR,
};
pub use transfer::{
    file_sha256_matches_sync, probe_url_head, HeadProbeResult, ResumableDownloader,
};
