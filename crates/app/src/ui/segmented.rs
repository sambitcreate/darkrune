//! Spring-animated segmented control (`StudioSegmented`) using Rune's native
//! `El::matched(key).matched_in_place()` + `Spring::new(0.22, 0.06)` + `Haptic::Selection`.

use std::rc::Rc;

use rune::{El, Haptic, Icon, Spring, Tx, el, icon, row, text};

use crate::state::AppState;
use crate::tokens::{size, space, ty};
use crate::ui::appearance::CardSurface;
use crate::ui::lighting::{MARK_FLAT, MARK_PILL};
use crate::ui::theme::StudioTheme;

/// Single option inside a [`StudioSegmented`] control.
#[derive(Clone, Copy)]
pub struct StudioSegment<T> {
    pub value: T,
    pub label: &'static str,
    pub icon: Option<&'static Icon>,
}

impl<T> StudioSegment<T> {
    pub const fn new(value: T, label: &'static str) -> Self {
        Self {
            value,
            label,
            icon: None,
        }
    }

    pub const fn with_icon(value: T, label: &'static str, icon: &'static Icon) -> Self {
        Self {
            value,
            label,
            icon: Some(icon),
        }
    }

    pub const fn icon_only(value: T, icon: &'static Icon) -> Self {
        Self {
            value,
            label: "",
            icon: Some(icon),
        }
    }
}

type SegSelectCallback<T> = Rc<dyn Fn(&mut AppState, T, &mut Tx)>;

/// Recessed segmented control with a physical spring-gliding elevated selection pill.
pub struct StudioSegmented<T: Copy + PartialEq + 'static> {
    group_key: String,
    active: T,
    segments: Vec<StudioSegment<T>>,
    compact: bool,
    equal_width: bool,
    full_width: bool,
    role: &'static str,
    aria_label: Option<String>,
    on_select: Option<SegSelectCallback<T>>,
}

impl<T: Copy + PartialEq + 'static> StudioSegmented<T> {
    pub fn new(group_key: impl Into<String>, active: T, segments: Vec<StudioSegment<T>>) -> Self {
        Self {
            group_key: group_key.into(),
            active,
            segments,
            compact: false,
            equal_width: true,
            full_width: false,
            role: "radiogroup",
            aria_label: None,
            on_select: None,
        }
    }

    /// Compact `24pt` inner height (ideal for toolbar/inline controls); default is `28pt`.
    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }

    /// Equal-width columns (`grow(1.0)`) vs content-hugging pills. Default: `true`.
    pub fn equal_width(mut self, equal: bool) -> Self {
        self.equal_width = equal;
        self
    }

    /// Stretch track to `w_full()`.
    pub fn full_width(mut self, full: bool) -> Self {
        self.full_width = full;
        self
    }

    /// Use `tablist` / `tab` ARIA semantics instead of `radiogroup` / `radio`.
    #[allow(clippy::wrong_self_convention)]
    pub fn as_tablist(mut self) -> Self {
        self.role = "tablist";
        self
    }

    pub fn aria_label(mut self, label: impl Into<String>) -> Self {
        self.aria_label = Some(label.into());
        self
    }

    pub fn on_select(mut self, f: impl Fn(&mut AppState, T, &mut Tx) + 'static) -> Self {
        self.on_select = Some(Rc::new(f));
        self
    }

    pub fn build(self, theme: &StudioTheme) -> El {
        let k = &theme.kit;
        let seg_h = if self.compact { 24.0 } else { 28.0 };
        let px_seg = if self.compact { 8.0 } else { 11.0 };
        let inner_r = (theme.control_radius - 2.0).max(2.0);
        let pill_match_id = format!("{}-pill", self.group_key);
        let item_role = if self.role == "tablist" {
            "tab"
        } else {
            "radio"
        };

        let mut track = row()
            .key(self.group_key.clone())
            .role(self.role)
            .padding(3.0)
            .gap(2.0)
            .items_center()
            .radius(theme.control_radius)
            .continuous_corners()
            .mark(MARK_FLAT);

        if self.full_width {
            track = track.w_full();
        }
        if let Some(lbl) = self.aria_label {
            track = track.label(lbl);
        }

        track = match theme.cfg.card_surface {
            CardSurface::Outline => track
                .fill(theme.recessed_bg)
                .border(1.0, theme.border_strong),
            CardSurface::Filled => track.fill(theme.recessed_bg).border(0.5, theme.divider),
            CardSurface::Shadow => {
                StudioTheme::apply_shadows(track.fill(theme.recessed_bg), &theme.inset_shadows)
            }
        };

        let label_font = if self.compact {
            rune::TextStyle {
                size: 11.0,
                line_height: 15.0,
                weight: 500.0,
                ..k.ty.small_medium
            }
        } else {
            ty::control_label_medium(k)
        };

        for (idx, seg) in self.segments.into_iter().enumerate() {
            let is_active = seg.value == self.active;
            let fg = if is_active {
                theme.ink
            } else {
                theme.ink_muted
            };

            let mut label_row = row()
                .items_center()
                .justify_center()
                .gap(space::XS)
                .px(px_seg);
            if let Some(ic) = seg.icon {
                let ic_size = if self.compact {
                    size::ICON_XS
                } else {
                    size::ICON_SM
                };
                label_row = label_row.child(icon(ic, ic_size).color(fg).a11y_hidden());
            }
            if !seg.label.is_empty() {
                label_row = label_row.child(text(seg.label).font(label_font).color(fg));
            }

            let mut seg_el = row()
                .key(format!("{}-seg-{idx}", self.group_key))
                .role(item_role)
                .checked(is_active)
                .focusable(true)
                .press_scale(0.98)
                .h(seg_h)
                .center()
                .radius(inner_r)
                .continuous_corners();

            if !seg.label.is_empty() {
                seg_el = seg_el.label(seg.label);
            }
            if self.equal_width {
                seg_el = seg_el.grow(1.0).min_w(0.0);
            }
            if !is_active {
                seg_el = seg_el.hover(theme.recessed_hover.alpha(0.65));
            }

            if is_active {
                let sliding_pill = theme
                    .apply_elevated_pill(
                        el().key(format!("{}-pill-{idx}", self.group_key))
                            .matched(pill_match_id.clone())
                            .matched_in_place()
                            .matched_motion(Spring::new(0.22, 0.06))
                            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                            .a11y_hidden(),
                        inner_r,
                    )
                    .mark(MARK_PILL);
                seg_el = seg_el.child(sliding_pill);
            }

            seg_el = seg_el.child(label_row);

            if let Some(cb) = self.on_select.clone() {
                let val = seg.value;
                seg_el = seg_el.on_press_tx(move |s: &mut AppState, tx| {
                    if s.appearance.haptics {
                        tx.haptic(Haptic::Selection);
                    }
                    cb(s, val, tx);
                });
            }

            track = track.child(seg_el);
        }

        track
    }
}
