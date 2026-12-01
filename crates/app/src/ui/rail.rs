//! Dockable vertical icon navigation rail (`VerticalIconRail`) with
//! `matched_in_place` sliding elevated tile, Edit Mode jiggle & custom panel
//! management, plus `HoverActionRow` using `.hover_group()` + `.group_opacity(0.0, 1.0)`.

use std::borrow::Cow;
use std::rc::Rc;

use darkrune_core::InspectorSide;
use rune::{Anim, Cursor, El, Haptic, Icon, Spring, Tx, col, el, icon, row, text};

use crate::state::AppState;
use crate::tokens::{border, radius, size, space, ty};
use crate::ui::card::{ICON_EDIT_PENCIL, ICON_MINUS, ICON_PLUS, studio_hairline};
use crate::ui::lighting::{MARK_CONTROL, MARK_FLAT, MARK_RAIL_TILE};
use crate::ui::theme::StudioTheme;
use crate::workspace_state::{jiggle_pose, jiggle_seed};

/// Canonical width of the docked vertical inspector icon rail (points).
pub const VERTICAL_RAIL_W: f32 = 54.0;

/// Single tool/tab item inside a [`VerticalIconRail`].
#[derive(Clone)]
pub struct RailItem<T> {
    pub value: T,
    pub slug: String,
    pub label: Cow<'static, str>,
    pub icon: &'static Icon,
    pub badge_dot: bool,
    pub editable_custom_id: Option<String>,
}

impl<T> RailItem<T> {
    pub fn new(
        value: T,
        slug: impl Into<String>,
        label: impl Into<Cow<'static, str>>,
        icon: &'static Icon,
    ) -> Self {
        Self {
            value,
            slug: slug.into(),
            label: label.into(),
            icon,
            badge_dot: false,
            editable_custom_id: None,
        }
    }

    pub fn with_dot(mut self, dot: bool) -> Self {
        self.badge_dot = dot;
        self
    }

    pub fn with_custom_id(mut self, id: impl Into<String>) -> Self {
        self.editable_custom_id = Some(id.into());
        self
    }
}

type RailSelectCallback<T> = Rc<dyn Fn(&mut AppState, T, &mut Tx)>;

/// Dockable Left/Right vertical icon navigation rail with a physical spring-gliding
/// elevated active tile (`El::matched(...).matched_in_place()`), optional Edit Mode
/// jiggle + custom panel CRUD affordances, and bottom `"Edit Workspace"` toggle.
pub struct VerticalIconRail<T: Clone + PartialEq + 'static> {
    group_key: String,
    active: T,
    items: Vec<RailItem<T>>,
    width: f32,
    dock_side: InspectorSide,
    edit_mode: bool,
    jiggle_time: f64,
    show_edit_toggle: bool,
    on_select: Option<RailSelectCallback<T>>,
}

impl<T: Clone + PartialEq + 'static> VerticalIconRail<T> {
    pub fn new(group_key: impl Into<String>, active: T, items: Vec<RailItem<T>>) -> Self {
        Self {
            group_key: group_key.into(),
            active,
            items,
            width: VERTICAL_RAIL_W,
            dock_side: InspectorSide::Left,
            edit_mode: false,
            jiggle_time: 0.0,
            show_edit_toggle: true,
            on_select: None,
        }
    }

    pub fn width(mut self, w: f32) -> Self {
        self.width = w;
        self
    }

    pub fn dock_side(mut self, side: InspectorSide) -> Self {
        self.dock_side = side;
        self
    }

    pub fn edit_mode(mut self, enabled: bool, jiggle_time: f64) -> Self {
        self.edit_mode = enabled;
        self.jiggle_time = jiggle_time;
        self
    }

    pub fn on_select(mut self, f: impl Fn(&mut AppState, T, &mut Tx) + 'static) -> Self {
        self.on_select = Some(Rc::new(f));
        self
    }

    pub fn build(self, theme: &StudioTheme) -> El {
        let k = &theme.kit;
        let tile_r = theme.control_radius.clamp(6.0, 11.0);
        let pill_match_id = format!("{}-rail-pill", self.group_key);

        let label_font = ty::rail_label(k);

        let divider_sides = match self.dock_side {
            InspectorSide::Left => [border::NONE, border::HAIRLINE, border::NONE, border::NONE],
            InspectorSide::Right => [border::NONE, border::NONE, border::NONE, border::HAIRLINE],
        };

        let mut rail = col()
            .key(self.group_key.clone())
            .role("tablist")
            .label("Inspector sections")
            .w(self.width)
            .h_full()
            .min_h(0.0)
            .px(5.0)
            .py(space::MD)
            .gap(space::XS)
            .items_center()
            .fill(theme.chrome_bg)
            .border_sides(divider_sides, theme.divider)
            .mark(MARK_FLAT);

        let mut items_col = col().w_full().gap(space::XS).items_center();

        for item in self.items {
            let is_active = item.value == self.active;
            let slug = item.slug;
            let label_str = item.label.into_owned();
            let ic_col = if is_active {
                theme.accent
            } else {
                theme.ink_muted
            };
            let txt_col = if is_active {
                theme.ink
            } else {
                theme.ink_muted
            };

            let content = col()
                .w_full()
                .h_full()
                .px(2.0)
                .center()
                .gap(3.0)
                .child(icon(item.icon, 15.0).color(ic_col).a11y_hidden())
                .child(
                    text(label_str.clone())
                        .font(label_font)
                        .color(txt_col)
                        .max_w((self.width - 14.0).max(24.0))
                        .truncate_fade(),
                );

            let tile_h = if self.edit_mode && item.editable_custom_id.is_some() {
                44.0
            } else {
                48.0
            };

            let mut tile = el()
                .key(format!("{}-item-{slug}", self.group_key))
                .role("tab")
                .label(label_str.clone())
                .help(label_str)
                .cursor(Cursor::Default)
                .checked(is_active)
                .focusable(true)
                .press_scale(0.96)
                .w_full()
                .h(tile_h)
                .radius(tile_r)
                .continuous_corners();

            if !is_active {
                tile = tile
                    .hover(theme.recessed_hover.alpha(0.7))
                    .mark(MARK_RAIL_TILE);
            }

            if is_active {
                let active_card = theme
                    .apply_elevated_pill(
                        el().key(format!("{}-active-{slug}", self.group_key))
                            .matched(pill_match_id.clone())
                            .matched_in_place()
                            .matched_motion(Spring::new(0.22, 0.06))
                            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                            .a11y_hidden(),
                        tile_r,
                    )
                    .mark(MARK_RAIL_TILE);
                tile = tile.child(active_card);
            }

            tile = tile.child(content);

            if item.badge_dot {
                tile = tile.child(
                    el().absolute(self.width - 18.0, 6.0)
                        .size(size::MODIFIED_DOT, size::MODIFIED_DOT)
                        .radius(radius::circle(size::MODIFIED_DOT))
                        .fill(theme.accent)
                        .mark(MARK_FLAT)
                        .a11y_hidden(),
                );
            }

            if let Some(cb) = self.on_select.clone() {
                let val = item.value;
                tile = tile.on_press_tx(move |s: &mut AppState, tx| {
                    if s.appearance.haptics {
                        tx.haptic(Haptic::Selection);
                    }
                    cb(s, val.clone(), tx);
                });
            }

            let mut entry = if self.edit_mode
                && let Some(custom_id) = item.editable_custom_id
            {
                let edit_id = custom_id.clone();
                let del_id = custom_id.clone();
                let edit_btn = row()
                    .key(format!("btn-rail-edit-panel-{custom_id}"))
                    .role("button")
                    .label("Edit custom panel")
                    .help("Rename or change icon")
                    .cursor(Cursor::Default)
                    .focusable(true)
                    .press_scale(0.92)
                    .grow(1.0)
                    .h(16.0)
                    .center()
                    .radius(theme.thumb_radius)
                    .continuous_corners()
                    .fill(theme.recessed_bg)
                    .hover(theme.recessed_hover)
                    .border(border::HAIRLINE, theme.border)
                    .mark(MARK_CONTROL)
                    .child(
                        icon(&ICON_EDIT_PENCIL, 9.5)
                            .color(theme.ink_muted)
                            .a11y_hidden(),
                    )
                    .on_press_tx(move |s: &mut AppState, tx| {
                        s.open_edit_panel_editor_tx(&edit_id, tx);
                    });
                let del_btn = row()
                    .key(format!("btn-rail-del-panel-{custom_id}"))
                    .role("button")
                    .label("Delete custom panel")
                    .help("Delete custom panel")
                    .cursor(Cursor::Default)
                    .focusable(true)
                    .press_scale(0.92)
                    .grow(1.0)
                    .h(16.0)
                    .center()
                    .radius(theme.thumb_radius)
                    .continuous_corners()
                    .fill(theme.danger_bg)
                    .hover(theme.danger.alpha(0.24))
                    .border(border::HAIRLINE, theme.danger.alpha(0.42))
                    .mark(MARK_CONTROL)
                    .child(icon(&ICON_MINUS, 9.5).color(theme.danger).a11y_hidden())
                    .on_press_tx(move |s: &mut AppState, tx| {
                        s.delete_custom_panel_tx(&del_id, tx);
                    });

                col()
                    .key(format!("{}-custom-wrap-{slug}", self.group_key))
                    .w_full()
                    .gap(2.0)
                    .child(tile)
                    .child(row().w_full().gap(2.0).child(edit_btn).child(del_btn))
            } else {
                tile
            };

            if self.edit_mode && self.jiggle_time > 0.0 {
                let pose = jiggle_pose(
                    self.jiggle_time,
                    jiggle_seed(&format!("rail-{slug}")),
                    1.35,
                    0.45,
                    0.25,
                );
                if pose.angle_rad.abs() > 1e-6 || pose.dx.abs() > 1e-6 || pose.dy.abs() > 1e-6 {
                    entry = entry
                        .origin(0.5, 0.5)
                        .rotate(pose.angle_rad)
                        .rotate_motion(Anim::INSTANT)
                        .offset(pose.dx, pose.dy)
                        .offset_motion(Anim::INSTANT);
                }
            }

            items_col = items_col.child(entry);
        }

        if self.edit_mode {
            let new_panel_btn = col()
                .key("btn-rail-new-panel")
                .role("button")
                .label("New Custom Panel")
                .help("Create a custom tool panel with your favorite tools and quick actions")
                .cursor(Cursor::Default)
                .focusable(true)
                .press_scale(0.95)
                .w_full()
                .h(46.0)
                .center()
                .gap(2.0)
                .radius(tile_r)
                .continuous_corners()
                .fill(theme.accent_soft)
                .hover(theme.accent.alpha(0.24))
                .border(border::HAIRLINE, theme.accent.alpha(0.45))
                .mark(MARK_CONTROL)
                .child(icon(&ICON_PLUS, 13.0).color(theme.accent).a11y_hidden())
                .child(text("New").font(label_font).color(theme.accent))
                .on_press_tx(|s: &mut AppState, tx| {
                    if s.appearance.haptics {
                        tx.haptic(Haptic::Selection);
                    }
                    s.open_new_panel_editor_tx(tx);
                });
            items_col = items_col.child(new_panel_btn);
        }

        let scroll_items = col()
            .key(format!("{}-scroll", self.group_key))
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(rune::ScrollSpec::default())
            .on_layout_tx(|_: &mut AppState, _, tx| tx.live_only())
            .child(items_col);

        rail = rail.child(scroll_items);

        if self.show_edit_toggle {
            let edit_active = self.edit_mode;
            let edit_toggle = col()
                .key("btn-rail-edit-workspace")
                .role("button")
                .label(if edit_active {
                    "Done Editing Workspace"
                } else {
                    "Edit Workspace"
                })
                .help(if edit_active {
                    "Finish editing workspace (Esc)"
                } else {
                    "Customize inspector panels, tool order & toolbar"
                })
                .cursor(Cursor::Default)
                .checked(edit_active)
                .focusable(true)
                .press_scale(0.95)
                .w_full()
                .h(44.0)
                .center()
                .gap(2.0)
                .radius(tile_r)
                .continuous_corners()
                .fill(if edit_active {
                    theme.accent_soft
                } else {
                    rune::Color::TRANSPARENT
                })
                .hover(if edit_active {
                    theme.accent.alpha(0.24)
                } else {
                    theme.recessed_hover.alpha(0.75)
                })
                .border(
                    border::HAIRLINE,
                    if edit_active {
                        theme.accent.alpha(0.5)
                    } else {
                        rune::Color::TRANSPARENT
                    },
                )
                .mark(MARK_CONTROL)
                .child(
                    icon(&ICON_EDIT_PENCIL, 13.0)
                        .color(if edit_active {
                            theme.accent
                        } else {
                            theme.ink_muted
                        })
                        .a11y_hidden(),
                )
                .child(
                    text(if edit_active { "Done" } else { "Edit" })
                        .font(label_font)
                        .color(if edit_active {
                            theme.accent
                        } else {
                            theme.ink_muted
                        }),
                )
                .on_press_tx(|s: &mut AppState, tx| {
                    s.toggle_workspace_edit_mode_tx(tx);
                });

            rail = rail.child(studio_hairline(theme)).child(edit_toggle);
        }

        rail
    }
}

/// Interactive row (Layers, Scenes, Keyboard Shortcuts) that reveals trailing
/// quick-action icons smoothly on hover using Rune's zero-rebuild `.hover_group()` +
/// `.group_opacity(0.0, 1.0)`.
pub struct HoverActionRow {
    key: String,
    active: bool,
    leading: El,
    actions: El,
}

impl HoverActionRow {
    pub fn new(key: impl Into<String>, leading: El, actions: El) -> Self {
        Self {
            key: key.into(),
            active: false,
            leading,
            actions,
        }
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn build(self, theme: &StudioTheme) -> El {
        let rest_opacity = if self.active { 1.0 } else { 0.0 };

        let actions_wrap = row()
            .items_center()
            .gap(space::XS)
            .group_opacity(rest_opacity, 1.0)
            .child(self.actions);

        let mut r = row()
            .key(self.key)
            .w_full()
            .min_h(36.0)
            .px(space::LG)
            .py(space::XS)
            .items_center()
            .justify_between()
            .gap(space::SM)
            .radius(theme.control_radius)
            .continuous_corners()
            .hover_group()
            .fill(if self.active {
                theme.accent_soft
            } else {
                rune::Color::TRANSPARENT
            })
            .hover(if self.active {
                theme.accent_soft
            } else {
                theme.recessed_hover
            })
            .mark(MARK_CONTROL)
            .child(self.leading)
            .child(actions_wrap);

        if self.active {
            r = r.border(border::HAIRLINE, theme.accent.alpha(0.32));
        }

        r
    }
}
