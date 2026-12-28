//! Studio card containers, spring-rotating collapsible cards, recessed boxes,
//! hairlines, and Tier 1 progressive disclosure rows.

use std::f32::consts::FRAC_PI_2;

use rune::{Anim, Cursor, Drag, El, Haptic, Icon, Phase, Spring, Tx, col, el, icon, row, text};
use rune_theme_opencode::icons;

use crate::state::AppState;
use crate::tokens::{border, radius, size, space, ty};
use crate::ui::lighting::{MARK_CARD, MARK_CONTROL, MARK_FLAT};
use crate::ui::theme::StudioTheme;
use crate::workspace_state::{ActiveInspectorPanel, JigglePose, WorkspaceDragTarget, jiggle_seed};

/// 6-dot `⋮⋮` vertical drag grip icon for reorderable workspace cards & toolbar items.
pub static ICON_DRAG_GRIP: Icon = Icon {
    name: "studio-drag-grip",
    view: 16.0,
    body: r#"<circle cx="5.5" cy="4" r="1.2" fill="currentColor"/><circle cx="10.5" cy="4" r="1.2" fill="currentColor"/><circle cx="5.5" cy="8" r="1.2" fill="currentColor"/><circle cx="10.5" cy="8" r="1.2" fill="currentColor"/><circle cx="5.5" cy="12" r="1.2" fill="currentColor"/><circle cx="10.5" cy="12" r="1.2" fill="currentColor"/>"#,
};

/// Minimal studio pencil icon for Edit Workspace toggle and panel renaming.
pub static ICON_EDIT_PENCIL: Icon = Icon {
    name: "studio-edit-pencil",
    view: 16.0,
    body: r#"<path d="M11.2 2.4a1.4 1.4 0 0 1 2 2L5.6 12l-2.9.8.8-2.9 7.7-7.5Z" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round" fill="none"/><path d="M9.6 4l2.4 2.4" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/>"#,
};

/// Clean `+` icon for adding tools, actions, and custom panels.
pub static ICON_PLUS: Icon = Icon {
    name: "studio-plus",
    view: 16.0,
    body: r#"<path d="M8 3.2v9.6M3.2 8h9.6" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#,
};

/// Clean `−` icon for hiding/removing tools and panels in Edit Mode.
pub static ICON_MINUS: Icon = Icon {
    name: "studio-minus",
    view: 16.0,
    body: r#"<path d="M3.6 8h8.8" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/>"#,
};

/// Compact upward arrow icon for moving cards up one slot.
pub static ICON_ARROW_UP: Icon = Icon {
    name: "studio-arrow-up",
    view: 16.0,
    body: r#"<path d="M4 10l4-4 4 4" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

/// Compact downward arrow icon for moving cards down one slot.
pub static ICON_ARROW_DOWN: Icon = Icon {
    name: "studio-arrow-down",
    view: 16.0,
    body: r#"<path d="M4 6l4 4 4-4" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

/// Primary floating/outlined/filled studio card container styled with `theme.cfg.card_surface`
/// and `theme.card_radius` + `.continuous_corners()`.
pub fn studio_card(theme: &StudioTheme, key: impl Into<String>) -> El {
    studio_card_padded(theme, key, space::CARD_PAD)
}

/// Studio card container with custom inner padding.
pub fn studio_card_padded(theme: &StudioTheme, key: impl Into<String>, pad: f32) -> El {
    theme
        .apply_card_surface(
            col()
                .key(Into::<String>::into(key))
                .w_full()
                .gap(space::CARD_HEADER_GAP)
                .padding(pad),
        )
        .mark(MARK_CARD)
}

/// Subtle 0.5pt horizontal hairline divider adapting cleanly to Light and Dark mode.
pub fn studio_hairline(theme: &StudioTheme) -> El {
    el().w_full()
        .h(border::HAIRLINE)
        .fill(theme.divider)
        .mark(MARK_FLAT)
        .a11y_hidden()
}

/// Subtle 0.5pt vertical hairline divider for toolbar and status-bar clusters.
pub fn studio_v_divider(theme: &StudioTheme, height: f32) -> El {
    el().w(border::HAIRLINE)
        .h(height)
        .fill(theme.divider)
        .mark(MARK_FLAT)
        .a11y_hidden()
}

/// Recessed search/text input shell (`32pt` height, continuous `control_radius`, `MARK_CONTROL`).
#[allow(dead_code)]
pub fn studio_text_field(theme: &StudioTheme, key: impl Into<String>) -> El {
    studio_text_field_sized(theme, key, 32.0)
}

/// Compact recessed text/search input shell (`28pt` height) for dense inspector cards.
#[allow(dead_code)]
pub fn studio_text_field_compact(theme: &StudioTheme, key: impl Into<String>) -> El {
    studio_text_field_sized(theme, key, 28.0)
}

#[allow(dead_code)]
fn studio_text_field_sized(theme: &StudioTheme, key: impl Into<String>, height: f32) -> El {
    theme
        .apply_recessed_field(
            row()
                .key(Into::<String>::into(key))
                .role("textbox")
                .w_full()
                .h(height)
                .px(space::LG)
                .gap(space::SM)
                .items_center()
                .hover(theme.recessed_hover.alpha(0.7)),
        )
        .mark(MARK_CONTROL)
}

/// Collapsible Studio card with spring-rotating disclosure chevron (`.icon_rotation`),
/// refined Title-Case SemiBold header in primary ink, subtle accent modified indicator dot,
/// optional `ⓘ` info badge, and optional right-aligned header actions.
#[allow(clippy::too_many_arguments)]
pub fn collapsible_studio_card(
    theme: &StudioTheme,
    key: impl Into<String>,
    title: &'static str,
    open: bool,
    modified: bool,
    on_toggle: impl Fn(&mut AppState) + 'static,
    info_badge_el: Option<El>,
    header_actions: Option<El>,
    content: El,
) -> El {
    let k = &theme.kit;
    let chev = icon(&icons::CHEVRON_RIGHT, size::ICON_SM)
        .color(theme.ink_faint)
        .icon_rotation(if open { FRAC_PI_2 } else { 0.0 })
        .motion(Spring::new(0.20, 0.06))
        .a11y_hidden();

    let mut toggle = row()
        .role("button")
        .label(format!("Toggle {title}"))
        .expanded(open)
        .focusable(true)
        .press_scale(0.98)
        .min_h(22.0)
        .radius(theme.thumb_radius)
        .continuous_corners()
        .items_center()
        .gap(space::SM)
        .child(chev)
        .child(text(title).font(ty::section_header(k)).color(theme.ink));

    if modified {
        toggle = toggle.child(
            el().size(size::MODIFIED_DOT, size::MODIFIED_DOT)
                .radius(radius::circle(size::MODIFIED_DOT))
                .fill(theme.accent)
                .mark(MARK_FLAT)
                .a11y_hidden(),
        );
    }

    let toggle = toggle.on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
        if s.appearance.haptics {
            tx.haptic(Haptic::Selection);
        }
        on_toggle(s);
    });

    let mut title_cluster = row().items_center().gap(space::SM).child(toggle);
    if let Some(badge) = info_badge_el {
        title_cluster = title_cluster.child(badge);
    }

    let mut header = row()
        .w_full()
        .min_h(22.0)
        .justify_between()
        .items_center()
        .child(title_cluster);
    if let Some(actions) = header_actions {
        header = header.child(actions);
    }

    let mut card = studio_card(theme, key).child(header);
    if open {
        card = card.child(studio_hairline(theme)).child(content);
    }
    card
}

/// Reusable Tier 1 inline disclosure row (`Advanced ▸`, `Exposed MCP Tools ▸`, etc.)
/// with spring-rotating chevron, recessed surface, and active-count accent pill.
#[allow(clippy::too_many_arguments)]
pub fn studio_disclosure_row(
    theme: &StudioTheme,
    key: impl Into<String>,
    label: &'static str,
    is_open: bool,
    modified_count: usize,
    total_count: usize,
    on_toggle: impl Fn(&mut AppState) + 'static,
) -> El {
    let k = &theme.kit;

    let mut right_el = row().items_center().gap(space::XS);
    if modified_count > 0 {
        right_el = right_el.child(
            row()
                .items_center()
                .gap(space::XS)
                .px(space::SM)
                .h(18.0)
                .radius(radius::circle(18.0))
                .fill(theme.accent_soft)
                .border(border::HAIRLINE, theme.accent.alpha(0.32))
                .mark(MARK_FLAT)
                .child(
                    el().size(size::MODIFIED_DOT, size::MODIFIED_DOT)
                        .radius(radius::circle(size::MODIFIED_DOT))
                        .fill(theme.accent)
                        .mark(MARK_FLAT)
                        .a11y_hidden(),
                )
                .child(
                    text(format!("{modified_count} active"))
                        .font(ty::badge_label(k))
                        .color(theme.accent),
                ),
        );
    } else if total_count > 0 {
        right_el = right_el.child(
            text(format!("{total_count}"))
                .font(ty::badge_label(k))
                .color(theme.ink_faint),
        );
    }

    let chev = icon(&icons::CHEVRON_RIGHT, size::ICON_XS)
        .color(theme.ink_faint)
        .icon_rotation(if is_open { FRAC_PI_2 } else { 0.0 })
        .motion(Spring::new(0.20, 0.06))
        .a11y_hidden();

    let emphasized = is_open || modified_count > 0;
    let base = row()
        .key(Into::<String>::into(key))
        .role("button")
        .label(format!("Toggle {label}"))
        .expanded(is_open)
        .focusable(true)
        .press_scale(0.99)
        .w_full()
        .h(30.0)
        .px(space::LG)
        .items_center()
        .justify_between()
        .hover(theme.recessed_hover)
        .child(
            row().items_center().gap(space::SM).child(chev).child(
                text(label)
                    .font(if emphasized {
                        ty::control_label_medium(k)
                    } else {
                        ty::control_label(k)
                    })
                    .color(if emphasized {
                        theme.ink
                    } else {
                        theme.ink_muted
                    }),
            ),
        )
        .child(right_el)
        .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
            if s.appearance.haptics {
                tx.haptic(Haptic::Selection);
            }
            on_toggle(s);
        });

    theme.apply_recessed_field(base).mark(MARK_CONTROL)
}

/// Wraps an inspector tool card or custom action card with Edit Mode drag-to-reorder chrome,
/// 6-dot `⋮⋮` drag grip, `↑`/`↓` keyboard-friendly reorder controls, `−` hide/remove badge,
/// `matched_in_place` reflow, and subtle staggered iOS-style jiggle kinematics.
///
/// Outside Edit Mode (`!s.workspace.edit_mode`), passes `card` through completely untouched
/// so zero extra `Kind::Layer` overhead is created during normal editing.
#[allow(clippy::too_many_arguments)]
pub fn editable_tool_card(
    s: &AppState,
    theme: &StudioTheme,
    panel: ActiveInspectorPanel,
    index: usize,
    total: usize,
    item_id: String,
    title: String,
    card: El,
) -> El {
    if !s.workspace.edit_mode {
        return card;
    }

    let k = &theme.kit;
    let is_dragged = s.workspace.is_dragging_id(&item_id);
    let visual_delta = s.workspace.drag_visual_delta(&item_id).unwrap_or(0.0);
    let pose = if is_dragged {
        JigglePose::default()
    } else {
        s.workspace
            .jiggle
            .pose(jiggle_seed(&item_id), 0.35, 0.85, 0.35)
    };
    let has_jiggle = pose.angle_rad.abs() > 1e-6 || pose.dx.abs() > 1e-6 || pose.dy.abs() > 1e-6;
    let icon_wobble = if has_jiggle {
        (pose.angle_rad * 10.8).clamp(-0.075, 0.075)
    } else {
        0.0
    };

    let mut grip_ic = icon(&ICON_DRAG_GRIP, 12.0)
        .color(if is_dragged {
            theme.accent
        } else {
            theme.ink_muted
        })
        .a11y_hidden();
    if icon_wobble.abs() > 1e-5 {
        grip_ic = grip_ic.icon_rotation(icon_wobble);
    }

    let drag_panel = panel.clone();
    let drag_id = item_id.clone();
    let make_drag_handler = move || {
        let drag_panel = drag_panel.clone();
        let drag_id = drag_id.clone();
        move |s: &mut AppState, d: &mut Drag, tx: &mut Tx| match d.phase {
            Phase::Down => {
                s.start_workspace_drag(WorkspaceDragTarget::InspectorCard {
                    panel: drag_panel.clone(),
                    index,
                    id: drag_id.clone(),
                });
            }
            Phase::Move => {
                s.update_workspace_drag_tx(d.dy, tx);
                tx.instant();
            }
            Phase::Up => {
                s.end_workspace_drag_tx(d.cancelled(), tx);
            }
        }
    };
    let drag_handle = row()
        .key(format!("ws-grip-{item_id}"))
        .role("button")
        .label(format!("Drag to reorder {title}"))
        .help(format!("Drag {title} up or down to reorder"))
        .cursor(if is_dragged {
            Cursor::Grabbing
        } else {
            Cursor::Grab
        })
        .grow(1.0)
        .min_w(0.0)
        .h(24.0)
        .px(space::SM)
        .items_center()
        .gap(space::SM)
        .radius(theme.pill_radius)
        .continuous_corners()
        .fill(if is_dragged {
            theme.accent_soft
        } else {
            theme.recessed_bg
        })
        .hover(theme.recessed_hover)
        .border(
            border::HAIRLINE,
            if is_dragged {
                theme.accent.alpha(0.55)
            } else {
                theme.border
            },
        )
        .child(grip_ic)
        .child(
            text(title.clone())
                .font(ty::mono_micro(k))
                .color(if is_dragged {
                    theme.accent
                } else {
                    theme.ink_muted
                })
                .min_w(0.0)
                .shrink()
                .truncate_fade(),
        )
        .mark(MARK_CONTROL)
        .on_drag(make_drag_handler());

    let can_up = index > 0;
    let can_down = index + 1 < total;
    let step_btn = |key: String, ic: &'static Icon, aria: String, enabled: bool, target: usize| {
        let mut b = row()
            .key(key)
            .role("button")
            .label(aria.clone())
            .help(aria)
            .cursor(if enabled {
                Cursor::Default
            } else {
                Cursor::NotAllowed
            })
            .focusable(enabled)
            .size(22.0, 22.0)
            .center()
            .radius(theme.thumb_radius)
            .continuous_corners()
            .fill(theme.recessed_bg)
            .border(border::HAIRLINE, theme.border)
            .mark(MARK_CONTROL)
            .child(
                icon(ic, 11.0)
                    .color(if enabled {
                        theme.ink_muted
                    } else {
                        theme.ink_faint
                    })
                    .a11y_hidden(),
            );
        if enabled {
            b = b.hover(theme.recessed_hover).press_scale(0.94).on_press(
                move |s: &mut AppState, tx: &mut rune::Tx| {
                    s.move_active_panel_item_tx(index, target, tx);
                },
            );
        } else {
            b = b.opacity(0.45);
        }
        b
    };

    let mut minus_ic = icon(&ICON_MINUS, 10.5).color(theme.danger).a11y_hidden();
    if icon_wobble.abs() > 1e-5 {
        minus_ic = minus_ic.icon_rotation(-icon_wobble);
    }

    let remove_btn = row()
        .key(format!("ws-remove-{item_id}"))
        .role("button")
        .label(format!("Hide {title}"))
        .help(format!("Remove {title} from this panel"))
        .cursor(Cursor::Default)
        .focusable(true)
        .press_scale(0.92)
        .size(22.0, 22.0)
        .center()
        .radius(radius::circle(22.0))
        .fill(theme.danger_bg)
        .hover(theme.danger.alpha(0.24))
        .border(border::HAIRLINE, theme.danger.alpha(0.42))
        .mark(MARK_CONTROL)
        .child(minus_ic)
        .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
            s.remove_active_panel_item_tx(index, tx);
        });

    let edit_bar = row()
        .key(format!("ws-edit-bar-{item_id}"))
        .w_full()
        .items_center()
        .gap(space::XS)
        .child(drag_handle)
        .child(step_btn(
            format!("ws-up-{item_id}"),
            &ICON_ARROW_UP,
            format!("Move {title} up"),
            can_up,
            index.saturating_sub(1),
        ))
        .child(step_btn(
            format!("ws-down-{item_id}"),
            &ICON_ARROW_DOWN,
            format!("Move {title} down"),
            can_down,
            (index + 1).min(total.saturating_sub(1)),
        ))
        .child(remove_btn)
        .mark(MARK_FLAT);

    // Full-bleed transparent shield over the card body in Edit Mode so dragging anywhere on
    // the card reorders it cleanly and inner sliders/buttons cannot misfire while jiggling.
    let shielded_card = el().w_full().child(card).child(
        el().key(format!("ws-card-shield-{item_id}"))
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .cursor(if is_dragged {
                Cursor::Grabbing
            } else {
                Cursor::Grab
            })
            .on_drag(make_drag_handler()),
    );

    let rect_key = item_id.clone();
    let mut wrap = col()
        .key(format!("ws-card-{item_id}"))
        .w_full()
        .gap(space::XS)
        .on_layout_tx(move |s: &mut AppState, rect, tx| {
            s.workspace.record_item_rect(&rect_key, rect);
            tx.live_only();
        })
        .child(edit_bar)
        .child(shielded_card);

    if is_dragged {
        wrap = wrap
            .raise()
            .origin(0.5, 0.5)
            .scale(1.02)
            .scale_motion(Spring::new(0.16, 0.0))
            .offset(0.0, visual_delta)
            .offset_motion(Anim::INSTANT)
            .padding(2.0)
            .radius(theme.card_radius + 2.0)
            .continuous_corners()
            .border(border::ACTIVE, theme.accent);
    } else {
        wrap = wrap
            .matched(format!("ws-match-{item_id}"))
            .matched_in_place()
            .matched_motion(Spring::new(0.22, 0.06));
        if has_jiggle {
            wrap = wrap
                .origin(0.5, 0.5)
                .rotate(pose.angle_rad)
                .rotate_motion(Anim::INSTANT)
                .offset(pose.dx, pose.dy)
                .offset_motion(Anim::INSTANT);
        }
    }

    wrap
}
