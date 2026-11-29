//! Unified dual Light/Dark Apple macOS Tahoe HIG titlebar & `Overlays ▾` Studio Popover.
//!
//! Respects `Cx::chrome_insets()` so macOS traffic lights (`[16, 17, 14, 14]`) never collide
//! with titlebar controls, enables native `.window_drag()` on empty bar area, and keeps
//! diagnostic overlays plus quick Appearance/Canvas Mat controls tucked inside a crisp
//! frosted `Overlays ▾` popover.

use std::f32::consts::PI;

use rune::{
    Align, ChromeInsets, Color, Curve, Easing, El, Haptic, Side, Spring, Transition, Tx, Vec2, col,
    el, icon, row, text,
};
use rune_editor_core::CompositionGrid;
use rune_kit::{Kit, scrim_tx};
use rune_theme_opencode::icons;

use crate::state::AppState;
use crate::tokens::{self, POPOVER_OPEN_SECS, border, color, radius, size, space, ty};
use crate::ui::lighting::MARK_PILL;
use crate::ui::{
    AmbientLightingMode, CanvasMat, ICON_MOON, ICON_SUN, StudioBadge, StudioBadgeTone,
    StudioButton, StudioButtonVariant, StudioIconButton, StudioKeycap, StudioSegment,
    StudioSegmented, StudioTheme, ThemeMode, studio_hairline, studio_v_divider,
};

pub fn top_toolbar(s: &AppState, k: &Kit, insets: ChromeInsets) -> El {
    let theme = tokens::active_theme();
    let left_pad = insets.leading + space::XXL;
    let right_pad = insets.trailing + space::XXL;
    let band_h = insets.height.max(size::TITLEBAR_H);

    // Left cluster: Traffic lights safe inset + brand + document filename + Edited badge
    let mut left = row()
        .key("toolbar-left")
        .items_center()
        .gap(space::MD)
        .min_w(0.0)
        .shrink()
        .no_window_drag()
        .child(
            row()
                .items_center()
                .gap(space::SM)
                .help("Rune Darkroom — Command Palette (⌘K)")
                .child(
                    icon(&icons::PHOTO, size::ICON_LG)
                        .color(theme.ink)
                        .a11y_hidden(),
                )
                .child(
                    text("Rune Darkroom")
                        .font(ty::brand_title(k))
                        .color(theme.ink),
                ),
        )
        .child(studio_v_divider(theme, size::DIVIDER_TOOLBAR_H))
        .child(
            text(s.image.display_name.as_str())
                .font(ty::control_label(k))
                .color(theme.ink_muted)
                .truncate_fade(),
        );

    if s.is_dirty() {
        left = left.child(
            StudioBadge::new("Edited")
                .tone(StudioBadgeTone::Accent)
                .build(theme),
        );
    }

    // Center cluster: sliding-pill Fit | 150% | 200% zoom control + Compare button
    let zoom_sel: Option<u8> = if (s.camera.zoom - 1.0).abs() < 0.03 {
        Some(0)
    } else if (s.camera.zoom - 1.5).abs() < 0.15 {
        Some(1)
    } else if (s.camera.zoom - 2.0).abs() < 0.15 {
        Some(2)
    } else {
        None
    };

    let zoom_seg = StudioSegmented::new(
        "toolbar-zoom-seg",
        zoom_sel,
        vec![
            StudioSegment::new(Some(0), "Fit"),
            StudioSegment::new(Some(1), "150%"),
            StudioSegment::new(Some(2), "200%"),
        ],
    )
    .compact(true)
    .equal_width(false)
    .aria_label("Viewport zoom")
    .on_select(|s: &mut AppState, val, _tx| match val {
        Some(0) => s.camera.reset(),
        Some(1) => s.camera.zoom = 1.5,
        Some(2) => s.camera.zoom = 2.0,
        _ => {}
    })
    .build(theme);

    let split_btn = StudioButton::new("Compare")
        .key("btn-toolbar-compare")
        .variant(StudioButtonVariant::Secondary)
        .icon(&icons::SPLIT)
        .active(s.camera.split_compare)
        .help("Toggle Before / After split compare (\\)")
        .on_press_tx(|s: &mut AppState, tx| {
            s.camera.split_compare = !s.camera.split_compare;
            s.sync_window_state(tx);
        })
        .build(theme);

    let center = row()
        .key("toolbar-center")
        .items_center()
        .gap(space::PILL_GAP)
        .no_window_drag()
        .child(zoom_seg)
        .child(split_btn);

    // Right cluster: Sun/Moon theme quick toggle, Overlays ▾, Grid, Settings (with MCP dot), Export CTA
    let current_dark = theme.dark;
    let theme_btn = StudioIconButton::new(
        if current_dark { &ICON_SUN } else { &ICON_MOON },
        if current_dark {
            "Switch to Light Mode"
        } else {
            "Switch to Dark Mode"
        },
    )
    .key("btn-toolbar-theme")
    .variant(StudioButtonVariant::Secondary)
    .size_pt(size::ACTION_PILL_H, size::ICON_MD)
    .help("Toggle Light / Dark appearance (⌘⇧L)")
    .on_press_tx(move |s: &mut AppState, tx| {
        s.toggle_light_dark_tx(current_dark, tx);
    })
    .build(theme);

    let active_overlays = s.active_overlay_count();
    let overlays_open = s.overlays_popover_open;
    let mut overlays_btn = row()
        .key("btn-overlays-popover")
        .role("button")
        .label("Overlays and diagnostic toggles")
        .help("Toggle Overlays, Theme Mode, Canvas Mat & Proof Margin")
        .expanded(overlays_open)
        .focusable(true)
        .press_scale(0.97)
        .h(size::ACTION_PILL_H)
        .px(space::LG)
        .items_center()
        .gap(space::SM)
        .radius(theme.pill_radius)
        .continuous_corners()
        .fill(if overlays_open {
            theme.accent_soft
        } else {
            theme.elevated_bg
        })
        .hover(if overlays_open {
            theme.accent_soft
        } else {
            theme.recessed_hover
        })
        .border(
            border::HAIRLINE,
            if overlays_open {
                theme.accent.alpha(0.45)
            } else if active_overlays > 0 {
                color::mask_guide_primary()
            } else {
                theme.border
            },
        )
        .child(
            icon(&icons::EYE, size::ICON_MD)
                .color(if overlays_open {
                    theme.accent
                } else if active_overlays > 0 {
                    theme.ink
                } else {
                    theme.ink_muted
                })
                .a11y_hidden(),
        )
        .child(
            text("Overlays")
                .font(ty::control_label_medium(k))
                .color(if overlays_open {
                    theme.accent
                } else {
                    theme.ink
                }),
        );

    if active_overlays > 0 {
        overlays_btn = overlays_btn.child(
            row()
                .px(space::XS)
                .h(16.0)
                .center()
                .radius(radius::circle(16.0))
                .fill(color::mask_guide_primary().alpha(0.20))
                .child(
                    text(format!("{active_overlays}"))
                        .font(ty::mono_probe(k))
                        .color(color::mask_guide_primary()),
                ),
        );
    }

    let overlays_btn = overlays_btn
        .child(
            icon(&icons::CHEVRON_DOWN, size::ICON_XS)
                .color(if overlays_open {
                    theme.accent
                } else {
                    theme.ink_muted
                })
                .icon_rotation(if overlays_open { PI } else { 0.0 })
                .motion(Spring::new(0.20, 0.06))
                .a11y_hidden(),
        )
        .on_press_tx(|s: &mut AppState, tx| {
            if s.appearance.haptics {
                tx.haptic(Haptic::Selection);
            }
            s.toggle_overlays_popover();
        });
    let overlays_btn = if overlays_open {
        overlays_btn.mark(MARK_PILL)
    } else {
        StudioTheme::apply_shadows(overlays_btn, &theme.pill_shadows).mark(MARK_PILL)
    };

    let grid_btn = StudioButton::new("Grid")
        .key("btn-toolbar-grid")
        .variant(StudioButtonVariant::Secondary)
        .icon(&icons::GRID_PLUS)
        .active(s.show_grid_browser)
        .help("Toggle multi-column Grid Browser view (G)")
        .on_press_tx(|s: &mut AppState, tx| s.toggle_grid_browser_tx(tx))
        .build(theme);

    let mcp_running = s.is_mcp_running();
    let mut settings_btn = row()
        .key("btn-toolbar-settings")
        .role("button")
        .label("Settings and Local MCP")
        .help("Open Settings, Style Lab & Local MCP controls (⌘,)")
        .focusable(true)
        .press_scale(0.97)
        .h(size::ACTION_PILL_H)
        .px(space::LG)
        .items_center()
        .gap(space::SM)
        .radius(theme.pill_radius)
        .continuous_corners()
        .fill(if s.show_settings {
            theme.accent_soft
        } else {
            theme.elevated_bg
        })
        .hover(if s.show_settings {
            theme.accent_soft
        } else {
            theme.recessed_hover
        })
        .border(
            border::HAIRLINE,
            if s.show_settings {
                theme.accent.alpha(0.45)
            } else {
                theme.border
            },
        )
        .child(
            icon(&icons::SETTINGS_GEAR, size::ICON_MD)
                .color(if s.show_settings {
                    theme.accent
                } else if mcp_running {
                    theme.ink
                } else {
                    theme.ink_muted
                })
                .a11y_hidden(),
        )
        .child(
            text("Settings")
                .font(ty::control_label_medium(k))
                .color(if s.show_settings {
                    theme.accent
                } else {
                    theme.ink
                }),
        );

    if mcp_running {
        settings_btn = settings_btn.child(
            el().size(size::STATUS_DOT, size::STATUS_DOT)
                .radius(radius::circle(size::STATUS_DOT))
                .fill(theme.green)
                .a11y_hidden(),
        );
    }

    let settings_btn = settings_btn.on_press_tx(|s: &mut AppState, tx| {
        if s.appearance.haptics {
            tx.haptic(Haptic::Selection);
        }
        let next = !s.show_settings;
        s.set_show_settings_tx(next, tx);
    });
    let settings_btn = if s.show_settings {
        settings_btn.mark(MARK_PILL)
    } else {
        StudioTheme::apply_shadows(settings_btn, &theme.pill_shadows).mark(MARK_PILL)
    };

    let export_btn = StudioButton::new("Export")
        .key("btn-toolbar-export")
        .variant(StudioButtonVariant::PrimaryCta)
        .icon(&icons::SHARE)
        .help("Open Multi-Recipe Export view (⌘⇧E)")
        .on_press_tx(|s: &mut AppState, tx| {
            let next = !s.show_export;
            s.set_show_export_tx(next, tx);
        })
        .build(theme);

    let right = row()
        .key("toolbar-right")
        .items_center()
        .gap(space::PILL_GAP)
        .no_window_drag()
        .child(theme_btn)
        .child(overlays_btn)
        .child(grid_btn)
        .child(settings_btn)
        .child(export_btn);

    row()
        .key("toolbar")
        .role("toolbar")
        .label("Darkroom toolbar")
        .w_full()
        .h(band_h)
        .pl(left_pad)
        .pr(right_pad)
        .gap(space::LG)
        .center_y()
        .justify_between()
        .fill(theme.chrome_bg)
        .border_sides(
            [border::NONE, border::NONE, border::REGULAR, border::NONE],
            theme.divider,
        )
        .window_drag()
        .child(left)
        .child(center)
        .child(right)
}

/// Crisp floating dual-theme macOS popover anchored cleanly below the titlebar `Overlays ▾` button.
pub fn overlays_popover_overlay(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();

    let toggle_row = |key: &'static str,
                      label: &'static str,
                      shortcut: &'static str,
                      active: bool,
                      accent: Color,
                      on_press: fn(&mut AppState, &mut Tx)| {
        row()
            .key(key)
            .role("menuitemcheckbox")
            .label(label)
            .checked(active)
            .w_full()
            .h(size::ACTION_PILL_H)
            .px(space::MD)
            .items_center()
            .justify_between()
            .radius(theme.pill_radius)
            .continuous_corners()
            .fill(if active {
                theme.accent_soft
            } else {
                Color::TRANSPARENT
            })
            .hover(theme.recessed_hover)
            .child(
                row()
                    .items_center()
                    .gap(space::MD)
                    .child(
                        el().size(size::STATUS_DOT, size::STATUS_DOT)
                            .radius(radius::circle(size::STATUS_DOT))
                            .fill(if active { accent } else { theme.border_strong })
                            .a11y_hidden(),
                    )
                    .child(
                        text(label)
                            .font(if active {
                                ty::control_label_medium(k)
                            } else {
                                ty::control_label(k)
                            })
                            .color(if active { theme.ink } else { theme.ink_muted }),
                    ),
            )
            .child(
                StudioKeycap::new(shortcut)
                    .compact(true)
                    .accent(active)
                    .build(theme),
            )
            .on_press_tx(on_press)
    };

    let grid_label = s.recipe.geometry.grid.label();
    let grid_active = s.recipe.geometry.grid != CompositionGrid::None;

    let theme_seg = StudioSegmented::new(
        "overlays-theme-mode",
        s.appearance.theme_mode,
        vec![
            StudioSegment::new(ThemeMode::System, "System"),
            StudioSegment::new(ThemeMode::Light, "Light"),
            StudioSegment::new(ThemeMode::Dark, "Dark"),
        ],
    )
    .compact(true)
    .full_width(true)
    .aria_label("Theme mode")
    .on_select(|s: &mut AppState, mode, tx| {
        s.set_theme_mode_tx(mode, tx);
    })
    .build(theme);

    let mat_seg = StudioSegmented::new(
        "overlays-canvas-mat",
        s.appearance.canvas_mat,
        vec![
            StudioSegment::new(CanvasMat::Dark, "Dark"),
            StudioSegment::new(CanvasMat::Neutral18, "18% Gray"),
            StudioSegment::new(CanvasMat::MatchUi, "Match UI"),
        ],
    )
    .compact(true)
    .full_width(true)
    .aria_label("Photo canvas mat")
    .on_select(|s: &mut AppState, mat, tx| {
        s.set_canvas_mat_tx(mat, tx);
    })
    .build(theme);

    let ambient_seg = StudioSegmented::new(
        "overlays-ambient-lighting",
        s.appearance.ambient_lighting,
        vec![
            StudioSegment::new(AmbientLightingMode::Off, "Off"),
            StudioSegment::new(AmbientLightingMode::Subtle, "Subtle"),
            StudioSegment::new(AmbientLightingMode::Balanced, "Balanced"),
            StudioSegment::new(AmbientLightingMode::Studio, "Studio"),
        ],
    )
    .compact(true)
    .full_width(true)
    .aria_label("Ambient image lighting")
    .on_select(|s: &mut AppState, mode, tx| {
        s.set_ambient_lighting_tx(mode, tx);
    })
    .build(theme);

    let card = StudioTheme::apply_shadows(
        col()
            .key("overlays-popover-card")
            .role("menu")
            .label("Overlays and diagnostics")
            .anchored_fit(
                "btn-overlays-popover",
                Side::Bottom,
                Align::End,
                (size::TITLEBAR_H - size::ACTION_PILL_H) * 0.5 + space::SM,
            )
            .anchored_round()
            .transition(Transition::scale_anchor(0.96, Vec2::new(1.0, 0.0)))
            .transition_motion(
                Curve::tween(POPOVER_OPEN_SECS, Easing::EASE_OUT),
                Curve::tween(0.08, Easing::EASE_IN),
            )
            .w(size::OVERLAYS_POPOVER_W)
            .padding(space::CARD_PAD)
            .gap(space::ROW_GAP)
            .radius(theme.card_radius)
            .continuous_corners()
            .backdrop_blur(size::HUD_BLUR_STRONG)
            .fill(theme.popover_bg)
            .border(border::HAIRLINE, theme.border_strong)
            .child(
                row()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        text("OVERLAYS & DIAGNOSTICS")
                            .font(ty::section_header(k))
                            .color(theme.ink_muted),
                    )
                    .child(
                        text(format!("{} active", s.active_overlay_count()))
                            .font(ty::mono_probe(k))
                            .color(theme.ink_faint),
                    ),
            )
            .child(studio_hairline(theme))
            .child(
                col()
                    .w_full()
                    .gap(space::XS)
                    .child(toggle_row(
                        "ov-clipping",
                        "Exposure Clipping",
                        "⌘E",
                        s.camera.exposure_warning,
                        theme.danger,
                        |s, tx| s.toggle_exposure_warning_tx(tx),
                    ))
                    .child(toggle_row(
                        "ov-focus-mask",
                        "Focus Mask",
                        "⌘M",
                        s.camera.focus_mask,
                        theme.green,
                        |s, tx| s.toggle_focus_mask_tx(tx),
                    ))
                    .child(toggle_row(
                        "ov-mask-red",
                        "Red Mask Overlay",
                        "M",
                        s.camera.mask_overlay_mode == 1,
                        color::mask_overlay_red(),
                        |s, tx| s.toggle_red_mask_overlay_tx(tx),
                    ))
                    .child(toggle_row(
                        "ov-mask-gray",
                        "Grayscale Mask",
                        "⌥M",
                        s.camera.mask_overlay_mode == 2,
                        color::mask_overlay_gray(),
                        |s, tx| s.toggle_gray_mask_overlay_tx(tx),
                    ))
                    .child(toggle_row(
                        "ov-loupe",
                        "GPU Loupe",
                        "O",
                        s.camera.loupe_enabled,
                        theme.accent,
                        |s, tx| s.toggle_loupe_tx(tx),
                    ))
                    .child(toggle_row(
                        "ov-grid",
                        "Composition Grid",
                        grid_label,
                        grid_active,
                        color::mask_guide_primary(),
                        |s, tx| {
                            let idx = CompositionGrid::ALL
                                .iter()
                                .position(|&g| g == s.recipe.geometry.grid)
                                .unwrap_or(0);
                            let next = CompositionGrid::ALL[(idx + 1) % CompositionGrid::ALL.len()];
                            s.update_geometry_slider_tx(true, tx, |r| r.geometry.grid = next);
                        },
                    ))
                    .child(toggle_row(
                        "ov-soft-proof",
                        "Soft Proof",
                        s.camera.soft_proof.profile.short_label(),
                        s.camera.soft_proof.is_active(),
                        theme.accent,
                        |s, tx| s.toggle_soft_proof_tx(tx),
                    ))
                    .child(toggle_row(
                        "ov-gamut-warning",
                        "Gamut Warning",
                        "Proof",
                        s.camera.soft_proof.gamut_warning,
                        color::gamut_warning(),
                        |s, tx| s.toggle_gamut_warning_tx(tx),
                    ))
                    .child(crate::proof_ui::proof_space_row(s, k)),
            )
            .child(studio_hairline(theme))
            .child(
                col()
                    .w_full()
                    .gap(space::SM)
                    .child(
                        row()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .child(
                                text("APPEARANCE & MAT")
                                    .font(ty::section_header(k))
                                    .color(theme.ink_muted),
                            )
                            .child(StudioKeycap::new("⌘⇧L").compact(true).build(theme)),
                    )
                    .child(theme_seg)
                    .child(mat_seg)
                    .child(ambient_seg),
            )
            .child(studio_hairline(theme))
            .child(
                row()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .px(space::MD)
                    .h(size::PILL_H)
                    .radius(theme.pill_radius)
                    .continuous_corners()
                    .hover(theme.recessed_hover)
                    .child(
                        text("Proof Margin")
                            .font(ty::control_label(k))
                            .color(theme.ink_muted),
                    )
                    .child(
                        text(format!("{} · ⌘⇧M", s.proof_margin.label()))
                            .font(ty::mono_probe(k))
                            .color(theme.ink),
                    )
                    .on_press_tx(|s: &mut AppState, tx| s.cycle_proof_margin_tx(tx)),
            ),
        &theme.card_shadows,
    );

    scrim_tx("overlays-popover-scrim", |s: &mut AppState, _| {
        s.overlays_popover_open = false;
    })
    .fill(Color::TRANSPARENT)
    .child(card)
}
