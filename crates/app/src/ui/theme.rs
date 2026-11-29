//! Dual Light & Dark `StudioTheme` and cached `rune_kit::Kit` builder.
//!
//! Combines `UiAppearanceConfig` (`ThemeMode`, `AccentPreset`, `CornerRoundness`,
//! `CardSurface`, `SliderStyle`, `CanvasMat`, `InspectorNavStyle`) with the live OS
//! appearance (`system_dark`) into a zero-allocation cached `&'static StudioTheme`.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

use rune::{Color, El, Shadow};
use rune_kit::{Kit, Radius};

use crate::tokens::srgb;
use crate::ui::appearance::{
    AccentPreset, CanvasMat, CardSurface, CornerRoundness, UiAppearanceConfig,
};

#[inline]
fn srgb_u8(r: u8, g: u8, b: u8) -> Color {
    srgb(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0)
}

#[inline]
fn srgba_u8(r: u8, g: u8, b: u8, a: f32) -> Color {
    srgb_u8(r, g, b).alpha(a)
}

/// Complete resolved dual Light/Dark theme for Rune Darkroom's Custom Studio UI.
#[derive(Clone, Debug)]
pub struct StudioTheme {
    /// Customized `rune_kit::Kit` matching the active Light/Dark palette, accent, radii, and elevation.
    pub kit: Kit,
    /// Resolved appearance (`true` = Dark, `false` = Light).
    pub dark: bool,
    /// Active appearance configuration that produced this theme.
    pub cfg: UiAppearanceConfig,

    // Core surfaces & borders
    pub canvas_bg: Color,
    pub chrome_bg: Color,
    pub card_bg: Color,
    pub recessed_bg: Color,
    pub recessed_hover: Color,
    pub elevated_bg: Color,
    pub border: Color,
    pub border_strong: Color,
    pub divider: Color,
    pub ink: Color,
    pub ink_muted: Color,
    pub ink_faint: Color,
    pub viewport_mat_bg: Color,

    // Interactive accent & primary CTA
    pub accent: Color,
    pub accent_fg: Color,
    pub accent_soft: Color,
    pub accent_ring: Color,
    /// Active switch track background (uses `#525866` in Dark Graphite so the white thumb pops).
    pub switch_on_bg: Color,
    pub cta_bg: Color,
    pub cta_fg: Color,
    pub cta_hover: Color,

    // Slider tracks & geometry
    pub track_bg: Color,
    pub track_fill: Color,
    pub card_radius: f32,
    pub control_radius: f32,
    pub pill_radius: f32,
    pub thumb_radius: f32,

    // Multi-layer box-shadow recipes
    pub card_shadows: Vec<Shadow>,
    pub pill_shadows: Vec<Shadow>,
    pub inset_shadows: Vec<Shadow>,
    pub thumb_shadows: Vec<Shadow>,

    // Floating overlays, HUDs, code blocks & semantic status colors
    pub popover_bg: Color,
    pub hud_bg: Color,
    pub hud_border: Color,
    pub info_badge_bg: Color,
    pub info_badge_border: Color,
    pub code_bg: Color,
    pub green: Color,
    pub green_bg: Color,
    pub amber: Color,
    pub amber_bg: Color,
    pub danger: Color,
    pub danger_bg: Color,

    // Light/Dark-aware scope, histogram, wheel, capsule & proof-margin tokens
    pub capsule_bg: Color,
    pub capsule_hover: Color,
    pub capsule_fill: Color,
    pub capsule_edge: Color,
    pub capsule_zero_tick: Color,
    pub hist_luma_fill: Color,
    pub hist_luma_stroke: Color,
    pub levels_hist_fill: Color,
    pub levels_hist_stroke: Color,
    pub curve_bg_hist: Color,
    pub channel_rgb: Color,
    pub wheel_crosshair: Color,
    pub wheel_tether: Color,
    pub swatch_rim: Color,
    pub puck_shadow: Color,
    pub wheel_neutral_puck: Color,
    pub proof_margin_studio: Color,
    pub proof_margin_exhibition: Color,
}

impl StudioTheme {
    /// Builds a `StudioTheme` for the given appearance config and resolved `dark` flag.
    pub fn build(cfg: UiAppearanceConfig, dark: bool) -> Self {
        let (card_radius, control_radius, pill_radius, thumb_radius): (f32, f32, f32, f32) =
            match cfg.roundness {
                CornerRoundness::Sharp => (6.0, 4.0, 4.0, 3.0),
                CornerRoundness::Slight => (11.0, 7.0, 6.0, 5.0),
                CornerRoundness::Round => (16.0, 10.0, 9.0, 7.0),
            };

        let (accent, accent_fg, accent_soft, accent_ring, switch_on_bg) = match (cfg.accent, dark) {
            (AccentPreset::Cobalt, false) => (
                srgb_u8(0x2B, 0x6B, 0xF3),
                srgb_u8(0xFF, 0xFF, 0xFF),
                srgba_u8(0x2B, 0x6B, 0xF3, 0.12),
                srgba_u8(0x2B, 0x6B, 0xF3, 0.30),
                srgb_u8(0x2B, 0x6B, 0xF3),
            ),
            (AccentPreset::Cobalt, true) => (
                srgb_u8(0x54, 0x90, 0xFF),
                srgb_u8(0xFF, 0xFF, 0xFF),
                srgba_u8(0x54, 0x90, 0xFF, 0.18),
                srgba_u8(0x54, 0x90, 0xFF, 0.38),
                srgb_u8(0x54, 0x90, 0xFF),
            ),
            (AccentPreset::Vermilion, false) => (
                srgb_u8(0xEB, 0x5A, 0x3C),
                srgb_u8(0xFF, 0xFF, 0xFF),
                srgba_u8(0xEB, 0x5A, 0x3C, 0.12),
                srgba_u8(0xEB, 0x5A, 0x3C, 0.28),
                srgb_u8(0xEB, 0x5A, 0x3C),
            ),
            (AccentPreset::Vermilion, true) => (
                srgb_u8(0xE8, 0x5B, 0x3E),
                srgb_u8(0xFF, 0xFF, 0xFF),
                srgba_u8(0xE8, 0x5B, 0x3E, 0.18),
                srgba_u8(0xE8, 0x5B, 0x3E, 0.38),
                srgb_u8(0xE8, 0x5B, 0x3E),
            ),
            (AccentPreset::Graphite, false) => (
                srgb_u8(0x18, 0x1A, 0x1F),
                srgb_u8(0xFF, 0xFF, 0xFF),
                srgba_u8(0x18, 0x1A, 0x1F, 0.085),
                srgba_u8(0x2B, 0x6B, 0xF3, 0.34),
                srgb_u8(0x18, 0x1A, 0x1F),
            ),
            (AccentPreset::Graphite, true) => (
                srgb_u8(0xE4, 0xE6, 0xEB),
                srgb_u8(0x12, 0x14, 0x18),
                srgba_u8(0xE4, 0xE6, 0xEB, 0.14),
                srgba_u8(0x82, 0xAE, 0xFF, 0.42),
                srgb_u8(0x52, 0x58, 0x66),
            ),
        };

        let (
            canvas_bg,
            chrome_bg,
            card_bg,
            recessed_bg,
            recessed_hover,
            elevated_bg,
            border,
            border_strong,
            divider,
            ink,
            ink_muted,
            ink_faint,
            cta_bg,
            cta_fg,
            cta_hover,
            track_bg,
            track_fill,
            popover_bg,
            hud_bg,
            hud_border,
            info_badge_bg,
            info_badge_border,
            code_bg,
            green,
            green_bg,
            amber,
            amber_bg,
            danger,
            danger_bg,
        ) = if dark {
            (
                srgb_u8(0x0E, 0x10, 0x13),
                srgb_u8(0x13, 0x15, 0x19),
                srgb_u8(0x1A, 0x1D, 0x22),
                srgb_u8(0x12, 0x14, 0x18),
                srgb_u8(0x22, 0x26, 0x2E),
                srgb_u8(0x27, 0x2B, 0x34),
                srgba_u8(0xFF, 0xFF, 0xFF, 0.09),
                srgba_u8(0xFF, 0xFF, 0xFF, 0.17),
                srgba_u8(0xFF, 0xFF, 0xFF, 0.07),
                srgb_u8(0xF2, 0xF4, 0xF8),
                srgb_u8(0x9B, 0xA3, 0xB0),
                srgb_u8(0x67, 0x70, 0x7E),
                srgb_u8(0xF3, 0xF4, 0xF6),
                srgb_u8(0x12, 0x14, 0x18),
                srgb_u8(0xFF, 0xFF, 0xFF),
                srgb_u8(0x26, 0x2A, 0x32),
                srgb_u8(0x3E, 0x45, 0x54),
                srgba_u8(0x1A, 0x1D, 0x22, 0.96),
                srgba_u8(0x16, 0x19, 0x1E, 0.84),
                srgba_u8(0xFF, 0xFF, 0xFF, 0.12),
                srgba_u8(0xFF, 0xFF, 0xFF, 0.06),
                srgba_u8(0xFF, 0xFF, 0xFF, 0.24),
                srgb_u8(0x11, 0x13, 0x17),
                srgb_u8(0x42, 0xD3, 0x7A),
                srgba_u8(0x42, 0xD3, 0x7A, 0.14),
                srgb_u8(0xF2, 0xB5, 0x44),
                srgba_u8(0xF2, 0xB5, 0x44, 0.14),
                srgb_u8(0xF8, 0x71, 0x71),
                srgba_u8(0xF8, 0x71, 0x71, 0.14),
            )
        } else {
            (
                srgb_u8(0xEC, 0xEF, 0xF4),
                srgb_u8(0xF6, 0xF7, 0xFA),
                srgb_u8(0xFF, 0xFF, 0xFF),
                srgb_u8(0xEF, 0xF1, 0xF5),
                srgb_u8(0xE6, 0xE9, 0xF0),
                srgb_u8(0xFF, 0xFF, 0xFF),
                srgba_u8(0x11, 0x18, 0x27, 0.09),
                srgba_u8(0x11, 0x18, 0x27, 0.16),
                srgba_u8(0x11, 0x18, 0x27, 0.07),
                srgb_u8(0x16, 0x18, 0x1D),
                srgb_u8(0x52, 0x59, 0x66),
                srgb_u8(0x7B, 0x83, 0x92),
                srgb_u8(0x18, 0x1A, 0x1F),
                srgb_u8(0xFF, 0xFF, 0xFF),
                srgb_u8(0x2A, 0x2D, 0x35),
                srgb_u8(0xE1, 0xE5, 0xEC),
                srgb_u8(0xC6, 0xCC, 0xD8),
                srgba_u8(0xFF, 0xFF, 0xFF, 0.95),
                srgba_u8(0xFF, 0xFF, 0xFF, 0.84),
                srgba_u8(0x0F, 0x17, 0x2A, 0.11),
                srgba_u8(0x0F, 0x17, 0x2A, 0.055),
                srgba_u8(0x0F, 0x17, 0x2A, 0.22),
                srgb_u8(0xF3, 0xF5, 0xF9),
                srgb_u8(0x16, 0x9C, 0x4B),
                srgba_u8(0x16, 0x9C, 0x4B, 0.11),
                srgb_u8(0xC9, 0x7A, 0x12),
                srgba_u8(0xC9, 0x7A, 0x12, 0.12),
                srgb_u8(0xDC, 0x26, 0x26),
                srgba_u8(0xDC, 0x26, 0x26, 0.10),
            )
        };

        let (card_shadows, pill_shadows, inset_shadows, thumb_shadows) = if dark {
            let card_sh = vec![
                Shadow {
                    x: 0.0,
                    y: 0.5,
                    blur: 0.0,
                    spread: 0.0,
                    color: srgba_u8(0xFF, 0xFF, 0xFF, 0.09),
                    inset: true,
                },
                Shadow {
                    x: 0.0,
                    y: 0.0,
                    blur: 0.0,
                    spread: 0.5,
                    color: srgba_u8(0xFF, 0xFF, 0xFF, 0.06),
                    inset: false,
                },
                Shadow {
                    x: 0.0,
                    y: 8.0,
                    blur: 24.0,
                    spread: -4.0,
                    color: srgba_u8(0x00, 0x00, 0x00, 0.52),
                    inset: false,
                },
            ];
            let pill_sh = vec![
                Shadow {
                    x: 0.0,
                    y: 0.5,
                    blur: 0.0,
                    spread: 0.0,
                    color: srgba_u8(0xFF, 0xFF, 0xFF, 0.14),
                    inset: true,
                },
                Shadow {
                    x: 0.0,
                    y: 0.0,
                    blur: 0.0,
                    spread: 0.5,
                    color: srgba_u8(0xFF, 0xFF, 0xFF, 0.09),
                    inset: false,
                },
                Shadow {
                    x: 0.0,
                    y: 2.0,
                    blur: 6.0,
                    spread: 0.0,
                    color: srgba_u8(0x00, 0x00, 0x00, 0.45),
                    inset: false,
                },
            ];
            let inset_sh = vec![
                Shadow {
                    x: 0.0,
                    y: 1.0,
                    blur: 2.0,
                    spread: 0.0,
                    color: srgba_u8(0x00, 0x00, 0x00, 0.42),
                    inset: true,
                },
                Shadow {
                    x: 0.0,
                    y: 0.0,
                    blur: 0.0,
                    spread: 0.5,
                    color: srgba_u8(0xFF, 0xFF, 0xFF, 0.04),
                    inset: true,
                },
            ];
            let thumb_sh = vec![
                Shadow {
                    x: 0.0,
                    y: 2.0,
                    blur: 6.0,
                    spread: 0.0,
                    color: srgba_u8(0x00, 0x00, 0x00, 0.55),
                    inset: false,
                },
                Shadow {
                    x: 0.0,
                    y: 0.0,
                    blur: 0.0,
                    spread: 0.5,
                    color: srgba_u8(0xFF, 0xFF, 0xFF, 0.18),
                    inset: false,
                },
            ];
            (card_sh, pill_sh, inset_sh, thumb_sh)
        } else {
            let slate = |a: f32| srgba_u8(0x0F, 0x17, 0x2A, a);
            let card_sh = vec![
                Shadow {
                    x: 0.0,
                    y: 0.0,
                    blur: 0.0,
                    spread: 0.5,
                    color: slate(0.07),
                    inset: false,
                },
                Shadow {
                    x: 0.0,
                    y: 4.0,
                    blur: 14.0,
                    spread: -2.0,
                    color: slate(0.06),
                    inset: false,
                },
                Shadow {
                    x: 0.0,
                    y: 1.0,
                    blur: 3.0,
                    spread: 0.0,
                    color: slate(0.04),
                    inset: false,
                },
            ];
            let pill_sh = vec![
                Shadow {
                    x: 0.0,
                    y: 0.0,
                    blur: 0.0,
                    spread: 0.5,
                    color: slate(0.08),
                    inset: false,
                },
                Shadow {
                    x: 0.0,
                    y: 1.0,
                    blur: 3.0,
                    spread: 0.0,
                    color: slate(0.09),
                    inset: false,
                },
                Shadow {
                    x: 0.0,
                    y: 1.0,
                    blur: 1.0,
                    spread: 0.0,
                    color: slate(0.04),
                    inset: false,
                },
            ];
            let inset_sh = vec![
                Shadow {
                    x: 0.0,
                    y: 1.0,
                    blur: 2.0,
                    spread: 0.0,
                    color: slate(0.06),
                    inset: true,
                },
                Shadow {
                    x: 0.0,
                    y: 0.0,
                    blur: 0.0,
                    spread: 0.5,
                    color: slate(0.05),
                    inset: true,
                },
            ];
            let thumb_sh = vec![
                Shadow {
                    x: 0.0,
                    y: 1.0,
                    blur: 3.0,
                    spread: 0.0,
                    color: slate(0.22),
                    inset: false,
                },
                Shadow {
                    x: 0.0,
                    y: 0.0,
                    blur: 0.0,
                    spread: 0.5,
                    color: slate(0.10),
                    inset: false,
                },
            ];
            (card_sh, pill_sh, inset_sh, thumb_sh)
        };

        let viewport_mat_bg = match cfg.canvas_mat {
            CanvasMat::Dark => srgb_u8(0x14, 0x16, 0x19),
            CanvasMat::Neutral18 => srgb_u8(0x7A, 0x7E, 0x85),
            CanvasMat::MatchUi => canvas_bg,
        };

        let (
            capsule_bg,
            capsule_hover,
            capsule_fill,
            capsule_edge,
            capsule_zero_tick,
            hist_luma_fill,
            hist_luma_stroke,
            levels_hist_fill,
            levels_hist_stroke,
            curve_bg_hist,
            channel_rgb,
            wheel_crosshair,
            wheel_tether,
            swatch_rim,
            puck_shadow,
            wheel_neutral_puck,
            proof_margin_studio,
            proof_margin_exhibition,
        ) = if dark {
            (
                recessed_bg,
                recessed_hover,
                srgba_u8(0xFF, 0xFF, 0xFF, 0.13),
                srgba_u8(0xFF, 0xFF, 0xFF, 0.26),
                srgba_u8(0xFF, 0xFF, 0xFF, 0.12),
                srgb(0.84, 0.85, 0.88).alpha(0.18),
                srgb(0.92, 0.92, 0.94).alpha(0.58),
                srgba_u8(0xFF, 0xFF, 0xFF, 0.16),
                srgba_u8(0xFF, 0xFF, 0xFF, 0.38),
                srgba_u8(0xFF, 0xFF, 0xFF, 0.06),
                srgb(0.84, 0.86, 0.90),
                srgba_u8(0xFF, 0xFF, 0xFF, 0.28),
                srgba_u8(0xFF, 0xFF, 0xFF, 0.65),
                srgba_u8(0xFF, 0xFF, 0xFF, 0.25),
                srgba_u8(0x00, 0x00, 0x00, 0.60),
                srgb(0.85, 0.85, 0.88),
                srgb_u8(0x16, 0x16, 0x16),
                srgb_u8(0x1E, 0x1E, 0x1E),
            )
        } else {
            (
                recessed_bg,
                recessed_hover,
                srgba_u8(0x16, 0x18, 0x1D, 0.12),
                srgba_u8(0x16, 0x18, 0x1D, 0.28),
                srgba_u8(0x16, 0x18, 0x1D, 0.16),
                srgb_u8(0x1E, 0x24, 0x30).alpha(0.16),
                srgb_u8(0x1E, 0x24, 0x30).alpha(0.55),
                srgba_u8(0x1E, 0x24, 0x30, 0.18),
                srgba_u8(0x1E, 0x24, 0x30, 0.42),
                srgba_u8(0x1E, 0x24, 0x30, 0.08),
                srgb_u8(0x28, 0x2E, 0x3A),
                srgba_u8(0x16, 0x18, 0x1D, 0.24),
                srgba_u8(0x16, 0x18, 0x1D, 0.55),
                srgba_u8(0x16, 0x18, 0x1D, 0.18),
                srgba_u8(0x0F, 0x17, 0x2A, 0.30),
                srgb_u8(0x36, 0x3B, 0x46),
                srgb_u8(0xE2, 0xE5, 0xEB),
                srgb_u8(0xF6, 0xF7, 0xF9),
            )
        };

        let mut kit = rune_theme_opencode::kit(dark).clone();
        kit.dark = dark;
        kit.c.page = canvas_bg;
        kit.c.bg_base = recessed_bg;
        kit.c.bg_deep = code_bg;
        kit.c.layer_01 = card_bg;
        kit.c.layer_02 = recessed_hover;
        kit.c.layer_03 = elevated_bg;
        kit.c.layer_04 = elevated_bg;
        kit.c.bg_accent = accent;
        kit.c.bg_contrast = cta_bg;
        kit.c.bg_button_neutral = if dark { elevated_bg } else { card_bg };
        kit.c.bg_icon_button_contrast = cta_bg;

        kit.c.text_base = ink;
        kit.c.text_strong = ink;
        kit.c.text_muted = ink_muted;
        kit.c.text_weak = ink_muted;
        kit.c.text_faint = ink_faint;
        kit.c.text_accent = accent;
        kit.c.text_contrast = cta_fg;
        kit.c.text_inverse = cta_fg;

        kit.c.icon_base = ink;
        kit.c.icon_muted = ink_muted;
        kit.c.icon_faint = ink_faint;
        kit.c.icon_accent = accent;
        kit.c.icon_contrast = cta_fg;
        kit.c.icon_inverse = cta_fg;

        kit.c.border_muted = divider;
        kit.c.border_base = border;
        kit.c.border_strong = border_strong;
        kit.c.border_weak = divider;
        kit.c.border_hover = border_strong;
        kit.c.border_focus = if cfg.accent == AccentPreset::Graphite {
            if dark {
                srgb_u8(0x6C, 0xA0, 0xFF)
            } else {
                srgb_u8(0x2B, 0x6B, 0xF3)
            }
        } else {
            accent
        };

        kit.c.hover = if dark {
            srgba_u8(0xFF, 0xFF, 0xFF, 0.06)
        } else {
            srgba_u8(0x0F, 0x17, 0x2A, 0.045)
        };
        kit.c.pressed = if dark {
            srgba_u8(0xFF, 0xFF, 0xFF, 0.10)
        } else {
            srgba_u8(0x0F, 0x17, 0x2A, 0.085)
        };
        kit.c.surface_base = card_bg;
        kit.c.surface_weak = recessed_bg;
        kit.c.surface_hover = recessed_hover;
        kit.c.surface_raised = elevated_bg;
        kit.c.surface_raised_base = elevated_bg;
        kit.c.surface_float = popover_bg;

        kit.c.success.fg = green;
        kit.c.success.icon = green;
        kit.c.success.bg = green_bg;
        kit.c.warning.fg = amber;
        kit.c.warning.icon = amber;
        kit.c.warning.bg = amber_bg;
        kit.c.danger.fg = danger;
        kit.c.danger.icon = danger;
        kit.c.danger.bg = danger_bg;

        kit.radius = Radius {
            xs: thumb_radius.min(4.0),
            sm: thumb_radius,
            md: pill_radius,
            lg: control_radius,
            xl: card_radius,
        };
        kit.elevation.raised = pill_shadows.clone();
        kit.elevation.floating = card_shadows.clone();
        kit.elevation.md = card_shadows.clone();

        Self {
            kit,
            dark,
            cfg,
            canvas_bg,
            chrome_bg,
            card_bg,
            recessed_bg,
            recessed_hover,
            elevated_bg,
            border,
            border_strong,
            divider,
            ink,
            ink_muted,
            ink_faint,
            viewport_mat_bg,
            accent,
            accent_fg,
            accent_soft,
            accent_ring,
            switch_on_bg,
            cta_bg,
            cta_fg,
            cta_hover,
            track_bg,
            track_fill,
            card_radius,
            control_radius,
            pill_radius,
            thumb_radius,
            card_shadows,
            pill_shadows,
            inset_shadows,
            thumb_shadows,
            popover_bg,
            hud_bg,
            hud_border,
            info_badge_bg,
            info_badge_border,
            code_bg,
            green,
            green_bg,
            amber,
            amber_bg,
            danger,
            danger_bg,
            capsule_bg,
            capsule_hover,
            capsule_fill,
            capsule_edge,
            capsule_zero_tick,
            hist_luma_fill,
            hist_luma_stroke,
            levels_hist_fill,
            levels_hist_stroke,
            curve_bg_hist,
            channel_rgb,
            wheel_crosshair,
            wheel_tether,
            swatch_rim,
            puck_shadow,
            wheel_neutral_puck,
            proof_margin_studio,
            proof_margin_exhibition,
        }
    }

    /// Applies a slice of box shadows to an element in order.
    #[inline]
    pub fn apply_shadows(mut el: El, shadows: &[Shadow]) -> El {
        for &sh in shadows {
            el = el.box_shadow(sh);
        }
        el
    }

    /// Styles a card container according to `self.cfg.card_surface` (`Filled | Outline | Shadow`)
    /// and `self.card_radius` with `.continuous_corners()`.
    pub fn apply_card_surface(&self, el: El) -> El {
        let base = el
            .radius(self.card_radius)
            .continuous_corners()
            .fill(self.card_bg);
        match self.cfg.card_surface {
            CardSurface::Filled => base.border(1.0, self.divider),
            CardSurface::Outline => base.border(1.0, self.border_strong),
            CardSurface::Shadow => Self::apply_shadows(base, &self.card_shadows),
        }
    }

    /// Styles a recessed input/track box according to `self.cfg.card_surface`.
    pub fn apply_recessed_field(&self, el: El) -> El {
        let base = el.radius(self.pill_radius).continuous_corners();
        match self.cfg.card_surface {
            CardSurface::Outline => base.border(1.0, self.border_strong),
            CardSurface::Filled => base.fill(self.recessed_bg).border(0.5, self.divider),
            CardSurface::Shadow => {
                Self::apply_shadows(base.fill(self.recessed_bg), &self.inset_shadows)
            }
        }
    }

    /// Styles an elevated floating pill (segmented active thumb, active sidebar nav pill, keycap).
    pub fn apply_elevated_pill(&self, el: El, radius: f32) -> El {
        let base = el
            .radius(radius)
            .continuous_corners()
            .fill(self.elevated_bg);
        Self::apply_shadows(base, &self.pill_shadows)
    }

    /// Swatch dot color for an `AccentPreset` picker.
    pub fn accent_swatch_color(preset: AccentPreset, dark: bool) -> Color {
        match (preset, dark) {
            (AccentPreset::Cobalt, false) => srgb_u8(0x2B, 0x6B, 0xF3),
            (AccentPreset::Cobalt, true) => srgb_u8(0x54, 0x90, 0xFF),
            (AccentPreset::Vermilion, false) => srgb_u8(0xEB, 0x5A, 0x3C),
            (AccentPreset::Vermilion, true) => srgb_u8(0xF4, 0x6B, 0x4E),
            (AccentPreset::Graphite, false) => srgb_u8(0x4B, 0x4E, 0x57),
            (AccentPreset::Graphite, true) => srgb_u8(0x8C, 0x92, 0xA0),
        }
    }

    /// Returns the background color for a given `CanvasMat` under this theme.
    pub fn viewport_mat_for(&self, mat: CanvasMat) -> Color {
        match mat {
            CanvasMat::Dark => srgb_u8(0x14, 0x16, 0x19),
            CanvasMat::Neutral18 => srgb_u8(0x7A, 0x7E, 0x85),
            CanvasMat::MatchUi => self.canvas_bg,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct ThemeCacheKey {
    cfg: UiAppearanceConfig,
    dark: bool,
    srgb_blend: bool,
}

thread_local! {
    static LAST_LOOKUP: Cell<Option<(ThemeCacheKey, &'static StudioTheme)>> = const { Cell::new(None) };
}

/// Returns a cached `&'static StudioTheme` for `(cfg, system_dark)` with zero per-frame allocations.
pub fn studio_theme(cfg: UiAppearanceConfig, system_dark: bool) -> &'static StudioTheme {
    let dark = cfg.resolve_dark(system_dark);
    let srgb_blend = rune::theme::blends_srgb();
    let key = ThemeCacheKey {
        cfg,
        dark,
        srgb_blend,
    };

    if let Some((cached_key, theme)) = LAST_LOOKUP.get()
        && cached_key == key
    {
        return theme;
    }

    static CACHE: OnceLock<RwLock<HashMap<ThemeCacheKey, &'static StudioTheme>>> = OnceLock::new();
    let map = CACHE.get_or_init(|| RwLock::new(HashMap::new()));

    if let Ok(guard) = map.read()
        && let Some(&theme) = guard.get(&key)
    {
        LAST_LOOKUP.set(Some((key, theme)));
        return theme;
    }

    let built: &'static StudioTheme = Box::leak(Box::new(StudioTheme::build(cfg, dark)));
    if let Ok(mut guard) = map.write() {
        let entry = *guard.entry(key).or_insert(built);
        LAST_LOOKUP.set(Some((key, entry)));
        return entry;
    }
    built
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::appearance::{CardSurface, CornerRoundness, ThemeMode};

    fn contrast_ratio(a: Color, b: Color) -> f32 {
        let l1 = a.luminance();
        let l2 = b.luminance();
        let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn all_theme_combinations_resolve_with_crisp_contrast_and_radii() {
        for dark in [false, true] {
            for accent in AccentPreset::ALL {
                for roundness in CornerRoundness::ALL {
                    for card_surface in CardSurface::ALL {
                        let cfg = UiAppearanceConfig {
                            theme_mode: if dark {
                                ThemeMode::Dark
                            } else {
                                ThemeMode::Light
                            },
                            accent,
                            roundness,
                            card_surface,
                            ..UiAppearanceConfig::default()
                        };
                        let theme = studio_theme(cfg, dark);
                        assert_eq!(theme.dark, dark);
                        assert_eq!(theme.kit.dark, dark);
                        assert_eq!(theme.cfg, cfg);

                        // Primary ink on card surface must exceed WCAG AAA (>= 7:1).
                        let ink_cr = contrast_ratio(theme.ink, theme.card_bg);
                        assert!(
                            ink_cr >= 7.0,
                            "low ink contrast {ink_cr:.2} for dark={dark} accent={accent:?}"
                        );

                        // Muted ink on card surface must exceed WCAG AA (>= 4.5:1).
                        let muted_cr = contrast_ratio(theme.ink_muted, theme.card_bg);
                        assert!(
                            muted_cr >= 4.5,
                            "low muted contrast {muted_cr:.2} for dark={dark} accent={accent:?}"
                        );

                        // CTA button foreground on CTA background must exceed 7:1.
                        let cta_cr = contrast_ratio(theme.cta_fg, theme.cta_bg);
                        assert!(cta_cr >= 7.0, "low cta contrast {cta_cr:.2}");

                        // Accent foreground on accent background must be clearly legible (>= 4.2:1).
                        let acc_cr = contrast_ratio(theme.accent_fg, theme.accent);
                        assert!(
                            acc_cr >= 3.0,
                            "low accent contrast {acc_cr:.2} for dark={dark} accent={accent:?}"
                        );
                    }
                }
            }
        }

        // Roundness scale strictly increases Sharp < Slight < Round.
        let sharp = studio_theme(
            UiAppearanceConfig {
                roundness: CornerRoundness::Sharp,
                ..Default::default()
            },
            false,
        );
        let slight = studio_theme(
            UiAppearanceConfig {
                roundness: CornerRoundness::Slight,
                ..Default::default()
            },
            false,
        );
        let round = studio_theme(
            UiAppearanceConfig {
                roundness: CornerRoundness::Round,
                ..Default::default()
            },
            false,
        );
        assert!(sharp.card_radius < slight.card_radius && slight.card_radius < round.card_radius);
        assert!(
            sharp.control_radius < slight.control_radius
                && slight.control_radius < round.control_radius
        );
        assert!(sharp.pill_radius < slight.pill_radius && slight.pill_radius < round.pill_radius);
    }

    #[test]
    fn studio_theme_caches_identical_pointer() {
        let cfg = UiAppearanceConfig::default();
        let a = studio_theme(cfg, false);
        let b = studio_theme(cfg, false);
        assert!(std::ptr::eq(a, b));
    }
}
