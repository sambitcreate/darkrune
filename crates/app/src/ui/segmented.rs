//! Spring-animated segmented control (`StudioSegmented`) using Rune's native
//! `El::matched(key).matched_in_place()` + `Spring::new(0.22, 0.06)` + `Haptic::Selection`.

use std::rc::Rc;

use rune::{Cursor, El, Haptic, Spring, Tx, el, row, text};

use crate::state::AppState;
use crate::tokens::{space, ty};
use crate::ui::appearance::CardSurface;
use crate::ui::focus::FocusExt as _;
use crate::ui::lighting::{MARK_CONTROL, MARK_PILL};
use crate::ui::theme::StudioTheme;

/// Single option inside a [`StudioSegmented`] control.
#[derive(Clone, Copy)]
pub struct StudioSegment<T> {
    pub value: T,
    pub label: &'static str,
}

impl<T> StudioSegment<T> {
    pub const fn new(value: T, label: &'static str) -> Self {
        Self { value, label }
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
    disabled: bool,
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
            disabled: false,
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

    /// Disables pointer presses, hover states, and keyboard focus with `Cursor::NotAllowed`
    /// and dimmed `0.48` opacity.
    #[allow(dead_code)]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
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
        let seg_h = if self.compact { 24.0 } else { 30.0 };
        let px_seg = if self.compact { 9.0 } else { 12.0 };
        // Keep outer track and inner active pill strictly concentric so Apple continuous
        // squircles don't saturate the outer compact track into a semicircle while the inner
        // pill stays visibly boxier.
        let outer_r = if self.compact {
            theme.control_radius.min(9.5)
        } else {
            theme.control_radius
        };
        let inner_r = (outer_r - 3.0).max(3.0);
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
            .radius(outer_r)
            .continuous_corners()
            .mark(MARK_CONTROL);

        if self.full_width {
            track = track.w_full();
        }
        if let Some(lbl) = self.aria_label {
            track = track.label(lbl);
        }
        if self.disabled {
            track = track
                .disabled(true)
                .hit()
                .cursor(Cursor::NotAllowed)
                .opacity(0.48);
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

        let active_font = if self.compact {
            ty::button_compact(k)
        } else {
            ty::control_label_medium(k)
        };
        let rest_font = if self.compact {
            ty::button_compact_rest(k)
        } else {
            ty::control_label(k)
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
            if !seg.label.is_empty() {
                label_row = label_row.child(
                    text(seg.label)
                        .font(if is_active { active_font } else { rest_font })
                        .color(fg),
                );
            }

            let mut seg_el = row()
                .key(format!("{}-seg-{idx}", self.group_key))
                .role(item_role)
                .checked(is_active)
                .focusable(!self.disabled)
                .focus_inset(theme)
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
            if self.disabled {
                seg_el = seg_el.disabled(true).hit().cursor(Cursor::NotAllowed);
            } else {
                seg_el = seg_el.press_scale(0.98);
                if !is_active {
                    seg_el = seg_el.hover(theme.recessed_hover.alpha(0.65));
                }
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

            if !self.disabled
                && let Some(cb) = self.on_select.clone()
            {
                let val = seg.value;
                seg_el = seg_el.on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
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
