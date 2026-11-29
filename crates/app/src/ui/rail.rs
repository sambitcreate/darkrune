//! Right-edge vertical icon navigation rail (`VerticalIconRail`, Image 3) with
//! `matched_in_place` sliding elevated tile, plus `HoverActionRow` (Image 2)
//! using zero-rebuild `.hover_group()` + `.group_opacity(0.0, 1.0)`.

use std::rc::Rc;

use rune::{El, Haptic, Icon, Spring, Tx, col, el, icon, row, text};

use crate::state::AppState;
use crate::tokens::{border, radius, size, space};
use crate::ui::lighting::{MARK_FLAT, MARK_RAIL_TILE};
use crate::ui::theme::StudioTheme;

/// Canonical width of the docked vertical inspector icon rail (points).
pub const VERTICAL_RAIL_W: f32 = 54.0;

/// Single tool/tab item inside a [`VerticalIconRail`].
#[derive(Clone, Copy)]
pub struct RailItem<T> {
    pub value: T,
    pub label: &'static str,
    pub icon: &'static Icon,
    pub badge_dot: bool,
}

impl<T> RailItem<T> {
    pub const fn new(value: T, label: &'static str, icon: &'static Icon) -> Self {
        Self {
            value,
            label,
            icon,
            badge_dot: false,
        }
    }

    pub const fn with_dot(mut self, dot: bool) -> Self {
        self.badge_dot = dot;
        self
    }
}

type RailSelectCallback<T> = Rc<dyn Fn(&mut AppState, T, &mut Tx)>;
type RowPressCallback = Rc<dyn Fn(&mut AppState, &mut Tx)>;

/// Image 3 right-edge vertical icon navigation rail with a physical spring-gliding
/// elevated active tile (`El::matched(...).matched_in_place()`).
pub struct VerticalIconRail<T: Copy + PartialEq + 'static> {
    group_key: String,
    active: T,
    items: Vec<RailItem<T>>,
    width: f32,
    tile_h: f32,
    aria_label: String,
    on_select: Option<RailSelectCallback<T>>,
}

impl<T: Copy + PartialEq + 'static> VerticalIconRail<T> {
    pub fn new(group_key: impl Into<String>, active: T, items: Vec<RailItem<T>>) -> Self {
        Self {
            group_key: group_key.into(),
            active,
            items,
            width: VERTICAL_RAIL_W,
            tile_h: 50.0,
            aria_label: "Inspector sections".to_owned(),
            on_select: None,
        }
    }

    pub fn width(mut self, w: f32) -> Self {
        self.width = w;
        self
    }

    pub fn tile_height(mut self, h: f32) -> Self {
        self.tile_h = h;
        self
    }

    pub fn aria_label(mut self, label: impl Into<String>) -> Self {
        self.aria_label = label.into();
        self
    }

    pub fn on_select(mut self, f: impl Fn(&mut AppState, T, &mut Tx) + 'static) -> Self {
        self.on_select = Some(Rc::new(f));
        self
    }

    pub fn build(self, theme: &StudioTheme) -> El {
        let k = &theme.kit;
        let tile_r = (theme.card_radius - 4.0).clamp(4.0, 12.0);
        let pill_match_id = format!("{}-rail-pill", self.group_key);

        let label_font = rune::TextStyle {
            size: 9.5,
            line_height: 12.0,
            weight: 520.0,
            ..k.ty.small_medium
        };

        let mut rail = col()
            .key(self.group_key.clone())
            .role("tablist")
            .label(self.aria_label)
            .w(self.width)
            .h_full()
            .px(5.0)
            .py(space::MD)
            .gap(space::XS)
            .items_center()
            .fill(theme.chrome_bg)
            .border_sides(
                [border::NONE, border::NONE, border::NONE, border::HAIRLINE],
                theme.divider,
            )
            .mark(MARK_FLAT);

        for (idx, item) in self.items.into_iter().enumerate() {
            let is_active = item.value == self.active;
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
                .center()
                .gap(3.0)
                .child(icon(item.icon, 14.0).color(ic_col).a11y_hidden())
                .child(text(item.label).font(label_font).color(txt_col));

            let mut tile = el()
                .key(format!("{}-item-{idx}", self.group_key))
                .role("tab")
                .label(item.label)
                .help(item.label)
                .checked(is_active)
                .focusable(true)
                .press_scale(0.96)
                .w_full()
                .h(self.tile_h)
                .radius(tile_r)
                .continuous_corners();

            if !is_active {
                tile = tile.hover(theme.recessed_hover.alpha(0.7));
            }

            if is_active {
                let active_card = theme
                    .apply_elevated_pill(
                        el().key(format!("{}-active-{idx}", self.group_key))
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
                        .a11y_hidden(),
                );
            }

            if let Some(cb) = self.on_select.clone() {
                let val = item.value;
                tile = tile.on_press_tx(move |s: &mut AppState, tx| {
                    if s.appearance.haptics {
                        tx.haptic(Haptic::Selection);
                    }
                    cb(s, val, tx);
                });
            }

            rail = rail.child(tile);
        }

        rail
    }
}

/// Image 2 interactive row (Layers, Scenes, Keyboard Shortcuts) that reveals trailing
/// quick-action icons smoothly on hover using Rune's zero-rebuild `.hover_group()` +
/// `.group_opacity(0.0, 1.0)`.
pub struct HoverActionRow {
    key: String,
    active: bool,
    always_show_actions: bool,
    min_h: f32,
    leading: El,
    actions: El,
    on_press: Option<RowPressCallback>,
}

impl HoverActionRow {
    pub fn new(key: impl Into<String>, leading: El, actions: El) -> Self {
        Self {
            key: key.into(),
            active: false,
            always_show_actions: false,
            min_h: 34.0,
            leading,
            actions,
            on_press: None,
        }
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn always_show_actions(mut self, always: bool) -> Self {
        self.always_show_actions = always;
        self
    }

    pub fn min_height(mut self, h: f32) -> Self {
        self.min_h = h;
        self
    }

    pub fn on_press(mut self, f: impl Fn(&mut AppState, &mut Tx) + 'static) -> Self {
        self.on_press = Some(Rc::new(f));
        self
    }

    pub fn build(self, theme: &StudioTheme) -> El {
        let rest_opacity = if self.active || self.always_show_actions {
            1.0
        } else {
            0.0
        };

        let actions_wrap = row()
            .items_center()
            .gap(space::XS)
            .group_opacity(rest_opacity, 1.0)
            .child(self.actions);

        let mut r = row()
            .key(self.key)
            .w_full()
            .min_h(self.min_h)
            .px(space::MD)
            .py(space::XS)
            .items_center()
            .justify_between()
            .gap(space::SM)
            .radius(theme.pill_radius)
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
            .child(self.leading)
            .child(actions_wrap);

        if self.active {
            r = r.border(border::HAIRLINE, theme.accent.alpha(0.32));
        }

        if let Some(cb) = self.on_press {
            r = r
                .press_scale(0.99)
                .on_press_tx(move |s: &mut AppState, tx| {
                    if s.appearance.haptics {
                        tx.haptic(Haptic::Selection);
                    }
                    cb(s, tx);
                });
        }

        r
    }
}
