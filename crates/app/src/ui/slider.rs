//! Unified Studio photographic sliders (`StudioSlider`, `SpectralSlider`, `EyeOpacitySlider`).
//!
//! All three visual archetypes (`SliderStyle::Capsule`, `SliderStyle::Paddle`,
//! `SliderStyle::ThinRing`) share one interaction engine:
//! - Drag scrubbing (`Phase::Down | Move | Up`)
//! - `⌥`-drag `0.2×` fine precision around the drag anchor
//! - Double-click (`d.clicks >= 2`) instant reset to `reset_val`
//! - Magnetic zero detent with `Haptic::Impact(ImpactStrength::Light)` when snapping into neutral
//! - Full keyboard navigation (`Arrow`, `Shift+Arrow` 5×, `⌥+Arrow` 0.2×, `Backspace`/`Delete` reset, `Home`/`End`)
//! - WAI-ARIA `role("slider")`, `range_value`, `range_step`, `a11y_value`

use std::cell::Cell;
use std::f32::consts::FRAC_PI_2;
use std::ops::RangeInclusive;
use std::rc::Rc;

use rune::{
    Color, Cursor, Drag, El, Haptic, ImpactStrength, Key, KeyEvent, Phase, Shadow, Tx, col, el,
    icon, row, text,
};
use rune_theme_opencode::icons;

use crate::state::AppState;
use crate::tokens::{border, radius, size, space, srgb, ty};
use crate::ui::appearance::{CardSurface, SliderStyle};
use crate::ui::button::ICON_SCRUB_LR;
use crate::ui::theme::StudioTheme;

thread_local! {
    /// Drag anchor for `⌥`-drag `0.2×` fine precision delta scrubbing:
    /// `(anchor_val, anchor_dx, alt_active, was_at_detent)`.
    static SLIDER_DRAG_ANCHOR: Cell<(f32, f32, bool, bool)> = const { Cell::new((0.0, 0.0, false, false)) };
}

/// Maps normalized `[0, 1]` scrub position into `min..=max` with a magnetic zero detent
/// around `reset_val`. Returns `(value, snapped_to_detent)`.
#[inline]
pub fn slider_value_from_norm(norm: f32, min: f32, max: f32, reset_val: f32) -> (f32, bool) {
    let span = max - min;
    if !span.is_finite() || span <= 0.0 {
        return (min, false);
    }
    let n = norm.clamp(0.0, 1.0);
    let reset_norm = ((reset_val - min) / span).clamp(0.0, 1.0);
    if reset_norm > 0.02 && reset_norm < 0.98 && (n - reset_norm).abs() < 0.016 {
        return (reset_val, true);
    }
    ((min + n * span).clamp(min, max), false)
}

/// Fine `⌥`-drag delta scrub (`0.2×` sensitivity around the drag anchor value,
/// without magnetic zero snapping so `0.01` micro-adjustments near zero work cleanly).
#[inline]
pub fn slider_fine_drag_value(anchor_val: f32, dx: f32, width: f32, min: f32, max: f32) -> f32 {
    let span = max - min;
    if !span.is_finite() || span <= 0.0 {
        return anchor_val.clamp(min, max);
    }
    let w = width.max(1.0);
    (anchor_val + (dx / w) * span * 0.2).clamp(min, max)
}

/// Keyboard nudge step: `Shift+Arrow` = `5×` coarse, `⌥+Arrow` = `0.2×` fine,
/// plain `Arrow` = standard (`1/40` span).
#[inline]
pub fn slider_kbd_step(span: f32, shift: bool, alt: bool) -> f32 {
    let base = (span / 40.0).max(1e-4);
    if shift {
        base * 5.0
    } else if alt {
        base * 0.2
    } else {
        base
    }
}

/// Callback invoked whenever a slider value changes (`done = true` on release/reset/keyboard).
pub type SliderCallback = Rc<dyn Fn(&mut AppState, f32, bool, &mut Tx)>;

/// Attaches the unified drag + `⌥`-fine + double-click reset + zero-detent haptic + keyboard
/// interaction engine to any slider track element.
#[allow(clippy::too_many_arguments)]
fn attach_slider_handlers(
    el_in: El,
    value: f32,
    min: f32,
    max: f32,
    reset_val: f32,
    relative_scrub: bool,
    on_change: SliderCallback,
) -> El {
    let span = (max - min).max(1e-6);
    let cb_drag = on_change.clone();
    let cb_key = on_change;

    el_in
        .on_drag(move |s: &mut AppState, d: &mut Drag, tx: &mut Tx| {
            if d.clicks >= 2 {
                if d.phase == Phase::Down {
                    if s.appearance.haptics {
                        tx.haptic(Haptic::Impact(ImpactStrength::Light));
                    }
                    cb_drag(s, reset_val, true, tx);
                }
                return;
            }
            let w = d.w.max(1.0);
            let alt = s.current_mods.alt;
            let (next, snapped) = match d.phase {
                Phase::Down => {
                    let (initial, snapped) = if alt || relative_scrub {
                        (value.clamp(min, max), false)
                    } else {
                        slider_value_from_norm(d.x / w, min, max, reset_val)
                    };
                    d.data = initial;
                    SLIDER_DRAG_ANCHOR.set((initial, d.dx, alt, snapped));
                    (initial, snapped)
                }
                Phase::Move | Phase::Up => {
                    let (mut anchor_val, mut anchor_dx, was_alt, was_detent) =
                        SLIDER_DRAG_ANCHOR.get();
                    if alt && !was_alt {
                        anchor_val = d.data;
                        anchor_dx = d.dx;
                        SLIDER_DRAG_ANCHOR.set((anchor_val, anchor_dx, true, was_detent));
                    }
                    let (v, snapped) = if alt {
                        (
                            slider_fine_drag_value(anchor_val, d.dx - anchor_dx, w, min, max),
                            false,
                        )
                    } else if relative_scrub {
                        let scale = (span / 140.0).max(1e-4);
                        let raw = (anchor_val + (d.dx - anchor_dx) * scale).clamp(min, max);
                        let norm = (raw - min) / span;
                        slider_value_from_norm(norm, min, max, reset_val)
                    } else {
                        let res = slider_value_from_norm(d.x / w, min, max, reset_val);
                        if was_alt {
                            SLIDER_DRAG_ANCHOR.set((res.0, d.dx, false, res.1));
                        }
                        res
                    };
                    if snapped && !was_detent && s.appearance.haptics {
                        tx.haptic(Haptic::Impact(ImpactStrength::Light));
                    }
                    SLIDER_DRAG_ANCHOR.set((anchor_val, anchor_dx, alt, snapped));
                    d.data = v;
                    (v, snapped)
                }
            };
            let _ = snapped;
            match d.phase {
                Phase::Down | Phase::Move => cb_drag(s, next, false, tx),
                Phase::Up => cb_drag(s, next, true, tx),
            }
        })
        .on_key(move |s: &mut AppState, ev: &KeyEvent, tx: &mut Tx| {
            let step = slider_kbd_step(
                span,
                ev.mods.shift || s.current_mods.shift,
                ev.mods.alt || s.current_mods.alt,
            );
            let next = match &ev.key {
                Key::Left | Key::Down => Some((value - step).clamp(min, max)),
                Key::Right | Key::Up => Some((value + step).clamp(min, max)),
                Key::Backspace | Key::Delete => Some(reset_val),
                Key::Home => Some(min),
                Key::End => Some(max),
                _ => None,
            };
            if let Some(v) = next {
                if s.appearance.haptics {
                    let h = if (v - reset_val).abs() < 1e-5 {
                        Haptic::Impact(ImpactStrength::Light)
                    } else {
                        Haptic::Selection
                    };
                    tx.haptic(h);
                }
                cb_key(s, v, true, tx);
                true
            } else {
                false
            }
        })
}

/// Multi-style Studio photographic slider (`Capsule`, `Paddle`, `ThinRing`).
pub struct StudioSlider {
    key: String,
    label: String,
    dot_color: Option<Color>,
    value: f32,
    range: RangeInclusive<f32>,
    reset_val: f32,
    value_fmt: String,
    width: f32,
    capsule_height: f32,
    style_override: Option<SliderStyle>,
    on_change: Option<SliderCallback>,
}

impl StudioSlider {
    pub fn new(
        key: impl Into<String>,
        label: impl Into<String>,
        value: f32,
        range: RangeInclusive<f32>,
        value_fmt: impl Into<String>,
    ) -> Self {
        let reset_val = if *range.start() <= 0.0 && *range.end() >= 0.0 {
            0.0
        } else {
            *range.start()
        };
        Self {
            key: key.into(),
            label: label.into(),
            dot_color: None,
            value,
            range,
            reset_val,
            value_fmt: value_fmt.into(),
            width: size::CARD_INNER_W,
            capsule_height: size::CAPSULE_SLIDER_H,
            style_override: None,
            on_change: None,
        }
    }

    pub fn dot_color(mut self, color: Option<Color>) -> Self {
        self.dot_color = color;
        self
    }

    pub fn reset_val(mut self, reset_val: f32) -> Self {
        self.reset_val = reset_val;
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width.max(110.0);
        self
    }

    pub fn capsule_height(mut self, height: f32) -> Self {
        self.capsule_height = height.max(20.0);
        self
    }

    pub fn style_override(mut self, style: SliderStyle) -> Self {
        self.style_override = Some(style);
        self
    }

    pub fn on_change(mut self, f: impl Fn(&mut AppState, f32, bool, &mut Tx) + 'static) -> Self {
        self.on_change = Some(Rc::new(f));
        self
    }

    pub fn build(mut self, theme: &StudioTheme) -> El {
        let style = self.style_override.unwrap_or(theme.cfg.slider_style);
        let cb: SliderCallback = self
            .on_change
            .take()
            .unwrap_or_else(|| Rc::new(|_, _, _, _| {}));

        match style {
            SliderStyle::Capsule => self.build_capsule(theme, cb),
            SliderStyle::Paddle => self.build_paddle(theme, cb),
            SliderStyle::ThinRing => self.build_thin_ring(theme, cb),
        }
    }

    fn label_cluster(&self, theme: &StudioTheme, modified: bool) -> El {
        let k = &theme.kit;
        let mut r = row().items_center().gap(space::SM);
        if let Some(c) = self.dot_color {
            r = r.child(
                el().size(size::CHANNEL_DOT, size::CHANNEL_DOT)
                    .radius(radius::circle(size::CHANNEL_DOT))
                    .fill(c)
                    .a11y_hidden(),
            );
        }
        r.child(
            text(self.label.clone())
                .font(ty::control_label(k))
                .color(if modified { theme.ink } else { theme.ink_muted }),
        )
    }

    fn build_capsule(self, theme: &StudioTheme, cb: SliderCallback) -> El {
        let k = &theme.kit;
        let min = *self.range.start();
        let max = *self.range.end();
        let span = (max - min).max(1e-6);
        let norm = ((self.value - min) / span).clamp(0.0, 1.0);
        let reset_norm = ((self.reset_val - min) / span).clamp(0.0, 1.0);
        let bipolar = reset_norm > 0.02 && reset_norm < 0.98;
        let modified = (self.value - self.reset_val).abs() > (span * 0.0025);
        let width = self.width;
        let height = self.capsule_height;
        let r = theme.pill_radius;

        let origin_norm = if bipolar { reset_norm } else { 0.0 };
        let fill_left = norm.min(origin_norm) * width;
        let fill_w = ((norm - origin_norm).abs() * width).max(0.0);
        let edge_x = (norm * width - size::CAPSULE_EDGE_W * 0.5)
            .clamp(0.0, (width - size::CAPSULE_EDGE_W).max(0.0));
        let kbd_step = (f64::from(span) / 40.0).max(1e-4);

        let content_row = row()
            .w_full()
            .h_full()
            .px(space::LG)
            .items_center()
            .justify_between()
            .child(self.label_cluster(theme, modified))
            .child(
                text(self.value_fmt.clone())
                    .font(ty::mono_value(k))
                    .color(if modified { theme.ink } else { theme.ink_muted }),
            );

        let mut capsule = el()
            .key(self.key)
            .role("slider")
            .label(self.label)
            .help("Drag horizontally to adjust • ⌥-drag for 0.2× fine precision • Double-click to reset")
            .range_value(f64::from(self.value), f64::from(min), f64::from(max))
            .range_step(kbd_step)
            .a11y_value(self.value_fmt)
            .focusable(true)
            .cursor(Cursor::ResizeColumn)
            .w(width)
            .h(height)
            .radius(r)
            .continuous_corners()
            .fill(theme.capsule_bg)
            .hover(theme.capsule_hover)
            .border(
                border::HAIRLINE,
                match theme.cfg.card_surface {
                    CardSurface::Outline => theme.border_strong,
                    _ => theme.border,
                },
            )
            .clip_rounded(r);

        if theme.cfg.card_surface == CardSurface::Shadow {
            capsule = StudioTheme::apply_shadows(capsule, &theme.inset_shadows);
        }

        if bipolar {
            let center_x = (reset_norm * width - size::CAPSULE_ZERO_TICK_W * 0.5).max(0.0);
            capsule = capsule.child(
                el().absolute(center_x, space::XS)
                    .size(size::CAPSULE_ZERO_TICK_W, (height - space::MD).max(2.0))
                    .fill(theme.capsule_zero_tick)
                    .a11y_hidden(),
            );
        }

        if fill_w >= 0.75 && (bipolar || modified) {
            capsule = capsule
                .child(
                    el().absolute(fill_left, 0.0)
                        .size(fill_w, height)
                        .fill(theme.capsule_fill)
                        .a11y_hidden(),
                )
                .child(
                    el().absolute(edge_x, 0.0)
                        .size(size::CAPSULE_EDGE_W, height)
                        .fill(theme.capsule_edge)
                        .a11y_hidden(),
                );
        }

        attach_slider_handlers(
            capsule.child(content_row),
            self.value,
            min,
            max,
            self.reset_val,
            false,
            cb,
        )
    }

    fn build_paddle(self, theme: &StudioTheme, cb: SliderCallback) -> El {
        let k = &theme.kit;
        let min = *self.range.start();
        let max = *self.range.end();
        let span = (max - min).max(1e-6);
        let norm = ((self.value - min) / span).clamp(0.0, 1.0);
        let reset_norm = ((self.reset_val - min) / span).clamp(0.0, 1.0);
        let bipolar = reset_norm > 0.02 && reset_norm < 0.98;
        let modified = (self.value - self.reset_val).abs() > (span * 0.0025);
        let kbd_step = (f64::from(span) / 40.0).max(1e-4);

        let pill_w = 84.0;
        let track_h = 26.0;
        let track_w = (self.width - pill_w - space::SM).max(80.0);
        let thumb_w = 15.0;
        let thumb_h = 24.0;
        let travel = (track_w - thumb_w - 2.0).max(1.0);
        let thumb_x = 1.0 + norm * travel;
        let fill_w = (thumb_x + thumb_w * 0.5).clamp(0.0, track_w);

        let mut track = theme.apply_recessed_field(
            el().key(self.key.clone())
                .role("slider")
                .label(self.label.clone())
                .help("Drag paddle or scrub numeric pill • ⌥-drag for 0.2× fine • Double-click to reset")
                .range_value(f64::from(self.value), f64::from(min), f64::from(max))
                .range_step(kbd_step)
                .a11y_value(self.value_fmt.clone())
                .focusable(true)
                .cursor(Cursor::ResizeEw)
                .w(track_w)
                .h(track_h)
                .clip_rounded(theme.pill_radius),
        );

        // Filled progress behind the paddle thumb
        if fill_w > 1.0 {
            track = track.child(
                el().absolute(0.0, 0.0)
                    .size(fill_w, track_h)
                    .fill(theme.track_fill)
                    .a11y_hidden(),
            );
        }

        // Bipolar center detent mark
        if bipolar {
            let cx = 1.0 + reset_norm * travel + thumb_w * 0.5;
            track = track.child(
                el().absolute(cx, 5.0)
                    .size(1.0, track_h - 10.0)
                    .fill(theme.capsule_zero_tick)
                    .a11y_hidden(),
            );
        }

        // Tactile elevated paddle block thumb
        let paddle = StudioTheme::apply_shadows(
            el().absolute(thumb_x, 1.0)
                .size(thumb_w, thumb_h)
                .radius(theme.thumb_radius)
                .continuous_corners()
                .fill(theme.elevated_bg)
                .border(border::REGULAR, theme.border_strong)
                .a11y_hidden(),
            &theme.thumb_shadows,
        );
        track = track.child(paddle);
        let track = attach_slider_handlers(
            track,
            self.value,
            min,
            max,
            self.reset_val,
            false,
            cb.clone(),
        );

        // Adjacent `<->` scrubbable numeric pill
        let scrub_pill = theme.apply_recessed_field(
            row()
                .key(format!("{}-scrub", self.key))
                .w(pill_w)
                .h(track_h)
                .px(space::SM)
                .items_center()
                .justify_between()
                .gap(space::XXS)
                .cursor(Cursor::ResizeEw)
                .hover(theme.recessed_hover)
                .help("Drag left/right to scrub • Double-click to reset")
                .child(
                    icon(&ICON_SCRUB_LR, 10.0)
                        .color(theme.ink_faint)
                        .a11y_hidden(),
                )
                .child(
                    text(self.value_fmt.clone())
                        .font(ty::mono_compact(k))
                        .color(if modified { theme.ink } else { theme.ink_muted }),
                ),
        );
        let scrub_pill =
            attach_slider_handlers(scrub_pill, self.value, min, max, self.reset_val, true, cb);

        let mut container = col().w(self.width).gap(3.0);
        if !self.label.is_empty() {
            container = container.child(
                row()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(self.label_cluster(theme, modified)),
            );
        }
        container.child(
            row()
                .w_full()
                .items_center()
                .gap(space::SM)
                .child(track)
                .child(scrub_pill),
        )
    }

    fn build_thin_ring(self, theme: &StudioTheme, cb: SliderCallback) -> El {
        let k = &theme.kit;
        let min = *self.range.start();
        let max = *self.range.end();
        let span = (max - min).max(1e-6);
        let norm = ((self.value - min) / span).clamp(0.0, 1.0);
        let reset_norm = ((self.reset_val - min) / span).clamp(0.0, 1.0);
        let bipolar = reset_norm > 0.02 && reset_norm < 0.98;
        let modified = (self.value - self.reset_val).abs() > (span * 0.0025);
        let kbd_step = (f64::from(span) / 40.0).max(1e-4);

        let track_h = 5.0;
        let hit_h = 20.0;
        let thumb_d = 15.0;
        let travel = (self.width - thumb_d).max(1.0);
        let thumb_x = norm * travel;
        let thumb_cx = thumb_x + thumb_d * 0.5;
        let origin_x = if bipolar {
            reset_norm * travel + thumb_d * 0.5
        } else {
            0.0
        };
        let fill_left = origin_x.min(thumb_cx);
        let fill_w = (thumb_cx - origin_x).abs();

        let track_y = (hit_h - track_h) * 0.5;
        let thumb_y = (hit_h - thumb_d) * 0.5;
        let label_el = self.label_cluster(theme, modified);

        let mut track_area = el()
            .key(self.key)
            .role("slider")
            .label(self.label.clone())
            .help("Drag horizontally • ⌥-drag for 0.2× fine precision • Double-click to reset")
            .range_value(f64::from(self.value), f64::from(min), f64::from(max))
            .range_step(kbd_step)
            .a11y_value(self.value_fmt.clone())
            .focusable(true)
            .cursor(Cursor::ResizeEw)
            .w(self.width)
            .h(hit_h)
            .child(
                el().absolute(0.0, track_y)
                    .size(self.width, track_h)
                    .radius(radius::circle(track_h))
                    .fill(theme.track_bg)
                    .a11y_hidden(),
            );

        if fill_w > 0.5 {
            track_area = track_area.child(
                el().absolute(fill_left, track_y)
                    .size(fill_w, track_h)
                    .radius(radius::circle(track_h))
                    .fill(theme.accent)
                    .a11y_hidden(),
            );
        }

        if bipolar {
            let zero_x = reset_norm * travel + thumb_d * 0.5 - 0.5;
            track_area = track_area.child(
                el().absolute(zero_x, track_y - 2.0)
                    .size(1.0, track_h + 4.0)
                    .fill(theme.capsule_zero_tick)
                    .a11y_hidden(),
            );
        }

        let ring_thumb = StudioTheme::apply_shadows(
            el().absolute(thumb_x, thumb_y)
                .size(thumb_d, thumb_d)
                .radius(radius::circle(thumb_d))
                .fill(Color::WHITE)
                .border(2.5, theme.accent)
                .a11y_hidden(),
            &theme.thumb_shadows,
        );
        track_area = track_area.child(ring_thumb);

        let track_area =
            attach_slider_handlers(track_area, self.value, min, max, self.reset_val, false, cb);

        let header = row()
            .w_full()
            .items_center()
            .justify_between()
            .child(label_el)
            .child(
                text(self.value_fmt)
                    .font(ty::mono_compact(k))
                    .color(if modified { theme.ink } else { theme.ink_muted }),
            );

        col().w(self.width).gap(2.0).child(header).child(track_area)
    }
}

/// Multi-stop spectral linear-gradient slider (Image 1) for Temperature, Tint, and Hue.
pub struct SpectralSlider {
    key: String,
    label: String,
    value: f32,
    range: RangeInclusive<f32>,
    reset_val: f32,
    value_fmt: String,
    width: f32,
    stops: Vec<(f32, Color)>,
    on_change: Option<SliderCallback>,
}

impl SpectralSlider {
    pub fn new(
        key: impl Into<String>,
        label: impl Into<String>,
        value: f32,
        range: RangeInclusive<f32>,
        value_fmt: impl Into<String>,
        stops: Vec<(f32, Color)>,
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

    /// Cool Kelvin blue -> neutral daylight -> warm amber tungsten gradient stops.
    pub fn temperature_stops() -> Vec<(f32, Color)> {
        vec![
            (0.00, srgb(0.26, 0.56, 0.96)),
            (0.28, srgb(0.58, 0.78, 0.96)),
            (0.50, srgb(0.88, 0.89, 0.91)),
            (0.72, srgb(0.96, 0.80, 0.46)),
            (1.00, srgb(0.95, 0.56, 0.18)),
        ]
    }

    /// Cool fluorescent green -> neutral -> warm magenta tint gradient stops.
    pub fn tint_stops() -> Vec<(f32, Color)> {
        vec![
            (0.00, srgb(0.22, 0.78, 0.46)),
            (0.28, srgb(0.60, 0.86, 0.70)),
            (0.50, srgb(0.88, 0.88, 0.90)),
            (0.72, srgb(0.88, 0.62, 0.84)),
            (1.00, srgb(0.88, 0.28, 0.76)),
        ]
    }

    /// Full 360° perceptual hue spectrum gradient stops.
    pub fn hue_stops() -> Vec<(f32, Color)> {
        vec![
            (0.00, srgb(0.94, 0.28, 0.28)),
            (0.17, srgb(0.95, 0.78, 0.22)),
            (0.33, srgb(0.26, 0.82, 0.40)),
            (0.50, srgb(0.20, 0.80, 0.88)),
            (0.67, srgb(0.30, 0.50, 0.96)),
            (0.83, srgb(0.82, 0.30, 0.88)),
            (1.00, srgb(0.94, 0.28, 0.28)),
        ]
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
        let hit_h = 22.0;
        let thumb_d = 16.0;
        let travel = (self.width - thumb_d).max(1.0);
        let thumb_x = norm * travel;
        let bar_y = (hit_h - bar_h) * 0.5;
        let thumb_y = (hit_h - thumb_d) * 0.5;

        let bar = el()
            .absolute(0.0, bar_y)
            .size(self.width, bar_h)
            .radius(radius::circle(bar_h))
            .linear_gradient(FRAC_PI_2, &self.stops)
            .border(0.5, Color::BLACK.alpha(0.18))
            .a11y_hidden();

        let thumb = el()
            .absolute(thumb_x, thumb_y)
            .size(thumb_d, thumb_d)
            .radius(radius::circle(thumb_d))
            .fill(Color::WHITE)
            .border(2.5, srgb(0.09, 0.10, 0.12))
            .box_shadow(Shadow {
                x: 0.0,
                y: 1.0,
                blur: 4.0,
                spread: 0.0,
                color: Color::BLACK.alpha(0.32),
                inset: false,
            })
            .a11y_hidden();

        let cb: SliderCallback = self.on_change.unwrap_or_else(|| Rc::new(|_, _, _, _| {}));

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
            self.value,
            min,
            max,
            self.reset_val,
            false,
            cb,
        );

        let header = row()
            .w_full()
            .items_center()
            .justify_between()
            .child(
                text(self.label)
                    .font(ty::control_label(k))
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

/// Image 1 inline Effect row: leading Eye visibility toggle + compact label + inline opacity slider.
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
        let k = &theme.kit;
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
            eye_btn = eye_btn.on_press_tx(move |s: &mut AppState, tx| {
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
            sl.on_change = Some(cb);
        }

        let _ = k;
        row()
            .w(self.width)
            .items_center()
            .gap(space::SM)
            .opacity(if self.enabled { 1.0 } else { 0.55 })
            .child(eye_btn)
            .child(sl.build(theme))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::appearance::UiAppearanceConfig;
    use crate::ui::theme::studio_theme;

    #[test]
    fn magnetic_zero_detent_snaps_within_band_and_stays_smooth_outside() {
        let (v_snap, snapped) = slider_value_from_norm(0.505, -5.0, 5.0, 0.0);
        assert!(snapped);
        assert_eq!(v_snap, 0.0);

        let (v_out, snapped_out) = slider_value_from_norm(0.75, -5.0, 5.0, 0.0);
        assert!(!snapped_out);
        assert!((v_out - 2.5).abs() < 1e-4);

        // Unipolar range [0, 1] with reset_val = 0 does not hijack near-zero values.
        let (v_uni, snapped_uni) = slider_value_from_norm(0.01, 0.0, 1.0, 0.0);
        assert!(!snapped_uni);
        assert!((v_uni - 0.01).abs() < 1e-5);
    }

    #[test]
    fn fine_drag_and_keyboard_steps_match_exact_precision_ratios() {
        // 0.2x fine drag over full 200px width across [-5, 5] (span 10) moves by +2.0 EV.
        let v = slider_fine_drag_value(0.0, 200.0, 200.0, -5.0, 5.0);
        assert!((v - 2.0).abs() < 1e-4);

        // Clamps cleanly at bounds
        assert_eq!(slider_fine_drag_value(4.5, 400.0, 200.0, -5.0, 5.0), 5.0);
        assert_eq!(slider_fine_drag_value(-4.5, -400.0, 200.0, -5.0, 5.0), -5.0);

        // Keyboard steps: standard = span/40, shift = 5x, alt = 0.2x
        let std_step = slider_kbd_step(10.0, false, false);
        let coarse = slider_kbd_step(10.0, true, false);
        let fine = slider_kbd_step(10.0, false, true);
        assert!((std_step - 0.25).abs() < 1e-5);
        assert!((coarse - 1.25).abs() < 1e-5);
        assert!((fine - 0.05).abs() < 1e-5);
    }

    #[test]
    fn all_three_slider_styles_and_spectral_build_in_light_and_dark() {
        for dark in [false, true] {
            for style in SliderStyle::ALL {
                let cfg = UiAppearanceConfig {
                    slider_style: style,
                    ..Default::default()
                };
                let theme = studio_theme(cfg, dark);
                let _el = StudioSlider::new("test-exp", "Exposure", 0.35, -5.0..=5.0, "+0.35")
                    .reset_val(0.0)
                    .width(280.0)
                    .build(theme);
            }
            let theme = studio_theme(UiAppearanceConfig::default(), dark);
            let _spec = SpectralSlider::new(
                "test-temp",
                "Temperature",
                0.0,
                -1.0..=1.0,
                "5500 K",
                SpectralSlider::temperature_stops(),
            )
            .build(theme);
            let _eye = EyeOpacitySlider::new("test-vig", "Vignette", true, 0.85).build(theme);
        }
    }
}
