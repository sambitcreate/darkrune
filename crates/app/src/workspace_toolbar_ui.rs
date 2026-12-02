//! Customizable macOS Tahoe titlebar clusters, iOS-style jiggle + horizontal drag-to-reorder
//! in Workspace Edit Mode, and the frosted `+ Add Toolbar Item` popover overlay.

use std::f32::consts::PI;

use darkrune_core::{CustomButtonSpec, ToolbarItemId};
use rune::{
    Align, Anim, Color, Cursor, Curve, Drag, Easing, El, Haptic, Phase, Side, Spring, Transition,
    Tx, Vec2, col, el, icon, row, text,
};
use rune_kit::{Kit, scrim_tx};
use rune_theme_opencode::icons;

use crate::scroller::darkroom_vscroll;
use crate::state::{AppState, ShortcutAction, WorkspaceMode};
use crate::tokens::{self, POPOVER_OPEN_SECS, border, color, radius, size, space, ty};
use crate::ui::lighting::{MARK_CONTROL, MARK_FLAT, MARK_PILL};
use crate::ui::{
    CardSurface, ICON_MINUS, ICON_MOON, ICON_PLUS, ICON_SUN, StudioButton, StudioButtonVariant,
    StudioIconButton, StudioSegment, StudioSegmented, StudioTheme, studio_hairline,
    studio_v_divider,
};
use crate::workspace_actions::{
    all_catalog_actions, custom_action_default_icon, custom_action_label, execute_custom_action_tx,
    is_custom_action_active, workspace_icon,
};
use crate::workspace_state::{WorkspaceDragTarget, jiggle_pose, jiggle_seed};

/// Builds the customizable `(center, right)` clusters for `top_toolbar`.
pub fn render_toolbar_clusters(s: &AppState, k: &Kit) -> (El, El) {
    let theme = tokens::active_theme();
    let edit_mode = s.workspace.edit_mode;

    let mut center = row()
        .key("toolbar-center")
        .items_center()
        .gap(if edit_mode {
            space::XS
        } else {
            space::PILL_GAP
        })
        .no_window_drag();

    if !edit_mode {
        let mode_switcher = StudioSegmented::new(
            "toolbar-mode-seg",
            s.workspace_mode(),
            vec![
                StudioSegment::new(WorkspaceMode::Studio, "Studio"),
                StudioSegment::new(WorkspaceMode::Develop, "Develop"),
            ],
        )
        .compact(true)
        .equal_width(false)
        .aria_label("Workspace mode: Studio or Develop")
        .on_select(|s: &mut AppState, mode, tx| {
            s.set_workspace_mode_tx(mode, tx);
        })
        .build(theme);
        center = center.child(mode_switcher);
        if !s.workspace.config.toolbar_center.is_empty() {
            center = center.child(studio_v_divider(theme, size::DIVIDER_TOOLBAR_H));
        }
    }

    for (idx, item) in s.workspace.config.toolbar_center.iter().enumerate() {
        center = center.child(wrap_toolbar_item(s, k, theme, item, false, idx));
    }

    let mut right = row()
        .key("toolbar-right")
        .items_center()
        .gap(if edit_mode {
            space::XS
        } else {
            space::PILL_GAP
        })
        .no_window_drag();

    for (idx, item) in s.workspace.config.toolbar_right.iter().enumerate() {
        right = right.child(wrap_toolbar_item(s, k, theme, item, true, idx));
    }

    if edit_mode {
        let open = s.workspace.add_toolbar_picker_open;
        let add_btn = StudioButton::new("Add")
            .key("btn-toolbar-add-item")
            .variant(StudioButtonVariant::Secondary)
            .icon(&ICON_PLUS)
            .compact(true)
            .active(open)
            .help("Add built-in controls or quick actions to the toolbar")
            .on_press_tx(|s: &mut AppState, tx| {
                let next = !s.workspace.add_toolbar_picker_open;
                s.set_add_toolbar_picker_open(next);
                if s.appearance.haptics {
                    tx.haptic(Haptic::Selection);
                }
            })
            .build(theme);
        right = right.child(add_btn);
    }

    (center, right)
}

fn wrap_toolbar_item(
    s: &AppState,
    k: &Kit,
    theme: &StudioTheme,
    item: &ToolbarItemId,
    cluster_right: bool,
    index: usize,
) -> El {
    let inner = render_toolbar_item(s, k, theme, item);
    if !s.workspace.edit_mode {
        return inner;
    }

    let item_key = item.item_key();
    let is_dragging = s.workspace.is_dragging_id(&item_key);
    let drag_dx = s.workspace.drag_visual_delta(&item_key).unwrap_or(0.0);
    let drag_cursor = if is_dragging {
        Cursor::Grabbing
    } else {
        Cursor::Grab
    };

    let key_for_drag = item_key.clone();
    let make_drag_handler = move || {
        let id = key_for_drag.clone();
        move |s: &mut AppState, d: &mut Drag, tx: &mut Tx| match d.phase {
            Phase::Down => s.start_workspace_drag(WorkspaceDragTarget::ToolbarItem {
                cluster_right,
                index,
                id: id.clone(),
            }),
            Phase::Move => {
                s.update_workspace_drag_tx(d.dx, tx);
                tx.instant();
            }
            Phase::Up => s.end_workspace_drag_tx(d.cancelled(), tx),
        }
    };

    // Transparent hit-shield over the toolbar control face so grabbing anywhere drags
    // smoothly and never fires Settings/Export/Overlays/Zoom clicks during Edit Mode.
    let shielded_inner = el().child(inner).child(
        el().key(format!("ws-tb-shield-{item_key}"))
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .cursor(drag_cursor)
            .on_drag(make_drag_handler()),
    );

    let remove_btn = row()
        .key(format!("ws-tb-rm-{item_key}"))
        .role("button")
        .label("Remove toolbar item")
        .help("Remove from toolbar")
        .cursor(Cursor::Default)
        .size(15.0, 15.0)
        .center()
        .radius(radius::circle(15.0))
        .fill(theme.danger_bg)
        .hover(theme.danger.alpha(0.28))
        .border(border::HAIRLINE, theme.danger.alpha(0.45))
        .mark(MARK_CONTROL)
        .child(icon(&ICON_MINUS, 8.5).color(theme.danger).a11y_hidden())
        .on_press_tx(move |s: &mut AppState, tx| {
            s.remove_toolbar_item_tx(cluster_right, index, tx);
        });

    let key_for_layout = item_key.clone();
    let shell = row()
        .key(format!("ws-tb-wrap-{item_key}"))
        .items_center()
        .gap(2.0)
        .px(2.0)
        .py(1.0)
        .radius(theme.pill_radius)
        .continuous_corners()
        .fill(if is_dragging {
            theme.accent_soft
        } else {
            theme.recessed_bg.alpha(0.55)
        })
        .border(
            if is_dragging {
                border::ACTIVE
            } else {
                border::HAIRLINE
            },
            if is_dragging {
                theme.accent
            } else {
                theme.border_strong
            },
        )
        .cursor(drag_cursor)
        .child(shielded_inner)
        .child(remove_btn)
        .on_layout_tx(move |s: &mut AppState, rect, tx| {
            s.workspace.record_item_rect(&key_for_layout, rect);
            tx.live_only();
        })
        .on_drag(make_drag_handler());

    if is_dragging {
        shell
            .raise()
            .origin(0.5, 0.5)
            .scale(1.03)
            .scale_motion(Spring::new(0.16, 0.0))
            .offset(drag_dx, 0.0)
            .offset_motion(Anim::INSTANT)
    } else {
        let pose = jiggle_pose(
            s.workspace.jiggle_time,
            jiggle_seed(&item_key),
            1.15,
            0.0,
            0.55,
        );
        shell
            .matched(format!("ws-tb-match-{item_key}"))
            .matched_in_place()
            .matched_motion(Spring::new(0.22, 0.06))
            .origin(0.5, 0.5)
            .rotate(pose.angle_rad)
            .rotate_motion(Anim::INSTANT)
            .offset(0.0, pose.dy)
            .offset_motion(Anim::INSTANT)
    }
}

fn render_toolbar_item(s: &AppState, k: &Kit, theme: &StudioTheme, item: &ToolbarItemId) -> El {
    match item {
        ToolbarItemId::ZoomControl => render_zoom_control(s, theme),
        ToolbarItemId::CompareSplit => render_compare_btn(s, theme),
        ToolbarItemId::ThemeToggle => render_theme_btn(theme),
        ToolbarItemId::OverlaysMenu => render_overlays_btn(s, k, theme),
        ToolbarItemId::GridBrowser => render_grid_btn(s, theme),
        ToolbarItemId::Settings => render_settings_btn(s, k, theme),
        ToolbarItemId::Export => render_export_btn(theme),
        ToolbarItemId::CustomAction { button } => render_custom_action_btn(s, theme, button),
    }
}

fn render_zoom_control(s: &AppState, theme: &StudioTheme) -> El {
    let zoom_sel: Option<u8> = s.camera.active_zoom_detent().map(|i| i as u8);

    StudioSegmented::new(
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
        Some(0) => s.reset_zoom_to_fit(),
        Some(1) => {
            let anchor = s.toolbar_zoom_anchor_uv();
            s.zoom_to_preset_at(1.5, anchor);
        }
        Some(2) => {
            let anchor = s.toolbar_zoom_anchor_uv();
            s.zoom_to_preset_at(2.0, anchor);
        }
        _ => {}
    })
    .build(theme)
}

fn render_compare_btn(s: &AppState, theme: &StudioTheme) -> El {
    let compare_key = s.shortcuts.display_key(ShortcutAction::CompareSplit);
    StudioButton::new("Compare")
        .key("btn-toolbar-compare")
        .variant(StudioButtonVariant::Secondary)
        .icon(&icons::SPLIT)
        .active(s.camera.split_compare)
        .help(format!(
            "Toggle Before / After split compare ({compare_key})"
        ))
        .on_press_tx(|s: &mut AppState, tx| {
            s.camera.split_compare = !s.camera.split_compare;
            s.sync_window_state(tx);
        })
        .build(theme)
}

fn render_theme_btn(theme: &StudioTheme) -> El {
    let current_dark = theme.dark;
    StudioIconButton::new(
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
    .build(theme)
}

fn render_overlays_btn(s: &AppState, k: &Kit, theme: &StudioTheme) -> El {
    let active_overlays = s.active_overlay_count();
    let overlays_open = s.overlays_popover_open;
    let mut overlays_btn = row()
        .key("btn-overlays-popover")
        .role("button")
        .label("Overlays and diagnostic toggles")
        .help("Toggle Overlays, Canvas Mat & Ambient Image Lighting")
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
        });
    if overlays_open {
        overlays_btn = overlays_btn.border(border::HAIRLINE, theme.accent.alpha(0.38));
    } else if active_overlays > 0 {
        overlays_btn = overlays_btn.border(border::HAIRLINE, color::mask_guide_primary());
    } else {
        match theme.cfg.card_surface {
            CardSurface::Shadow => {}
            CardSurface::Filled => {
                overlays_btn = overlays_btn.border(border::HAIRLINE, theme.border);
            }
            CardSurface::Outline => {
                overlays_btn = overlays_btn.border(border::REGULAR, theme.border_strong);
            }
        }
    }
    overlays_btn = overlays_btn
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
                .mark(MARK_FLAT)
                .child(
                    text(format!("{active_overlays}"))
                        .font(ty::badge_label(k))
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
    if overlays_open || theme.cfg.card_surface != CardSurface::Shadow {
        overlays_btn.mark(MARK_PILL)
    } else {
        StudioTheme::apply_shadows(overlays_btn, &theme.pill_shadows).mark(MARK_PILL)
    }
}

fn render_grid_btn(s: &AppState, theme: &StudioTheme) -> El {
    let grid_key = s.shortcuts.display_key(ShortcutAction::GridBrowser);
    StudioButton::new("Grid")
        .key("btn-toolbar-grid")
        .variant(StudioButtonVariant::Secondary)
        .icon(&icons::GRID_PLUS)
        .active(s.show_grid_browser)
        .help(format!(
            "Toggle multi-column Grid Browser view ({grid_key})"
        ))
        .on_press_tx(|s: &mut AppState, tx| s.toggle_grid_browser_tx(tx))
        .build(theme)
}

fn render_settings_btn(s: &AppState, k: &Kit, theme: &StudioTheme) -> El {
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
        });
    if s.show_settings {
        settings_btn = settings_btn.border(border::HAIRLINE, theme.accent.alpha(0.38));
    } else {
        match theme.cfg.card_surface {
            CardSurface::Shadow => {}
            CardSurface::Filled => {
                settings_btn = settings_btn.border(border::HAIRLINE, theme.border);
            }
            CardSurface::Outline => {
                settings_btn = settings_btn.border(border::REGULAR, theme.border_strong);
            }
        }
    }
    settings_btn = settings_btn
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
                .mark(MARK_FLAT)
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
    if s.show_settings || theme.cfg.card_surface != CardSurface::Shadow {
        settings_btn.mark(MARK_PILL)
    } else {
        StudioTheme::apply_shadows(settings_btn, &theme.pill_shadows).mark(MARK_PILL)
    }
}

fn render_export_btn(theme: &StudioTheme) -> El {
    StudioButton::new("Export")
        .key("btn-toolbar-export")
        .variant(StudioButtonVariant::PrimaryCta)
        .icon(&icons::SHARE)
        .help("Open Multi-Recipe Export view (⌘⇧E)")
        .on_press_tx(|s: &mut AppState, tx| {
            let next = !s.show_export;
            s.set_show_export_tx(next, tx);
        })
        .build(theme)
}

fn render_custom_action_btn(s: &AppState, theme: &StudioTheme, button: &CustomButtonSpec) -> El {
    let label = button
        .label
        .clone()
        .unwrap_or_else(|| custom_action_label(&button.action));
    let ic = workspace_icon(
        button
            .icon
            .unwrap_or_else(|| custom_action_default_icon(&button.action)),
    );
    let active = is_custom_action_active(s, &button.action);
    let action = button.action.clone();
    StudioButton::new(label.clone())
        .key(format!("btn-toolbar-custom-{}", button.id))
        .variant(StudioButtonVariant::Secondary)
        .icon(ic)
        .compact(true)
        .active(active)
        .help(label)
        .on_press_tx(move |s: &mut AppState, tx| {
            execute_custom_action_tx(s, &action, tx);
        })
        .build(theme)
}

/// Frosted overlay popover anchored below `+ Add` in Edit Mode to restore hidden built-ins
/// or add custom action / preset pills to the toolbar.
pub fn add_toolbar_popover_overlay(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();

    let present_keys: std::collections::HashSet<String> = s
        .workspace
        .config
        .toolbar_center
        .iter()
        .chain(&s.workspace.config.toolbar_right)
        .map(ToolbarItemId::item_key)
        .collect();

    let hidden_builtins: Vec<ToolbarItemId> = ToolbarItemId::all_builtins()
        .into_iter()
        .filter(|item| !present_keys.contains(&item.item_key()))
        .collect();

    let mut list = col().w_full().gap(space::XS);
    if !hidden_builtins.is_empty() {
        list = list.child(
            text("Restore Built-In Controls")
                .font(ty::group_label(k))
                .color(theme.ink_faint),
        );
        for item in hidden_builtins {
            let label = item.builtin_label().unwrap_or("Control").to_owned();
            let key = item.item_key();
            let right_cluster = !matches!(
                item,
                ToolbarItemId::ZoomControl | ToolbarItemId::CompareSplit
            );
            let item_clone = item.clone();
            list = list.child(
                row()
                    .key(format!("add-tb-builtin-{key}"))
                    .role("button")
                    .label(format!("Restore {label}"))
                    .cursor(Cursor::Default)
                    .w_full()
                    .h(30.0)
                    .px(space::MD)
                    .items_center()
                    .justify_between()
                    .radius(theme.pill_radius)
                    .continuous_corners()
                    .hover(theme.recessed_hover)
                    .child(text(label).font(ty::control_label(k)).color(theme.ink))
                    .child(
                        icon(&ICON_PLUS, size::ICON_SM)
                            .color(theme.accent)
                            .a11y_hidden(),
                    )
                    .on_press_tx(move |s: &mut AppState, tx| {
                        s.add_toolbar_item_tx(right_cluster, item_clone.clone(), tx);
                    }),
            );
        }
        list = list.child(studio_hairline(theme));
    }

    list = list.child(
        text("Quick Actions & Style Presets")
            .font(ty::group_label(k))
            .color(theme.ink_faint),
    );
    for action in all_catalog_actions() {
        let label = custom_action_label(&action);
        let ic = workspace_icon(custom_action_default_icon(&action));
        let slug = action.slug();
        let added_count = s
            .workspace
            .config
            .toolbar_center
            .iter()
            .chain(&s.workspace.config.toolbar_right)
            .filter(|it| matches!(it, ToolbarItemId::CustomAction { button } if button.action == action))
            .count();
        let action_clone = action.clone();
        let mut trailing = row().items_center().gap(space::XS);
        if added_count > 0 {
            trailing = trailing.child(
                text(format!("×{added_count}"))
                    .font(ty::mono_micro(k))
                    .color(theme.accent),
            );
        }
        trailing = trailing.child(
            icon(&ICON_PLUS, size::ICON_SM)
                .color(theme.accent)
                .a11y_hidden(),
        );
        list = list.child(
            row()
                .key(format!("add-tb-action-{slug}"))
                .role("button")
                .label(format!("Add {label} to toolbar"))
                .cursor(Cursor::Default)
                .w_full()
                .h(30.0)
                .px(space::MD)
                .items_center()
                .justify_between()
                .radius(theme.pill_radius)
                .continuous_corners()
                .hover(theme.recessed_hover)
                .child(
                    row()
                        .items_center()
                        .gap(space::SM)
                        .min_w(0.0)
                        .shrink()
                        .child(icon(ic, size::ICON_SM).color(theme.ink_muted).a11y_hidden())
                        .child(
                            text(label)
                                .font(ty::control_label(k))
                                .color(theme.ink)
                                .truncate_fade(),
                        ),
                )
                .child(trailing)
                .on_press_tx(move |s: &mut AppState, tx| {
                    s.add_toolbar_item_tx(
                        true,
                        ToolbarItemId::CustomAction {
                            button: CustomButtonSpec {
                                id: String::new(),
                                label: None,
                                icon: None,
                                action: action_clone.clone(),
                            },
                        },
                        tx,
                    );
                }),
        );
    }

    let reset_btn = StudioButton::new("Reset Toolbar")
        .key("btn-popover-reset-toolbar")
        .variant(StudioButtonVariant::Ghost)
        .compact(true)
        .on_press_tx(|s: &mut AppState, tx| s.reset_toolbar_tx(tx))
        .build(theme);

    let card = StudioTheme::apply_shadows(
        col()
            .key("add-toolbar-popover-card")
            .role("dialog")
            .label("Add Toolbar Item")
            .anchored_fit(
                "btn-toolbar-add-item",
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
            .w(284.0)
            .max_h(390.0)
            .padding(space::CARD_PAD)
            .gap(space::ROW_GAP)
            .radius(theme.card_radius)
            .continuous_corners()
            .backdrop_blur(size::HUD_BLUR_STRONG)
            .fill(theme.popover_bg)
            .border(border::HAIRLINE, theme.border_strong)
            .on_press(|_: &mut AppState| {})
            .child(
                row()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        text("Add Toolbar Item")
                            .font(ty::section_header(k))
                            .color(theme.ink),
                    )
                    .child(reset_btn),
            )
            .child(studio_hairline(theme))
            .child(col().w_full().h(300.0).min_h(0.0).child(darkroom_vscroll(
                "add-toolbar-scroll",
                k,
                list,
            ))),
        &theme.card_shadows,
    );

    scrim_tx("add-toolbar-popover-scrim", |s: &mut AppState, _| {
        s.set_add_toolbar_picker_open(false);
    })
    .fill(Color::TRANSPARENT)
    .child(card)
}
