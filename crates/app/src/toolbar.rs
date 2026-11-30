//! Unified dual Light/Dark Apple macOS Tahoe HIG titlebar & `Overlays ▾` Studio Popover.
//!
//! Respects `Cx::chrome_insets()` so macOS traffic lights (`[16, 17, 14, 14]`) never collide
//! with titlebar controls, enables native `.window_drag()` on empty bar area, and keeps
//! diagnostic overlays plus quick Appearance/Canvas Mat controls tucked inside a crisp
//! frosted `Overlays ▾` popover.

use rune::{
    Align, ChromeInsets, Color, Curve, Easing, El, Side, Transition, Tx, Vec2, col, el, icon, row,
    text,
};
use rune_editor_core::CompositionGrid;
use rune_kit::{Kit, scrim_tx};
use rune_theme_opencode::icons;

use crate::state::{AppState, ShortcutAction};
use crate::tokens::{self, POPOVER_OPEN_SECS, border, color, radius, size, space, ty};
use crate::ui::{
    AmbientLightingMode, CanvasMat, StudioBadge, StudioBadgeTone, StudioKeycap, StudioSegment,
    StudioSegmented, StudioTheme, ThemeMode, studio_hairline, studio_v_divider,
};

pub fn top_toolbar(s: &AppState, k: &Kit, insets: ChromeInsets) -> El {
    let theme = tokens::active_theme();
    let left_pad = insets.leading + space::XXL;
    let right_pad = insets.trailing + space::XXL;
    let band_h = insets.height.max(size::TITLEBAR_H);

    let edit_mode = s.workspace.edit_mode;

    // Left cluster: Traffic lights safe inset + brand (+ document filename & Edited badge outside Edit Mode)
    let mut brand_btn = row()
        .key("btn-brand-command-palette")
        .role("button")
        .label("Open Command Palette")
        .focusable(true)
        .items_center()
        .gap(space::SM)
        .px(space::XS)
        .h(size::ACTION_PILL_H)
        .radius(theme.pill_radius)
        .hover(theme.recessed_hover)
        .help("Rune Darkroom — Open Command Palette (⌘K)")
        .child(
            icon(&icons::PHOTO, size::ICON_LG)
                .color(theme.ink)
                .a11y_hidden(),
        )
        .on_press_tx(|s: &mut AppState, tx| s.open_command_palette_tx(tx));

    if !edit_mode {
        brand_btn = brand_btn.child(
            text("Rune Darkroom")
                .font(ty::brand_title(k))
                .color(theme.ink),
        );
    }

    let mut left = row()
        .key("toolbar-left")
        .items_center()
        .gap(space::MD)
        .min_w(0.0)
        .shrink()
        .no_window_drag()
        .child(brand_btn);

    if !edit_mode {
        left = left
            .child(studio_v_divider(theme, size::DIVIDER_TOOLBAR_H))
            .child(
                text(s.active_display_name())
                    .font(ty::control_label(k))
                    .color(theme.ink_muted)
                    .min_w(0.0)
                    .shrink()
                    .truncate_fade(),
            );
        if s.is_dirty() {
            left = left.child(
                StudioBadge::new("Edited")
                    .tone(StudioBadgeTone::Accent)
                    .build(theme),
            );
        }
    }

    let (center, right) = crate::workspace_toolbar_ui::render_toolbar_clusters(s, k);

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
                      trailing: El,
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
            .child(trailing)
            .on_press_tx(on_press)
    };

    let keycap = |label: String, active: bool| {
        StudioKeycap::new(label)
            .compact(true)
            .accent(active)
            .build(theme)
    };
    let status_badge = |label: &str, active: bool| {
        StudioBadge::new(label)
            .tone(if active {
                StudioBadgeTone::Accent
            } else {
                StudioBadgeTone::Neutral
            })
            .build(theme)
    };

    let grid_active = (s.camera.crop_mode || s.camera.grid_overlay_always)
        && s.recipe.geometry.grid != CompositionGrid::None;
    let grid_label = if grid_active {
        s.recipe.geometry.grid.label()
    } else {
        "Off"
    };
    let mask_red_key = s.shortcuts.display_key(ShortcutAction::RedMaskOverlay);
    let mask_gray_key = format!("⌥{mask_red_key}");
    let loupe_key = s.shortcuts.display_key(ShortcutAction::Loupe);

    let appearance_seg = StudioSegmented::new(
        "overlays-theme-mode",
        theme.dark,
        vec![
            StudioSegment::new(true, "Dark"),
            StudioSegment::new(false, "Light"),
        ],
    )
    .compact(true)
    .full_width(true)
    .aria_label("Workspace appearance: Dark or Light")
    .on_select(|s: &mut AppState, dark, tx| {
        s.set_theme_mode_tx(
            if dark {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            },
            tx,
        );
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
                        keycap("⌘E".to_owned(), s.camera.exposure_warning),
                        s.camera.exposure_warning,
                        theme.danger,
                        |s, tx| s.toggle_exposure_warning_tx(tx),
                    ))
                    .child(toggle_row(
                        "ov-focus-mask",
                        "Focus Mask",
                        keycap("⌘M".to_owned(), s.camera.focus_mask),
                        s.camera.focus_mask,
                        theme.green,
                        |s, tx| s.toggle_focus_mask_tx(tx),
                    ))
                    .child(toggle_row(
                        "ov-mask-red",
                        "Red Mask Overlay",
                        keycap(mask_red_key, s.camera.mask_overlay_mode == 1),
                        s.camera.mask_overlay_mode == 1,
                        color::mask_overlay_red(),
                        |s, tx| s.toggle_red_mask_overlay_tx(tx),
                    ))
                    .child(toggle_row(
                        "ov-mask-gray",
                        "Grayscale Mask",
                        keycap(mask_gray_key, s.camera.mask_overlay_mode == 2),
                        s.camera.mask_overlay_mode == 2,
                        color::mask_overlay_gray(),
                        |s, tx| s.toggle_gray_mask_overlay_tx(tx),
                    ))
                    .child(toggle_row(
                        "ov-loupe",
                        "GPU Loupe",
                        keycap(loupe_key, s.camera.loupe_enabled),
                        s.camera.loupe_enabled,
                        theme.accent,
                        |s, tx| s.toggle_loupe_tx(tx),
                    ))
                    .child(toggle_row(
                        "ov-grid",
                        "Composition Grid",
                        status_badge(grid_label, grid_active),
                        grid_active,
                        color::mask_guide_primary(),
                        |s, tx| {
                            if !s.camera.crop_mode && !s.camera.grid_overlay_always {
                                s.camera.grid_overlay_always = true;
                                if s.recipe.geometry.grid == CompositionGrid::None {
                                    s.update_geometry_slider_tx(true, tx, |r| {
                                        r.geometry.grid = CompositionGrid::RuleOfThirds;
                                    });
                                } else {
                                    s.bump_chrome_rev();
                                    s.sync_window_state(tx);
                                }
                                return;
                            }
                            let idx = CompositionGrid::ALL
                                .iter()
                                .position(|&g| g == s.recipe.geometry.grid)
                                .unwrap_or(0);
                            let next = CompositionGrid::ALL[(idx + 1) % CompositionGrid::ALL.len()];
                            s.camera.grid_overlay_always = next != CompositionGrid::None;
                            s.update_geometry_slider_tx(true, tx, |r| r.geometry.grid = next);
                        },
                    ))
                    .child(toggle_row(
                        "ov-soft-proof",
                        "Soft Proof",
                        status_badge(
                            s.camera.soft_proof.profile.short_label(),
                            s.camera.soft_proof.is_active(),
                        ),
                        s.camera.soft_proof.is_active(),
                        theme.accent,
                        |s, tx| s.toggle_soft_proof_tx(tx),
                    ))
                    .child(toggle_row(
                        "ov-gamut-warning",
                        "Gamut Warning",
                        status_badge(
                            if s.camera.soft_proof.gamut_warning {
                                "On"
                            } else {
                                "Off"
                            },
                            s.camera.soft_proof.gamut_warning,
                        ),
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
                        text("APPEARANCE, MAT & AMBIENT LIGHT")
                            .font(ty::section_header(k))
                            .color(theme.ink_muted),
                    )
                    .child(appearance_seg)
                    .child(mat_seg)
                    .child(ambient_seg),
            ),
        &theme.card_shadows,
    );

    scrim_tx("overlays-popover-scrim", |s: &mut AppState, _| {
        s.overlays_popover_open = false;
    })
    .fill(Color::TRANSPARENT)
    .child(card)
}
