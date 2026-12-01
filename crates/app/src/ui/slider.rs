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
use std::ops::RangeInclusive;
use std::rc::Rc;

use rune::{
    Color, Cursor, Drag, El, Haptic, ImpactStrength, Key, KeyEvent, Phase, Tx, col, el, icon, row,
    text,
};

use crate::capsule_slider::{
    CapsuleDragState, capsule_value_from_norm_detent, click1_begin, click1_coalesce_double_click,
    click1_commit_if_unmoved, step_capsule_drag,
};
use crate::state::AppState;
use crate::tokens::{border, radius, size, space, ty};
use crate::ui::appearance::{CardSurface, SliderStyle};
use crate::ui::button::ICON_SCRUB_LR;
use crate::ui::lighting::{MARK_CONTROL, MARK_FLAT, MARK_PILL};
use crate::ui::theme::StudioTheme;

thread_local! {
    /// Active drag state for `⌥`-drag `0.2×` fine precision, smooth post-`⌥`-release continuation,
    /// and zero-detent haptic tracking.
    static SLIDER_DRAG_STATE: Cell<CapsuleDragState> = const { Cell::new(CapsuleDragState {
        anchor_val: 0.0,
        anchor_dx: 0.0,
        last_dx: 0.0,
        alt_active: false,
        alt_used: false,
        moved: false,
        at_detent: false,
    }) };
}

/// Maps normalized `[0, 1]` scrub position into `min..=max` with a magnetic zero detent
/// around `reset_val`. Returns `(value, snapped_to_detent)`.
#[inline]
pub fn slider_value_from_norm(norm: f32, min: f32, max: f32, reset_val: f32) -> (f32, bool) {
    capsule_value_from_norm_detent(norm, min, max, reset_val, true)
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

/// Attaches the unified drag + `⌥`-fine + smooth post-`⌥`-release continuation + double-click
/// reset (with click-1 undo coalescing) + zero-detent haptic + keyboard interaction engine.
#[allow(clippy::too_many_arguments)]
pub(crate) fn attach_slider_handlers(
    el_in: El,
    key_for_drag: String,
    value: f32,
    min: f32,
    max: f32,
    reset_val: f32,
    relative_scrub: bool,
    coalesce_recipe_undo: bool,
    on_change: SliderCallback,
) -> El {
    let span = (max - min).max(1e-6);
    let reset_norm = ((reset_val - min) / span).clamp(0.0, 1.0);
    let bipolar = reset_norm > 0.02 && reset_norm < 0.98;
    let cb_drag = on_change.clone();
    let cb_key = on_change;

    el_in
        .on_drag(move |s: &mut AppState, d: &mut Drag, tx: &mut Tx| {
            if d.clicks >= 2 {
                if d.phase == Phase::Down {
                    if s.appearance.haptics {
                        tx.haptic(Haptic::Impact(ImpactStrength::Light));
                    }
                    if coalesce_recipe_undo
                        && click1_coalesce_double_click(&key_for_drag, reset_val, s, tx)
                    {
                        return;
                    }
                    cb_drag(s, reset_val, true, tx);
                }
                return;
            }
            if coalesce_recipe_undo && d.phase == Phase::Down {
                click1_begin(&key_for_drag, value, s);
            }

            let mut drag_state = SLIDER_DRAG_STATE.get();
            let was_detent = drag_state.at_detent;
            let next = if relative_scrub {
                let w = d.w.max(1.0);
                let alt = s.current_mods.alt;
                match d.phase {
                    Phase::Down => {
                        let initial = value.clamp(min, max);
                        drag_state = CapsuleDragState {
                            anchor_val: initial,
                            anchor_dx: d.dx,
                            last_dx: d.dx,
                            alt_active: alt,
                            alt_used: alt,
                            moved: false,
                            at_detent: false,
                        };
                        initial
                    }
                    Phase::Move => {
                        if d.dx.abs() > 3.0 {
                            drag_state.moved = true;
                        }
                        if alt != drag_state.alt_active {
                            drag_state.anchor_val = d.data.clamp(min, max);
                            drag_state.anchor_dx = drag_state.last_dx;
                            drag_state.alt_active = alt;
                            if alt {
                                drag_state.alt_used = true;
                            }
                        }
                        let (v, snapped) = if alt {
                            (
                                slider_fine_drag_value(
                                    drag_state.anchor_val,
                                    d.dx - drag_state.anchor_dx,
                                    w,
                                    min,
                                    max,
                                ),
                                false,
                            )
                        } else {
                            let scale = (span / 140.0).max(1e-4);
                            let raw = (drag_state.anchor_val
                                + (d.dx - drag_state.anchor_dx) * scale)
                                .clamp(min, max);
                            slider_value_from_norm((raw - min) / span, min, max, reset_val)
                        };
                        drag_state.last_dx = d.dx;
                        drag_state.at_detent = snapped;
                        v
                    }
                    Phase::Up => d.data.clamp(min, max),
                }
            } else {
                step_capsule_drag(
                    &mut drag_state,
                    d.phase,
                    d.x,
                    d.dx,
                    d.w,
                    s.current_mods.alt,
                    value,
                    d.data,
                    min,
                    max,
                    reset_val,
                    bipolar,
                )
            };

            if d.phase == Phase::Move && drag_state.at_detent && !was_detent && s.appearance.haptics
            {
                tx.haptic(Haptic::Impact(ImpactStrength::Light));
            }
            d.data = next;
            SLIDER_DRAG_STATE.set(drag_state);

            match d.phase {
                Phase::Down | Phase::Move => cb_drag(s, next, false, tx),
                Phase::Up => {
                    cb_drag(s, next, true, tx);
                    if coalesce_recipe_undo {
                        click1_commit_if_unmoved(&key_for_drag, drag_state.moved, s);
                    }
                }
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
    unipolar: bool,
    coalesce_recipe_undo: bool,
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
            unipolar: false,
            coalesce_recipe_undo: false,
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

    /// Forces unipolar left-to-right fill from `min` (0%) with a subtle reference tick at
    /// `reset_val` when `reset_val` lies strictly inside `range` (e.g. Studio macros `0..=150%`
    /// defaulting to `100%`, or `Opacity` `0..=100%` defaulting to `100%`).
    pub fn unipolar(mut self, enabled: bool) -> Self {
        self.unipolar = enabled;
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

    pub fn coalesce_recipe_undo(mut self, enabled: bool) -> Self {
        self.coalesce_recipe_undo = enabled;
        self
    }

    pub fn on_change(mut self, f: impl Fn(&mut AppState, f32, bool, &mut Tx) + 'static) -> Self {
        self.on_change = Some(Rc::new(f));
        self
    }

    pub(crate) fn on_change_rc(mut self, cb: SliderCallback) -> Self {
        self.on_change = Some(cb);
        self
    }

    pub fn build(mut self, theme: &StudioTheme) -> El {
        let style = theme.cfg.slider_style;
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
                    .mark(MARK_FLAT)
                    .a11y_hidden(),
            );
        }
        r.child(
            text(self.label.clone())
                .font(if modified {
                    ty::control_label_medium(k)
                } else {
                    ty::control_label(k)
                })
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
        let has_default_tick = reset_norm > 0.02 && reset_norm < 0.98;
        let bipolar = !self.unipolar && has_default_tick;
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

        let value_text = text(self.value_fmt.clone()).font(ty::mono_value(k)).color(
            if modified || (self.unipolar && norm > 0.005) {
                theme.ink
            } else {
                theme.ink_muted
            },
        );
        // On unipolar sliders (e.g. Intensity 85%–95%), wrap the right-hand numeric readout in a
        // subtle inset contrast pill so the fill bar's hard right edge never bisects the digits.
        let value_el = if self.unipolar {
            row()
                .h((height - 6.0).max(14.0))
                .px(5.0)
                .items_center()
                .radius(theme.thumb_radius.min(5.0))
                .continuous_corners()
                .fill(theme.capsule_bg.alpha(0.88))
                .mark(MARK_FLAT)
                .child(value_text)
        } else {
            value_text
        };

        let content_row = row()
            .w_full()
            .h_full()
            .pl(space::LG)
            .pr(if self.unipolar { space::SM } else { space::LG })
            .items_center()
            .justify_between()
            .child(self.label_cluster(theme, modified || (self.unipolar && norm > 0.005)))
            .child(value_el);

        let key_for_drag = self.key.clone();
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
            .mark(MARK_CONTROL);

        capsule = match theme.cfg.card_surface {
            CardSurface::Outline => capsule.border(border::REGULAR, theme.border_strong),
            CardSurface::Filled => capsule.border(border::HAIRLINE, theme.border),
            CardSurface::Shadow => StudioTheme::apply_shadows(capsule, &theme.inset_shadows),
        };

        // Keep `.clip_rounded(r)` strictly on an inner fill+tick layer behind `content_row`
        // so label and numeric value glyphs stay outside `Kind::Layer` and route through
        // `text_ui` -> `TextPolicy` + `TextLinearizePipeline`.
        let mut fill_layer = el()
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .clip_rounded(r)
            .mark(MARK_FLAT)
            .a11y_hidden();
        let mut has_fill_children = false;

        if has_default_tick {
            let center_x = (reset_norm * width - size::CAPSULE_ZERO_TICK_W * 0.5).max(0.0);
            has_fill_children = true;
            if width < 120.0 {
                let notch_h = 3.5_f32.min((height * 0.22).max(2.0));
                fill_layer = fill_layer
                    .child(
                        el().absolute(center_x, 0.0)
                            .size(size::CAPSULE_ZERO_TICK_W, notch_h)
                            .fill(theme.capsule_zero_tick)
                            .mark(MARK_FLAT)
                            .a11y_hidden(),
                    )
                    .child(
                        el().absolute(center_x, (height - notch_h).max(0.0))
                            .size(size::CAPSULE_ZERO_TICK_W, notch_h)
                            .fill(theme.capsule_zero_tick)
                            .mark(MARK_FLAT)
                            .a11y_hidden(),
                    );
            } else {
                fill_layer = fill_layer.child(
                    el().absolute(center_x, space::XS)
                        .size(size::CAPSULE_ZERO_TICK_W, (height - space::MD).max(2.0))
                        .fill(theme.capsule_zero_tick)
                        .mark(MARK_FLAT)
                        .a11y_hidden(),
                );
            }
        }

        if fill_w >= 0.75 && (self.unipolar || bipolar || modified) {
            has_fill_children = true;
            fill_layer = fill_layer.child(
                el().absolute(fill_left, 0.0)
                    .size(fill_w, height)
                    .fill(theme.capsule_fill)
                    .mark(MARK_FLAT)
                    .a11y_hidden(),
            );
            // Draw the leading-edge handle cleanly, avoiding visual collision with the
            // right-hand numeric readout pill (`width - 62..width`) on high unipolar values.
            let show_edge = if self.unipolar {
                norm > 0.01 && norm < 0.99
            } else {
                true
            };
            if show_edge {
                let in_value_zone = self.unipolar && edge_x > (width - 62.0).max(40.0);
                if in_value_zone {
                    fill_layer = fill_layer.child(
                        el().absolute(edge_x, (height - 3.5).max(0.0))
                            .size(size::CAPSULE_EDGE_W, 3.5)
                            .fill(theme.capsule_edge)
                            .mark(MARK_FLAT)
                            .a11y_hidden(),
                    );
                } else {
                    fill_layer = fill_layer.child(
                        el().absolute(edge_x, 0.0)
                            .size(size::CAPSULE_EDGE_W, height)
                            .fill(theme.capsule_edge)
                            .mark(MARK_FLAT)
                            .a11y_hidden(),
                    );
                }
            }
        }

        if has_fill_children {
            capsule = capsule.child(fill_layer);
        }

        attach_slider_handlers(
            capsule.child(content_row),
            key_for_drag,
            self.value,
            min,
            max,
            self.reset_val,
            false,
            self.coalesce_recipe_undo,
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

        let pill_w = 86.0;
        let track_h = 30.0;
        let track_w = (self.width - pill_w - space::SM).max(80.0);
        let thumb_w = 18.0;
        let thumb_h = 26.0;
        let thumb_r = (theme.pill_radius - 1.5).max(3.0);
        let travel = (track_w - thumb_w - 4.0).max(1.0);
        let thumb_x = 2.0 + norm * travel;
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
                .clip_rounded(theme.control_radius)
                .mark(MARK_CONTROL),
        );

        // Filled progress behind the paddle thumb
        if fill_w > 1.0 {
            track = track.child(
                el().absolute(0.0, 0.0)
                    .size(fill_w, track_h)
                    .fill(theme.track_fill)
                    .mark(MARK_FLAT)
                    .a11y_hidden(),
            );
        }

        // Bipolar center detent mark
        if bipolar {
            let cx = 2.0 + reset_norm * travel + thumb_w * 0.5;
            track = track.child(
                el().absolute(cx, 6.0)
                    .size(1.0, track_h - 12.0)
                    .fill(theme.capsule_zero_tick)
                    .mark(MARK_FLAT)
                    .a11y_hidden(),
            );
        }

        // Tactile elevated paddle block thumb (matches reference Distortion paddle)
        let paddle = StudioTheme::apply_shadows(
            el().absolute(thumb_x, 2.0)
                .size(thumb_w, thumb_h)
                .radius(thumb_r)
                .continuous_corners()
                .fill(theme.elevated_bg)
                .border(border::HAIRLINE, theme.border_strong)
                .mark(MARK_PILL)
                .a11y_hidden(),
            &theme.thumb_shadows,
        );
        track = track.child(paddle);
        let track = attach_slider_handlers(
            track,
            self.key.clone(),
            self.value,
            min,
            max,
            self.reset_val,
            false,
            self.coalesce_recipe_undo,
            cb.clone(),
        );

        // Adjacent `<->` scrubbable numeric pill
        let scrub_key = format!("{}-scrub", self.key);
        let scrub_pill = theme
            .apply_recessed_field(
                row()
                    .key(scrub_key.clone())
                    .w(pill_w)
                    .h(track_h)
                    .px(space::MD)
                    .items_center()
                    .justify_between()
                    .gap(space::XS)
                    .cursor(Cursor::ResizeEw)
                    .hover(theme.recessed_hover)
                    .help("Drag left/right to scrub • Double-click to reset")
                    .child(
                        icon(&ICON_SCRUB_LR, 11.0)
                            .color(theme.ink_faint)
                            .a11y_hidden(),
                    )
                    .child(
                        text(self.value_fmt.clone())
                            .font(ty::mono_value(k))
                            .color(if modified { theme.ink } else { theme.ink_muted }),
                    ),
            )
            .mark(MARK_CONTROL);
        let scrub_pill = attach_slider_handlers(
            scrub_pill,
            scrub_key,
            self.value,
            min,
            max,
            self.reset_val,
            true,
            self.coalesce_recipe_undo,
            cb,
        );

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
        let has_default_tick = reset_norm > 0.02 && reset_norm < 0.98;
        let bipolar = !self.unipolar && has_default_tick;
        let modified = (self.value - self.reset_val).abs() > (span * 0.0025);
        let kbd_step = (f64::from(span) / 40.0).max(1e-4);

        let track_h = 4.5;
        let hit_h = 22.0;
        let thumb_d = 16.0;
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

        let key_for_drag = self.key.clone();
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
                    .mark(MARK_CONTROL)
                    .a11y_hidden(),
            );

        if fill_w > 0.5 {
            track_area = track_area.child(
                el().absolute(fill_left, track_y)
                    .size(fill_w, track_h)
                    .radius(radius::circle(track_h))
                    .fill(theme.accent)
                    .mark(MARK_FLAT)
                    .a11y_hidden(),
            );
        }

        if has_default_tick {
            let zero_x = reset_norm * travel + thumb_d * 0.5 - 0.5;
            track_area = track_area.child(
                el().absolute(zero_x, track_y - 2.0)
                    .size(1.0, track_h + 4.0)
                    .fill(theme.capsule_zero_tick)
                    .mark(MARK_FLAT)
                    .a11y_hidden(),
            );
        }

        let ring_thumb = StudioTheme::apply_shadows(
            el().absolute(thumb_x, thumb_y)
                .size(thumb_d, thumb_d)
                .radius(radius::circle(thumb_d))
                .fill(Color::WHITE)
                .border(2.5, theme.accent)
                .mark(MARK_PILL)
                .a11y_hidden(),
            &theme.thumb_shadows,
        );
        track_area = track_area.child(ring_thumb);

        let track_area = attach_slider_handlers(
            track_area,
            key_for_drag,
            self.value,
            min,
            max,
            self.reset_val,
            false,
            self.coalesce_recipe_undo,
            cb,
        );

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::appearance::UiAppearanceConfig;
    use crate::ui::spectral_slider::{EyeOpacitySlider, SpectralSlider};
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
