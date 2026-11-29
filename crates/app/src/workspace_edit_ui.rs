//! Floating frosted Edit Mode overlays for Rune Darkroom:
//! 1. Top-center `"Editing Workspace"` frosted HUD bar (`Done`, `New Panel`, `Left/Right`, `Reset`).
//! 2. Add Tool & Action Picker modal (33 tools grouped by category + Quick Actions & Built-In Presets).
//! 3. Create / Edit Custom Panel modal (`TextInput` name + 16-icon visual `WorkspaceIconId` grid).
//!
//! All overlays carry `MARK_OVERLAY` and use `.backdrop_blur(...)` safely above the lit chrome pass.

use std::collections::HashSet;

use rune::{
    Color, Cursor, El, Haptic, Key, KeyEvent, Transition, col, el, icon, row, text, text_input,
};
use rune_editor_core::{
    BuiltInTabId, CustomButtonAction, CustomPanelItem, InspectorSide, ToolCardId, WorkspaceIconId,
};
use rune_kit::Kit;
use rune_theme_opencode::icons;

use crate::scroller::darkroom_vscroll;
use crate::state::AppState;
use crate::tokens::{self, border, radius, size, space, ty};
use crate::ui::lighting::MARK_OVERLAY;
use crate::ui::{
    ICON_PLUS, StudioButton, StudioButtonVariant, StudioIconButton, StudioTheme, studio_hairline,
    studio_v_divider,
};
use crate::workspace_actions::{
    all_catalog_actions, custom_action_default_icon, custom_action_label, workspace_icon,
};
use crate::workspace_state::{ActiveInspectorPanel, PanelEditorState, tab_to_builtin};

/// Top-center frosted `"Editing Workspace"` HUD bar (mounted below toasts/modals).
pub fn edit_mode_hud_overlay(s: &AppState, k: &Kit, win_size: (f32, f32)) -> Option<El> {
    if s.workspace.edit_mode && !s.show_settings && !s.show_export && !s.show_grid_browser {
        Some(editing_hud_bar(s, k, win_size))
    } else {
        None
    }
}

/// Workspace Edit Mode modal dialogs (mounted above toasts and floating info popovers).
pub fn edit_mode_modal_overlays(s: &AppState, k: &Kit, win_size: (f32, f32)) -> Vec<El> {
    let mut overlays = Vec::new();
    if s.workspace.add_tool_picker_open {
        overlays.push(add_tool_picker_modal(s, k, win_size));
    }
    if let Some(editor) = &s.workspace.panel_editor {
        overlays.push(panel_editor_modal(s, k, editor, win_size));
    }
    overlays
}

/// Top-center frosted `"Editing Workspace"` HUD bar centered over the photo stage
/// so it never collides with the Left- or Right-docked inspector header.
fn editing_hud_bar(s: &AppState, k: &Kit, win_size: (f32, f32)) -> El {
    let theme = tokens::active_theme();
    let side = s.workspace.config.inspector_side;
    let next_side = match side {
        InspectorSide::Left => InspectorSide::Right,
        InspectorSide::Right => InspectorSide::Left,
    };
    let dock_label = match side {
        InspectorSide::Left => "Dock: Left",
        InspectorSide::Right => "Dock: Right",
    };

    let insp_w = if s.show_inspector {
        s.inspector_w
            .clamp(size::INSPECTOR_MIN_W, size::INSPECTOR_MAX_W)
    } else {
        0.0
    };
    let (stage_left, stage_w) = match side {
        InspectorSide::Left => (insp_w, (win_size.0 - insp_w).max(320.0)),
        InspectorSide::Right => (0.0, (win_size.0 - insp_w).max(320.0)),
    };
    let hud_w = (stage_w - 24.0)
        .clamp(440.0, 520.0)
        .min((win_size.0 - 16.0).max(320.0));
    let hud_x =
        (stage_left + (stage_w - hud_w) * 0.5).clamp(8.0, (win_size.0 - hud_w - 8.0).max(8.0));
    let hud_y = size::TITLEBAR_H + 10.0;

    let status_cluster = row()
        .items_center()
        .gap(space::SM)
        .child(
            el().size(7.0, 7.0)
                .radius(radius::circle(7.0))
                .fill(theme.accent)
                .a11y_hidden(),
        )
        .child(
            text("Editing Workspace")
                .font(ty::control_label_medium(k))
                .color(theme.ink),
        );

    let bar = StudioTheme::apply_shadows(
        row()
            .key("ws-edit-hud")
            .role("toolbar")
            .label("Workspace editing controls")
            .absolute(hud_x, hud_y)
            .w(hud_w)
            .h(40.0)
            .px(space::XL)
            .items_center()
            .justify_between()
            .gap(space::SM)
            .radius(theme.card_radius)
            .continuous_corners()
            .backdrop_blur(size::HUD_BLUR_STRONG)
            .fill(theme.hud_bg)
            .border(border::HAIRLINE, theme.hud_border)
            .transition(Transition::scale(0.97))
            .motion(tokens::PANEL_SPRING)
            .child(status_cluster)
            .child(studio_v_divider(theme, 16.0))
            .child(
                row()
                    .items_center()
                    .gap(space::XS)
                    .child(
                        StudioButton::new("New Panel")
                            .key("btn-hud-new-panel")
                            .icon(&ICON_PLUS)
                            .variant(StudioButtonVariant::Secondary)
                            .compact(true)
                            .help("Create a custom tool panel")
                            .on_press_tx(|s: &mut AppState, tx| s.open_new_panel_editor_tx(tx))
                            .build(theme),
                    )
                    .child(
                        StudioButton::new(dock_label)
                            .key("btn-hud-flip-dock")
                            .variant(StudioButtonVariant::Ghost)
                            .compact(true)
                            .help("Switch inspector between Left and Right side")
                            .on_press_tx(move |s: &mut AppState, tx| {
                                s.set_inspector_side_tx(next_side, tx);
                            })
                            .build(theme),
                    )
                    .child(
                        StudioButton::new("Reset")
                            .key("btn-hud-reset-ws")
                            .variant(StudioButtonVariant::Ghost)
                            .compact(true)
                            .help("Reset workspace panels, cards & toolbar to defaults")
                            .on_press_tx(|s: &mut AppState, tx| {
                                s.reset_workspace_layout_tx(tx);
                            })
                            .build(theme),
                    )
                    .child(
                        StudioButton::new("Done")
                            .key("btn-hud-done-edit")
                            .variant(StudioButtonVariant::PrimaryCta)
                            .compact(true)
                            .help("Finish editing workspace (Esc)")
                            .on_press_tx(|s: &mut AppState, tx| {
                                s.set_workspace_edit_mode_tx(false, tx);
                            })
                            .build(theme),
                    ),
            ),
        &theme.card_shadows,
    );

    bar.mark(MARK_OVERLAY)
}

fn active_panel_display_name(s: &AppState) -> String {
    match s.resolved_active_panel() {
        ActiveInspectorPanel::BuiltIn(tab) => tab_to_builtin(tab).label().to_owned(),
        ActiveInspectorPanel::Custom(_) => s
            .workspace
            .active_custom_panel()
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "Custom Panel".to_owned()),
    }
}

fn existing_cards_in_active_panel(s: &AppState) -> HashSet<ToolCardId> {
    match s.resolved_active_panel() {
        ActiveInspectorPanel::BuiltIn(tab) => s
            .workspace
            .config
            .cards_for_tab(tab_to_builtin(tab))
            .into_iter()
            .collect(),
        ActiveInspectorPanel::Custom(_) => s
            .workspace
            .active_custom_panel()
            .map(|p| {
                p.items
                    .iter()
                    .filter_map(|it| match it {
                        CustomPanelItem::Tool { card } => Some(*card),
                        CustomPanelItem::Action { .. } => None,
                    })
                    .collect()
            })
            .unwrap_or_default(),
    }
}

fn close_add_tool_picker_tx(s: &mut AppState, tx: &mut rune::Tx) {
    s.set_add_tool_picker_open(false);
    if s.workspace.edit_mode && !rune::tooling::is_headless() {
        tx.wake_after(std::time::Duration::from_millis(8));
    }
}

fn close_panel_editor_tx(s: &mut AppState, tx: &mut rune::Tx) {
    s.close_panel_editor();
    if s.workspace.edit_mode && !rune::tooling::is_headless() {
        tx.wake_after(std::time::Duration::from_millis(8));
    }
}

fn two_col_section<T>(
    title: impl Into<String>,
    items: &[T],
    k: &Kit,
    theme: &StudioTheme,
    mut build_tile: impl FnMut(&T) -> El,
) -> El {
    let mut group = col().w_full().gap(space::SM).child(
        text(title.into())
            .font(ty::section_header(k))
            .color(theme.ink_muted),
    );
    for chunk in items.chunks(2) {
        let mut r = row().w_full().gap(space::SM);
        for item in chunk {
            r = r.child(build_tile(item));
        }
        if chunk.len() == 1 {
            r = r.child(el().grow(1.0).min_w(0.0).a11y_hidden());
        }
        group = group.child(r);
    }
    group
}

/// Frosted modal picker listing all 33 tools grouped by category plus Quick Actions & Presets.
fn add_tool_picker_modal(s: &AppState, k: &Kit, win_size: (f32, f32)) -> El {
    let theme = tokens::active_theme();
    let is_custom = matches!(s.resolved_active_panel(), ActiveInspectorPanel::Custom(_));
    let panel_name = active_panel_display_name(s);
    let existing = existing_cards_in_active_panel(s);

    let dialog_w = (win_size.0 - 48.0).clamp(360.0, 620.0);
    let dialog_h = (win_size.1 - 110.0).clamp(340.0, 560.0);

    let header = row()
        .w_full()
        .px(space::MODAL_PAD)
        .py(space::XXL)
        .items_center()
        .justify_between()
        .gap(space::MD)
        .child(
            col()
                .min_w(0.0)
                .shrink()
                .gap(2.0)
                .child(
                    text(if is_custom {
                        format!("Add Tool or Action to {panel_name}")
                    } else {
                        format!("Add Tool to {panel_name}")
                    })
                    .font(ty::dialog_title(k))
                    .color(theme.ink)
                    .truncate_fade(),
                )
                .child(
                    text(if is_custom {
                        "Click any tool card, quick action, or style preset to append it."
                    } else {
                        "Click any of the 33 darkroom tool cards to add it to this tab."
                    })
                    .font(ty::caption(k))
                    .color(theme.ink_muted),
                ),
        )
        .child(
            StudioIconButton::new(&icons::CLOSE, "Close picker")
                .key("btn-ws-picker-close")
                .variant(StudioButtonVariant::Ghost)
                .compact()
                .on_press_tx(close_add_tool_picker_tx)
                .build(theme),
        );

    let mut list = col()
        .key("ws-add-tool-list")
        .w_full()
        .padding(space::MODAL_PAD)
        .gap(space::GROUP_GAP);

    for cat in BuiltInTabId::ALL {
        let cat_cards: Vec<ToolCardId> = ToolCardId::ALL
            .iter()
            .copied()
            .filter(|c| c.category() == cat)
            .collect();
        let group = two_col_section(
            cat.label().to_ascii_uppercase(),
            &cat_cards,
            k,
            theme,
            |&card| {
                let pinned_hist = card == ToolCardId::Histogram && s.workspace.config.pin_histogram;
                let added = existing.contains(&card) || pinned_hist;
                let mut item = row()
                    .key(format!("ws-pick-tool-{}", card.slug()))
                    .role("button")
                    .label(if pinned_hist {
                        format!("{} (Pinned at top)", card.label())
                    } else {
                        format!("Add {}", card.label())
                    })
                    .cursor(if added {
                        Cursor::NotAllowed
                    } else {
                        Cursor::Default
                    })
                    .focusable(!added)
                    .grow(1.0)
                    .min_w(0.0)
                    .h(34.0)
                    .px(space::LG)
                    .items_center()
                    .justify_between()
                    .gap(space::SM)
                    .radius(theme.pill_radius)
                    .continuous_corners()
                    .fill(if added {
                        theme.accent_soft
                    } else {
                        theme.recessed_bg
                    })
                    .border(
                        border::HAIRLINE,
                        if added {
                            theme.accent.alpha(0.35)
                        } else {
                            theme.border
                        },
                    )
                    .child(
                        text(card.label())
                            .font(ty::control_label(k))
                            .color(if added { theme.accent } else { theme.ink })
                            .min_w(0.0)
                            .shrink()
                            .truncate_fade(),
                    )
                    .child(if pinned_hist {
                        text("Pinned").font(ty::mono_micro(k)).color(theme.accent)
                    } else {
                        icon(
                            if added { &icons::CHECK } else { &ICON_PLUS },
                            size::ICON_SM,
                        )
                        .color(if added { theme.accent } else { theme.ink_muted })
                        .a11y_hidden()
                    });
                if added {
                    item = item.opacity(0.72);
                } else {
                    item = item
                        .press_scale(0.98)
                        .hover(theme.recessed_hover)
                        .on_press_tx(move |s: &mut AppState, tx| {
                            s.add_tool_to_active_panel_tx(card, tx);
                        });
                }
                item
            },
        );
        list = list.child(group);
    }

    if is_custom {
        let all_actions = all_catalog_actions();
        let (preset_actions, quick_actions): (Vec<_>, Vec<_>) = all_actions
            .into_iter()
            .partition(|a| matches!(a, CustomButtonAction::ApplyPreset { .. }));

        let build_action_section = |title: &'static str, actions: &[CustomButtonAction]| {
            two_col_section(title, actions, k, theme, |action| {
                let lbl = custom_action_label(action);
                let ic = workspace_icon(custom_action_default_icon(action));
                let act = action.clone();
                let added_count = s
                    .workspace
                    .active_custom_panel()
                    .map(|p| {
                        p.items
                            .iter()
                            .filter(|it| {
                                matches!(it, CustomPanelItem::Action { button } if button.action == *action)
                            })
                            .count()
                    })
                    .unwrap_or(0);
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
                        .color(theme.ink_muted)
                        .a11y_hidden(),
                );
                row()
                    .key(format!("ws-pick-act-{}", action.slug()))
                    .role("button")
                    .label(format!("Add action {lbl}"))
                    .cursor(Cursor::Default)
                    .focusable(true)
                    .press_scale(0.98)
                    .grow(1.0)
                    .min_w(0.0)
                    .h(34.0)
                    .px(space::LG)
                    .items_center()
                    .justify_between()
                    .gap(space::SM)
                    .radius(theme.pill_radius)
                    .continuous_corners()
                    .fill(if added_count > 0 {
                        theme.accent_soft
                    } else {
                        theme.recessed_bg
                    })
                    .hover(theme.recessed_hover)
                    .border(
                        border::HAIRLINE,
                        if added_count > 0 {
                            theme.accent.alpha(0.35)
                        } else {
                            theme.border
                        },
                    )
                    .child(
                        row()
                            .min_w(0.0)
                            .shrink()
                            .items_center()
                            .gap(space::SM)
                            .child(icon(ic, size::ICON_MD).color(theme.accent).a11y_hidden())
                            .child(
                                text(lbl)
                                    .font(ty::control_label(k))
                                    .color(theme.ink)
                                    .min_w(0.0)
                                    .shrink()
                                    .truncate_fade(),
                            ),
                    )
                    .child(trailing)
                    .on_press_tx(move |s: &mut AppState, tx| {
                        s.add_action_to_active_panel_tx(act.clone(), tx);
                    })
            })
        };

        list = list
            .child(studio_hairline(theme))
            .child(build_action_section("QUICK ACTIONS", &quick_actions))
            .child(build_action_section("BUILT-IN PRESETS", &preset_actions));
    }

    let footer = row()
        .w_full()
        .px(space::MODAL_PAD)
        .py(space::XL)
        .gap(space::MD)
        .items_center()
        .justify_between()
        .child(
            text(format!("{}/33 tools on {panel_name}", existing.len()))
                .font(ty::mono_micro(k))
                .color(theme.ink_faint)
                .min_w(0.0)
                .shrink()
                .truncate_fade(),
        )
        .child(
            StudioButton::new("Done")
                .key("btn-ws-picker-done")
                .variant(StudioButtonVariant::PrimaryCta)
                .compact(true)
                .on_press_tx(close_add_tool_picker_tx)
                .build(theme),
        );

    let dialog = StudioTheme::apply_shadows(
        col()
            .key("ws-add-tool-dialog")
            .role("dialog")
            .label("Add Tool & Action Picker")
            .w(dialog_w)
            .h(dialog_h)
            .radius(theme.card_radius)
            .continuous_corners()
            .backdrop_blur(size::HUD_BLUR_STRONG)
            .fill(theme.popover_bg)
            .border(border::HAIRLINE, theme.border_strong)
            .transition(Transition::scale(0.97))
            .motion(tokens::PANEL_SPRING)
            .modal_tx(true, |s: &mut AppState, tx| {
                close_add_tool_picker_tx(s, tx);
                tx.instant();
            })
            .on_press(|_: &mut AppState| {})
            .child(header)
            .child(studio_hairline(theme))
            .child(darkroom_vscroll("ws-add-tool-scroll", k, list))
            .child(studio_hairline(theme))
            .child(footer),
        &theme.card_shadows,
    );

    let scrim_bg = Color::BLACK.alpha(if theme.dark { 0.44 } else { 0.22 });
    col()
        .key("ws-add-tool-scrim")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .fill(scrim_bg)
        .on_press_tx(close_add_tool_picker_tx)
        .child(dialog)
        .mark(MARK_OVERLAY)
}

/// Frosted modal for creating or editing a user Custom Tool Panel (name + 16-icon picker).
fn panel_editor_modal(
    s: &AppState,
    k: &Kit,
    editor: &PanelEditorState,
    win_size: (f32, f32),
) -> El {
    let theme = tokens::active_theme();
    let is_editing = editor.editing_id.is_some();
    let dialog_w = (win_size.0 - 48.0).clamp(340.0, 424.0);

    let header = row()
        .w_full()
        .px(space::MODAL_PAD)
        .py(space::XXL)
        .items_center()
        .justify_between()
        .child(
            text(if is_editing {
                "Edit Custom Panel"
            } else {
                "New Custom Panel"
            })
            .font(ty::dialog_title(k))
            .color(theme.ink),
        )
        .child(
            StudioIconButton::new(&icons::CLOSE, "Close panel editor")
                .key("btn-ws-panel-editor-close")
                .variant(StudioButtonVariant::Ghost)
                .compact()
                .on_press_tx(close_panel_editor_tx)
                .build(theme),
        );

    let name_input = text_input(&s.workspace.panel_name_edit, ty::control_label(k))
        .key("ws-panel-name-input")
        .role("textbox")
        .label("Custom panel name")
        .single_line()
        .truncate_fade()
        .grow(1.0)
        .min_w(0.0)
        .color(theme.ink)
        .placeholder("Portrait, Color Grade, Retouch…", theme.ink_faint)
        .caret(theme.ink, theme.accent.alpha(0.35))
        .on_edit(|s: &mut AppState| &mut s.workspace.panel_name_edit)
        .on_input_key(|s: &mut AppState, ev: &KeyEvent, tx| match ev.key {
            Key::Enter => {
                s.save_panel_editor_tx(tx);
                true
            }
            Key::Escape => {
                close_panel_editor_tx(s, tx);
                true
            }
            _ => false,
        });

    let name_field = col()
        .w_full()
        .gap(space::SM)
        .child(
            text("PANEL NAME")
                .font(ty::section_header(k))
                .color(theme.ink_muted),
        )
        .child(
            row()
                .w_full()
                .h(34.0)
                .px(space::LG)
                .items_center()
                .radius(theme.control_radius)
                .continuous_corners()
                .fill(theme.recessed_bg)
                .border(
                    border::HAIRLINE,
                    if s.workspace.panel_name_edit.focused {
                        theme.accent
                    } else {
                        theme.border
                    },
                )
                .child(name_input),
        );

    let mut icon_grid = col().w_full().gap(space::XS);
    for chunk in WorkspaceIconId::ALL.chunks(4) {
        let mut r = row().w_full().gap(space::XS);
        for &ic_id in chunk {
            let sel = editor.icon == ic_id;
            let fg = if sel { theme.accent } else { theme.ink_muted };
            let bg = if sel {
                theme.accent_soft
            } else {
                theme.recessed_bg
            };
            let tile = col()
                .key(format!("ws-panel-icon-{}", ic_id.slug()))
                .role("radio")
                .label(ic_id.label())
                .checked(sel)
                .cursor(Cursor::Default)
                .focusable(true)
                .press_scale(0.96)
                .grow(1.0)
                .min_w(0.0)
                .h(50.0)
                .px(space::XS)
                .center()
                .gap(3.0)
                .radius(theme.pill_radius)
                .continuous_corners()
                .fill(bg)
                .hover(if sel { bg } else { theme.recessed_hover })
                .border(
                    if sel {
                        border::ACTIVE
                    } else {
                        border::HAIRLINE
                    },
                    if sel { theme.accent } else { theme.border },
                )
                .child(icon(workspace_icon(ic_id), 15.0).color(fg).a11y_hidden())
                .child(
                    text(ic_id.label())
                        .font(ty::mono_micro(k))
                        .color(fg)
                        .truncate_fade(),
                )
                .on_press_tx(move |s: &mut AppState, tx| {
                    if s.appearance.haptics {
                        tx.haptic(Haptic::Selection);
                    }
                    if let Some(ed) = s.workspace.panel_editor.as_mut() {
                        ed.icon = ic_id;
                        s.bump_workspace_ui(false, true);
                    }
                });
            r = r.child(tile);
        }
        icon_grid = icon_grid.child(r);
    }

    let icon_section = col()
        .w_full()
        .gap(space::SM)
        .child(
            text("RAIL ICON")
                .font(ty::section_header(k))
                .color(theme.ink_muted),
        )
        .child(icon_grid);

    let body = col()
        .w_full()
        .padding(space::MODAL_PAD)
        .gap(space::GROUP_GAP)
        .child(name_field)
        .child(icon_section);

    let mut left_actions = row().items_center().gap(space::XS);
    if let Some(edit_id) = editor.editing_id.clone() {
        left_actions = left_actions.child(
            StudioButton::new("Delete Panel")
                .key("btn-ws-panel-editor-delete")
                .variant(StudioButtonVariant::Danger)
                .compact(true)
                .on_press_tx(move |s: &mut AppState, tx| {
                    s.delete_custom_panel_tx(&edit_id, tx);
                })
                .build(theme),
        );
    }

    let right_actions = row()
        .items_center()
        .gap(space::SM)
        .child(
            StudioButton::new("Cancel")
                .key("btn-ws-panel-editor-cancel")
                .variant(StudioButtonVariant::Ghost)
                .compact(true)
                .on_press_tx(close_panel_editor_tx)
                .build(theme),
        )
        .child(
            StudioButton::new(if is_editing {
                "Save Panel"
            } else {
                "Create Panel"
            })
            .key("btn-ws-panel-editor-save")
            .variant(StudioButtonVariant::PrimaryCta)
            .compact(true)
            .on_press_tx(|s: &mut AppState, tx| s.save_panel_editor_tx(tx))
            .build(theme),
        );

    let footer = row()
        .w_full()
        .px(space::MODAL_PAD)
        .py(space::XL)
        .items_center()
        .justify_between()
        .child(left_actions)
        .child(right_actions);

    let dialog = StudioTheme::apply_shadows(
        col()
            .key("ws-panel-editor-dialog")
            .role("dialog")
            .label("Custom Panel Editor")
            .w(dialog_w)
            .radius(theme.card_radius)
            .continuous_corners()
            .backdrop_blur(size::HUD_BLUR_STRONG)
            .fill(theme.popover_bg)
            .border(border::HAIRLINE, theme.border_strong)
            .transition(Transition::scale(0.97))
            .motion(tokens::PANEL_SPRING)
            .modal_tx(true, |s: &mut AppState, tx| {
                close_panel_editor_tx(s, tx);
                tx.instant();
            })
            .on_press(|_: &mut AppState| {})
            .child(header)
            .child(studio_hairline(theme))
            .child(body)
            .child(studio_hairline(theme))
            .child(footer),
        &theme.card_shadows,
    );

    let scrim_bg = Color::BLACK.alpha(if theme.dark { 0.44 } else { 0.22 });
    col()
        .key("ws-panel-editor-scrim")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .fill(scrim_bg)
        .on_press_tx(close_panel_editor_tx)
        .child(dialog)
        .mark(MARK_OVERLAY)
}
