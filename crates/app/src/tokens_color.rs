//! Semantic colors, translucent HUD surfaces, scope channels, and photographic swatches.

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
