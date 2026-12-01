//! Unified monochrome Scrubbable Capsule slider shared across develop recipe controls,
//! `Style Strength`, and Brush / Heal / Magic tool parameter capsules.
//!
//! Features:
//! - Horizontal scrub with optional bipolar center detent (`CapsuleFillMode::BipolarFromReset`)
//! - `⌥`-drag `0.2×` fine precision with smooth `1.0×` relative delta continuation on mid-drag
//!   `⌥` release (never snapping back to absolute `d.x / w`) and direct `Phase::Up` commit
//! - Native double-click reset with click-1 undo coalescing so accidental click-1 jumps never
//!   pollute `HistoryStack`
//! - Full keyboard nudging (`←`/`→`/`↑`/`↓` with `⇧` `5×` coarse & `⌥` `0.2×` fine, `Home`/`End`,
//!   `Backspace`/`Delete` reset)

use std::cell::{Cell, RefCell};

use darkrune_core::{DevelopRecipe, HistoryStack};
use rune::{Cursor, Drag, El, Key, KeyEvent, Phase, Tx, el};
use rune_kit::Kit;

use crate::state::AppState;
use crate::tokens::{self, border, size};
use crate::ui::appearance::CardSurface;
use crate::ui::lighting::{MARK_CONTROL, MARK_FLAT};
use crate::ui::theme::StudioTheme;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct CapsuleDragState {
    pub(crate) anchor_val: f32,
    pub(crate) anchor_dx: f32,
    pub(crate) last_dx: f32,
    pub(crate) alt_active: bool,
    pub(crate) alt_used: bool,
    pub(crate) moved: bool,
    pub(crate) at_detent: bool,
}

struct CapsuleClick1Pending {
    key: String,
    pre_val: f32,
    pre_recipe: DevelopRecipe,
    pre_history: HistoryStack,
}

struct CapsuleClick1Committed {
    key: String,
    pre_val: f32,
    pre_recipe: DevelopRecipe,
    pre_history: HistoryStack,
    post_recipe: DevelopRecipe,
}

thread_local! {
    /// Active drag state for Scrubbable Capsule `⌥`-drag fine precision & smooth `⌥`-release.
    static CAPSULE_DRAG_STATE: Cell<CapsuleDragState> = const { Cell::new(CapsuleDragState {
        anchor_val: 0.0,
        anchor_dx: 0.0,
        last_dx: 0.0,
        alt_active: false,
        alt_used: false,
        moved: false,
        at_detent: false,
    }) };

    /// Snapshot captured before click 1 of a recipe slider press so a subsequent double-click
    /// (`d.clicks == 2`) resets cleanly without polluting undo with click 1's accidental snap.
    static CAPSULE_CLICK1_PENDING: RefCell<Option<CapsuleClick1Pending>> = const { RefCell::new(None) };
    static CAPSULE_CLICK1_COMMITTED: RefCell<Option<CapsuleClick1Committed>> = const { RefCell::new(None) };
}

pub(crate) fn click1_begin(key: &str, pre_val: f32, s: &AppState) {
    CAPSULE_CLICK1_COMMITTED.with(|c| *c.borrow_mut() = None);
    CAPSULE_CLICK1_PENDING.with(|c| {
        *c.borrow_mut() = Some(CapsuleClick1Pending {
            key: key.to_owned(),
            pre_val,
            pre_recipe: s.recipe.clone(),
            pre_history: s.history.clone(),
        });
    });
}

pub(crate) fn click1_commit_if_unmoved(key: &str, moved: bool, s: &AppState) {
    let pending = CAPSULE_CLICK1_PENDING.with(|c| c.borrow_mut().take());
    let committed = if !moved {
        pending.and_then(|p| {
            (p.key == key).then(|| CapsuleClick1Committed {
                key: p.key,
                pre_val: p.pre_val,
                pre_recipe: p.pre_recipe,
                pre_history: p.pre_history,
                post_recipe: s.recipe.clone(),
            })
        })
    } else {
        None
    };
    CAPSULE_CLICK1_COMMITTED.with(|c| *c.borrow_mut() = committed);
}

/// Restores pre-click-1 recipe/history before a double-click reset so click 1's snap never
/// pollutes `HistoryStack`. Returns `true` if `pre_val` was already at `reset_val` (no push needed).
pub(crate) fn click1_coalesce_double_click(
    key: &str,
    reset_val: f32,
    s: &mut AppState,
    tx: &mut Tx,
) -> bool {
    let pending = CAPSULE_CLICK1_PENDING.with(|c| c.borrow_mut().take());
    let committed = CAPSULE_CLICK1_COMMITTED.with(|c| c.borrow_mut().take());
    let restored = if let Some(p) = pending.filter(|p| p.key == key) {
        Some((p.pre_val, p.pre_recipe, p.pre_history))
    } else if let Some(c) = committed.filter(|c| c.key == key && c.post_recipe == s.recipe) {
        Some((c.pre_val, c.pre_recipe, c.pre_history))
    } else {
        None
    };
    if let Some((pre_val, pre_recipe, pre_history)) = restored {
        s.recipe = pre_recipe;
        s.history = pre_history;
        s.drag_undo_snapshot = None;
        if (pre_val - reset_val).abs() <= 1e-6 {
            s.catalog.update_active_recipe(s.recipe.clone());
            s.recompute_histogram();
            s.sync_window_state(tx);
            return true;
        }
    }
    false
}

/// Maps a normalized `[0, 1]` scrub position into `min..=max` with an optional subtle
/// magnetic zero detent around `reset_val` for effortless neutral resets.
/// Returns `(value, snapped_to_detent)`.
#[inline]
pub(crate) fn capsule_value_from_norm_detent(
    norm: f32,
    min: f32,
    max: f32,
    reset_val: f32,
    magnetic_detent: bool,
) -> (f32, bool) {
    let span = max - min;
    if !span.is_finite() || span <= 0.0 {
        return (min, false);
    }
    let n = norm.clamp(0.0, 1.0);
    if magnetic_detent {
        let reset_norm = ((reset_val - min) / span).clamp(0.0, 1.0);
        if reset_norm > 0.02 && reset_norm < 0.98 && (n - reset_norm).abs() < 0.016 {
            return (reset_val, true);
        }
    }
    ((min + n * span).clamp(min, max), false)
}

/// Relative delta scrub around `anchor_val` scaled by `scale` (`0.2` for `⌥`-fine, `1.0` for
/// smooth post-`⌥` release continuation). Safely returns `min` on inverted/degenerate ranges.
#[inline]
pub(crate) fn capsule_delta_drag_value(
    anchor_val: f32,
    dx: f32,
    width: f32,
    min: f32,
    max: f32,
    scale: f32,
) -> f32 {
    let span = max - min;
    if !span.is_finite() || span <= 0.0 {
        return min;
    }
    let w = width.max(1.0);
    (anchor_val + (dx / w) * span * scale).clamp(min, max)
}

/// Fine `⌥`-drag delta scrub (`0.2×` sensitivity around the drag anchor value,
/// without magnetic zero snapping so `0.01` micro-adjustments near zero work cleanly).
#[inline]
fn capsule_fine_drag_value(anchor_val: f32, dx: f32, width: f32, min: f32, max: f32) -> f32 {
    capsule_delta_drag_value(anchor_val, dx, width, min, max, 0.2)
}

/// Pure drag-step state machine for Scrubbable Capsule sliders.
///
/// - Pressing `⌥` mid-drag re-anchors at `live_val` and switches to `0.2×` fine delta mode.
/// - Releasing `⌥` mid-drag (`!alt && alt_used`) re-anchors and stays in smooth `1.0×` relative
///   delta mode for the rest of the drag instead of snapping back to `x / w`.
/// - `Phase::Up` commits the live dragged value `live_val` directly instead of recomputing `x / w`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn step_capsule_drag(
    state: &mut CapsuleDragState,
    phase: Phase,
    x: f32,
    dx: f32,
    width: f32,
    alt: bool,
    current_val: f32,
    live_val: f32,
    min: f32,
    max: f32,
    reset_val: f32,
    magnetic_detent: bool,
) -> f32 {
    let span = max - min;
    if !span.is_finite() || span <= 0.0 {
        return min;
    }
    let w = width.max(1.0);
    match phase {
        Phase::Down => {
            let (initial, snapped) = if alt {
                (current_val.clamp(min, max), false)
            } else {
                capsule_value_from_norm_detent(x / w, min, max, reset_val, magnetic_detent)
            };
            *state = CapsuleDragState {
                anchor_val: initial,
                anchor_dx: dx,
                last_dx: dx,
                alt_active: alt,
                alt_used: alt,
                moved: false,
                at_detent: snapped,
            };
            initial
        }
        Phase::Move => {
            if dx.abs() > 3.0 {
                state.moved = true;
            }
            if alt != state.alt_active {
                state.anchor_val = live_val.clamp(min, max);
                state.anchor_dx = state.last_dx;
                state.alt_active = alt;
                if alt {
                    state.alt_used = true;
                }
            }
            let (v, snapped) = if alt {
                (
                    capsule_fine_drag_value(state.anchor_val, dx - state.anchor_dx, w, min, max),
                    false,
                )
            } else if state.alt_used {
                (
                    capsule_delta_drag_value(
                        state.anchor_val,
                        dx - state.anchor_dx,
                        w,
                        min,
                        max,
                        1.0,
                    ),
                    false,
                )
            } else {
                capsule_value_from_norm_detent(x / w, min, max, reset_val, magnetic_detent)
            };
            state.last_dx = dx;
            state.at_detent = snapped;
            v
        }
        Phase::Up => live_val.clamp(min, max),
    }
}

/// Keyboard nudge step for focused Scrubbable Capsules:
/// `Shift+Arrow` = `5×` coarse, `Option+Arrow` = `0.2×` fine, plain `Arrow` = standard (`1/40` span).
#[inline]
fn capsule_kbd_step(span: f32, shift: bool, alt: bool) -> f32 {
    let base = (span / 40.0).max(1e-4);
    if shift {
        base * 5.0
    } else if alt {
        base * 0.2
    } else {
        base
    }
}

/// Single reusable token-driven monochrome Scrubbable Capsule slider shared across develop
/// recipe sliders, `Style Strength`, and Brush / Heal / Magic tool parameter capsules.
#[allow(clippy::too_many_arguments)]
pub(crate) fn capsule_slider_core(
    _k: &Kit,
    key: String,
    a11y_label: String,
    height: f32,
    width: f32,
    value: f32,
    range: std::ops::RangeInclusive<f32>,
    value_fmt: String,
    reset_val: f32,
    content_row: El,
    coalesce_recipe_undo: bool,
    apply: impl Fn(&mut AppState, &mut Tx, f32, bool) + Copy + 'static,
) -> El {
    let theme = tokens::active_theme();
    let raw_min = *range.start();
    let raw_max = *range.end();
    let (min, max) = if raw_min <= raw_max {
        (raw_min, raw_max)
    } else {
        (raw_min, raw_min)
    };
    let span = (max - min).max(1e-6);
    let norm = ((value - min) / span).clamp(0.0, 1.0);
    let reset_norm = ((reset_val - min) / span).clamp(0.0, 1.0);
    let bipolar = reset_norm > 0.02 && reset_norm < 0.98;
    let modified = (value - reset_val).abs() > (span * 0.0025);

    // Bipolar sliders grow strictly from center `reset_norm` (clean empty capsule at 0);
    // unipolar sliders grow cleanly from the left edge (`0.0`).
    let origin_norm = if bipolar { reset_norm } else { 0.0 };
    let fill_left = norm.min(origin_norm) * width;
    let fill_w = ((norm - origin_norm).abs() * width).max(0.0);
    let edge_x = (norm * width - size::CAPSULE_EDGE_W * 0.5)
        .clamp(0.0, (width - size::CAPSULE_EDGE_W).max(0.0));
    let kbd_step = (f64::from(span) / 40.0).max(1e-4);

    let key_for_drag = key.clone();
    let mut capsule = el()
        .key(key)
        .role("slider")
        .label(a11y_label)
        .help(
            "Drag horizontally to adjust • ⌥-drag for 0.2× fine precision • Double-click to reset",
        )
        .range_value(f64::from(value), f64::from(min), f64::from(max))
        .range_step(kbd_step)
        .a11y_value(value_fmt)
        .focusable(true)
        .cursor(Cursor::ResizeColumn)
        .w(width)
        .h(height)
        .radius(theme.pill_radius)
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
        .clip_rounded(theme.pill_radius)
        .mark(MARK_FLAT)
        .a11y_hidden();
    let mut has_fill_children = false;

    // Subtle top & bottom edge detent notches for bipolar sliders so the center text band
    // (e.g. color wheel `Y -0.04` capsules) is never bisected by a full-height vertical tick.
    let notch_h = 3.5_f32.min((height * 0.22).max(2.0));
    if bipolar {
        let center_x = (reset_norm * width - size::CAPSULE_ZERO_TICK_W * 0.5).max(0.0);
        has_fill_children = true;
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
    }

    // Internal monochrome fill bar + crisp leading edge highlight when non-empty.
    // On compact centered capsules (e.g. color-wheel luma `Y ±0.0x`), use top/bottom edge
    // notches for the leading edge too so small adjustments near zero never slice digits.
    if fill_w >= 0.75 && (bipolar || modified) {
        has_fill_children = true;
        fill_layer = fill_layer.child(
            el().absolute(fill_left, 0.0)
                .size(fill_w, height)
                .fill(theme.capsule_fill)
                .mark(MARK_FLAT)
                .a11y_hidden(),
        );
        if height <= 24.0 {
            fill_layer = fill_layer
                .child(
                    el().absolute(edge_x, 0.0)
                        .size(size::CAPSULE_EDGE_W, notch_h)
                        .fill(theme.capsule_edge)
                        .mark(MARK_FLAT)
                        .a11y_hidden(),
                )
                .child(
                    el().absolute(edge_x, (height - notch_h).max(0.0))
                        .size(size::CAPSULE_EDGE_W, notch_h)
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

    if has_fill_children {
        capsule = capsule.child(fill_layer);
    }

    capsule
        .child(content_row)
        .on_drag(move |s: &mut AppState, d: &mut Drag, tx: &mut Tx| {
            // Native AppKit double-click resets cleanly to default value without letting
            // click 1's accidental jump pollute the undo stack.
            if d.clicks >= 2 {
                if d.phase == Phase::Down {
                    if coalesce_recipe_undo
                        && click1_coalesce_double_click(&key_for_drag, reset_val, s, tx)
                    {
                        return;
                    }
                    apply(s, tx, reset_val, true);
                }
                return;
            }

            if coalesce_recipe_undo && d.phase == Phase::Down {
                click1_begin(&key_for_drag, value, s);
            }

            let mut drag_state = CAPSULE_DRAG_STATE.get();
            let next = step_capsule_drag(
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
            );
            d.data = next;
            CAPSULE_DRAG_STATE.set(drag_state);

            match d.phase {
                Phase::Down | Phase::Move => apply(s, tx, next, false),
                Phase::Up => {
                    apply(s, tx, next, true);
                    if coalesce_recipe_undo {
                        click1_commit_if_unmoved(&key_for_drag, drag_state.moved, s);
                    }
                }
            }
        })
        .on_key(move |s: &mut AppState, ev: &KeyEvent, tx: &mut Tx| {
            let step = capsule_kbd_step(
                span,
                ev.mods.shift || s.current_mods.shift,
                ev.mods.alt || s.current_mods.alt,
            );
            match &ev.key {
                Key::Left | Key::Down => {
                    apply(s, tx, (value - step).clamp(min, max), true);
                    true
                }
                Key::Right | Key::Up => {
                    apply(s, tx, (value + step).clamp(min, max), true);
                    true
                }
                Key::Backspace | Key::Delete => {
                    apply(s, tx, reset_val.clamp(min, max), true);
                    true
                }
                Key::Home => {
                    apply(s, tx, min, true);
                    true
                }
                Key::End => {
                    apply(s, tx, max, true);
                    true
                }
                _ => false,
            }
        })
}

/// Core recipe-backed Scrubbable Capsule slider delegating to [`capsule_slider_core`].
#[allow(clippy::too_many_arguments)]
pub(crate) fn capsule_slider_el(
    k: &Kit,
    key: String,
    a11y_label: String,
    height: f32,
    width: f32,
    value: f32,
    range: std::ops::RangeInclusive<f32>,
    value_fmt: String,
    reset_val: f32,
    content_row: El,
    refresh_histogram: bool,
    setter: impl Fn(&mut DevelopRecipe, f32) + Copy + 'static,
) -> El {
    capsule_slider_core(
        k,
        key,
        a11y_label,
        height,
        width,
        value,
        range,
        value_fmt,
        reset_val,
        content_row,
        true,
        move |s: &mut AppState, tx: &mut Tx, v: f32, done: bool| {
            if refresh_histogram {
                s.update_slider_tx(done, tx, |r| setter(r, v));
            } else {
                s.update_geometry_slider_tx(done, tx, |r| setter(r, v));
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime, ScrollBars};

    #[test]
    fn capsule_fine_drag_and_keyboard_precision() {
        // 0.2× fine delta scrub around anchor value without snapping near zero
        let v = capsule_fine_drag_value(0.0, 16.6, 332.0, -5.0, 5.0);
        assert!((v - 0.1).abs() < 1e-4, "expected +0.10 EV, got {v}");
        let micro = capsule_fine_drag_value(0.0, 1.66, 332.0, -5.0, 5.0);
        assert!(
            (micro - 0.01).abs() < 1e-4,
            "expected +0.01 EV micro step, got {micro}"
        );
        // Clamps cleanly to bounds
        assert_eq!(capsule_fine_drag_value(4.95, 200.0, 332.0, -5.0, 5.0), 5.0);
        assert_eq!(
            capsule_fine_drag_value(-4.95, -200.0, 332.0, -5.0, 5.0),
            -5.0
        );

        // Inverted / degenerate ranges return `min` cleanly without panicking in clamp()
        assert_eq!(capsule_fine_drag_value(3.0, 20.0, 332.0, 5.0, -5.0), 5.0);
        assert_eq!(capsule_fine_drag_value(3.0, 20.0, 332.0, 2.0, 2.0), 2.0);
        assert_eq!(
            capsule_fine_drag_value(3.0, 20.0, 332.0, 1.0, f32::NAN),
            1.0
        );

        // Keyboard step ratios: Shift = 5×, Option = 0.2×, plain = 1×
        let plain = capsule_kbd_step(10.0, false, false);
        let coarse = capsule_kbd_step(10.0, true, false);
        let fine = capsule_kbd_step(10.0, false, true);
        assert!((plain - 0.25).abs() < 1e-6);
        assert!((coarse - plain * 5.0).abs() < 1e-6);
        assert!((fine - plain * 0.2).abs() < 1e-6);
    }

    #[test]
    fn capsule_mid_drag_alt_release_stays_in_smooth_delta_mode_and_up_commits_live_value() {
        let mut st = CapsuleDragState::default();
        let w = 332.0;

        // 1. Start drag with ⌥ held near left edge (x = 33.2 => absolute would be -4.0 EV),
        //    while current slider value is +1.0 EV: must stay anchored at +1.0 EV.
        let v0 = step_capsule_drag(
            &mut st,
            Phase::Down,
            33.2,
            0.0,
            w,
            true,
            1.0,
            0.0,
            -5.0,
            5.0,
            0.0,
            true,
        );
        assert!((v0 - 1.0).abs() < 1e-5);
        assert!(st.alt_used && st.alt_active);

        // 2. Fine drag right by +33.2px with ⌥ held: +0.20 EV => +1.20 EV.
        let v1 = step_capsule_drag(
            &mut st,
            Phase::Move,
            66.4,
            33.2,
            w,
            true,
            1.0,
            v0,
            -5.0,
            5.0,
            0.0,
            true,
        );
        assert!((v1 - 1.2).abs() < 1e-4, "expected +1.20 EV, got {v1}");

        // 3. Release ⌥ mid-drag while moving +16.6px further (x = 83.0 => absolute would be -2.5 EV!).
        //    Must continue smoothly in 1.0× relative delta mode (+0.50 EV => +1.70 EV), NEVER snapping to -2.5!
        let v2 = step_capsule_drag(
            &mut st,
            Phase::Move,
            83.0,
            49.8,
            w,
            false,
            1.0,
            v1,
            -5.0,
            5.0,
            0.0,
            true,
        );
        assert!(
            (v2 - 1.7).abs() < 1e-4,
            "releasing ⌥ mid-drag must stay in smooth 1.0× delta mode (+1.70 EV), got {v2}"
        );

        // 4. Phase::Up commits the live dragged value (v2) directly even when x/w disagrees.
        let v_up = step_capsule_drag(
            &mut st,
            Phase::Up,
            10.0,
            49.8,
            w,
            false,
            1.0,
            v2,
            -5.0,
            5.0,
            0.0,
            true,
        );
        assert!((v_up - v2).abs() < 1e-6);
    }

    #[test]
    fn capsule_double_click_reset_coalesces_click1_without_undo_pollution() {
        let mut s = AppState::default();
        s.set_active_tab(crate::state::InspectorTab::Light);
        s.recipe.exposure = 2.0;
        let mut rt = Runtime::new(s, crate::view, size::WINDOW_DEFAULT, Env::new(true, 1.0));
        rt.set_system_scroll_bars(ScrollBars::Always);
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);

        let rect = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("sl-exposure"))
            .expect("sl-exposure slider")
            .rect;
        let x = rect[0] + rect[2] * 0.85;
        let y = rect[1] + rect[3] * 0.5;

        // Rapid double-click at 85% across the slider (click 1 jumps toward +3.5 EV, click 2 resets to 0.0)
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);

        assert!(
            rt.state.recipe.exposure.abs() < 1e-4,
            "double-click must reset exposure to 0.0, got {}",
            rt.state.recipe.exposure
        );

        // Single Undo must return straight to pre-click-1 value (2.0), NOT click 1's accidental ~3.5 jump!
        assert!(rt.state.history.undo(&mut rt.state.recipe));
        assert!(
            (rt.state.recipe.exposure - 2.0).abs() < 1e-4,
            "undo after double-click reset must restore pre-click-1 value 2.0, got {}",
            rt.state.recipe.exposure
        );
        assert!(
            !rt.state.history.can_undo(),
            "double-click reset must leave exactly 1 clean undo entry"
        );

        // Single click-to-jump still pushes 1 clean undo entry
        let click_x = rect[0] + rect[2] * 0.2;
        rt.pointer_move(click_x, y);
        rt.pointer_down(click_x, y);
        rt.pointer_up(click_x, y);
        rt.frame(1.0 / 60.0);
        assert!(
            rt.state.recipe.exposure < 0.0,
            "single click at 20% must jump negative, got {}",
            rt.state.recipe.exposure
        );
        assert!(rt.state.history.can_undo());

        // Double-clicking an already-neutral slider must NOT pollute undo or redo
        rt.update(|st, _| {
            st.recipe.exposure = 0.0;
            st.history.clear();
        });
        rt.frame(1.0 / 60.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
        assert!(rt.state.recipe.exposure.abs() < 1e-4);
        assert!(
            !rt.state.history.can_undo() && !rt.state.history.can_redo(),
            "double-clicking an already-neutral slider must push 0 undo/redo entries"
        );
    }
}
