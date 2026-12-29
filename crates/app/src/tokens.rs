//! Centralized Anomaly OpenCode & Studio dual Light/Dark design tokens for Darkrune.
//!
//! All UI modules (`main.rs`, `toolbar.rs`, `widgets.rs`, `filmstrip.rs`,
//! `color_wheel_tex.rs`, `settings_view.rs`, `ui/*`) pull surfaces, hairlines, radii,
//! typography, spacing, and semantic scope/diagnostic colors exclusively from this module.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

use rune::color::srgb_decode;
use rune::{Color, Spring, TextStyle};
use rune_kit::Kit;

use crate::ui::appearance::UiAppearanceConfig;
pub use crate::ui::theme::{StudioTheme, studio_theme};

/// Standardized modal dialog footprints clamped to the active window (`opencode-rune` parity).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DialogSize {
    /// 480 × 368 — confirmations, about sheets, and compact forms.
    #[default]
    Normal,
    /// 680 × 600 — command palette, pickers, and searchable lists.
    Large,
}

impl DialogSize {
    /// Nominal width clamped to `win_w - 32.0`.
    #[inline]
    pub fn width(self, win_w: f32) -> f32 {
        let nominal = match self {
            Self::Normal => 480.0,
            Self::Large => 680.0,
        };
        (win_w - 32.0).min(nominal).max(0.0)
    }

    /// Nominal height clamped cleanly inside the window.
    #[inline]
    pub fn height(self, win_h: f32) -> f32 {
        match self {
            Self::Normal => (win_h - 32.0).min(368.0),
            Self::Large => (win_h - 96.0).min(600.0),
        }
        .max(0.0)
    }

    /// Top inset keeping a top-anchored modal vertically balanced inside the window.
    #[inline]
    pub fn top(self, win_h: f32) -> f32 {
        ((win_h - self.height(win_h)) * 0.5).max(16.0)
    }
}

/// Centralized motion constants (`Studio Airy` panel collapse & popover open cadence).
pub mod motion {
    use super::Spring;

    /// Smooth critically damped spring for inspector/filmstrip rail collapse and toast transitions.
    pub const PANEL_SPRING: Spring = Spring::new(0.24, 0.0);
    /// Standard popover entrance duration in seconds (`120 ms`).
    pub const POPOVER_OPEN_SECS: f32 = 0.12;
}

pub use motion::{PANEL_SPRING, POPOVER_OPEN_SECS};

thread_local! {
    /// Active `StudioTheme` for the current render frame (persists after `view()` returns so
    /// lazy `.virtual_rows(...)` closures in `browser.rs` / `list_view.rs` see the live theme).
    static ACTIVE_THEME: Cell<Option<&'static StudioTheme>> = const { Cell::new(None) };
}

static LAST_RESOLVED_DARK: AtomicBool = AtomicBool::new(true);

/// Updates the active frame `StudioTheme` (and `last_resolved_dark()`).
/// Persists across lazy virtual-row callbacks invoked after `view()` returns.
#[inline]
pub fn set_active_theme(theme: &'static StudioTheme) {
    ACTIVE_THEME.set(Some(theme));
    LAST_RESOLVED_DARK.store(theme.dark, Ordering::Relaxed);
}

/// Returns the active thread-local `&'static StudioTheme` (falling back to the default
/// dark `StudioTheme` outside `view()` so unit tests remain deterministic).
#[inline]
pub fn active_theme() -> &'static StudioTheme {
    ACTIVE_THEME
        .get()
        .unwrap_or_else(|| studio_theme(UiAppearanceConfig::default(), true))
}

/// Returns the most recently resolved Light/Dark boolean across frames (`true` = Dark).
/// Safe to read from lazy `.virtual_rows(...)` closures and region cache keys.
#[inline]
pub fn last_resolved_dark() -> bool {
    ACTIVE_THEME
        .get()
        .map_or_else(|| LAST_RESOLVED_DARK.load(Ordering::Relaxed), |t| t.dark)
}

/// Converts sRGB `(r, g, b)` components (`0.0..=1.0`) to a linear `rune::Color`.
#[inline]
pub fn srgb(r: f32, g: f32, b: f32) -> Color {
    Color {
        r: srgb_decode(r),
        g: srgb_decode(g),
        b: srgb_decode(b),
        a: 1.0,
    }
}

/// Spacing & padding scale (points) — locked `Studio Airy` rhythm.
pub mod space {
    pub const MICRO: f32 = 1.0;
    pub const XXS: f32 = 2.0;
    pub const TINY: f32 = 3.0;
    pub const XS: f32 = 4.0;
    pub const TIGHT: f32 = 5.0;
    pub const SM: f32 = 6.0;
    pub const CONTROL: f32 = 7.0;
    pub const MD: f32 = 8.0;
    pub const LG: f32 = 10.0;
    pub const XL: f32 = 12.0;
    pub const XXL: f32 = 14.0;
    pub const HUD_Y: f32 = 16.0;
    pub const HUD_X: f32 = 18.0;
    pub const HUD_BELOW_SPLIT: f32 = 48.0;
    pub const MODAL_PAD: f32 = 20.0;

    // Studio Airy semantic layout rhythm (DESIGN.md §4)
    /// Outer bento gutter around inspector cards (`2*12 + 2*16 = 56pt` → exact `332pt` `CARD_INNER_W`).
    #[allow(dead_code)]
    pub const PANEL_PAD: f32 = 12.0;
    pub const CARD_PAD: f32 = 16.0;
    #[allow(dead_code)]
    pub const SETTINGS_CARD_PAD: f32 = 18.0;
    pub const CARD_GAP: f32 = 12.0;
    #[allow(dead_code)]
    pub const SETTINGS_CARD_GAP: f32 = 14.0;
    pub const CARD_HEADER_GAP: f32 = 12.0;
    pub const ROW_GAP: f32 = 8.0;
    pub const GROUP_GAP: f32 = 14.0;
    pub const PILL_GAP: f32 = 6.0;
}

/// Layout, widget, icon, and viewport dimensions (points) — locked `Studio Airy` metrics.
pub mod size {
    pub const WINDOW_DEFAULT: (f32, f32) = (1360.0, 860.0);
    pub const WINDOW_MIN: (f32, f32) = (1024.0, 680.0);

    pub const TITLEBAR_H: f32 = 50.0;
    pub const STATUS_BAR_H: f32 = 30.0;
    pub const INSPECTOR_W: f32 = 388.0;
    pub const INSPECTOR_MIN_W: f32 = 320.0;
    pub const INSPECTOR_MAX_W: f32 = 540.0;
    pub const CARD_INNER_W: f32 = 332.0;

    pub const HISTOGRAM_H: f32 = 72.0;
    pub const PROBE_FOOTER_H: f32 = 20.0;
    pub const LEVELS_STRIP_H: f32 = 42.0;
    pub const CURVE_H: f32 = 152.0;

    pub const FILMSTRIP_H: f32 = 160.0;
    pub const FILMSTRIP_MIN_H: f32 = 116.0;
    pub const FILMSTRIP_MAX_H: f32 = 240.0;
    pub const RESIZE_HANDLE_HIT: f32 = 8.0;
    pub const FILMSTRIP_HEADER_H: f32 = 36.0;
    pub const THUMB_CARD_W: f32 = 150.0;
    pub const THUMB_PREVIEW_W: f32 = 140.0;
    pub const THUMB_EMPTY_H: f32 = 92.0;
    pub const FLAG_BADGE: f32 = 16.0;

    pub const MASTER_WHEEL_DIAMETER: f32 = 152.0;
    pub const WHEEL_PUCK: f32 = 11.0;
    pub const WHEEL_CROSSHAIR_ARM: f32 = 5.0;

    pub const SWATCH_RING: f32 = 28.0;
    pub const SWATCH_DOT: f32 = 15.0;
    pub const MODIFIED_DOT: f32 = 4.5;
    pub const CHANNEL_DOT: f32 = 6.0;
    pub const BAND_DOT: f32 = 8.0;
    pub const PROBE_SWATCH: f32 = 8.0;
    pub const TARGET_SWATCH: f32 = 14.0;
    pub const COLOR_TAG_DOT: f32 = 8.0;
    pub const COLOR_TAG_BTN: f32 = 16.0;
    pub const VARIANT_STRIP_H: f32 = 34.0;
    pub const PIN_MARKER: f32 = 18.0;
    pub const GRID_CARD_W: f32 = 216.0;
    pub const GRID_PREVIEW_H: f32 = 132.0;
    pub const EXPORT_CONTENT_MAX_W: f32 = 720.0;

    pub const PILL_COMPACT_H: f32 = 26.0;
    pub const PILL_H: f32 = 28.0;
    pub const ASPECT_PILL_H: f32 = 28.0;
    pub const ACTION_PILL_H: f32 = 30.0;
    pub const CAPSULE_SLIDER_H: f32 = 32.0;
    pub const MINI_CAPSULE_SLIDER_H: f32 = 24.0;
    pub const CAPSULE_ZERO_TICK_W: f32 = 1.0;
    pub const CAPSULE_EDGE_W: f32 = 1.0;
    pub const MINI_AUTO_BTN: f32 = 22.0;

    pub const INFO_BADGE_SIZE: f32 = 15.0;
    pub const INFO_POPOVER_W: f32 = 288.0;
    pub const OVERLAYS_POPOVER_W: f32 = 268.0;

    pub const CURVE_PT: f32 = 8.0;
    pub const CURVE_PT_DRAG: f32 = 10.0;
    pub const CURVE_PROBE_DOT: f32 = 6.0;

    pub const ICON_XS: f32 = 10.0;
    pub const ICON_SM: f32 = 11.0;
    pub const ICON_MD: f32 = 13.0;
    pub const ICON_LG: f32 = 15.0;

    pub const DIVIDER_TOOLBAR_H: f32 = 16.0;
    pub const DIVIDER_STATUS_H: f32 = 12.0;

    pub const EXPORT_SIDEBAR_W: f32 = 224.0;
    pub const SETTINGS_SIDEBAR_W: f32 = 246.0;
    pub const SETTINGS_CONTENT_MAX_W: f32 = 700.0;
    pub const STATUS_DOT: f32 = 7.0;

    pub const HUD_BLUR: f32 = 12.0;
    pub const HUD_BLUR_STRONG: f32 = 14.0;
    pub const SCROLL_FADE: f32 = 14.0;

    /// Phase 5 Capture One Proof Margin outer mat padding (points; adds to shader's ~14pt pad).
    pub const PROOF_MARGIN_STUDIO: f32 = 34.0;
    pub const PROOF_MARGIN_EXHIBITION: f32 = 70.0;
}

/// Border widths, focus rings, and vector stroke weights (points).
pub mod border {
    pub const NONE: f32 = 0.0;
    pub const HAIRLINE: f32 = 0.5;
    pub const THIN: f32 = 0.75;
    pub const REGULAR: f32 = 1.0;
    pub const CURVE_GHOST: f32 = 1.25;
    pub const ACTIVE: f32 = 1.5;
    pub const CURVE_ACTIVE: f32 = 1.75;
    pub const DROP_TARGET: f32 = 2.0;

    pub const FOCUS_RING: f32 = 2.0;
    pub const FOCUS_OFFSET: f32 = 2.0;

    pub const PUCK_SHADOW_Y: f32 = 1.0;
    pub const PUCK_SHADOW_BLUR: f32 = 3.0;
}

/// Radius helpers augmenting `k.radius.*`.
pub mod radius {
    pub const PROBE_SWATCH: f32 = 2.0;

    #[inline]
    pub const fn circle(diameter: f32) -> f32 {
        diameter * 0.5
    }

    /// Apple HIG continuous app-icon squircle corner radius (`22.37%` of tile side).
    #[inline]
    pub const fn squircle(size: f32) -> f32 {
        size * 0.2237
    }
}

/// Named Studio typography tokens built on bundled `InterVariable.ttf` (automatic optical sizing
/// `opsz`, size-specific negative/positive optical tracking, `'cv05' 1`, `'case' 1`, and tabular
/// sans numerals `'tnum' 1` for zero-jitter 120 Hz scrubbing) plus `IBM Plex Mono` strictly for
/// code, CLI, and JSON blocks (`code_block`, `code_inline`).
pub mod ty {
    use super::*;

    /// Disambiguated lowercase `l` (`cv05`) + optically centered punctuation (`case`).
    const FEAT_UI: &str = "'cv05' 1, 'case' 1";
    /// Clean prose UI copy (`cv05`).
    const FEAT_PROSE: &str = "'cv05' 1";
    /// Tabular proportional Inter numerals for sliders, scopes, counters, badges, and keycaps.
    const FEAT_TNUM: &str = "'tnum' 1, 'cv05' 1, 'case' 1";

    #[inline]
    const fn sans(
        size: f32,
        weight: f32,
        line_height: f32,
        tracking: f32,
        features: &'static str,
    ) -> TextStyle {
        TextStyle::new(size, weight)
            .lh(line_height)
            .tracking(tracking)
            .features(features)
    }

    #[allow(dead_code)]
    #[inline]
    const fn mono_code(size: f32, weight: f32, line_height: f32) -> TextStyle {
        TextStyle::new(size, weight)
            .mono()
            .lh(line_height)
            .features("'tnum' 1")
    }

    /// Settings page hero title (`Appearance & UI`, `Workflow & Capture`, etc.).
    #[allow(dead_code)]
    #[inline]
    pub fn page_title(_k: &Kit) -> TextStyle {
        sans(20.0, 620.0, 26.0, -0.38, FEAT_UI)
    }

    /// Modal / popover / Look DNA hero title.
    #[inline]
    pub fn dialog_title(_k: &Kit) -> TextStyle {
        sans(15.0, 600.0, 21.0, -0.22, FEAT_UI)
    }

    /// Titlebar brand mark & popover header title.
    #[inline]
    pub fn brand_title(_k: &Kit) -> TextStyle {
        sans(13.5, 600.0, 18.5, -0.16, FEAT_UI)
    }

    /// Refined Title-Case SemiBold card & section header (paired with primary `theme.ink`).
    #[inline]
    pub fn section_header(_k: &Kit) -> TextStyle {
        sans(13.0, 600.0, 18.0, -0.14, FEAT_UI)
    }

    /// Settings page subtitle & modal body copy.
    #[inline]
    pub fn dialog_body(_k: &Kit) -> TextStyle {
        sans(13.0, 420.0, 19.5, -0.06, FEAT_PROSE)
    }

    /// Active control labels, setting row titles, primary buttons, and selected tabs.
    #[inline]
    pub fn control_label_medium(_k: &Kit) -> TextStyle {
        sans(12.5, 550.0, 17.5, -0.08, FEAT_UI)
    }

    /// Rest control labels, list/layer rows, and text inputs.
    #[inline]
    pub fn control_label(_k: &Kit) -> TextStyle {
        sans(12.5, 450.0, 17.5, -0.06, FEAT_UI)
    }

    /// Compact button & active compact segmented control label.
    #[inline]
    pub fn button_compact(_k: &Kit) -> TextStyle {
        sans(12.0, 540.0, 16.0, -0.05, FEAT_UI)
    }

    /// Rest / inactive compact segmented control & chip label.
    #[inline]
    pub fn button_compact_rest(_k: &Kit) -> TextStyle {
        sans(12.0, 460.0, 16.0, -0.04, FEAT_UI)
    }

    /// Quiet Title-Case secondary group label (`Studio`, `Agents & System`, `Mask Tools`).
    #[allow(dead_code)]
    #[inline]
    pub fn group_label(_k: &Kit) -> TextStyle {
        sans(11.5, 560.0, 16.0, -0.02, FEAT_PROSE)
    }

    /// Helper descriptions, look mood subtitles, and secondary metadata.
    #[inline]
    pub fn caption(_k: &Kit) -> TextStyle {
        sans(11.5, 430.0, 16.5, 0.0, FEAT_PROSE)
    }

    /// Compact semantic status/count badge & physical keycap label (tabular Inter).
    #[inline]
    pub fn badge_label(_k: &Kit) -> TextStyle {
        sans(10.5, 550.0, 14.5, 0.02, FEAT_TNUM)
    }

    /// Vertical icon rail tile label (positive tracking for crisp 10pt legibility).
    #[inline]
    pub fn rail_label(_k: &Kit) -> TextStyle {
        sans(10.0, 520.0, 13.0, 0.04, FEAT_PROSE)
    }

    /// Tabular Inter readout for scopes, clipping percentages, and micro telemetry.
    #[inline]
    pub fn mono_probe(_k: &Kit) -> TextStyle {
        sans(10.5, 520.0, 14.5, 0.02, FEAT_TNUM)
    }

    /// Tabular Inter readout for compact pills, counts, and badge metrics.
    #[inline]
    pub fn mono_micro(_k: &Kit) -> TextStyle {
        sans(10.5, 520.0, 14.5, 0.02, FEAT_TNUM)
    }

    /// Tabular Inter readout for Paddle/ThinRing sliders, filmstrip, and compact stats.
    #[inline]
    pub fn mono_compact(_k: &Kit) -> TextStyle {
        sans(11.5, 500.0, 16.0, -0.02, FEAT_TNUM)
    }

    /// Tabular Inter readout for primary Capsule sliders (`+0.35 EV`, `5500 K`, `100%`).
    #[inline]
    pub fn mono_value(_k: &Kit) -> TextStyle {
        sans(12.0, 500.0, 16.5, -0.04, FEAT_TNUM)
    }

    /// Tabular Inter readout for bottom status bar telemetry.
    #[inline]
    pub fn mono_status(_k: &Kit) -> TextStyle {
        sans(11.5, 500.0, 16.0, -0.02, FEAT_TNUM)
    }

    /// Tabular Inter readout for floating viewport HUDs.
    #[inline]
    pub fn mono_hud(_k: &Kit) -> TextStyle {
        sans(12.0, 500.0, 16.5, -0.04, FEAT_TNUM)
    }

    /// True monospace (`IBM Plex Mono`) strictly for code, JSON, CLI, and `settings.json` blocks.
    #[allow(dead_code)]
    #[inline]
    pub fn code_block(_k: &Kit) -> TextStyle {
        mono_code(11.5, 420.0, 17.5)
    }

    /// True monospace (`IBM Plex Mono`) strictly for inline file paths, CLI keys, and repo IDs.
    #[allow(dead_code)]
    #[inline]
    pub fn code_inline(_k: &Kit) -> TextStyle {
        mono_code(11.0, 450.0, 15.5)
    }

    /// Single-line text inputs (`lh >= 20pt` prevents descender clipping under `.truncate_fade()`).
    #[inline]
    pub fn input_text(_k: &Kit) -> TextStyle {
        sans(12.5, 450.0, 20.0, -0.06, FEAT_UI)
    }

    /// Single-line tabular numeric/template text inputs (`lh >= 20pt` prevents descender clipping).
    #[inline]
    pub fn input_mono(_k: &Kit) -> TextStyle {
        sans(11.5, 500.0, 20.0, -0.02, FEAT_TNUM)
    }

    /// Command palette search input (`lh = 21pt` prevents descender clipping under `.truncate_fade()`).
    #[inline]
    pub fn command_input(_k: &Kit) -> TextStyle {
        sans(13.0, 420.0, 21.0, -0.06, FEAT_PROSE)
    }
}

/// Semantic colors, translucent HUD surfaces, scope channels, and photographic swatches.
#[path = "tokens_color.rs"]
pub mod color;
