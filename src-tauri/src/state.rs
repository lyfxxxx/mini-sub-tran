use mini_sub_core::{
    AppDatabase, CoreResult, EventSink, FileSecretStore, JobScheduler, SecretStore, TaskCacheStore,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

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
        // Self-heal whisper-cli / model paths from the managed assets dir and `PATH`
        // so a fresh install is usable without manually re-importing the same files.
        if crate::commands::assets::heal_local_asr(&mut settings, &assets_dir) {
            db.save_settings(&settings)?;
        }
        let scheduler = JobScheduler::from_deps(
            Arc::clone(&db),
            Arc::clone(&cache),
            Arc::clone(&secrets),
            settings.cloud_concurrency,
            emit,
        );

        Ok(Self {
            app_data_dir,
            cache_root,
            assets_dir,
            db,
            cache,
            secrets,
            scheduler,
            tray_sleep_active: Arc::new(AtomicBool::new(false)),
        })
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
