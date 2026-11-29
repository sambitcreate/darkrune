//! Tactile pill toggle switch (`StudioSwitch`) and circular accent swatch picker
//! (`AccentSwatchPicker`) matching the Studio Style Lab reference.

use std::rc::Rc;

use rune::{Color, El, Haptic, Shadow, Spring, Tx, el, row};

use crate::state::AppState;
use crate::tokens::{radius, space};
use crate::ui::appearance::AccentPreset;
use crate::ui::lighting::{MARK_CONTROL, MARK_FLAT};
use crate::ui::theme::StudioTheme;

type SwitchToggleCallback = Rc<dyn Fn(&mut AppState, &mut Tx)>;
type AccentSelectCallback = Rc<dyn Fn(&mut AppState, AccentPreset, &mut Tx)>;

/// Tactile 36×21pt pill switch with spring-gliding thumb, inset track shadow,
/// `.press_scale(0.95)`, WAI-ARIA `switch` semantics, and `Haptic::Selection`.
pub struct StudioSwitch {
    key: String,
    aria_label: String,
    on: bool,
    disabled: bool,
    help: Option<String>,
    on_toggle: Option<SwitchToggleCallback>,
}

impl StudioSwitch {
    pub fn new(key: impl Into<String>, aria_label: impl Into<String>, on: bool) -> Self {
        Self {
            key: key.into(),
            aria_label: aria_label.into(),
            on,
            disabled: false,
            help: None,
            on_toggle: None,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }

    pub fn on_toggle(mut self, f: impl Fn(&mut AppState, &mut Tx) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(f));
        self
    }

    pub fn build(self, theme: &StudioTheme) -> El {
        let track_w = 36.0;
        let track_h = 21.0;
        let thumb_d = 16.0;
        let pad = 2.5;
        let thumb_x = if self.on {
            track_w - thumb_d - pad
        } else {
            pad
        };

        let track_bg = if self.on {
            theme.switch_on_bg
        } else {
            theme.track_bg
        };

        let thumb = el()
            .key(format!("{}-thumb", self.key))
            .absolute(thumb_x, pad)
            .size(thumb_d, thumb_d)
            .radius(radius::circle(thumb_d))
            .fill(Color::WHITE)
            .box_shadow(Shadow {
                x: 0.0,
                y: 1.0,
                blur: 3.0,
                spread: 0.0,
                color: Color::BLACK.alpha(0.28),
                inset: false,
            })
            .motion(Spring::new(0.20, 0.08))
            .mark(MARK_CONTROL)
            .a11y_hidden();

        let mut sw = StudioTheme::apply_shadows(
            el().key(self.key)
                .role("switch")
                .label(self.aria_label)
                .checked(self.on)
                .focusable(!self.disabled)
                .size(track_w, track_h)
                .radius(radius::circle(track_h))
                .fill(track_bg)
                .mark(MARK_FLAT)
                .child(thumb),
            &theme.inset_shadows,
        );

        if let Some(h) = self.help {
            sw = sw.help(h);
        }

        if self.disabled {
            sw = sw.opacity(0.45);
        } else {
            sw = sw.press_scale(0.95);
            if let Some(cb) = self.on_toggle {
                sw = sw.on_press_tx(move |s: &mut AppState, tx| {
                    if s.appearance.haptics {
                        tx.haptic(Haptic::Selection);
                    }
                    cb(s, tx);
                });
            }
        }

        sw
    }
}

/// 3-dot circular Accent preset picker (`Cobalt`, `Vermilion`, `Graphite`) with an outer
/// focus/selection halo ring around the active dot.
pub struct AccentSwatchPicker {
    key: String,
    active: AccentPreset,
    dot_size: f32,
    on_select: Option<AccentSelectCallback>,
}

impl AccentSwatchPicker {
    pub fn new(key: impl Into<String>, active: AccentPreset) -> Self {
        Self {
            key: key.into(),
            active,
            dot_size: 20.0,
            on_select: None,
        }
    }

    pub fn dot_size(mut self, size: f32) -> Self {
        self.dot_size = size;
        self
    }

    pub fn on_select(mut self, f: impl Fn(&mut AppState, AccentPreset, &mut Tx) + 'static) -> Self {
        self.on_select = Some(Rc::new(f));
        self
    }

    pub fn build(self, theme: &StudioTheme) -> El {
        let outer = self.dot_size + 6.0;
        let mut group = row()
            .key(self.key.clone())
            .role("radiogroup")
            .label("Accent color")
            .items_center()
            .gap(space::SM);

        for preset in AccentPreset::ALL {
            let is_active = preset == self.active;
            let dot_color = StudioTheme::accent_swatch_color(preset, theme.dark);
            let ring_color = if preset == AccentPreset::Graphite {
                if theme.dark {
                    crate::tokens::srgb(0.42, 0.58, 0.96)
                } else {
                    crate::tokens::srgb(0.17, 0.42, 0.95)
                }
            } else {
                dot_color
            };

            let inner_dot = el()
                .size(self.dot_size, self.dot_size)
                .radius(radius::circle(self.dot_size))
                .fill(dot_color)
                .border(0.5, theme.swatch_rim)
                .opacity(if is_active { 1.0 } else { 0.82 })
                .a11y_hidden();

            let mut swatch_btn = el()
                .key(format!("{}-{}", self.key, preset.slug()))
                .role("radio")
                .label(format!("{} accent", preset.label()))
                .help(format!("{} accent", preset.label()))
                .checked(is_active)
                .focusable(true)
                .press_scale(0.94)
                .size(outer, outer)
                .center()
                .radius(radius::circle(outer))
                .fill(theme.card_bg)
                .child(inner_dot);

            if is_active {
                swatch_btn = swatch_btn.border(2.0, ring_color);
            } else {
                swatch_btn = swatch_btn.hover(theme.recessed_hover);
            }

            if let Some(cb) = self.on_select.clone() {
                swatch_btn = swatch_btn.on_press_tx(move |s: &mut AppState, tx| {
                    if s.appearance.haptics {
                        tx.haptic(Haptic::Selection);
                    }
                    cb(s, preset, tx);
                });
            }

            group = group.child(swatch_btn);
        }

        group
    }
}
