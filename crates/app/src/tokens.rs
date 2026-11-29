//! Centralized Anomaly OpenCode & Studio dual Light/Dark design tokens for Rune Darkroom.
//!
//! All UI modules (`main.rs`, `toolbar.rs`, `widgets.rs`, `filmstrip.rs`,
//! `color_wheel_tex.rs`, `settings_view.rs`, `ui/*`) pull surfaces, hairlines, radii,
//! typography, spacing, and semantic scope/diagnostic colors exclusively from this module.

#![allow(dead_code)]

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

use rune::color::srgb_decode;
use rune::{Color, Cursor, El, Spring, TextStyle};
use rune_kit::Kit;

use crate::ui::appearance::UiAppearanceConfig;
pub use crate::ui::theme::{StudioTheme, studio_theme};

/// Applies `Cursor::NotAllowed` to a disabled control while leaving enabled controls
/// on the default macOS arrow cursor.
#[inline]
pub(crate) fn with_disabled_cursor(el: El, disabled: bool) -> El {
    if disabled {
        el.cursor(Cursor::NotAllowed)
    } else {
        el
    }
}

/// Standardized modal dialog footprints clamped to the active window (`opencode-rune` parity).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[allow(dead_code)]
pub enum DialogSize {
    /// 480 × 368 — confirmations, about sheets, and compact forms.
    #[default]
    Normal,
    /// 680 × 600 — command palette, pickers, and searchable lists.
    Large,
    /// 880 × 680 — long documents and settings-style modal panels.
    XLarge,
}

impl DialogSize {
    /// Nominal width clamped to `win_w - 32.0`.
    #[inline]
    pub fn width(self, win_w: f32) -> f32 {
        let nominal = match self {
            Self::Normal => 480.0,
            Self::Large => 680.0,
            Self::XLarge => 880.0,
        };
        (win_w - 32.0).min(nominal).max(0.0)
    }

    /// Nominal height clamped cleanly inside the window.
    #[inline]
    pub fn height(self, win_h: f32) -> f32 {
        match self {
            Self::Normal => (win_h - 32.0).min(368.0),
            Self::Large => (win_h - 96.0).min(600.0),
            Self::XLarge => (win_h - 96.0).min(680.0),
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

/// RAII drop guard restoring the previous thread-local `StudioTheme` when leaving a scoped block.
struct StudioThemeGuard {
    prev_theme: Option<&'static StudioTheme>,
    prev_dark: bool,
}

impl Drop for StudioThemeGuard {
    fn drop(&mut self) {
        ACTIVE_THEME.set(self.prev_theme);
        LAST_RESOLVED_DARK.store(self.prev_dark, Ordering::Relaxed);
    }
}

/// Runs `f` with `theme` installed as the thread-local active `StudioTheme`,
/// restoring the prior theme cleanly on return or unwind.
#[inline]
pub fn with_studio_theme<R>(theme: &'static StudioTheme, f: impl FnOnce() -> R) -> R {
    let _guard = StudioThemeGuard {
        prev_theme: ACTIVE_THEME.replace(Some(theme)),
        prev_dark: LAST_RESOLVED_DARK.swap(theme.dark, Ordering::Relaxed),
    };
    f()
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

/// Returns the cached customized `&'static Kit` for `(appearance, system_dark)`.
#[inline]
pub fn kit_for(appearance: UiAppearanceConfig, system_dark: bool) -> &'static Kit {
    &studio_theme(appearance, system_dark).kit
}

/// Returns the active frame's customized `&'static Kit` (dual Light/Dark aware; falls back
/// to the default dark `StudioTheme` kit in headless unit tests).
#[inline]
pub fn kit() -> &'static Kit {
    &active_theme().kit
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
    pub const CARD_PAD: f32 = 14.0;
    pub const CARD_GAP: f32 = 12.0;
    pub const CARD_HEADER_GAP: f32 = 10.0;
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

    pub const HISTOGRAM_W: f32 = 332.0;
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

    #[allow(dead_code)]
    pub const WHEEL_DIAMETER: f32 = 96.0;
    pub const MASTER_WHEEL_DIAMETER: f32 = 152.0;
    pub const WHEEL_PUCK: f32 = 11.0;
    pub const WHEEL_CROSSHAIR_ARM: f32 = 5.0;

    pub const SWATCH_RING: f32 = 28.0;
    pub const SWATCH_DOT: f32 = 15.0;
    pub const MODIFIED_DOT: f32 = 4.0;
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

    pub const SETTINGS_SIDEBAR_W: f32 = 224.0;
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
    pub const FOCUS_OFFSET_TIGHT: f32 = 1.0;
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
}

/// Named OpenCode / `Studio Airy` typography tokens (1.48–1.50× relaxed line-height,
/// tabular monospace numerals `'tnum' 1`).
pub mod ty {
    use super::*;

    fn mono_sized(k: &Kit, size: f32, line_height: f32) -> TextStyle {
        TextStyle {
            size,
            line_height,
            ..k.ty.mono
        }
        .features("'tnum' 1")
    }

    #[inline]
    pub fn mono_probe(k: &Kit) -> TextStyle {
        mono_sized(k, 10.5, 15.5)
    }

    #[inline]
    pub fn mono_micro(k: &Kit) -> TextStyle {
        mono_sized(k, 10.5, 15.5)
    }

    #[inline]
    pub fn mono_compact(k: &Kit) -> TextStyle {
        mono_sized(k, 11.0, 16.5)
    }

    #[inline]
    pub fn mono_value(k: &Kit) -> TextStyle {
        mono_sized(k, 12.0, 18.0)
    }

    #[inline]
    pub fn mono_status(k: &Kit) -> TextStyle {
        mono_sized(k, 11.5, 17.0)
    }

    #[inline]
    pub fn mono_hud(k: &Kit) -> TextStyle {
        mono_sized(k, 12.0, 18.0)
    }

    #[inline]
    pub fn section_header(k: &Kit) -> TextStyle {
        TextStyle {
            size: 11.5,
            line_height: 17.0,
            weight: 600.0,
            tracking: 0.65,
            ..k.ty.small_medium
        }
    }

    #[inline]
    pub fn control_label(k: &Kit) -> TextStyle {
        TextStyle {
            size: 12.5,
            line_height: 18.5,
            weight: 440.0,
            ..k.ty.text_xsmall
        }
    }

    #[inline]
    pub fn control_label_medium(k: &Kit) -> TextStyle {
        TextStyle {
            size: 12.5,
            line_height: 18.5,
            weight: 530.0,
            ..k.ty.text_xsmall_medium
        }
    }

    #[inline]
    pub fn brand_title(k: &Kit) -> TextStyle {
        TextStyle {
            size: 13.0,
            line_height: 19.5,
            weight: 530.0,
            ..k.ty.ui_medium
        }
    }

    #[inline]
    pub fn caption(k: &Kit) -> TextStyle {
        TextStyle {
            size: 12.0,
            line_height: 18.0,
            tracking: 0.0,
            ..k.ty.small
        }
    }

    #[inline]
    pub fn dialog_title(k: &Kit) -> TextStyle {
        TextStyle {
            size: 15.0,
            line_height: 22.0,
            weight: 530.0,
            ..k.ty.body_medium
        }
    }

    #[inline]
    pub fn dialog_body(k: &Kit) -> TextStyle {
        TextStyle {
            size: 13.0,
            line_height: 20.0,
            weight: 400.0,
            ..k.ty.text_small
        }
    }
}

/// Semantic colors, translucent HUD surfaces, scope channels, and photographic swatches.
#[path = "tokens_color.rs"]
pub mod color;
