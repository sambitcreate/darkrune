//! Scrubbable tabular numeric pill (`ScrubNumericPill`) and Image 1 dashed box-model
//! margin visualizer (`ProofMarginBoxModel`) using `El::border_dash(3.0, 3.0)`.

use std::cell::Cell;
use std::ops::RangeInclusive;
use std::rc::Rc;

use rune::{
    Cursor, Drag, El, Haptic, ImpactStrength, Key, KeyEvent, Phase, Tx, col, el, icon, row, text,
};
use rune_theme_opencode::icons;

use crate::state::AppState;
use crate::tokens::{border, size, space, ty};
use crate::ui::button::ICON_SCRUB_LR;
use crate::ui::slider::{slider_fine_drag_value, slider_kbd_step};
use crate::ui::theme::StudioTheme;

thread_local! {
    static SCRUB_ANCHOR: Cell<(f32, f32)> = const { Cell::new((0.0, 0.0)) };
}

type ScrubCallback = Rc<dyn Fn(&mut AppState, f32, bool, &mut Tx)>;
type LinkToggleCallback = Rc<dyn Fn(&mut AppState, &mut Tx)>;

/// Horizontal drag-to-scrub numeric readout pill (`Cursor::ResizeEw`, `'tnum' 1`,
/// `⌥`-0.2× fine scrub, double-click reset, keyboard arrow nudge).
pub struct ScrubNumericPill {
    key: String,
    aria_label: String,
    value: f32,
    range: RangeInclusive<f32>,
    reset_val: f32,
    formatted: String,
    width: Option<f32>,
    show_arrows: bool,
    on_change: Option<ScrubCallback>,
}

impl ScrubNumericPill {
    pub fn new(
        key: impl Into<String>,
        aria_label: impl Into<String>,
        value: f32,
        range: RangeInclusive<f32>,
        formatted: impl Into<String>,
    ) -> Self {
        Self {
            key: key.into(),
            aria_label: aria_label.into(),
            value,
            range,
            reset_val: 0.0,
            formatted: formatted.into(),
            width: None,
            show_arrows: true,
            on_change: None,
        }
    }

    pub fn reset_val(mut self, reset_val: f32) -> Self {
        self.reset_val = reset_val;
        self
    }

    pub fn width(mut self, w: f32) -> Self {
        self.width = Some(w);
        self
    }

    pub fn show_arrows(mut self, show: bool) -> Self {
        self.show_arrows = show;
        self
    }

    pub fn on_change(mut self, f: impl Fn(&mut AppState, f32, bool, &mut Tx) + 'static) -> Self {
        self.on_change = Some(Rc::new(f));
        self
    }

    pub fn build(self, theme: &StudioTheme) -> El {
        let k = &theme.kit;
        let min = *self.range.start();
        let max = *self.range.end();
        let span = (max - min).max(1e-6);
        let reset_val = self.reset_val.clamp(min, max);
        let modified = (self.value - reset_val).abs() > span * 0.0025;

        let mut pill = row()
            .key(self.key)
            .role("spinbutton")
            .label(self.aria_label)
            .range_value(f64::from(self.value), f64::from(min), f64::from(max))
            .a11y_value(self.formatted.clone())
            .focusable(true)
            .cursor(Cursor::ResizeEw)
            .h(24.0)
            .px(space::SM)
            .items_center()
            .justify_between()
            .gap(space::XS)
            .hover(theme.recessed_hover)
            .help("Drag left/right to scrub • ⌥-drag for 0.2× fine • Double-click to reset");

        if let Some(w) = self.width {
            pill = pill.w(w);
        }
        if self.show_arrows {
            pill = pill.child(
                icon(&ICON_SCRUB_LR, 10.0)
                    .color(theme.ink_faint)
                    .a11y_hidden(),
            );
        }
        pill = pill.child(
            text(self.formatted)
                .font(ty::mono_compact(k))
                .color(if modified { theme.ink } else { theme.ink_muted }),
        );

        let pill = theme.apply_recessed_field(pill);

        let Some(cb) = self.on_change else {
            return pill;
        };
        let cb_drag = cb.clone();
        let cb_key = cb;
        let current = self.value;

        pill.on_drag(move |s: &mut AppState, d: &mut Drag, tx: &mut Tx| {
            if d.clicks >= 2 {
                if d.phase == Phase::Down {
                    if s.appearance.haptics {
                        tx.haptic(Haptic::Impact(ImpactStrength::Light));
                    }
                    cb_drag(s, reset_val, true, tx);
                }
                return;
            }
            let alt = s.current_mods.alt;
            let next = match d.phase {
                Phase::Down => {
                    let init = current.clamp(min, max);
                    SCRUB_ANCHOR.set((init, d.dx));
                    init
                }
                Phase::Move | Phase::Up => {
                    let (anchor_val, anchor_dx) = SCRUB_ANCHOR.get();
                    if alt {
                        slider_fine_drag_value(anchor_val, d.dx - anchor_dx, 140.0, min, max)
                    } else {
                        (anchor_val + ((d.dx - anchor_dx) / 140.0) * span).clamp(min, max)
                    }
                }
            };
            cb_drag(s, next, d.phase == Phase::Up, tx);
        })
        .on_key(move |s: &mut AppState, ev: &KeyEvent, tx: &mut Tx| {
            let step = slider_kbd_step(
                span,
                ev.mods.shift || s.current_mods.shift,
                ev.mods.alt || s.current_mods.alt,
            );
            let next = match &ev.key {
                Key::Left | Key::Down => Some((current - step).clamp(min, max)),
                Key::Right | Key::Up => Some((current + step).clamp(min, max)),
                Key::Backspace | Key::Delete => Some(reset_val),
                _ => None,
            };
            if let Some(v) = next {
                if s.appearance.haptics {
                    tx.haptic(Haptic::Selection);
                }
                cb_key(s, v, true, tx);
                true
            } else {
                false
            }
        })
    }
}

/// Image 1 dashed box-model visualizer for Proof Margins / Crop Insets.
/// Displays a dashed outer frame (`El::border_dash(3.0, 3.0)`), top/right/bottom/left
/// tabular margin readouts, and a central accent Link/Lock button.
pub struct ProofMarginBoxModel {
    key: String,
    top_label: String,
    right_label: String,
    bottom_label: String,
    left_label: String,
    linked: bool,
    on_toggle_link: Option<LinkToggleCallback>,
}

impl ProofMarginBoxModel {
    pub fn uniform(key: impl Into<String>, value_label: impl Into<String>, linked: bool) -> Self {
        let lbl = value_label.into();
        Self {
            key: key.into(),
            top_label: lbl.clone(),
            right_label: lbl.clone(),
            bottom_label: lbl.clone(),
            left_label: lbl,
            linked,
            on_toggle_link: None,
        }
    }

    pub fn edges(
        key: impl Into<String>,
        top: impl Into<String>,
        right: impl Into<String>,
        bottom: impl Into<String>,
        left: impl Into<String>,
        linked: bool,
    ) -> Self {
        Self {
            key: key.into(),
            top_label: top.into(),
            right_label: right.into(),
            bottom_label: bottom.into(),
            left_label: left.into(),
            linked,
            on_toggle_link: None,
        }
    }

    pub fn on_toggle_link(mut self, f: impl Fn(&mut AppState, &mut Tx) + 'static) -> Self {
        self.on_toggle_link = Some(Rc::new(f));
        self
    }

    pub fn build(self, theme: &StudioTheme) -> El {
        let k = &theme.kit;
        let readout = |lbl: String| text(lbl).font(ty::mono_compact(k)).color(theme.ink);

        let mut link_btn = row()
            .key(format!("{}-link", self.key))
            .role("button")
            .label(if self.linked {
                "Margins linked"
            } else {
                "Margins unlinked"
            })
            .checked(self.linked)
            .focusable(true)
            .press_scale(0.95)
            .h(26.0)
            .px(12.0)
            .center()
            .radius(theme.pill_radius)
            .continuous_corners()
            .fill(if self.linked {
                theme.accent
            } else {
                theme.elevated_bg
            })
            .border(
                border::HAIRLINE,
                if self.linked {
                    theme.accent
                } else {
                    theme.border_strong
                },
            )
            .child(
                icon(&icons::LINK, size::ICON_SM)
                    .color(if self.linked {
                        theme.accent_fg
                    } else {
                        theme.ink_muted
                    })
                    .a11y_hidden(),
            );

        if let Some(cb) = self.on_toggle_link {
            link_btn = link_btn.on_press_tx(move |s: &mut AppState, tx| {
                if s.appearance.haptics {
                    tx.haptic(Haptic::Selection);
                }
                cb(s, tx);
            });
        }

        let inner_box = el()
            .w(84.0)
            .h(44.0)
            .center()
            .radius(theme.pill_radius)
            .continuous_corners()
            .fill(theme.card_bg)
            .border(border::REGULAR, theme.border_strong)
            .child(link_btn);

        col()
            .key(self.key)
            .w_full()
            .py(space::MD)
            .px(space::LG)
            .items_center()
            .gap(space::SM)
            .radius(theme.control_radius)
            .continuous_corners()
            .fill(theme.recessed_bg)
            .border(border::REGULAR, theme.border_strong)
            .border_dash(3.0, 3.0)
            .child(readout(self.top_label))
            .child(
                row()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .px(space::MD)
                    .child(readout(self.left_label))
                    .child(inner_box)
                    .child(readout(self.right_label)),
            )
            .child(readout(self.bottom_label))
    }
}
