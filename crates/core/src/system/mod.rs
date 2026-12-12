//! Lightweight, dependency-free hardware probing used to recommend GGML model tiers.
//!
//! Only CPU/RAM come from `sysinfo`; GPU information is read from the OS natively (Windows
//! registry `qwMemorySize`, macOS unified memory on Apple silicon, Linux DRM sysfs). No CUDA or
//! Vulkan SDK is linked, and the deprecated `wmic` CLI is never invoked.

mod hardware;

pub use hardware::{
    available_space_for, detect_hardware_profile, recommend_slot_for_hardware, HardwareProfileDto,
};
