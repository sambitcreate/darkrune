//! Multi-stop spectral gradient sliders (`SpectralSlider`) and inline visibility+opacity
//! rows (`EyeOpacitySlider`) sharing the `StudioSlider` interaction engine.

use std::f32::consts::FRAC_PI_2;
use std::ops::RangeInclusive;
use std::rc::Rc;
use std::sync::OnceLock;

use rune::{Color, Cursor, El, Haptic, Tx, col, el, icon, row, text};
use rune_theme_opencode::icons;

use crate::state::AppState;
use crate::tokens::{radius, size, space, srgb, ty};
use crate::ui::lighting::{MARK_CONTROL, MARK_PILL};
use crate::ui::slider::{SliderCallback, StudioSlider, attach_slider_handlers};
use crate::ui::theme::StudioTheme;

/// Multi-stop spectral linear-gradient slider for Temperature, Tint, and Hue.
pub struct SpectralSlider {
    key: String,
    label: String,
    value: f32,
    range: RangeInclusive<f32>,
    reset_val: f32,
    value_fmt: String,
    width: f32,
    stops: &'static [(f32, Color)],
    on_change: Option<SliderCallback>,
}

impl SpectralSlider {
    pub fn new(
        key: impl Into<String>,
        label: impl Into<String>,
        value: f32,
        range: RangeInclusive<f32>,
        value_fmt: impl Into<String>,
        stops: &'static [(f32, Color)],
    ) -> Self {
        let reset_val = if *range.start() <= 0.0 && *range.end() >= 0.0 {
            0.0
        } else {
            *range.start()
        };
        Self {
            key: key.into(),
            label: label.into(),
            value,
            range,
            reset_val,
            value_fmt: value_fmt.into(),
            width: size::CARD_INNER_W,
            stops,
            on_change: None,
        }
    }

    pub fn reset_val(mut self, reset_val: f32) -> Self {
        self.reset_val = reset_val;
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width.max(110.0);
        self
    }

    pub fn on_change(mut self, f: impl Fn(&mut AppState, f32, bool, &mut Tx) + 'static) -> Self {
        self.on_change = Some(Rc::new(f));
        self
    }

    /// Cool Kelvin blue -> neutral daylight -> warm amber tungsten gradient stops (cached).
    pub fn temperature_stops() -> &'static [(f32, Color)] {
        static STOPS: OnceLock<[(f32, Color); 5]> = OnceLock::new();
        STOPS.get_or_init(|| {
            [
                (0.00, srgb(0.26, 0.56, 0.96)),
                (0.28, srgb(0.58, 0.78, 0.96)),
                (0.50, srgb(0.88, 0.89, 0.91)),
                (0.72, srgb(0.96, 0.80, 0.46)),
                (1.00, srgb(0.95, 0.56, 0.18)),
            ]
        })
    }

    /// Cool fluorescent green -> neutral -> warm magenta tint gradient stops (cached).
    pub fn tint_stops() -> &'static [(f32, Color)] {
        static STOPS: OnceLock<[(f32, Color); 5]> = OnceLock::new();
        STOPS.get_or_init(|| {
            [
                (0.00, srgb(0.22, 0.78, 0.46)),
                (0.28, srgb(0.60, 0.86, 0.70)),
                (0.50, srgb(0.88, 0.88, 0.90)),
                (0.72, srgb(0.88, 0.62, 0.84)),
                (1.00, srgb(0.88, 0.28, 0.76)),
            ]
        })
    }

    /// Full 360° perceptual hue spectrum gradient stops (cached).
    pub fn hue_stops() -> &'static [(f32, Color)] {
        static STOPS: OnceLock<[(f32, Color); 7]> = OnceLock::new();
        STOPS.get_or_init(|| {
            [
                (0.00, srgb(0.94, 0.28, 0.28)),
                (0.17, srgb(0.95, 0.78, 0.22)),
                (0.33, srgb(0.26, 0.82, 0.40)),
                (0.50, srgb(0.20, 0.80, 0.88)),
                (0.67, srgb(0.30, 0.50, 0.96)),
                (0.83, srgb(0.82, 0.30, 0.88)),
                (1.00, srgb(0.94, 0.28, 0.28)),
            ]
        })
    }

    pub fn build(self, theme: &StudioTheme) -> El {
        let k = &theme.kit;
        let min = *self.range.start();
        let max = *self.range.end();
        let span = (max - min).max(1e-6);
        let norm = ((self.value - min) / span).clamp(0.0, 1.0);
        let modified = (self.value - self.reset_val).abs() > (span * 0.0025);
        let kbd_step = (f64::from(span) / 40.0).max(1e-4);

        let bar_h = 10.0;
        let hit_h = 24.0;
        let thumb_d = 17.0;
        let travel = (self.width - thumb_d).max(1.0);
        let thumb_x = norm * travel;
        let bar_y = (hit_h - bar_h) * 0.5;
        let thumb_y = (hit_h - thumb_d) * 0.5;

        let bar = el()
            .absolute(0.0, bar_y)
            .size(self.width, bar_h)
            .radius(radius::circle(bar_h))
            .fill(theme.recessed_bg)
            .linear_gradient(FRAC_PI_2, self.stops)
            .border(0.5, Color::BLACK.alpha(0.14))
            .mark(MARK_CONTROL)
            .a11y_hidden();

        let thumb = StudioTheme::apply_shadows(
            el().absolute(thumb_x, thumb_y)
                .size(thumb_d, thumb_d)
                .radius(radius::circle(thumb_d))
                .fill(Color::WHITE)
                .border(2.0, srgb(0.10, 0.11, 0.13))
                .mark(MARK_PILL)
                .a11y_hidden(),
            &theme.thumb_shadows,
        );

        let cb: SliderCallback = self.on_change.unwrap_or_else(|| Rc::new(|_, _, _, _| {}));

        let key_for_drag = self.key.clone();
        let track_area = attach_slider_handlers(
            el().key(self.key)
                .role("slider")
                .label(self.label.clone())
                .help("Drag spectral slider • ⌥-drag for 0.2× fine • Double-click to reset")
                .range_value(f64::from(self.value), f64::from(min), f64::from(max))
                .range_step(kbd_step)
                .a11y_value(self.value_fmt.clone())
                .focusable(true)
                .cursor(Cursor::ResizeEw)
                .w(self.width)
                .h(hit_h)
                .child(bar)
                .child(thumb),
            key_for_drag,
            self.value,
            min,
            max,
            self.reset_val,
            false,
            true,
            cb,
        );

        let header = row()
            .w_full()
            .items_center()
            .justify_between()
            .child(
                text(self.label)
                    .font(if modified {
                        ty::control_label_medium(k)
                    } else {
                        ty::control_label(k)
                    })
                    .color(if modified { theme.ink } else { theme.ink_muted }),
            )
            .child(
                text(self.value_fmt)
                    .font(ty::mono_compact(k))
                    .color(if modified { theme.ink } else { theme.ink_muted }),
            );

        col().w(self.width).gap(3.0).child(header).child(track_area)
    }
}

/// Callback invoked whenever a toggle icon inside a slider row is pressed.
pub type ToggleCallback = Rc<dyn Fn(&mut AppState, &mut Tx)>;

/// Inline Effect row: leading Eye visibility toggle + compact label + inline opacity slider.
pub struct EyeOpacitySlider {
    key: String,
    label: String,
    enabled: bool,
    opacity: f32,
    width: f32,
    on_toggle: Option<ToggleCallback>,
    on_change: Option<SliderCallback>,
}

impl EyeOpacitySlider {
    pub fn new(
        key: impl Into<String>,
        label: impl Into<String>,
        enabled: bool,
        opacity: f32,
    ) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            enabled,
            opacity: opacity.clamp(0.0, 1.0),
            width: size::CARD_INNER_W,
            on_toggle: None,
            on_change: None,
        }
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width.max(160.0);
        self
    }

    pub fn on_toggle(mut self, f: impl Fn(&mut AppState, &mut Tx) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(f));
        self
    }

    pub fn on_change(mut self, f: impl Fn(&mut AppState, f32, bool, &mut Tx) + 'static) -> Self {
        self.on_change = Some(Rc::new(f));
        self
    }

    pub fn build(self, theme: &StudioTheme) -> El {
        let eye_ic = if self.enabled {
            &icons::EYE
        } else {
            &icons::OUTLINE_EYE_SLASH
        };

        let mut eye_btn = row()
            .key(format!("{}-eye", self.key))
            .role("button")
            .label(format!("Toggle {}", self.label))
            .checked(self.enabled)
            .focusable(true)
            .press_scale(0.94)
            .size(24.0, 24.0)
            .center()
            .radius(theme.thumb_radius)
            .continuous_corners()
            .hover(theme.recessed_hover)
            .mark(MARK_CONTROL)
            .child(
                icon(eye_ic, size::ICON_MD)
                    .color(if self.enabled {
                        theme.ink
                    } else {
                        theme.ink_faint
                    })
                    .a11y_hidden(),
            );

        if let Some(cb) = self.on_toggle {
            eye_btn = eye_btn.on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                if s.appearance.haptics {
                    tx.haptic(Haptic::Selection);
                }
                cb(s, tx);
            });
        }

        let pct = (self.opacity * 100.0).round() as i32;
        let slider_w = (self.width - 32.0).max(110.0);
        let mut sl = StudioSlider::new(
            self.key,
            self.label,
            self.opacity,
            0.0..=1.0,
            format!("{pct}%"),
        )
        .reset_val(1.0)
        .width(slider_w)
        .capsule_height(26.0);
        if let Some(cb) = self.on_change {
            sl = sl.on_change_rc(cb);
        }

        row()
            .w(self.width)
            .items_center()
            .gap(space::SM)
            .opacity(if self.enabled { 1.0 } else { 0.55 })
            .child(eye_btn)
            .child(sl.build(theme))
    }
}
