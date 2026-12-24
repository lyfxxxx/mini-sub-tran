use serde::{Deserialize, Serialize};
use std::path::Path;

/// Below this much RAM the `fast` tier is the only sane recommendation.
const FAST_RAM_CEILING_MB: u64 = 9_216;
/// Discrete GPUs with at least 8 GB of VRAM can drive the flagship models.
const FLAGSHIP_VRAM_FLOOR_MB: u64 = 8_192;
/// Apple silicon needs at least 24 GB of unified memory to run flagship models comfortably.
const APPLE_FLAGSHIP_RAM_FLOOR_MB: u64 = 24_576;
/// Share of unified memory an Apple silicon GPU can realistically use.
#[cfg_attr(
    not(all(target_os = "macos", target_arch = "aarch64")),
    allow(dead_code)
)]
const APPLE_UNIFIED_MEMORY_RATIO: f64 = 0.6;

/// Detected machine capability summary surfaced in the model download modal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct HardwareProfileDto {
    /// `false` when even CPU/RAM probing failed; the UI then hides the recommendation banner.
    pub detected: bool,
    /// Human-readable one-liner hint (`CPU · RAM · GPU`).
    pub tier_label: String,
    pub cpu_model: String,
    pub cpu_cores: usize,
    pub gpu_summary: String,
    pub vram_mb: Option<u64>,
    pub has_gpu_accel: bool,
    pub total_ram_mb: u64,
    /// Manifest `slot` recommended for this machine (`fast` / `balanced` / `flagship`).
    pub recommended_slot: Option<String>,
}

impl HardwareProfileDto {
    /// Neutral profile used when probing is unavailable or not yet executed.
    pub fn undetected() -> Self {
        Self {
            detected: false,
            tier_label: String::new(),
            cpu_model: String::new(),
            cpu_cores: 0,
            gpu_summary: String::new(),
            vram_mb: None,
            has_gpu_accel: false,
            total_ram_mb: 0,
            recommended_slot: None,
        }
    }
}

/// Maps a hardware profile onto one manifest slot.
///
/// Order matters: low-RAM or CPU-only machines must fall into `fast` before any VRAM check, so a
/// laptop with a small discrete GPU and 8 GB of RAM is never told to run `large-v3`.
pub fn recommend_slot_for_hardware(profile: &HardwareProfileDto) -> Option<String> {
    if !profile.detected {
        return None;
    }
    if profile.total_ram_mb <= FAST_RAM_CEILING_MB || !profile.has_gpu_accel {
        return Some("fast".to_string());
    }
    let apple_silicon_flagship = cfg!(all(target_os = "macos", target_arch = "aarch64"))
        && profile.total_ram_mb >= APPLE_FLAGSHIP_RAM_FLOOR_MB;
    if profile
        .vram_mb
        .is_some_and(|mb| mb >= FLAGSHIP_VRAM_FLOOR_MB)
        || apple_silicon_flagship
    {
        return Some("flagship".to_string());
    }
    Some("balanced".to_string())
}

/// Probes CPU, RAM and GPU capability for the current machine.
///
/// The function never panics and never blocks for long: Windows shells out to `reg query` with
/// `CREATE_NO_WINDOW`, Linux reads DRM sysfs, and macOS derives unified memory from total RAM.
pub fn detect_hardware_profile() -> HardwareProfileDto {
    let mut system = sysinfo::System::new();
    system.refresh_cpu_all();
    system.refresh_memory();

    let total_ram_mb = system.total_memory() / (1024 * 1024);
    let cpu_cores = system.cpus().len();
    let cpu_model = system
        .cpus()
        .first()
        .map(|cpu| cpu.brand().trim().to_string())
        .unwrap_or_default();

    if total_ram_mb == 0 && cpu_cores == 0 {
        return HardwareProfileDto::undetected();
    }

    let gpu = detect_gpu(total_ram_mb);
    let mut profile = HardwareProfileDto {
        detected: true,
        tier_label: String::new(),
        cpu_model,
        cpu_cores,
        gpu_summary: gpu.summary,
        vram_mb: gpu.vram_mb,
        has_gpu_accel: gpu.has_accel,
        total_ram_mb,
        recommended_slot: None,
    };
    profile.recommended_slot = recommend_slot_for_hardware(&profile);
    profile.tier_label = build_tier_label(&profile);
    profile
}

/// Free bytes on the volume that hosts `dir`.
///
/// Returns 0 when no mount point matches (the caller then hides the free-space hint instead of
/// showing a misleading number).
pub fn available_space_for(dir: &Path) -> u64 {
    let dir_key = mount_key(dir);
    let disks = sysinfo::Disks::new_with_refreshed_list();
    let mut best: Option<(usize, u64)> = None;
    for disk in disks.list() {
        let mount = disk.mount_point();
        // Normalized, case-insensitive **prefix** match with directory boundaries: a mount key
        // like `c:\` must match a subdir key `c:\models` (and its verbatim/case variants), but
        // never `c:\models-old`. A plain `==` here would silently fall back to the
        // case-sensitive `Path::starts_with` and miss lowercase drive letters on Windows.
        let mount_prefix = with_trailing_separator(&mount_key(mount));
        if dir_key != mount_key(mount) && !dir_key.starts_with(&mount_prefix) {
            continue;
        }
        let depth = mount.components().count();
        if best
            .map(|(best_depth, _)| depth > best_depth)
            .unwrap_or(true)
        {
            best = Some((depth, disk.available_space()));
        }
    }
    best.map(|(_, bytes)| bytes).unwrap_or(0)
}

/// Appends the platform separator unless the key already ends with one (`C:\`, `/`).
fn with_trailing_separator(key: &str) -> String {
    if key.ends_with('\\') || key.ends_with('/') {
        key.to_string()
    } else {
        format!("{key}\\")
    }
}

/// Normalized, case-insensitive mount key with `\?\` verbatim prefixes removed.
fn mount_key(path: &Path) -> String {
    let raw = std::fs::canonicalize(path)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| path.to_string_lossy().into_owned());
    let stripped = raw
        .strip_prefix(r"\\?\")
        .map(str::to_string)
        .unwrap_or(raw)
        .replace('/', "\\");
    stripped.to_ascii_lowercase()
}

fn build_tier_label(profile: &HardwareProfileDto) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !profile.cpu_model.is_empty() {
        parts.push(profile.cpu_model.clone());
    } else if profile.cpu_cores > 0 {
        parts.push(format!("{} cores", profile.cpu_cores));
    }
    if profile.total_ram_mb > 0 {
        parts.push(format!("{} GB RAM", profile.total_ram_mb / 1024));
    }
    if !profile.gpu_summary.is_empty() {
        parts.push(profile.gpu_summary.clone());
    }
    parts.join(" · ")
}

struct GpuInfo {
    summary: String,
    vram_mb: Option<u64>,
    has_accel: bool,
}

fn no_gpu() -> GpuInfo {
    GpuInfo {
        summary: String::new(),
        vram_mb: None,
        has_accel: false,
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn detect_gpu(total_ram_mb: u64) -> GpuInfo {
    let unified = (total_ram_mb as f64 * APPLE_UNIFIED_MEMORY_RATIO).round() as u64;
    GpuInfo {
        summary: format!("Apple Silicon GPU ({} GB unified)", unified / 1024),
        vram_mb: Some(unified),
        has_accel: true,
    }
}

#[cfg(all(target_os = "macos", not(target_arch = "aarch64")))]
fn detect_gpu(_total_ram_mb: u64) -> GpuInfo {
    no_gpu()
}

#[cfg(target_os = "windows")]
fn detect_gpu(_total_ram_mb: u64) -> GpuInfo {
    gpu_from_adapters(&win_reg::read_gpu_adapters())
}

/// Picks the best physical display adapter out of the registry enumeration.
///
/// Only `DriverDesc` (adapter name) and `HardwareInformation.qwMemorySize` (64-bit QWORD VRAM) are
/// consulted. The legacy `HardwareInformation.AdapterRAM` value is a 32-bit DWORD capped at 4 GB,
/// so it is deliberately ignored in favour of the QWORD.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn gpu_from_adapters(adapters: &[(String, Option<u64>)]) -> GpuInfo {
    // Placeholder adapters ("Microsoft Basic Display Adapter" / "Microsoft Remote Display") carry no
    // acceleration, so they must not claim GPU capability.
    let mut real: Vec<&(String, Option<u64>)> = adapters
        .iter()
        .filter(|(desc, _)| !desc.trim().is_empty() && !is_virtual_adapter(desc))
        .collect();
    real.sort_by(|a, b| a.0.cmp(&b.0));
    let Some(best) = real.iter().max_by_key(|(_, vram)| vram.unwrap_or(0)) else {
        return no_gpu();
    };

    GpuInfo {
        summary: describe_gpu(&best.0, best.1),
        vram_mb: best.1.map(|bytes| bytes / (1024 * 1024)),
        has_accel: true,
    }
}

/// Reads display-adapter metadata directly from the Windows registry via `advapi32`.
///
/// This is a native in-process registry read: no `wmic`, no `reg.exe`, and no console window. Keys
/// that are missing or unreadable are skipped, so the probe degrades to "no GPU acceleration"
/// instead of failing.
#[cfg(target_os = "windows")]
mod win_reg {
    use std::ffi::c_void;

    type Hkey = isize;
    const HKEY_LOCAL_MACHINE: Hkey = 0x8000_0002u32 as isize;
    const KEY_READ: u32 = 0x0002_0019;
    const REG_SZ: u32 = 1;
    const REG_QWORD: u32 = 11;
    const DISPLAY_CLASS_KEY: &str =
        r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";

    #[link(name = "advapi32")]
    extern "system" {
        fn RegOpenKeyExW(
            hkey: Hkey,
            sub_key: *const u16,
            options: u32,
            sam: u32,
            result: *mut Hkey,
        ) -> i32;
        fn RegEnumKeyExW(
            hkey: Hkey,
            index: u32,
            name: *mut u16,
            name_len: *mut u32,
            reserved: *mut u32,
            class: *mut u16,
            class_len: *mut u32,
            last_write: *mut c_void,
        ) -> i32;
        fn RegQueryValueExW(
            hkey: Hkey,
            value_name: *const u16,
            reserved: *mut u32,
            value_type: *mut u32,
            data: *mut u8,
            data_len: *mut u32,
        ) -> i32;
        fn RegCloseKey(hkey: Hkey) -> i32;
    }

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn from_wide(buf: &[u16]) -> String {
        let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end])
    }

    struct Key(Hkey);

    impl Drop for Key {
        fn drop(&mut self) {
            // SAFETY: the handle came from a successful `RegOpenKeyExW` and is closed once.
            unsafe {
                RegCloseKey(self.0);
            }
        }
    }

    fn open(parent: Hkey, path: &str) -> Option<Key> {
        let mut handle: Hkey = 0;
        let status =
            unsafe { RegOpenKeyExW(parent, wide(path).as_ptr(), 0, KEY_READ, &mut handle) };
        (status == 0).then_some(Key(handle))
    }

    fn enum_subkey(key: &Key, index: u32) -> Option<String> {
        let mut name = [0u16; 256];
        let mut len = name.len() as u32;
        let status = unsafe {
            RegEnumKeyExW(
                key.0,
                index,
                name.as_mut_ptr(),
                &mut len,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        (status == 0).then(|| from_wide(&name))
    }

    fn query_string(key: &Key, name: &str) -> Option<String> {
        let mut value_type = 0u32;
        let mut len: u32 = 0;
        let status = unsafe {
            RegQueryValueExW(
                key.0,
                wide(name).as_ptr(),
                std::ptr::null_mut(),
                &mut value_type,
                std::ptr::null_mut(),
                &mut len,
            )
        };
        if status != 0 || value_type != REG_SZ || len < 2 {
            return None;
        }
        let mut buf = vec![0u16; (len as usize / 2) + 1];
        let mut out_len = (buf.len() * 2) as u32;
        let status = unsafe {
            RegQueryValueExW(
                key.0,
                wide(name).as_ptr(),
                std::ptr::null_mut(),
                &mut value_type,
                buf.as_mut_ptr().cast::<u8>(),
                &mut out_len,
            )
        };
        (status == 0).then(|| from_wide(&buf))
    }

    fn query_qword(key: &Key, name: &str) -> Option<u64> {
        let mut value_type = 0u32;
        let mut data = [0u8; 8];
        let mut len = data.len() as u32;
        let status = unsafe {
            RegQueryValueExW(
                key.0,
                wide(name).as_ptr(),
                std::ptr::null_mut(),
                &mut value_type,
                data.as_mut_ptr(),
                &mut len,
            )
        };
        if status != 0 {
            return None;
        }
        match value_type {
            REG_QWORD => Some(u64::from_le_bytes(data)),
            // Some drivers publish the size as a little-endian byte array under the same name.
            _ if len == 8 => Some(u64::from_le_bytes(data)),
            _ => None,
        }
    }

    /// Enumerates `DriverDesc` / `qwMemorySize` for every display-adapter subkey.
    pub(super) fn read_gpu_adapters() -> Vec<(String, Option<u64>)> {
        let Some(class_key) = open(HKEY_LOCAL_MACHINE, DISPLAY_CLASS_KEY) else {
            return Vec::new();
        };
        let mut adapters = Vec::new();
        for index in 0..32u32 {
            let Some(child) = enum_subkey(&class_key, index) else {
                break;
            };
            let Some(key) = open(class_key.0, &child) else {
                continue;
            };
            let Some(desc) = query_string(&key, "DriverDesc") else {
                continue;
            };
            let vram = query_qword(&key, "HardwareInformation.qwMemorySize");
            adapters.push((desc, vram));
        }
        adapters
    }
}

fn is_virtual_adapter(desc: &str) -> bool {
    let lower = desc.to_ascii_lowercase();
    lower.contains("microsoft basic") || lower.contains("remote display") || lower.contains("idd ")
}

fn describe_gpu(name: &str, vram_bytes: Option<u64>) -> String {
    match vram_bytes {
        Some(bytes) if bytes >= 1024 * 1024 * 1024 => {
            format!("{name} ({} GB)", bytes / (1024 * 1024 * 1024))
        }
        Some(bytes) if bytes > 0 => format!("{name} ({} MB)", bytes / (1024 * 1024)),
        _ => name.to_string(),
    }
}

#[cfg(target_os = "linux")]
fn detect_gpu(_total_ram_mb: u64) -> GpuInfo {
    let mut best_mb: Option<u64> = None;
    for card in 0..8 {
        let path = format!("/sys/class/drm/card{card}/device/mem_info_vram_total");
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(bytes) = raw.trim().parse::<u64>() else {
            continue;
        };
        if bytes == 0 {
            continue;
        }
        let mb = bytes / (1024 * 1024);
        best_mb = Some(best_mb.map_or(mb, |prev| prev.max(mb)));
    }

    match best_mb {
        Some(mb) => GpuInfo {
            summary: format!("GPU ({} GB VRAM)", mb / 1024),
            vram_mb: Some(mb),
            has_accel: true,
        },
        None => no_gpu(),
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn detect_gpu(_total_ram_mb: u64) -> GpuInfo {
    no_gpu()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(ram_mb: u64, vram_mb: Option<u64>, accel: bool) -> HardwareProfileDto {
        HardwareProfileDto {
            detected: true,
            tier_label: String::new(),
            cpu_model: "Test CPU".to_string(),
            cpu_cores: 8,
            gpu_summary: String::new(),
            vram_mb,
            has_gpu_accel: accel,
            total_ram_mb: ram_mb,
            recommended_slot: None,
        }
    }

    #[test]
    fn recommendation_matrix_matches_the_design_table() {
        assert_eq!(
            recommend_slot_for_hardware(&profile(8_192, None, false)),
            Some("fast".into())
        );
        assert_eq!(
            recommend_slot_for_hardware(&profile(8_192, Some(16_384), true)),
            Some("fast".into())
        );
        assert_eq!(
            recommend_slot_for_hardware(&profile(16_384, Some(4_096), true)),
            Some("balanced".into())
        );
        let expected_32g_4g_vram = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            "flagship"
        } else {
            "balanced"
        };
        assert_eq!(
            recommend_slot_for_hardware(&profile(32_768, Some(4_096), true)),
            Some(expected_32g_4g_vram.into())
        );
        assert_eq!(
            recommend_slot_for_hardware(&profile(32_768, Some(8_192), true)),
            Some("flagship".into())
        );
        assert_eq!(
            recommend_slot_for_hardware(&profile(64_000, None, false)),
            Some("fast".into())
        );

        let mut absent = profile(0, None, false);
        absent.detected = false;
        assert_eq!(recommend_slot_for_hardware(&absent), None);
    }

    #[test]
    fn undetected_profile_has_no_tier_label_or_slot() {
        let absent = HardwareProfileDto::undetected();
        assert!(!absent.detected);
        assert!(absent.tier_label.is_empty());
        assert!(absent.recommended_slot.is_none());
        assert_eq!(recommend_slot_for_hardware(&absent), None);
    }

    #[test]
    fn windows_qword_vram_beyond_four_gigabytes_is_reported_in_full() {
        // 12 GB as a 64-bit QWORD: the legacy 32-bit `AdapterRAM` field would clamp this to 4 GB.
        let twelve_gb: u64 = 12 * 1024 * 1024 * 1024;
        let adapters = vec![("NVIDIA GeForce RTX 4070".to_string(), Some(twelve_gb))];

        let gpu = gpu_from_adapters(&adapters);
        assert_eq!(gpu.vram_mb, Some(12 * 1024));
        assert!(gpu.has_accel);
        assert!(gpu.summary.contains("RTX 4070"));
        assert!(gpu.summary.contains("12 GB"));
    }

    #[test]
    fn windows_vram_picks_the_largest_adapter_and_ignores_placeholders() {
        let adapters = vec![
            ("Microsoft Basic Display Adapter".to_string(), None),
            (
                "Intel(R) UHD Graphics 770".to_string(),
                Some(8 * 1024 * 1024 * 1024),
            ),
            (
                "Microsoft Remote Display Adapter".to_string(),
                Some(16 * 1024 * 1024 * 1024),
            ),
            (
                "AMD Radeon RX 7800 XT".to_string(),
                Some(16 * 1024 * 1024 * 1024),
            ),
        ];

        let gpu = gpu_from_adapters(&adapters);
        assert!(gpu.has_accel);
        assert_eq!(gpu.vram_mb, Some(16 * 1024));
        assert!(gpu.summary.contains("AMD Radeon"));
        assert!(!gpu.summary.contains("Microsoft"));

        // Only placeholder adapters: report no acceleration so the matrix lands on `fast`.
        let virtual_only = vec![
            ("Microsoft Basic Display Adapter".to_string(), None),
            ("Microsoft Remote Display Adapter".to_string(), None),
        ];
        let gpu = gpu_from_adapters(&virtual_only);
        assert!(!gpu.has_accel);
        assert!(gpu.vram_mb.is_none());
        assert!(!gpu_from_adapters(&[]).has_accel);
    }

    #[test]
    fn adapter_without_vram_still_counts_as_accelerated() {
        let gpu = gpu_from_adapters(&[("Apple M2 Pro".to_string(), None)]);
        assert!(gpu.has_accel);
        assert_eq!(gpu.vram_mb, None);
        assert_eq!(gpu.summary, "Apple M2 Pro");
    }

    #[test]
    fn available_space_matches_subdirectories_case_insensitively() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("Models");
        std::fs::create_dir_all(&dir).unwrap();

        let direct = available_space_for(&dir);
        assert!(direct > 0, "an existing dir must resolve to a real volume");

        // Lower-cased, NON-canonical custom dir string (exactly what a user types into the
        // storage modal): canonicalize fails, so the raw fallback path must still match the
        // volume through the normalized prefix, not the case-sensitive starts_with fallback.
        let lower_root = tmp.path().to_string_lossy().to_lowercase();
        let lower_dir = std::path::PathBuf::from(format!(
            "{}\\models\\nested",
            lower_root.trim_end_matches(['\\', '/'])
        ));
        let via_lower = available_space_for(&lower_dir);
        assert!(
            via_lower > 0,
            "lowercase subdir must resolve to the same volume (got 0 for {})",
            lower_dir.display()
        );
        // Free space drifts while other processes write; a same-volume match is "close enough".
        assert!(
            direct.abs_diff(via_lower) < 1024 * 1024 * 1024,
            "same volume => free space within 1 GB ({direct} vs {via_lower})"
        );

        // Directory-boundary check: a sibling sharing the prefix resolves to the same volume
        // (never 0 / a different mount); the real guard is with_trailing_separator.
        let sibling = tmp.path().join("Models-backup");
        std::fs::create_dir_all(&sibling).unwrap();
        let sibling_space = available_space_for(&sibling);
        assert!(sibling_space > 0);
        assert!(sibling_space.abs_diff(direct) < 1024 * 1024 * 1024);
        assert_eq!(with_trailing_separator(r"c:\models"), r"c:\models\");
        assert_eq!(with_trailing_separator(r"c:\"), r"c:\");
        assert_eq!(with_trailing_separator("/"), "/");
    }

    #[test]
    fn detect_hardware_profile_reports_ram_and_slot_when_probing_works() {
        let detected = detect_hardware_profile();
        if !detected.detected {
            // Sandboxes without sysinfo access still must not panic.
            assert!(detected.recommended_slot.is_none());
            return;
        }
        assert!(detected.total_ram_mb > 0);
        assert!(detected.cpu_cores > 0);
        assert!(!detected.tier_label.is_empty());
        assert!(detected.recommended_slot.is_some());
    }
}
