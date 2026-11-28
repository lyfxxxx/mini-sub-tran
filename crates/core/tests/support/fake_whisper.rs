use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Once, OnceLock};
use tokio::sync::Mutex;

static BUILD_ONCE: Once = Once::new();
static ENV_MUTEX: OnceLock<Mutex<()>> = OnceLock::new();

/// Async mutex serializing tests that mutate process-wide `FAKE_WHISPER_*` env vars.
pub fn env_lock() -> &'static Mutex<()> {
    ENV_MUTEX.get_or_init(|| Mutex::new(()))
}

/// RAII guard restoring an environment variable on drop.
pub struct ScopedEnvVar {
    key: String,
    previous: Option<OsString>,
}

impl ScopedEnvVar {
    pub fn set(key: impl Into<String>, value: impl AsRef<OsStr>) -> Self {
        let key = key.into();
        let previous = std::env::var_os(&key);
        std::env::set_var(&key, value);
        Self { key, previous }
    }

    pub fn remove(key: impl Into<String>) -> Self {
        let key = key.into();
        let previous = std::env::var_os(&key);
        std::env::remove_var(&key);
        Self { key, previous }
    }
}

impl Drop for ScopedEnvVar {
    fn drop(&mut self) {
        match &self.previous {
            Some(val) => std::env::set_var(&self.key, val),
            None => std::env::remove_var(&self.key),
        }
    }
}

/// Locates the compiled `fake-whisper` binary in Cargo's target directory,
/// building it on demand if not yet compiled.
pub fn fake_whisper_bin() -> PathBuf {
    if let Some(explicit) = std::env::var_os("FAKE_WHISPER_BIN")
        .or_else(|| std::env::var_os("CARGO_BIN_EXE_fake-whisper"))
    {
        let p = PathBuf::from(explicit);
        if p.is_file() {
            return p;
        }
    }

    let (candidate, is_release) = resolve_target_bin_path();
    if candidate.is_file() {
        return candidate;
    }

    BUILD_ONCE.call_once(|| {
        let mut cmd = Command::new("cargo");
        cmd.args(["build", "--offline", "-p", "fake-whisper"]);
        if is_release {
            cmd.arg("--release");
        }
        let status = cmd
            .status()
            .expect("invoke cargo build --offline -p fake-whisper");
        assert!(status.success(), "cargo build -p fake-whisper failed");
    });

    assert!(
        candidate.is_file(),
        "fake-whisper binary not found at {}",
        candidate.display()
    );
    candidate
}

/// Copies `fake-whisper` into `dir` as separate `whisper-cli-vulkan` and `whisper-cli-cpu`
/// binaries so `LocalWhisperEngine` fallback can be exercised deterministically.
pub fn prepare_vulkan_and_cpu_bins(dir: &Path) -> (PathBuf, PathBuf) {
    fs::create_dir_all(dir).expect("create temp bin dir");
    let src = fake_whisper_bin();
    let suffix = if cfg!(windows) { ".exe" } else { "" };
    let vulkan_bin = dir.join(format!("whisper-cli-vulkan{suffix}"));
    let cpu_bin = dir.join(format!("whisper-cli-cpu{suffix}"));

    fs::copy(&src, &vulkan_bin).expect("copy fake-whisper as vulkan bin");
    fs::copy(&src, &cpu_bin).expect("copy fake-whisper as cpu bin");

    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;
        for bin in [&vulkan_bin, &cpu_bin] {
            fs::set_permissions(bin, fs::Permissions::from_mode(0o755))
                .expect("set executable bit on fake-whisper copy");
        }
    }

    (vulkan_bin, cpu_bin)
}

fn resolve_target_bin_path() -> (PathBuf, bool) {
    let bin_name = if cfg!(windows) {
        "fake-whisper.exe"
    } else {
        "fake-whisper"
    };
    let exe = std::env::current_exe().expect("resolve current test executable path");
    let is_release = exe.components().any(|c| {
        c.as_os_str()
            .to_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("release"))
    });
    let profile_dir_name = if is_release { "release" } else { "debug" };

    // Walk ancestors of the test binary (handles both `target/debug/deps/...` and
    // `target/debug/build/<pkg>/<hash>/out/...` layouts).
    for ancestor in exe.ancestors().skip(1) {
        if ancestor
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case(profile_dir_name))
        {
            return (ancestor.join(bin_name), is_release);
        }
    }

    if let Some(target_dir) = std::env::var_os("CARGO_TARGET_DIR") {
        return (
            PathBuf::from(target_dir)
                .join(profile_dir_name)
                .join(bin_name),
            is_release,
        );
    }

    let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root");
    (
        workspace_root
            .join("target")
            .join(profile_dir_name)
            .join(bin_name),
        is_release,
    )
}
