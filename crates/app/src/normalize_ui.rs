//! GUI Normalize tool (Capture One Color tab → Normalize, 2026-11 parity wave 2).
//!
//! Two one-shot eyedroppers: **Pick Target** stores the developed display colour under the
//! cursor as the saved target, **Normalize** samples a source colour and solves White Balance
//! temperature/tint through `darkrune_core::normalize` so it becomes neutral grey (or the
//! saved target). Edits go through `commit_recipe_change` (undo history, dirty tracking, MCP
//! sync) exactly like `dr normalize` and MCP `darkrune_edit_photo` `normalize`.

use darkrune_core::normalize::{develop_display_linear, normalize_white_balance};
use rune::{El, Tx, col, el, row, text};
use rune_kit::Kit;

use crate::state::{AppState, InfoTip};
use crate::tokens::{self, border, size, space, srgb, ty};
use crate::ui::lighting::{MARK_CONTROL, MARK_FLAT, MARK_PILL};
use crate::widgets::apply_calm_pill_border;

/// Armed Normalize eyedropper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NormalizePick {
    /// Click samples the colour to normalise.
    Source,
    /// Click stores the target colour.
    Target,
}

/// Transient GUI state of the Normalize card.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NormalizeUiState {
    pub open: bool,
    pub picker: Option<NormalizePick>,
    /// Saved target colour (encoded display sRGB `0..=1`); `None` = neutral grey.
    pub target: Option<[f32; 3]>,
}

impl AppState {
    /// Arms / disarms a Normalize eyedropper (disarming every other picker).
    pub fn toggle_normalize_picker_tx(&mut self, pick: NormalizePick, tx: &mut Tx) {
        if self.normalize.picker == Some(pick) {
            self.clear_all_pickers();
            self.status_message = Some("Cancelled Normalize eyedropper".to_owned());
        } else {
            self.clear_all_pickers();
            self.normalize.picker = Some(pick);
            self.camera.crop_mode = false;
            self.crop_drag = None;
            self.status_message = Some(match pick {
                NormalizePick::Source => "Normalize — click the colour to neutralise".to_owned(),
                NormalizePick::Target => "Normalize — click the target colour".to_owned(),
            });
        }
        self.bump_all_ui_revs();
        self.sync_window_state(tx);
    }

    pub fn clear_normalize_target_tx(&mut self, tx: &mut Tx) {
        self.normalize.target = None;
        self.status_message = Some("Normalize target: neutral grey".to_owned());
        self.bump_inspector_rev();
        self.bump_status_rev();
        self.sync_window_state(tx);
    }

    /// Applies the armed Normalize eyedropper at a viewport click.
    pub fn pick_normalize_at_viewport(&mut self, local_x: f32, local_y: f32) -> bool {
        let Some(pick) = self.normalize.picker.take() else {
            return false;
        };
        let Some([su, sv]) = self.viewport_local_to_source_uv(local_x, local_y) else {
            self.status_message = Some("Click inside the photo to Normalize".to_owned());
            return false;
        };
        let raw = self.sample_raw_patch_linear(su, sv, 2);
        self.apply_normalize_sample(pick, raw)
    }

    /// Shared by the viewport click and tests: `raw` is a pre-grade linear source sample.
    pub fn apply_normalize_sample(&mut self, pick: NormalizePick, raw: [f32; 3]) -> bool {
        match pick {
            NormalizePick::Target => {
                let t =
                    develop_display_linear(raw, &self.recipe).map(darkrune_core::linear_to_srgb);
                if t.iter().all(|v| *v < 1e-3) {
                    self.status_message = Some("Normalize target must not be black".to_owned());
                    return false;
                }
                self.normalize.target = Some(t);
                self.status_message = Some(format!(
                    "Normalize target set to {:.0} {:.0} {:.0}",
                    t[0] * 255.0,
                    t[1] * 255.0,
                    t[2] * 255.0
                ));
                true
            }
            NormalizePick::Source => {
                let Some(res) = normalize_white_balance(raw, &self.recipe, self.normalize.target)
                else {
                    self.status_message =
                        Some("Normalize: sampled colour is too dark to normalise".to_owned());
                    return false;
                };
                let mut next = self.recipe.clone();
                if res.patch.apply_to(&mut next, None).is_err() {
                    return false;
                }
                if next == self.recipe {
                    self.status_message = Some("Normalize: colour already matches".to_owned());
                    return true;
                }
                next.preset_name = None;
                self.commit_recipe_change(
                    next,
                    format!(
                        "Normalized colour (temp {:+.2}, tint {:+.2}{})",
                        res.temperature_after,
                        res.tint_after,
                        if res.clamped {
                            ", WB limit reached"
                        } else {
                            ""
                        }
                    ),
                );
                true
            }
        }
    }

    pub fn pick_normalize_at_viewport_tx(&mut self, local_x: f32, local_y: f32, tx: &mut Tx) {
        self.pick_normalize_at_viewport(local_x, local_y);
        self.sync_window_state(tx);
    }

    /// Viewport HUD badge + hint while a Normalize eyedropper is armed.
    pub fn normalize_picker_hud(&self) -> Option<(&'static str, String)> {
        self.normalize.picker.map(|p| match p {
            NormalizePick::Source => (
                "NORMALIZE",
                "Click the colour to neutralise  •  Esc to cancel".to_owned(),
            ),
            NormalizePick::Target => (
                "NORMALIZE TARGET",
                "Click the target colour  •  Esc to cancel".to_owned(),
            ),
        })
    }
}

fn pill(
    k: &Kit,
    key: &'static str,
    label: &'static str,
    armed: bool,
    on_press: fn(&mut AppState, &mut Tx),
) -> El {
    let theme = tokens::active_theme();
    apply_calm_pill_border(
        row()
            .key(key)
            .role("button")
            .label(label)
            .help(label)
            .focusable(true)
            .press_scale(0.97)
            .grow(1.0)
            .min_w(0.0)
            .h(size::PILL_H)
            .px(space::MD)
            .items_center()
            .justify_center()
            .radius(theme.pill_radius)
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
            .child(
                text(label)
                    .font(if armed {
                        ty::button_compact(k)
                    } else {
                        ty::button_compact_rest(k)
                    })
                    .color(if armed { theme.accent } else { theme.ink })
                    .truncate_fade(),
            )
            .on_press_tx(on_press),
        theme,
        armed,
    )
}

/// Color tab → Normalize card.
pub fn normalize_section(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let picker = s.normalize.picker;
    let (swatch, target_label) = match s.normalize.target {
        Some(t) => (
            srgb(t[0], t[1], t[2]),
            format!(
                "{:.0} {:.0} {:.0}",
                t[0] * 255.0,
                t[1] * 255.0,
                t[2] * 255.0
            ),
        ),
        None => (srgb(0.5, 0.5, 0.5), "Neutral grey".to_owned()),
    };
    let target_row = row()
        .w_full()
        .items_center()
        .justify_between()
        .child(
            text("Target")
                .font(ty::control_label(k))
                .color(theme.ink_muted),
        )
        .child(
            row()
                .items_center()
                .gap(space::SM)
                .child(
                    el().size(size::STATUS_DOT * 2.0, size::STATUS_DOT * 2.0)
                        .radius(theme.thumb_radius.min(4.0))
                        .continuous_corners()
                        .fill(swatch)
                        .border(border::HAIRLINE, theme.swatch_rim)
                        .mark(MARK_FLAT)
                        .a11y_hidden(),
                )
                .child(text(target_label).font(ty::mono_probe(k)).color(theme.ink)),
        );
    let mut buttons = row()
        .w_full()
        .gap(space::XS)
        .child(pill(
            k,
            "btn-normalize-pick",
            "Normalize",
            picker == Some(NormalizePick::Source),
            |s, tx| s.toggle_normalize_picker_tx(NormalizePick::Source, tx),
        ))
        .child(pill(
            k,
            "btn-normalize-target",
            "Pick Target",
            picker == Some(NormalizePick::Target),
            |s, tx| s.toggle_normalize_picker_tx(NormalizePick::Target, tx),
        ));
    if s.normalize.target.is_some() {
        buttons = buttons.child(pill(k, "btn-normalize-clear", "Grey", false, |s, tx| {
            s.clear_normalize_target_tx(tx)
        }));
    }
    let content = col()
        .w_full()
        .gap(space::ROW_GAP)
        .child(target_row)
        .child(buttons);
    crate::widgets::collapsible_section_card(
        k,
        "sec-normalize",
        "Normalize",
        s.normalize.open,
        s.normalize.target.is_some(),
        |s| s.toggle_tool_card_open(darkrune_core::ToolCardId::Normalize),
        s.hovered_info,
        InfoTip {
            title: "Normalize",
            shortcut: None,
            description: "Click a colour that should be neutral (or match the saved target) and Darkrune solves White Balance temperature/tint through the full develop pipeline.",
            cli_key: "dr normalize --at x,y [--target r,g,b]",
            tier: "Tier 0 · Color",
        },
        None,
        content,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_pick_neutralises_and_target_pick_is_saved() {
        let mut s = AppState::default();
        let cast = [0.21, 0.18, 0.15];
        assert!(s.apply_normalize_sample(NormalizePick::Source, cast));
        let dev = develop_display_linear(cast, &s.recipe);
        assert!((dev[0] - dev[2]).abs() < 0.01, "{dev:?}");
        assert!(s.history.can_undo(), "normalize is undoable");

        assert!(s.apply_normalize_sample(NormalizePick::Target, [0.22, 0.18, 0.16]));
        assert!(s.normalize.target.is_some());
        assert!(!s.apply_normalize_sample(NormalizePick::Target, [0.0; 3]));
    }
}
