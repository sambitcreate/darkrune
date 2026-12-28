//! Capture One-style full-screen Slideshow: cycles the currently filtered photos with a
//! configurable interval and crossfade. `Space` pauses/resumes, `←`/`→` step, `Esc` exits.
//!
//! Timing runs on the window's own `wake_after` timer: one wake per slide, and none while paused.

use std::time::{Duration, Instant};

use rune::{Curve, Easing, El, Key, KeyEvent, Transition, Tx, col, row, text};
use rune_kit::Kit;

use crate::state::AppState;
use crate::tokens::{space, ty};

/// Allowed slide interval range in seconds.
pub const MIN_INTERVAL_SECS: f32 = 1.0;
pub const MAX_INTERVAL_SECS: f32 = 60.0;
pub const DEFAULT_INTERVAL_SECS: f32 = 4.0;
/// Crossfade duration in seconds.
pub const FADE_SECS: f32 = 0.6;

/// Slideshow runtime state (one field on `AppState`).
pub struct SlideshowState {
    pub active: bool,
    pub paused: bool,
    pub interval_secs: f32,
    /// Monotonic counter keyed into the slide element so each slide fades in.
    pub slide_counter: u64,
    pub last_advance: Option<Instant>,
    /// Inspector / filmstrip visibility restored on exit.
    restore: Option<(bool, bool, bool)>,
}

impl Default for SlideshowState {
    fn default() -> Self {
        Self {
            active: false,
            paused: false,
            interval_secs: DEFAULT_INTERVAL_SECS,
            slide_counter: 0,
            last_advance: None,
            restore: None,
        }
    }
}

/// Clamps an untrusted interval into the supported range (non-finite → default).
pub fn sanitize_interval(secs: f32) -> f32 {
    if secs.is_finite() {
        secs.clamp(MIN_INTERVAL_SECS, MAX_INTERVAL_SECS)
    } else {
        DEFAULT_INTERVAL_SECS
    }
}

/// Parses `--slideshow` / `--slideshow-interval=<secs>` from GUI launch args.
pub fn parse_launch_args(args: &[String]) -> Option<f32> {
    if !args.iter().any(|a| a == "--slideshow") {
        return None;
    }
    let interval = args
        .iter()
        .find_map(|a| a.strip_prefix("--slideshow-interval="))
        .and_then(|v| v.parse::<f32>().ok())
        .unwrap_or(DEFAULT_INTERVAL_SECS);
    Some(sanitize_interval(interval))
}

impl AppState {
    /// Number of photos the slideshow cycles (current filter).
    pub fn slideshow_len(&self) -> usize {
        self.catalog.filtered_indices().len()
    }

    /// Enters slideshow mode (no-op without photos).
    pub fn start_slideshow(&mut self, interval_secs: f32) -> bool {
        if self.slideshow_len() == 0 {
            self.status_message = Some("Slideshow: no photos match the current filter".into());
            return false;
        }
        let ss = &mut self.slideshow;
        if !ss.active {
            ss.restore = Some((
                self.show_inspector,
                self.show_filmstrip,
                self.show_grid_browser,
            ));
        }
        ss.active = true;
        ss.paused = false;
        ss.interval_secs = sanitize_interval(interval_secs);
        ss.slide_counter = ss.slide_counter.wrapping_add(1);
        ss.last_advance = Some(Instant::now());
        self.show_grid_browser = false;
        self.show_inspector = false;
        self.show_filmstrip = false;
        true
    }

    pub fn stop_slideshow(&mut self) {
        let ss = &mut self.slideshow;
        if !ss.active {
            return;
        }
        ss.active = false;
        ss.paused = false;
        if let Some((inspector, filmstrip, grid)) = ss.restore.take() {
            self.show_inspector = inspector;
            self.show_filmstrip = filmstrip;
            self.show_grid_browser = grid;
        }
    }

    /// Returns whether the slideshow is running afterwards (`false` with no visible photos).
    pub fn start_slideshow_tx(&mut self, interval_secs: f32, tx: &mut Tx) -> bool {
        let started = self.start_slideshow(interval_secs);
        if started {
            tx.set_full_screen(true);
        }
        self.sync_window_state(tx);
        started
    }

    pub fn stop_slideshow_tx(&mut self, tx: &mut Tx) {
        if self.slideshow.active {
            self.stop_slideshow();
            tx.set_full_screen(false);
        }
        self.sync_window_state(tx);
    }

    /// Steps to the next (`forward`) or previous filtered photo, wrapping around.
    pub fn slideshow_step_tx(&mut self, forward: bool, tx: &mut Tx) {
        let visible = self.catalog.filtered_indices();
        if visible.is_empty() {
            self.stop_slideshow_tx(tx);
            return;
        }
        let pos = self
            .catalog
            .active_index
            .and_then(|a| visible.iter().position(|&i| i == a));
        let next = match (pos, forward) {
            (None, _) => visible[0],
            (Some(p), true) => visible[(p + 1) % visible.len()],
            (Some(p), false) => visible[(p + visible.len() - 1) % visible.len()],
        };
        self.switch_catalog_index_tx(next, tx);
        self.slideshow.slide_counter = self.slideshow.slide_counter.wrapping_add(1);
        self.slideshow.last_advance = Some(Instant::now());
        tx.animated();
        self.sync_window_state(tx);
    }

    /// Time until the current slide is due, or `None` when nothing is playing.
    fn slideshow_due_in(&self) -> Option<Duration> {
        let ss = &self.slideshow;
        (ss.active && !ss.paused).then(|| {
            let shown = ss.last_advance.map_or(Duration::MAX, |t| t.elapsed());
            Duration::from_secs_f32(ss.interval_secs).saturating_sub(shown)
        })
    }

    /// Advances a due slide and arms the wake for the next one. Returns whether the slide changed.
    pub fn poll_slideshow_tx(&mut self, tx: &mut Tx) -> bool {
        let due = self.slideshow_due_in() == Some(Duration::ZERO);
        if due {
            self.slideshow_step_tx(true, tx);
        }
        if let Some(wait) = self.slideshow_due_in() {
            tx.wake_after_key(crate::power::WAKE_SLIDESHOW, wait);
        }
        due
    }
}

/// Slideshow key handling; returns `true` when the key was consumed.
pub fn handle_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if !s.slideshow.active {
        return false;
    }
    match &ev.key {
        Key::Escape => s.stop_slideshow_tx(tx),
        Key::Text(t) if t == " " => {
            s.slideshow.paused = !s.slideshow.paused;
            s.slideshow.last_advance = Some(Instant::now());
            s.sync_window_state(tx);
        }
        Key::Right | Key::Down => s.slideshow_step_tx(true, tx),
        Key::Left | Key::Up => s.slideshow_step_tx(false, tx),
        // Swallow everything else so editing shortcuts can't fire mid-show.
        _ => {}
    }
    true
}

/// Full-window slideshow stage: the (already built) photo viewport inside a keyed fade
/// wrapper plus a minimal HUD.
pub fn slideshow_view(s: &AppState, k: &Kit, viewport: El) -> El {
    let ss = &s.slideshow;
    let visible = s.catalog.filtered_indices();
    let pos = s
        .catalog
        .active_index
        .and_then(|a| visible.iter().position(|&i| i == a))
        .map_or(0, |p| p + 1);
    let name = s.active_display_name().to_owned();
    let hud = row()
        .key("slideshow-hud")
        .w_full()
        .justify_between()
        .items_center()
        .gap(space::MD)
        .px(space::HUD_X)
        .py(space::MD)
        .child(
            text(format!("{name}  ·  {pos}/{}", visible.len()))
                .font(ty::caption(k))
                .color(k.c.text_muted)
                .shrink()
                .truncate_fade(),
        )
        .child(
            text(format!(
                "{}  ·  {:.0}s  ·  Space pause · ←/→ step · Esc exit",
                if ss.paused { "Paused" } else { "Playing" },
                ss.interval_secs
            ))
            .font(ty::caption(k))
            .color(k.c.text_faint),
        );
    let slide = col()
        .key(format!("slideshow-slide-{}", ss.slide_counter))
        .grow(1.0)
        .w_full()
        .min_h(0.0)
        .transition(Transition::opacity())
        .transition_motion(
            Curve::tween(FADE_SECS, Easing::EASE_OUT),
            Curve::tween(FADE_SECS * 0.5, Easing::EASE_IN),
        )
        .child(viewport);
    col()
        .key("slideshow-root")
        .role("region")
        .label("Slideshow")
        .grow(1.0)
        .w_full()
        .h_full()
        .min_h(0.0)
        .fill(k.c.black)
        .child(slide)
        .child(hud)
}

#[cfg(test)]
mod tests {
    use super::*;
    use darkrune_core::SessionEntry;

    #[test]
    fn launch_args_and_interval_sanitizing() {
        assert_eq!(parse_launch_args(&["x.jpg".into()]), None);
        assert_eq!(
            parse_launch_args(&["--slideshow".into()]),
            Some(DEFAULT_INTERVAL_SECS)
        );
        assert_eq!(
            parse_launch_args(&["--slideshow".into(), "--slideshow-interval=0.1".into()]),
            Some(MIN_INTERVAL_SECS)
        );
        assert_eq!(sanitize_interval(f32::NAN), DEFAULT_INTERVAL_SECS);
        assert_eq!(sanitize_interval(500.0), MAX_INTERVAL_SECS);
    }

    #[test]
    fn start_stop_restores_chrome_and_requires_photos() {
        let mut s = AppState::default();
        s.catalog.entries.clear();
        assert!(!s.start_slideshow(3.0));
        s.catalog.entries = (0..3)
            .map(|i| SessionEntry::new(format!("/tmp/none-{i}.jpg").into(), Default::default()))
            .collect();
        s.show_inspector = true;
        s.show_filmstrip = true;
        assert!(s.start_slideshow(3.0));
        assert!(s.slideshow.active && !s.show_inspector && !s.show_filmstrip);
        s.stop_slideshow();
        assert!(!s.slideshow.active && s.show_inspector && s.show_filmstrip);
        assert_eq!(s.slideshow_due_in(), None);
    }

    #[test]
    fn slideshow_wakes_once_per_slide_and_never_while_paused() {
        let mut s = AppState::default();
        s.catalog.entries = (0..3)
            .map(|i| SessionEntry::new(format!("/tmp/none-{i}.jpg").into(), Default::default()))
            .collect();
        assert_eq!(s.slideshow_due_in(), None, "not started");
        assert!(s.start_slideshow(3.0));
        let wait = s.slideshow_due_in().expect("playing");
        assert!(wait > Duration::from_secs(2) && wait <= Duration::from_secs(3));
        s.slideshow.last_advance = Instant::now().checked_sub(Duration::from_secs(4));
        assert_eq!(s.slideshow_due_in(), Some(Duration::ZERO), "overdue");
        s.slideshow.paused = true;
        assert_eq!(
            s.slideshow_due_in(),
            None,
            "paused slideshows ask for nothing"
        );
    }
}
