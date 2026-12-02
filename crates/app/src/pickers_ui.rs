//! GUI Tone Curve eyedropper (Capture One "Pick Curve Point", 2026-11 parity wave 3).
//!
//! One-shot picker armed from the TONE CURVE card: a click on the photo samples a 3×3 raw
//! patch, evaluates it to the tone-curve stage through `darkrune_core::curve_pick` (the same
//! math as `dr curve pick` and MCP `darkrune_edit_photo` `curve_pick`), and adds — or selects — a
//! point on the active curve tab. The new point is then dragged in the curve widget as usual.
//! Edits go through `commit_recipe_change` (undo history, dirty tracking, MCP sync).

use darkrune_core::curve_pick::{CurvePickChannel, pick_curve_point};
use rune::{El, Tx, row, text};
use rune_kit::Kit;

use crate::state::{AppState, CurveChannel};
use crate::tokens::{self, size, ty};
use crate::ui::lighting::{MARK_CONTROL, MARK_PILL};
use crate::widgets::apply_calm_pill_border;

/// Armed wave-3 picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickTarget {
    /// Tone Curve "Pick Curve Point".
    CurvePoint,
}

/// Transient GUI state of the wave-3 pickers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PickersUiState {
    pub armed: Option<PickTarget>,
}

fn curve_pick_channel(ch: CurveChannel) -> CurvePickChannel {
    match ch {
        CurveChannel::Rgb => CurvePickChannel::Rgb,
        CurveChannel::Luma => CurvePickChannel::Luma,
        CurveChannel::Red => CurvePickChannel::Red,
        CurveChannel::Green => CurvePickChannel::Green,
        CurveChannel::Blue => CurvePickChannel::Blue,
    }
}

impl AppState {
    /// Arms / disarms the Tone Curve "Pick Curve Point" eyedropper.
    pub fn toggle_curve_picker_tx(&mut self, tx: &mut Tx) {
        if self.pickers.armed == Some(PickTarget::CurvePoint) {
            self.clear_all_pickers();
            self.status_message = Some("Cancelled Curve Point picker".to_owned());
        } else {
            self.clear_all_pickers();
            self.camera.crop_mode = false;
            self.crop_drag = None;
            self.pickers.armed = Some(PickTarget::CurvePoint);
            self.curve_open = true;
            self.status_message = Some(format!(
                "Pick Curve Point — click the photo to add a {} curve point",
                self.curve_channel.label()
            ));
        }
        self.bump_all_ui_revs();
        self.sync_window_state(tx);
    }

    /// Applies the armed wave-3 picker at a viewport click. Returns `true` when consumed.
    pub fn pick_wave3_at_viewport(&mut self, local_x: f32, local_y: f32) -> bool {
        let Some(target) = self.pickers.armed.take() else {
            return false;
        };
        let Some([su, sv]) = self.viewport_local_to_source_uv(local_x, local_y) else {
            self.status_message = Some("Click inside the photo to pick".to_owned());
            return false;
        };
        let raw = self.sample_raw_patch_linear(su, sv, 1);
        match target {
            PickTarget::CurvePoint => {
                let channel = curve_pick_channel(self.curve_channel);
                match pick_curve_point(&self.recipe, &self.compiled_recipe, raw, channel, None) {
                    Ok(out) => {
                        self.dragging_curve_pt = None;
                        if !out.added {
                            self.status_message = Some(format!(
                                "Selected {} curve point {} (input {:.3})",
                                self.curve_channel.label(),
                                out.index + 1,
                                out.input
                            ));
                            return true;
                        }
                        let mut next = self.recipe.clone();
                        if out.patch().apply_to(&mut next, None).is_err() {
                            return false;
                        }
                        next.preset_name = None;
                        self.commit_recipe_change(
                            next,
                            format!(
                                "Picked {} curve point at {:.3} — drag it in the curve",
                                self.curve_channel.label(),
                                out.input
                            ),
                        );
                        true
                    }
                    Err(e) => {
                        self.status_message = Some(format!("Curve picker: {e}"));
                        false
                    }
                }
            }
        }
    }

    pub fn pick_wave3_at_viewport_tx(&mut self, local_x: f32, local_y: f32, tx: &mut Tx) {
        self.pick_wave3_at_viewport(local_x, local_y);
        self.sync_window_state(tx);
    }

    /// Viewport HUD badge + hint while a wave-3 picker is armed.
    pub fn pickers_hud(&self) -> Option<(&'static str, String)> {
        self.pickers.armed.map(|p| match p {
            PickTarget::CurvePoint => (
                "PICK CURVE POINT",
                format!(
                    "Click the photo to add a {} curve point  •  Esc to cancel",
                    self.curve_channel.label()
                ),
            ),
        })
    }
}

/// Compact eyedropper pill styled like the Levels card pickers.
pub fn picker_btn(
    s: &AppState,
    k: &Kit,
    target: PickTarget,
    on_press: fn(&mut AppState, &mut Tx),
) -> El {
    let theme = tokens::active_theme();
    let armed = s.pickers.armed == Some(target);
    let (key, help) = match target {
        PickTarget::CurvePoint => (
            "btn-curve-pick",
            "Pick Curve Point — click the photo to add a point on the active curve",
        ),
    };
    apply_calm_pill_border(
        row()
            .key(key)
            .role("button")
            .label(help)
            .help(help)
            .focusable(true)
            .press_scale(0.94)
            .size(size::MINI_AUTO_BTN, size::MINI_AUTO_BTN)
            .center()
            .radius(theme.thumb_radius)
            .continuous_corners()
            .fill(if armed {
                theme.accent_soft
            } else {
                theme.recessed_bg
            })
            .hover(if armed {
                theme.accent_soft
            } else {
                theme.recessed_hover
            })
            .mark(if armed { MARK_PILL } else { MARK_CONTROL })
            .child(text("◎").font(ty::mono_compact(k)).color(if armed {
                theme.accent
            } else {
                theme.ink_muted
            }))
            .on_press_tx(on_press),
        theme,
        armed,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curve_channel_mapping_is_total() {
        for ch in CurveChannel::ALL {
            let slug = curve_pick_channel(ch).slug();
            assert!(CurvePickChannel::from_slug(slug).is_some());
        }
    }

    #[test]
    fn curve_picker_adds_point_on_active_tab_then_selects_and_disarms() {
        let mut s = AppState {
            viewport_rect_pts: [800.0, 600.0],
            viewport_scale: 1.0,
            ..AppState::default()
        };
        assert!(!s.pick_wave3_at_viewport(400.0, 300.0), "not armed");
        s.curve_channel = CurveChannel::Green;
        s.smart.levels_picker = Some(true);
        s.clear_all_pickers();
        s.pickers.armed = Some(PickTarget::CurvePoint);
        assert!(s.smart.levels_picker.is_none(), "other pickers disarmed");
        assert!(
            s.pick_wave3_at_viewport(400.0, 300.0),
            "{:?}",
            s.status_message
        );
        assert!(s.pickers.armed.is_none(), "one-shot picker disarms");
        assert_eq!(s.recipe.curves.green.len(), 3, "point added on G tab");
        assert_eq!(s.recipe.curves.luma.len(), 2, "other tabs untouched");
        assert!(s.history.can_undo());
        // Same spot again selects the existing point without a new edit.
        s.pickers.armed = Some(PickTarget::CurvePoint);
        assert!(s.pick_wave3_at_viewport(400.0, 300.0));
        assert_eq!(s.recipe.curves.green.len(), 3);
        assert!(s.pickers_hud().is_none());
    }
}
