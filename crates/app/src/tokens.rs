//! Centralized Anomaly OpenCode & Studio dual Light/Dark design tokens for Rune Darkroom.
//!
//! All UI modules (`main.rs`, `toolbar.rs`, `widgets.rs`, `filmstrip.rs`,
//! `color_wheel_tex.rs`, `settings_view.rs`, `ui/*`) pull surfaces, hairlines, radii,
//! typography, spacing, and semantic scope/diagnostic colors exclusively from this module.

#![allow(dead_code)]

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

use rune::color::srgb_decode;
use rune::{Color, Spring, TextStyle};
use rune_kit::Kit;

use crate::ui::appearance::UiAppearanceConfig;
pub use crate::ui::theme::{StudioTheme, studio_theme};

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
    #[allow(dead_code)]
    pub const POPOVER_OPEN_SECS: f32 = 0.12;
}

#[allow(unused_imports)]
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
    pub const THUMB_PREVIEW_H: f32 = 74.0;
    pub const THUMB_EMPTY_H: f32 = 92.0;
    pub const FLAG_BADGE: f32 = 16.0;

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

    #[allow(dead_code)]
    pub const DIALOG_ABOUT_W: f32 = 360.0;
    #[allow(dead_code)]
    pub const DIALOG_CLOSE_W: f32 = 380.0;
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
pub mod color {
    use super::*;

    pub const REJECT_CARD_OPACITY: f32 = 0.55;
    pub const HUD_ALPHA: f32 = 0.78;
    pub const HUD_STRONG_ALPHA: f32 = 0.86;
    pub const CURVE_GHOST_ALPHA: f32 = 0.32;

    #[inline]
    pub fn curve_ghost(base: Color) -> Color {
        base.alpha(CURVE_GHOST_ALPHA)
    }

    #[inline]
    pub fn hud_surface(k: &Kit) -> Color {
        if k.dark {
            srgb(0.086, 0.098, 0.118).alpha(HUD_ALPHA)
        } else {
            srgb(1.0, 1.0, 1.0).alpha(0.84)
        }
    }

    #[inline]
    pub fn hud_surface_strong(k: &Kit) -> Color {
        if k.dark {
            srgb(0.086, 0.098, 0.118).alpha(HUD_STRONG_ALPHA)
        } else {
            srgb(1.0, 1.0, 1.0).alpha(0.92)
        }
    }

    #[inline]
    pub fn pill_fill(k: &Kit, active: bool) -> Color {
        if active { k.c.layer_03 } else { k.c.bg_base }
    }

    #[inline]
    pub fn pill_border(k: &Kit, active: bool) -> Color {
        if active {
            k.c.border_focus
        } else {
            k.c.border_base
        }
    }

    // Scrubbable Capsule slider tokens (dual Light/Dark aware)
    #[inline]
    pub fn capsule_bg(k: &Kit) -> Color {
        k.c.bg_base
    }

    #[inline]
    pub fn capsule_hover(k: &Kit) -> Color {
        k.c.layer_02
    }

    #[inline]
    pub fn capsule_fill(k: &Kit) -> Color {
        if k.dark {
            k.c.white.alpha(0.13)
        } else {
            srgb(0.086, 0.094, 0.114).alpha(0.12)
        }
    }

    #[inline]
    pub fn capsule_edge(k: &Kit) -> Color {
        if k.dark {
            k.c.white.alpha(0.24)
        } else {
            srgb(0.086, 0.094, 0.114).alpha(0.28)
        }
    }

    #[inline]
    pub fn capsule_zero_tick(k: &Kit) -> Color {
        if k.dark {
            k.c.white.alpha(0.12)
        } else {
            srgb(0.086, 0.094, 0.114).alpha(0.16)
        }
    }

    #[inline]
    pub fn curve_bg_hist(k: &Kit) -> Color {
        if k.dark {
            k.c.white.alpha(0.06)
        } else {
            srgb(0.118, 0.141, 0.188).alpha(0.08)
        }
    }

    #[inline]
    pub fn levels_hist_fill(k: &Kit) -> Color {
        if k.dark {
            k.c.white.alpha(0.16)
        } else {
            srgb(0.118, 0.141, 0.188).alpha(0.18)
        }
    }

    #[inline]
    pub fn levels_hist_stroke(k: &Kit) -> Color {
        if k.dark {
            k.c.white.alpha(0.38)
        } else {
            srgb(0.118, 0.141, 0.188).alpha(0.42)
        }
    }

    /// Capture One-style active tool modified indicator dot.
    #[inline]
    pub fn tool_modified_dot(k: &Kit) -> Color {
        k.c.text_accent
    }

    /// Capture One Pro warm-orange live cursor tonal indicator on the Tone Curve graph.
    #[inline]
    pub fn curve_tonal_indicator() -> Color {
        srgb(0.96, 0.56, 0.16)
    }

    #[inline]
    pub fn curve_tonal_indicator_line() -> Color {
        srgb(0.96, 0.56, 0.16).alpha(0.82)
    }

    /// Warm-amber bottom bar indicator on modified per-channel Levels & Color Editor tabs.
    #[inline]
    pub fn levels_modified_bar() -> Color {
        srgb(0.96, 0.56, 0.16)
    }

    /// Viewport diagnostic HUD accent when `View Selected Color Range` mask is active.
    #[inline]
    pub fn color_range_hud() -> Color {
        srgb(0.96, 0.56, 0.16)
    }

    /// Capture One Pro iconic warm-orange Compare Variant reference border (`#E87A2A`).
    #[inline]
    pub fn compare_reference_border() -> Color {
        srgb(0.91, 0.48, 0.16)
    }

    #[inline]
    pub fn compare_reference_bg() -> Color {
        srgb(0.91, 0.48, 0.16).alpha(0.14)
    }

    /// High-contrast ring accent for pinned canvas Color Readout markers (`#1..#4`).
    #[inline]
    pub fn pin_marker_ring() -> Color {
        srgb(0.96, 0.56, 0.16)
    }

    /// Phase 4 Rubylith Red Mask Overlay HUD & active accent.
    #[inline]
    pub fn mask_overlay_red() -> Color {
        srgb(0.94, 0.30, 0.30)
    }

    /// Soft-proof Gamut Warning accent (matches the magenta `develop.wgsl` overlay).
    pub fn gamut_warning() -> Color {
        srgb(0.90, 0.16, 0.80)
    }

    /// Phase 4 Grayscale Mask Overlay HUD accent.
    #[inline]
    pub fn mask_overlay_gray() -> Color {
        if active_theme().dark {
            srgb(0.84, 0.86, 0.90)
        } else {
            srgb(0.32, 0.36, 0.42)
        }
    }

    /// Capture One warm-orange primary vector guide stroke for Linear & Radial gradient masks.
    #[inline]
    pub fn mask_guide_primary() -> Color {
        srgb(0.96, 0.56, 0.16)
    }

    /// Softer feather boundary stroke for Linear & Radial gradient canvas guides.
    #[inline]
    pub fn mask_guide_feather() -> Color {
        srgb(0.96, 0.56, 0.16).alpha(0.58)
    }

    /// Spot Heal target ring accent (warm orange).
    #[inline]
    pub fn heal_target_ring() -> Color {
        srgb(0.96, 0.56, 0.16)
    }

    /// Clone Stamp target ring accent (cool cyan).
    #[inline]
    pub fn clone_target_ring() -> Color {
        srgb(0.32, 0.78, 0.96)
    }

    /// Spot Heal / Clone source patch circle ring.
    #[inline]
    pub fn heal_source_ring() -> Color {
        srgb(0.94, 0.95, 0.97).alpha(0.90)
    }

    /// Dashed connector stroke linking a Heal/Clone target to its source patch.
    #[inline]
    pub fn heal_connector_line() -> Color {
        srgb(0.94, 0.95, 0.97).alpha(0.60)
    }

    /// Phase 5 Studio Proof Margin neutral gallery mat (adapts to Light/Dark StudioTheme).
    #[inline]
    pub fn proof_margin_studio() -> Color {
        active_theme().proof_margin_studio
    }

    /// Phase 5 Exhibition Proof Margin gallery mat (adapts to Light/Dark StudioTheme).
    #[inline]
    pub fn proof_margin_exhibition() -> Color {
        active_theme().proof_margin_exhibition
    }

    /// Phase 5 Film Negative C-41 amber HUD & badge accent.
    #[inline]
    pub fn film_negative_accent() -> Color {
        srgb(0.95, 0.56, 0.24)
    }

    /// Converts a Capture One `ColorTag` to a linear `rune::Color` swatch.
    #[inline]
    pub fn color_tag_swatch(tag: rune_editor_core::ColorTag, k: &Kit) -> Color {
        if tag == rune_editor_core::ColorTag::None {
            return k.c.border_strong;
        }
        let [r, g, b] = tag.srgb_u8();
        srgb(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0)
    }

    /// Combined RGB Tone Curve channel stroke/dot accent.
    #[inline]
    pub fn channel_rgb() -> Color {
        active_theme().channel_rgb
    }

    #[inline]
    pub fn wheel_crosshair(k: &Kit) -> Color {
        if k.dark {
            k.c.white.alpha(0.28)
        } else {
            srgb(0.086, 0.094, 0.114).alpha(0.24)
        }
    }

    #[inline]
    pub fn wheel_tether(k: &Kit) -> Color {
        if k.dark {
            k.c.white.alpha(0.65)
        } else {
            srgb(0.086, 0.094, 0.114).alpha(0.55)
        }
    }

    #[inline]
    pub fn swatch_rim(k: &Kit) -> Color {
        if k.dark {
            k.c.white.alpha(0.25)
        } else {
            srgb(0.086, 0.094, 0.114).alpha(0.18)
        }
    }

    #[inline]
    pub fn puck_shadow(k: &Kit) -> Color {
        if k.dark {
            k.c.black.alpha(0.60)
        } else {
            srgb(0.059, 0.090, 0.165).alpha(0.30)
        }
    }

    // Calibrated scope / histogram channel palette (dual Light/Dark aware)
    #[inline]
    pub fn hist_luma_fill() -> Color {
        active_theme().hist_luma_fill
    }
    #[inline]
    pub fn hist_luma_stroke() -> Color {
        active_theme().hist_luma_stroke
    }
    #[inline]
    pub fn hist_r_fill() -> Color {
        if active_theme().dark {
            srgb(0.95, 0.34, 0.34).alpha(0.28)
        } else {
            srgb(0.86, 0.22, 0.22).alpha(0.24)
        }
    }
    #[inline]
    pub fn hist_r_stroke() -> Color {
        if active_theme().dark {
            srgb(0.96, 0.40, 0.40).alpha(0.82)
        } else {
            srgb(0.84, 0.20, 0.20).alpha(0.86)
        }
    }
    #[inline]
    pub fn hist_g_fill() -> Color {
        if active_theme().dark {
            srgb(0.32, 0.86, 0.48).alpha(0.26)
        } else {
            srgb(0.14, 0.66, 0.32).alpha(0.24)
        }
    }
    #[inline]
    pub fn hist_g_stroke() -> Color {
        if active_theme().dark {
            srgb(0.38, 0.88, 0.52).alpha(0.78)
        } else {
            srgb(0.12, 0.62, 0.30).alpha(0.84)
        }
    }
    #[inline]
    pub fn hist_b_fill() -> Color {
        if active_theme().dark {
            srgb(0.34, 0.58, 0.98).alpha(0.30)
        } else {
            srgb(0.18, 0.44, 0.90).alpha(0.26)
        }
    }
    #[inline]
    pub fn hist_b_stroke() -> Color {
        if active_theme().dark {
            srgb(0.42, 0.64, 0.98).alpha(0.82)
        } else {
            srgb(0.16, 0.42, 0.88).alpha(0.86)
        }
    }

    // Tone curve & 6-channel B&W indicator dots
    #[inline]
    pub fn channel_red() -> Color {
        srgb(0.95, 0.36, 0.36)
    }
    #[inline]
    pub fn channel_yellow() -> Color {
        srgb(0.94, 0.80, 0.30)
    }
    #[inline]
    pub fn channel_green() -> Color {
        srgb(0.35, 0.86, 0.48)
    }
    #[inline]
    pub fn channel_cyan() -> Color {
        srgb(0.32, 0.82, 0.88)
    }
    #[inline]
    pub fn channel_blue() -> Color {
        srgb(0.38, 0.62, 0.98)
    }
    #[inline]
    pub fn channel_magenta() -> Color {
        srgb(0.86, 0.40, 0.82)
    }

    /// Calibrated 8-band HSL display swatches for OpenCode dark chrome.
    #[inline]
    pub fn hsl_band_swatch(index: usize) -> Color {
        match index {
            0 => srgb(0.92, 0.28, 0.28), // Red
            1 => srgb(0.94, 0.56, 0.22), // Orange
            2 => srgb(0.92, 0.82, 0.26), // Yellow
            3 => srgb(0.32, 0.80, 0.42), // Green
            4 => srgb(0.24, 0.78, 0.84), // Aqua / Cyan
            5 => srgb(0.32, 0.56, 0.96), // Blue
            6 => srgb(0.62, 0.40, 0.94), // Purple
            _ => srgb(0.88, 0.34, 0.72), // Magenta
        }
    }

    /// Neutral puck fill when a color wheel sits at center.
    #[inline]
    pub fn wheel_neutral_puck() -> Color {
        active_theme().wheel_neutral_puck
    }

    /// Live MCP server running status dot & subtle badge tint.
    #[inline]
    pub fn mcp_running() -> Color {
        active_theme().green
    }

    #[inline]
    pub fn mcp_running_bg() -> Color {
        active_theme().green_bg
    }

    /// Stopped / offline muted status indicator.
    #[inline]
    pub fn mcp_stopped(k: &Kit) -> Color {
        k.c.text_muted
    }

    /// Code block background surface inside Settings connect snippets.
    #[inline]
    pub fn code_surface(k: &Kit) -> Color {
        k.c.bg_deep
    }

    /// Subtle circular outline for Tier 2 `ⓘ` hover info badges.
    #[inline]
    pub fn info_badge_border() -> Color {
        active_theme().info_badge_border
    }

    /// Subtle neutral surface fill for Tier 2 `ⓘ` hover info badges at rest.
    #[inline]
    pub fn info_badge_bg() -> Color {
        active_theme().info_badge_bg
    }

    /// Frosted floating popover surface (`Overlays ▾` & hover `ⓘ` info cards).
    #[inline]
    pub fn popover_bg() -> Color {
        active_theme().popover_bg
    }

    /// Interactive AI Select positive (`+ Include`) prompt marker fill (`#47D67A`).
    #[inline]
    pub fn ai_point_positive() -> Color {
        srgb(0.28, 0.84, 0.48)
    }

    /// Interactive AI Select negative (`− Exclude`) prompt marker fill (`#F17471`).
    #[inline]
    pub fn ai_point_negative() -> Color {
        srgb(0.95, 0.45, 0.44)
    }

    /// Interactive AI Select bounding-box dashed stroke (`#A2BCFF`).
    #[inline]
    pub fn ai_bbox_stroke() -> Color {
        srgb(0.64, 0.74, 1.0)
    }

    /// Warning / partial install badge accent.
    #[inline]
    pub fn ai_badge_warning() -> Color {
        active_theme().amber
    }

    #[inline]
    pub fn ai_badge_warning_bg() -> Color {
        active_theme().amber_bg
    }

    /// Danger / download error badge tint.
    #[inline]
    pub fn ai_badge_error_bg() -> Color {
        active_theme().danger_bg
    }

    /// Accent / downloading progress bar tint.
    #[inline]
    pub fn ai_progress_bg() -> Color {
        active_theme().accent_soft
    }
}
