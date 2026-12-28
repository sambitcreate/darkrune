//! Opt-in frame counters for power tests (`scripts/measure_idle_power.py`).
//!
//! With `DARKRUNE_FRAME_STATS=1` the compositor writes one line to stderr per drawn frame with
//! running totals of the GPU work it recorded. Nothing is written, and no clock is read, otherwise.

use std::sync::OnceLock;

/// Running totals of the passes [`crate::compositor::DarkroomCompositor`] recorded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameStats {
    /// Frames the compositor drew.
    pub frames: u64,
    /// Frames that ran the chrome, text and `rune-light` passes.
    pub lit: u64,
    /// Frames that ran the develop shader for the on-screen photograph.
    pub photo: u64,
    /// Frames that ran the develop shader for the half-resolution light emission.
    pub emission: u64,
}

fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("DARKRUNE_FRAME_STATS").is_some_and(|v| v == "1"))
}

impl FrameStats {
    pub fn log(&self) {
        if enabled() {
            eprintln!(
                "darkrune-frame frames={} lit={} photo={} emission={}",
                self.frames, self.lit, self.photo, self.emission
            );
        }
    }
}
