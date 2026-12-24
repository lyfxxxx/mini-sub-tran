use mini_sub_core::{
    migrate_legacy_asr_settings_if_needed, AppDatabase, CoreResult, EncoderProbeResult, EventSink,
    FileSecretStore, HardwareProfileDto, JobScheduler, SecretStore, TaskCacheStore,
};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

use mini_sub_core::NetworkRegionDto;

/// Cached FFmpeg/ffprobe version, `libass` capability, and real hardware encoder probes.
#[derive(Debug, Clone)]
pub struct CachedFfmpegProbe {
    pub ffmpeg_path: PathBuf,
    pub ffprobe_path: Option<PathBuf>,
    pub ffmpeg_version: Option<String>,
    pub ffprobe_version: Option<String>,
    pub supports_libass: bool,
    pub encoder_probes: Vec<EncoderProbeResult>,
}

/// Shared Tauri managed application state wrapping `mini-sub-core` storage, secrets, and scheduler.
#[derive(Clone)]
pub struct AppState {
    pub app_data_dir: PathBuf,
    pub cache_root: PathBuf,
    pub assets_dir: PathBuf,
    pub db: Arc<AppDatabase>,
    pub cache: Arc<TaskCacheStore>,
    pub secrets: Arc<dyn SecretStore>,
    pub scheduler: JobScheduler,
    tray_sleep_active: Arc<AtomicBool>,
    /// Cancellation handles for in-flight asset downloads, keyed by `asset_id`.
    pub active_downloads: Arc<Mutex<HashMap<String, CancellationToken>>>,
    /// Asset ids whose cancellation requested deleting `.part` (Cancel vs Pause).
    pub discarded_downloads: Arc<Mutex<HashSet<String>>>,
    /// One-shot, cached network-region probe result; never blocks cold start twice.
    pub detected_region: Arc<tokio::sync::OnceCell<NetworkRegionDto>>,
    /// One-shot hardware capability probe backing the model recommendation banner.
    pub hardware_profile: Arc<tokio::sync::OnceCell<HardwareProfileDto>>,
    /// Cached FFmpeg/ffprobe capability & real H.264 encoder probe, invalidated on path change or manual re-probe.
    pub ffmpeg_probe_cache: Arc<tokio::sync::Mutex<Option<CachedFfmpegProbe>>>,
}

impl AppState {
    /// Initializes SQLite DB, file secret store, task cache, and job scheduler under `app_data_dir`.
    pub fn init(app_data_dir: PathBuf, cache_root: PathBuf, emit: EventSink) -> CoreResult<Self> {
        std::fs::create_dir_all(&app_data_dir)?;
        std::fs::create_dir_all(&cache_root)?;
        let assets_dir = app_data_dir.join("assets");
        std::fs::create_dir_all(&assets_dir)?;

        let db = Arc::new(AppDatabase::open(&app_data_dir.join("mini-sub-tran.db"))?);
        let cache = Arc::new(TaskCacheStore::new(cache_root.clone()));
        let secrets: Arc<dyn SecretStore> =
            Arc::new(FileSecretStore::new(app_data_dir.join("secrets.json")));
        let mut settings = db.load_settings()?;
        // Fold legacy `active_asr_mode` into the two-layer routing model exactly once. The
        // `asr_routing_migrated` flag keeps a deleted model from being resurrected on restart.
        let mut settings_changed =
            migrate_legacy_asr_settings_if_needed(&mut settings, &assets_dir);
        // Repair binary paths only (never models): a missing model must stay missing so the UI can
        // report it instead of silently re-binding whatever file happens to sit in the folder.
        if crate::commands::assets::heal_local_asr(&mut settings, &assets_dir) {
            settings_changed = true;
        }
        if settings_changed {
            db.save_settings(&settings)?;
        }
        let scheduler = JobScheduler::from_deps(
            Arc::clone(&db),
            Arc::clone(&cache),
            Arc::clone(&secrets),
            settings.cloud_concurrency,
            emit,
        )
        .with_assets_dir(assets_dir.clone());

        Ok(Self {
            app_data_dir,
            cache_root,
            assets_dir,
            db,
            cache,
            secrets,
            scheduler,
            tray_sleep_active: Arc::new(AtomicBool::new(false)),
            active_downloads: Arc::new(Mutex::new(HashMap::new())),
            discarded_downloads: Arc::new(Mutex::new(HashSet::new())),
            detected_region: Arc::new(tokio::sync::OnceCell::new()),
            hardware_profile: Arc::new(tokio::sync::OnceCell::new()),
            ffmpeg_probe_cache: Arc::new(tokio::sync::Mutex::new(None)),
        })
    }

    /// Registers a cancellation token for `asset_id`, replacing any stale handle.
    pub fn register_download(&self, asset_id: &str, token: CancellationToken) {
        if let Ok(mut discarded) = self.discarded_downloads.lock() {
            discarded.remove(asset_id);
        }
        if let Ok(mut guard) = self.active_downloads.lock() {
            guard.insert(asset_id.to_string(), token);
        }
    }

    /// Marks `asset_id` so cancellation deletes its `.part` file instead of pausing.
    pub fn mark_download_discarded(&self, asset_id: &str) {
        if let Ok(mut discarded) = self.discarded_downloads.lock() {
            discarded.insert(asset_id.to_string());
        }
    }

    /// Consumes the discard flag for `asset_id`.
    pub fn take_download_discarded(&self, asset_id: &str) -> bool {
        self.discarded_downloads
            .lock()
            .map(|mut discarded| discarded.remove(asset_id))
            .unwrap_or(false)
    }

    /// Cancels an in-flight download, keeping the `.part` file so a later run resumes it.
    ///
    /// Returns `true` when a download was actually active.
    pub fn cancel_download(&self, asset_id: &str) -> bool {
        let Ok(mut guard) = self.active_downloads.lock() else {
            return false;
        };
        match guard.remove(asset_id) {
            Some(token) => {
                token.cancel();
                true
            }
            None => false,
        }
    }

    /// Removes a finished (completed / failed) download handle.
    pub fn unregister_download(&self, asset_id: &str) {
        if let Ok(mut guard) = self.active_downloads.lock() {
            guard.remove(asset_id);
        }
    }

    /// Returns `true` while `asset_id` has a live download handle.
    pub fn is_download_active(&self, asset_id: &str) -> bool {
        self.active_downloads
            .lock()
            .map(|guard| guard.contains_key(asset_id))
            .unwrap_or(false)
    }

    /// Returns `true` when closing the main window should destroy the WebView and sleep in tray.
    pub fn should_sleep_to_tray(&self) -> bool {
        if !self.scheduler.has_active_jobs() {
            return false;
        }
        self.db
            .load_settings()
            .map(|s| s.minimize_to_tray_on_close)
            .unwrap_or(true)
    }

    /// Records whether the main window was intentionally destroyed for background tray sleep.
    pub fn set_tray_sleep(&self, sleeping: bool) {
        self.tray_sleep_active.store(sleeping, Ordering::SeqCst);
    }

    /// Returns `true` while the app is sleeping in the system tray without a WebView window.
    pub fn is_tray_sleep(&self) -> bool {
        self.tray_sleep_active.load(Ordering::SeqCst)
    }
}
