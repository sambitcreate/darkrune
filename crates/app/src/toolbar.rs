//! Unified dual Light/Dark Apple macOS Tahoe HIG titlebar & `Overlays ▾` Studio Popover.
//!
//! Respects `Cx::chrome_insets()` so macOS traffic lights (`[16, 17, 14, 14]`) never collide
//! with titlebar controls, enables native `.window_drag()` on empty bar area, and keeps
//! diagnostic overlays plus quick Appearance/Canvas Mat controls tucked inside a crisp
//! frosted `Overlays ▾` popover.

use darkrune_core::CompositionGrid;
use rune::{
    Align, ChromeInsets, Color, Curve, Easing, El, Side, Transition, Tx, Vec2, col, el, icon, row,
    text,
};
use rune_kit::{Kit, scrim_tx};
use rune_theme_opencode::icons;

use crate::state::{AppState, OverlaysPopoverTab, ShortcutAction};
use crate::tokens::{self, POPOVER_OPEN_SECS, border, color, radius, size, space, ty};
use crate::ui::lighting::MARK_FLAT;
use crate::ui::{
    AmbientLightingMode, AmbientShadowMode, CanvasMat, StudioBadge, StudioBadgeTone, StudioKeycap,
    StudioSegment, StudioSegmented, StudioSwitch, StudioTheme, ThemeMode, studio_hairline,
    studio_v_divider,
};

pub fn top_toolbar(s: &AppState, k: &Kit, insets: ChromeInsets) -> El {
    let theme = tokens::active_theme();
    let left_pad = insets.leading + space::XXL;
    let right_pad = insets.trailing + space::XXL;
    let band_h = insets.height.max(size::TITLEBAR_H);

    let edit_mode = s.workspace.edit_mode;

    // Left cluster: Traffic lights safe inset + Darkrune brand Settings button (+ document filename & Edited badge outside Edit Mode)
    let mcp_running = s.is_mcp_running();
    let settings_open = s.show_settings;
    let mut brand_btn = row()
        .key("btn-brand-settings")
        .role("button")
        .label(if mcp_running {
            "Darkrune Settings (Local MCP running)"
        } else {
            "Darkrune Settings"
        })
        .focusable(true)
        .press_scale(0.98)
        .items_center()
        .gap(space::SM)
        .px(space::SM)
        .h(size::ACTION_PILL_H)
        .radius(theme.pill_radius)
        .continuous_corners()
        .fill(if settings_open {
            theme.accent_soft
        } else {
            Color::TRANSPARENT
        })
        .hover(if settings_open {
            theme.accent_soft
        } else {
            theme.recessed_hover
        })
        .mark(if settings_open {
            crate::ui::lighting::MARK_PILL
        } else {
            crate::ui::lighting::MARK_CONTROL
        })
        .help("Darkrune — Open Settings, Style Lab & Local MCP")
        .help_keys(["⌘", ","])
        .child(crate::app_icon::brand_icon_el(
            s.appearance.app_icon,
            size::ICON_LG,
        ))
        .on_press(|s: &mut AppState, tx: &mut rune::Tx| {
            if s.appearance.haptics {
                tx.haptic(rune::Haptic::Selection);
            }
            let next = !s.show_settings;
            s.set_show_settings_tx(next, tx);
        });

    if settings_open {
        brand_btn = brand_btn.border(border::HAIRLINE, theme.accent.alpha(0.38));
    }

    if !edit_mode {
        brand_btn = brand_btn.child(text("Darkrune").font(ty::brand_title(k)).color(
            if settings_open {
                theme.accent
            } else {
                theme.ink
            },
        ));
    }
    if mcp_running {
        brand_btn = brand_btn.child(
            el().size(size::STATUS_DOT, size::STATUS_DOT)
                .radius(radius::circle(size::STATUS_DOT))
                .fill(theme.green)
                .mark(MARK_FLAT)
                .a11y_hidden(),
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
        let display_name = s.active_display_name();
        left = left
            .child(studio_v_divider(theme, size::DIVIDER_TOOLBAR_H))
            .child(
                text(display_name)
                    .font(ty::control_label(k))
                    .color(theme.ink_muted)
                    .min_w(0.0)
                    .shrink()
                    .truncate_fade()
                    .help_when_truncated(display_name),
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
        .window_drag_thresholded()
        .child(left)
        .child(center)
        .child(right)
}

/// Crisp floating dual-theme macOS popover anchored cleanly below the titlebar `Overlays ▾` button.
pub fn overlays_popover_overlay(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();

    let active_count = s.active_overlay_count();

    let tab_switcher = StudioSegmented::new(
        "overlays-popover-tabs",
        s.overlays_popover_tab,
        vec![
            StudioSegment::new(OverlaysPopoverTab::Overlays, "Overlays"),
            StudioSegment::new(OverlaysPopoverTab::ViewLight, "View & Light"),
        ],
    )
    .compact(true)
    .full_width(true)
    .as_tablist()
    .aria_label("Overlays popover section")
    .on_select(|s: &mut AppState, tab, tx| {
        s.overlays_popover_tab = tab;
        s.bump_chrome_rev();
        if s.appearance.haptics {
            tx.haptic(rune::Haptic::Selection);
        }
    })
    .build(theme);

    let group_title = |title: &'static str, hint: Option<String>| {
        let mut r = row()
            .w_full()
            .items_center()
            .justify_between()
            .px(space::XS)
            .child(text(title).font(ty::group_label(k)).color(theme.ink_faint));
        if let Some(h) = hint {
            r = r.child(text(h).font(ty::mono_micro(k)).color(theme.ink_faint));
        }
        r
    };

    let switch_row = |key: &'static str,
                      label: &'static str,
                      shortcut: Option<String>,
                      active: bool,
                      accent: Color,
                      on_toggle: fn(&mut AppState, &mut Tx)| {
        let mut left = row().items_center().gap(space::SM).child(
            el().size(size::STATUS_DOT, size::STATUS_DOT)
                .radius(radius::circle(size::STATUS_DOT))
                .fill(if active { accent } else { theme.border_strong })
                .mark(MARK_FLAT)
                .a11y_hidden(),
        );
        left = left.child(
            text(label)
                .font(if active {
                    ty::control_label_medium(k)
                } else {
                    ty::control_label(k)
                })
                .color(if active { theme.ink } else { theme.ink_muted }),
        );

        let mut right = row().items_center().gap(space::SM);
        if let Some(sc) = shortcut {
            right = right.child(text(sc).font(ty::mono_micro(k)).color(theme.ink_faint));
        }
        right = right.child(
            StudioSwitch::new(format!("{key}-sw"), label, active)
                .compact(true)
                .passive(true)
                .build(theme),
        );

        row()
            .key(key)
            .role("menuitemcheckbox")
            .label(label)
            .checked(active)
            .focusable(true)
            .focus_ring(
                crate::ui::focus::WIDTH,
                crate::ui::focus::INSET,
                crate::ui::focus::color(theme),
            )
            .w_full()
            .h(size::ACTION_PILL_H)
            .px(space::SM)
            .items_center()
            .justify_between()
            .radius(theme.pill_radius)
            .continuous_corners()
            .hover(theme.recessed_hover)
            .child(left)
            .child(right)
            .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                if s.appearance.haptics {
                    tx.haptic(rune::Haptic::Selection);
                }
                on_toggle(s, tx);
            })
    };

    let body = match s.overlays_popover_tab {
        OverlaysPopoverTab::Overlays => {
            let grid_active = (s.camera.crop_mode || s.camera.grid_overlay_always)
                && s.recipe.geometry.grid != CompositionGrid::None;
            let grid_label = if grid_active {
                s.recipe.geometry.grid.label()
            } else {
                "Off"
            };
            let mask_red_key = s.shortcuts.display_key(ShortcutAction::RedMaskOverlay);
            let mask_hint = format!("{mask_red_key} / ⌥{mask_red_key}");
            let loupe_key = s.shortcuts.display_key(ShortcutAction::Loupe);

            let mask_seg = StudioSegmented::new(
                "ov-mask-mode",
                s.camera.mask_overlay_mode,
                vec![
                    StudioSegment::new(0i32, "Off"),
                    StudioSegment::new(1i32, "Red"),
                    StudioSegment::new(2i32, "Gray"),
                ],
            )
            .compact(true)
            .full_width(true)
            .aria_label("Mask overlay mode")
            .on_select(|s: &mut AppState, mode, tx| {
                s.camera.mask_overlay_mode = mode;
                s.bump_chrome_rev();
                s.sync_window_state(tx);
            })
            .build(theme);

            let grid_row =
                row()
                    .key("ov-grid")
                    .role("button")
                    .label("Cycle composition grid")
                    .help("Click to cycle composition grid overlays")
                    .focusable(true)
                    .press_scale(0.99)
                    .w_full()
                    .h(size::ACTION_PILL_H)
                    .px(space::SM)
                    .items_center()
                    .justify_between()
                    .radius(theme.pill_radius)
                    .continuous_corners()
                    .hover(theme.recessed_hover)
                    .child(
                        row()
                            .items_center()
                            .gap(space::SM)
                            .child(
                                el().size(size::STATUS_DOT, size::STATUS_DOT)
                                    .radius(radius::circle(size::STATUS_DOT))
                                    .fill(if grid_active {
                                        color::mask_guide_primary()
                                    } else {
                                        theme.border_strong
                                    })
                                    .mark(MARK_FLAT)
                                    .a11y_hidden(),
                            )
                            .child(
                                text("Composition Grid")
                                    .font(if grid_active {
                                        ty::control_label_medium(k)
                                    } else {
                                        ty::control_label(k)
                                    })
                                    .color(if grid_active {
                                        theme.ink
                                    } else {
                                        theme.ink_muted
                                    }),
                            ),
                    )
                    .child(
                        row()
                            .items_center()
                            .gap(space::XS)
                            .px(space::SM)
                            .h(22.0)
                            .radius(theme.thumb_radius)
                            .continuous_corners()
                            .fill(if grid_active {
                                theme.accent_soft
                            } else {
                                theme.recessed_bg
                            })
                            .child(text(grid_label).font(ty::badge_label(k)).color(
                                if grid_active {
                                    theme.accent
                                } else {
                                    theme.ink_muted
                                },
                            ))
                            .child(
                                icon(&icons::CHEVRON_RIGHT, size::ICON_XS)
                                    .color(if grid_active {
                                        theme.accent
                                    } else {
                                        theme.ink_faint
                                    })
                                    .a11y_hidden(),
                            ),
                    )
                    .on_press(|s: &mut AppState, tx: &mut rune::Tx| {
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
                    });

            let soft_proof_on = s.camera.soft_proof.is_active();
            let mut proof_section = col()
                .w_full()
                .gap(space::XS)
                .child(group_title("Soft Proofing", None))
                .child(switch_row(
                    "ov-soft-proof",
                    "Soft Proof",
                    None,
                    soft_proof_on,
                    theme.accent,
                    |s, tx| s.toggle_soft_proof_tx(tx),
                ));

            if soft_proof_on {
                proof_section = proof_section.child(
                    col()
                        .w_full()
                        .padding(space::XS)
                        .gap(space::XXS)
                        .radius(theme.control_radius)
                        .continuous_corners()
                        .fill(theme.recessed_bg)
                        .mark(MARK_FLAT)
                        .child(crate::proof_ui::proof_space_row(s, k))
                        .child(switch_row(
                            "ov-gamut-warning",
                            "Gamut Warning",
                            None,
                            s.camera.soft_proof.gamut_warning,
                            color::gamut_warning(),
                            |s, tx| s.toggle_gamut_warning_tx(tx),
                        )),
                );
            }

            col()
                .w_full()
                .gap(space::SM)
                .child(
                    col()
                        .w_full()
                        .gap(space::XXS)
                        .child(group_title(
                            "Diagnostics",
                            (active_count > 0).then(|| format!("{active_count} active")),
                        ))
                        .child(switch_row(
                            "ov-clipping",
                            "Exposure Clipping",
                            Some("⌘E".to_owned()),
                            s.camera.exposure_warning,
                            theme.danger,
                            |s, tx| s.toggle_exposure_warning_tx(tx),
                        ))
                        .child(switch_row(
                            "ov-focus-mask",
                            "Focus Mask",
                            Some("⌘M".to_owned()),
                            s.camera.focus_mask,
                            theme.green,
                            |s, tx| s.toggle_focus_mask_tx(tx),
                        ))
                        .child(switch_row(
                            "ov-loupe",
                            "GPU Loupe",
                            Some(loupe_key),
                            s.camera.loupe_enabled,
                            theme.accent,
                            |s, tx| s.toggle_loupe_tx(tx),
                        )),
                )
                .child(studio_hairline(theme))
                .child(
                    col()
                        .w_full()
                        .gap(space::XS)
                        .child(group_title("Masks & Grid", Some(mask_hint)))
                        .child(mask_seg)
                        .child(grid_row),
                )
                .child(studio_hairline(theme))
                .child(proof_section)
        }
        OverlaysPopoverTab::ViewLight => {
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

            let shadows_enabled = s.appearance.ambient_lighting.is_enabled();
            let shadows_seg = StudioSegmented::new(
                "overlays-ambient-shadows",
                s.appearance.ambient_shadows,
                vec![
                    StudioSegment::new(AmbientShadowMode::Off, "Off"),
                    StudioSegment::new(AmbientShadowMode::Soft, "Soft"),
                    StudioSegment::new(AmbientShadowMode::Deep, "Deep"),
                ],
            )
            .compact(true)
            .full_width(true)
            .disabled(!shadows_enabled)
            .aria_label("Ambient shadow depth")
            .on_select(|s: &mut AppState, mode, tx| {
                s.set_ambient_shadows_tx(mode, tx);
            })
            .build(theme);

            let labeled_control = |title: &'static str, hint: Option<&'static str>, control: El| {
                let mut hdr = row()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .px(space::XXS)
                    .child(
                        text(title)
                            .font(ty::control_label_medium(k))
                            .color(theme.ink),
                    );
                if let Some(h) = hint {
                    hdr = hdr.child(text(h).font(ty::caption(k)).color(theme.ink_faint));
                }
                col().w_full().gap(space::XS).child(hdr).child(control)
            };

            let shadows_group = labeled_control(
                "Ambient Shadows",
                Some(if shadows_enabled {
                    "Decoupled from glow"
                } else {
                    "Light is off"
                }),
                shadows_seg,
            );

            let settings_link = row()
                .key("overlays-open-appearance-settings")
                .role("button")
                .label("Open Appearance & Style Lab Settings")
                .help("Customize accent, corners, card surfaces, and slider ergonomics (⌘,)")
                .focusable(true)
                .press_scale(0.99)
                .w_full()
                .h(size::ACTION_PILL_H)
                .px(space::SM)
                .items_center()
                .justify_between()
                .radius(theme.pill_radius)
                .continuous_corners()
                .hover(theme.recessed_hover)
                .child(
                    row()
                        .items_center()
                        .gap(space::SM)
                        .child(
                            icon(&icons::SETTINGS_GEAR, size::ICON_SM)
                                .color(theme.ink_muted)
                                .a11y_hidden(),
                        )
                        .child(
                            text("Appearance & Style Lab…")
                                .font(ty::control_label(k))
                                .color(theme.ink),
                        ),
                )
                .child(
                    row()
                        .items_center()
                        .gap(space::XS)
                        .child(StudioKeycap::new("⌘,").compact(true).build(theme))
                        .child(
                            icon(&icons::CHEVRON_RIGHT, size::ICON_XS)
                                .color(theme.ink_faint)
                                .a11y_hidden(),
                        ),
                )
                .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.open_appearance_settings_tx(tx));

            col()
                .w_full()
                .gap(space::MD)
                .child(labeled_control("Theme", None, appearance_seg))
                .child(labeled_control("Canvas Mat", None, mat_seg))
                .child(studio_hairline(theme))
                .child(labeled_control(
                    "Photo Light",
                    Some("Glow & bevel rims"),
                    ambient_seg,
                ))
                .child(shadows_group)
                .child(studio_hairline(theme))
                .child(settings_link)
        }
    };

    let card = StudioTheme::apply_shadows(
        col()
            .key("overlays-popover-card")
            .role("menu")
            .label("Overlays, diagnostics, and studio lighting")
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
            .gap(space::MD)
            .radius(theme.card_radius)
            .continuous_corners()
            .backdrop_blur(size::HUD_BLUR_STRONG)
            .fill(theme.popover_bg)
            .child(tab_switcher)
            .child(body),
        &theme.card_shadows,
    );

    scrim_tx("overlays-popover-scrim", |s: &mut AppState, _| {
        s.overlays_popover_open = false;
    })
    .fill(Color::TRANSPARENT)
    .child(card)
}
