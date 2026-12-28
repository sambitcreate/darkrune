//! Power preferences Rune does not hand to app code.

use rune::WakeKey;

// `poll_app` runs on every frame, and plain `wake_after` timers pile up when asked for again: each
// frame drawn while one is pending would add another wake later. Keyed ones replace each other.
pub const WAKE_DOCK_ICON: WakeKey = WakeKey::new(1);
pub const WAKE_HOVER_INTENT: WakeKey = WakeKey::new(2);
pub const WAKE_TOAST: WakeKey = WakeKey::new(3);
pub const WAKE_SLIDESHOW: WakeKey = WakeKey::new(4);
pub const WAKE_JIGGLE: WakeKey = WakeKey::new(5);

/// Whether the system asks apps to save energy (macOS Low Power Mode).
///
/// Rune already slows ambient motion then; the light rig also skips its half-second fades, each
/// frame of which relights the whole window.
#[cfg(target_os = "macos")]
pub fn low_power_mode() -> bool {
    objc2_foundation::NSProcessInfo::processInfo().isLowPowerModeEnabled()
}

#[cfg(not(target_os = "macos"))]
pub fn low_power_mode() -> bool {
    false
}
