//! Per-tool presets in the Tone Curve and Levels panels (Capture One "tool presets"):
//! a collapsible "Presets" disclosure listing the shared `rune_editor_core::tool_presets`
//! tables (+ user curve presets) and a "Save current curve" row. CLI/MCP use the same tables.

use rune::{Cursor, El, TextEdit, Tx, col, row, text};
use rune_editor_core::ToneCurves;
use rune_editor_core::tool_presets::{
    BUILTIN_CURVE_PRESETS, BUILTIN_LEVELS_PRESETS, USER_CURVE_PRESET_PREFIX, UserCurvePreset,
    curve_preset_patch, default_curve_presets_dir, levels_preset_patch,
    list_user_curve_presets_in_dir, save_user_curve_preset_in_dir,
};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, TextInput};

use crate::state::AppState;
use crate::tokens::{border, color, space, ty};
use crate::widgets::advanced_disclosure_row;

/// GUI state for the per-tool preset disclosures (one field on `AppState`).
pub struct ToolPresetsUi {
    pub curve_open: bool,
    pub levels_open: bool,
    pub curve_name_edit: TextEdit,
    pub user_curves: Vec<(String, UserCurvePreset)>,
}

impl Default for ToolPresetsUi {
    fn default() -> Self {
        Self {
            curve_open: false,
            levels_open: false,
            curve_name_edit: TextEdit::new(""),
            user_curves: list_user_curve_presets_in_dir(&default_curve_presets_dir()),
        }
    }
}

fn pill(
    k: &Kit,
    key: String,
    label: String,
    active: bool,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(format!("Apply preset {label}"))
        .focusable(true)
        .cursor(Cursor::Pointer)
        .grow(1.0)
        .min_w(0.0)
        .px(space::MD)
        .py(space::SM)
        .radius(k.radius.sm)
        .fill(color::pill_fill(k, active))
        .hover(k.c.hover)
        .border(border::HAIRLINE, color::pill_border(k, active))
        .child(
            text(label)
                .font(ty::control_label_medium(k))
                .color(if active {
                    k.c.text_accent
                } else {
                    k.c.text_base
                })
                .truncate(),
        )
        .on_press_tx(on_press)
}

fn pill_grid(items: Vec<El>) -> El {
    let mut grid = col().w_full().gap(space::PILL_GAP);
    let mut items = items.into_iter().peekable();
    while items.peek().is_some() {
        let mut r = row().w_full().gap(space::PILL_GAP);
        for _ in 0..2 {
            if let Some(it) = items.next() {
                r = r.child(it);
            }
        }
        grid = grid.child(r);
    }
    grid
}

fn curves_match(a: &ToneCurves, b: &ToneCurves) -> bool {
    let eq = |x: &[[f32; 2]], y: &[[f32; 2]]| {
        x.len() == y.len()
            && x.iter()
                .zip(y)
                .all(|(p, q)| (p[0] - q[0]).abs() < 1e-4 && (p[1] - q[1]).abs() < 1e-4)
    };
    eq(&a.rgb, &b.rgb)
        && eq(&a.luma, &b.luma)
        && eq(&a.red, &b.red)
        && eq(&a.green, &b.green)
        && eq(&a.blue, &b.blue)
}

fn resolved_builtin_curves(id: &str) -> Option<ToneCurves> {
    let mut r = rune_editor_core::DevelopRecipe::default();
    curve_preset_patch(id, &default_curve_presets_dir())
        .ok()?
        .apply_to(&mut r, None)
        .ok()?;
    Some(r.curves)
}

/// "Presets" disclosure for the Tone Curve card.
pub fn curve_presets_block(s: &AppState, k: &Kit) -> El {
    let ui = &s.tool_presets;
    let mut body = col()
        .w_full()
        .gap(space::ROW_GAP)
        .child(advanced_disclosure_row(
            k,
            "adv-curve-presets",
            "Curve Presets",
            ui.curve_open,
            0,
            BUILTIN_CURVE_PRESETS.len() + ui.user_curves.len(),
            |s| s.tool_presets.curve_open = !s.tool_presets.curve_open,
        ));
    if !ui.curve_open {
        return body;
    }
    let mut pills = Vec::new();
    for p in BUILTIN_CURVE_PRESETS {
        let active =
            resolved_builtin_curves(p.id).is_some_and(|c| curves_match(&c, &s.recipe.curves));
        let id = p.id;
        pills.push(pill(
            k,
            format!("curve-preset-{id}"),
            p.label.to_owned(),
            active,
            move |s, tx| s.apply_curve_preset_tx(id, tx),
        ));
    }
    for (slug, preset) in &ui.user_curves {
        let active = curves_match(&preset.curves, &s.recipe.curves);
        let id = format!("{USER_CURVE_PRESET_PREFIX}{slug}");
        pills.push(pill(
            k,
            format!("curve-preset-user-{slug}"),
            preset.name.clone(),
            active,
            move |s, tx| s.apply_curve_preset_tx(&id, tx),
        ));
    }
    let save_row = row()
        .w_full()
        .items_center()
        .gap(space::XS)
        .child(
            rune::el().grow(1.0).min_w(0.0).child(
                TextInput::new(&ui.curve_name_edit)
                    .placeholder("Save curve as…")
                    .width(None)
                    .on_edit(|s: &mut AppState| &mut s.tool_presets.curve_name_edit)
                    .on_submit(|s: &mut AppState, tx| s.save_curve_preset_tx(tx))
                    .build(k),
            ),
        )
        .child(
            Button::new("Save")
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .on_press_tx(|s: &mut AppState, tx| s.save_curve_preset_tx(tx))
                .build(k),
        );
    body = body.child(pill_grid(pills)).child(save_row);
    body
}

/// "Presets" disclosure for the Levels card.
pub fn levels_presets_block(s: &AppState, k: &Kit) -> El {
    let ui = &s.tool_presets;
    let mut body = col()
        .w_full()
        .gap(space::ROW_GAP)
        .child(advanced_disclosure_row(
            k,
            "adv-levels-presets",
            "Levels Presets",
            ui.levels_open,
            0,
            BUILTIN_LEVELS_PRESETS.len(),
            |s| s.tool_presets.levels_open = !s.tool_presets.levels_open,
        ));
    if !ui.levels_open {
        return body;
    }
    let lv = &s.recipe.levels;
    let pills = BUILTIN_LEVELS_PRESETS
        .iter()
        .map(|p| {
            let active = lv.red.is_identity()
                && lv.green.is_identity()
                && lv.blue.is_identity()
                && (lv.in_black - p.in_black).abs() < 1e-4
                && (lv.in_mid - p.in_mid).abs() < 1e-4
                && (lv.in_white - p.in_white).abs() < 1e-4
                && (lv.out_black - p.out_black).abs() < 1e-4
                && (lv.out_white - p.out_white).abs() < 1e-4;
            let id = p.id;
            pill(
                k,
                format!("levels-preset-{id}"),
                p.label.to_owned(),
                active,
                move |s, tx| s.apply_levels_preset_tx(id, tx),
            )
        })
        .collect();
    body = body.child(pill_grid(pills));
    body
}

impl AppState {
    /// Applies a curve preset (built-in id or `user:<slug>`) as one undoable step.
    pub fn apply_curve_preset(&mut self, id: &str) -> Result<(), String> {
        let patch =
            curve_preset_patch(id, &default_curve_presets_dir()).map_err(|e| e.to_string())?;
        let mut next = self.recipe.clone();
        patch.apply_to(&mut next, None).map_err(|e| e.to_string())?;
        next.preset_name = None;
        self.commit_recipe_change(next, format!("Curve preset: {id}"));
        Ok(())
    }

    pub fn apply_curve_preset_tx(&mut self, id: &str, tx: &mut Tx) {
        if let Err(e) = self.apply_curve_preset(id) {
            self.status_message = Some(format!("Curve preset failed: {e}"));
        }
        self.sync_window_state(tx);
    }

    /// Applies a built-in Levels preset as one undoable step.
    pub fn apply_levels_preset(&mut self, id: &str) -> Result<(), String> {
        let patch = levels_preset_patch(id).map_err(|e| e.to_string())?;
        let mut next = self.recipe.clone();
        patch.apply_to(&mut next, None).map_err(|e| e.to_string())?;
        next.preset_name = None;
        self.commit_recipe_change(next, format!("Levels preset: {id}"));
        Ok(())
    }

    pub fn apply_levels_preset_tx(&mut self, id: &str, tx: &mut Tx) {
        if let Err(e) = self.apply_levels_preset(id) {
            self.status_message = Some(format!("Levels preset failed: {e}"));
        }
        self.sync_window_state(tx);
    }

    /// Saves the current 5-channel curve as a user curve preset in `dir` (never overwrites).
    pub fn save_curve_preset_in_dir(
        &mut self,
        dir: &std::path::Path,
        name: &str,
    ) -> Result<(), String> {
        save_user_curve_preset_in_dir(dir, name, &self.recipe.curves, false)
            .map_err(|e| e.to_string())?;
        self.tool_presets.user_curves = list_user_curve_presets_in_dir(dir);
        self.tool_presets.curve_name_edit.clear();
        self.status_message = Some(format!("Saved curve preset: {}", name.trim()));
        Ok(())
    }

    pub fn save_curve_preset_tx(&mut self, tx: &mut Tx) {
        let name = self.tool_presets.curve_name_edit.text.clone();
        if let Err(e) = self.save_curve_preset_in_dir(&default_curve_presets_dir(), &name) {
            self.status_message = Some(format!("Save curve preset failed: {e}"));
        }
        self.sync_window_state(tx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_a_curve_preset_name_suppresses_shortcuts() {
        let mut s = AppState::default();
        assert!(!s.any_text_input_focused());
        s.tool_presets.curve_name_edit.focused = true;
        assert!(
            s.any_text_input_focused(),
            "letters typed into the curve preset name must not trigger single-key shortcuts"
        );
    }

    #[test]
    fn gui_curve_and_levels_presets_are_undoable_and_user_save_refreshes() {
        let mut s = AppState::default();
        s.apply_curve_preset("strong_contrast").unwrap();
        assert!(!s.recipe.curves.is_identity());
        assert!(
            resolved_builtin_curves("strong_contrast")
                .is_some_and(|c| curves_match(&c, &s.recipe.curves))
        );
        s.undo();
        assert!(s.recipe.curves.is_identity());
        s.apply_levels_preset("faded_print").unwrap();
        assert!((s.recipe.levels.out_white - 0.93).abs() < 1e-6);
        assert!(s.apply_curve_preset("does_not_exist").is_err());

        let dir =
            std::env::temp_dir().join(format!("rune-gui-curve-presets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        s.save_curve_preset_in_dir(&dir, "GUI Curve").unwrap();
        assert!(
            s.tool_presets
                .user_curves
                .iter()
                .any(|(slug, _)| slug == "gui_curve")
        );
        assert!(s.save_curve_preset_in_dir(&dir, "GUI Curve").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
