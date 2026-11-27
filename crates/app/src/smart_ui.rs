//! GUI hooks for Smart Adjustments & Auto Analysis (2026-11 parity wave).
//!
//! All pixel statistics come from `rune_editor_core::smart` / `auto_adjust`; this module only
//! routes results through the normal `commit_recipe_change` mutation path (undo history,
//! `preset_name` clearing, dirty tracking) and persists catalog sidecars for batch targets.

use std::path::PathBuf;

use rune::Tx;
use rune_editor_core::{
    DevelopRecipe, EditActor, RecipePatch, recipe_field_diffs,
    smart::{SmartAdjustOptions, SmartReference, smart_match, smart_reference},
};
use rune_editor_decode::load_file_proxy;

use crate::state::AppState;

/// Maximum number of session photos processed by one background Smart Adjustments batch.
pub const MAX_GUI_SMART_BATCH: usize = 2000;

/// Smart Adjustments reference chosen in the GUI.
#[derive(Clone, Debug, PartialEq)]
pub struct SmartReferenceState {
    pub name: String,
    pub path: Option<PathBuf>,
    pub stats: SmartReference,
}

/// Transient GUI state for the Smart Adjustments & Auto Analysis area.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SmartUiState {
    pub reference: Option<SmartReferenceState>,
    /// `true` while a background session batch is running.
    pub batch_running: bool,
}

struct BatchJob {
    index: usize,
    path: PathBuf,
    recipe: DevelopRecipe,
}

struct BatchResult {
    index: usize,
    path: PathBuf,
    recipe_before: DevelopRecipe,
    patch: Option<RecipePatch>,
}

fn smart_opts(wb: bool) -> SmartAdjustOptions {
    SmartAdjustOptions {
        exposure: true,
        white_balance: wb,
        max_exposure_delta: None,
    }
}

impl AppState {
    /// Uses the current photo (as currently developed) as the Smart Adjustments reference.
    pub fn set_smart_reference(&mut self) -> bool {
        match smart_reference(&self.image.histogram_proxy, &self.recipe) {
            Some(stats) => {
                self.status_message = Some(format!(
                    "Smart Adjustments reference: {} ({:+.2} EV vs 18% grey)",
                    self.image.display_name, stats.ev_rel_18pct
                ));
                self.smart.reference = Some(SmartReferenceState {
                    name: self.image.display_name.clone(),
                    path: self.image.source_path.clone(),
                    stats,
                });
                true
            }
            None => {
                self.status_message =
                    Some("Photo has too few usable midtones to act as a reference".to_owned());
                false
            }
        }
    }

    pub fn set_smart_reference_tx(&mut self, tx: &mut Tx) {
        self.set_smart_reference();
        self.sync_window_state(tx);
    }

    pub fn clear_smart_reference_tx(&mut self, tx: &mut Tx) {
        if self.smart.reference.take().is_some() {
            self.status_message = Some("Cleared Smart Adjustments reference".to_owned());
            self.sync_window_state(tx);
        }
    }

    /// Matches the current photo's exposure (and WB when `wb`) to the chosen reference.
    pub fn apply_smart_adjustments(&mut self, wb: bool) -> bool {
        let Some(reference) = self.smart.reference.clone() else {
            self.status_message = Some("Set a Smart Adjustments reference first".to_owned());
            return false;
        };
        let Some(m) = smart_match(
            &reference.stats,
            &self.image.histogram_proxy,
            &self.recipe,
            smart_opts(wb),
        ) else {
            self.status_message = Some("Photo has too few usable midtones to match".to_owned());
            return false;
        };
        let mut next = self.recipe.clone();
        let dims = Some([self.image.width, self.image.height]);
        if m.patch.apply_to(&mut next, dims).is_err() {
            return false;
        }
        next.preset_name = None;
        let delta = m.exposure_after - m.exposure_before;
        self.commit_recipe_change(
            next,
            format!(
                "Smart Adjustments → {} (Exp {delta:+.2} EV{})",
                reference.name,
                if wb { ", WB" } else { "" }
            ),
        );
        true
    }

    pub fn apply_smart_adjustments_tx(&mut self, wb: bool, tx: &mut Tx) {
        if self.apply_smart_adjustments(wb) {
            self.sync_window_state(tx);
        }
    }

    /// Applies Smart Adjustments to the current photo and, on a background thread, to every
    /// other photo in the filtered session (the browser's current selection set).
    pub fn apply_smart_adjustments_to_session_tx(&mut self, wb: bool, tx: &mut Tx) {
        let Some(reference) = self.smart.reference.clone() else {
            self.status_message = Some("Set a Smart Adjustments reference first".to_owned());
            self.sync_window_state(tx);
            return;
        };
        if self.smart.batch_running {
            self.status_message = Some("Smart Adjustments batch already running".to_owned());
            self.sync_window_state(tx);
            return;
        }
        let same_as_ref = |p: &PathBuf| reference.path.as_ref() == Some(p);
        if !self.image.source_path.as_ref().is_some_and(&same_as_ref) {
            self.apply_smart_adjustments(wb);
        }
        let active = self.catalog.active_index;
        let jobs: Vec<BatchJob> = self
            .catalog
            .filtered_indices()
            .into_iter()
            .filter(|&i| Some(i) != active)
            .filter_map(|i| self.catalog.entries.get(i).map(|e| (i, e)))
            .filter(|(_, e)| !e.sidecar_corrupt && !same_as_ref(&e.path))
            .take(MAX_GUI_SMART_BATCH)
            .map(|(index, e)| BatchJob {
                index,
                path: e.path.clone(),
                recipe: e.meta.recipe.clone(),
            })
            .collect();
        let Some(handle) = self.app_handle.clone().filter(|_| !jobs.is_empty()) else {
            self.sync_window_state(tx);
            return;
        };
        self.smart.batch_running = true;
        self.status_message = Some(format!(
            "Smart Adjustments: matching {} more photo(s) to {}…",
            jobs.len(),
            reference.name
        ));
        self.sync_window_state(tx);

        let stats = reference.stats;
        let ref_name = reference.name.clone();
        std::thread::spawn(move || {
            let results: Vec<BatchResult> = jobs
                .into_iter()
                .map(|job| {
                    let patch = load_file_proxy(&job.path, Some(320)).ok().and_then(|img| {
                        smart_match(&stats, &img.histogram_proxy, &job.recipe, smart_opts(wb))
                            .map(|m| m.patch)
                    });
                    BatchResult {
                        index: job.index,
                        path: job.path,
                        recipe_before: job.recipe,
                        patch,
                    }
                })
                .collect();
            handle.update_if(move |s, tx| {
                s.smart.batch_running = false;
                let (applied, skipped) = s.apply_smart_batch_results(results, &ref_name);
                s.status_message = Some(format!(
                    "Smart Adjustments matched {applied} session photo(s) to {ref_name} ({skipped} skipped)"
                ));
                s.sync_window_state(tx);
                true
            });
        });
    }

    fn apply_smart_batch_results(
        &mut self,
        results: Vec<BatchResult>,
        ref_name: &str,
    ) -> (usize, usize) {
        let (mut applied, mut skipped) = (0usize, 0usize);
        for r in results {
            let Some(patch) = r.patch else {
                skipped += 1;
                continue;
            };
            let active = self.catalog.active_index;
            let Some(entry) = self.catalog.entries.get_mut(r.index) else {
                skipped += 1;
                continue;
            };
            // Never clobber edits made while the batch was running, or the live photo.
            if entry.path != r.path
                || entry.meta.recipe != r.recipe_before
                || active == Some(r.index)
            {
                skipped += 1;
                continue;
            }
            let before = entry.meta.recipe.clone();
            if patch.apply_to(&mut entry.meta.recipe, None).is_err() {
                entry.meta.recipe = before;
                skipped += 1;
                continue;
            }
            entry.meta.recipe = entry.meta.recipe.clone().sanitized();
            let diffs = recipe_field_diffs(&before, &entry.meta.recipe);
            if diffs.is_empty() {
                continue;
            }
            entry.meta.recipe.preset_name = None;
            entry.meta.push_history(
                EditActor::Auto {
                    rule: "smart_adjustments".to_owned(),
                },
                format!("Smart Adjustments → {ref_name}"),
                diffs,
                Some(before.clone()),
            );
            if self.catalog.save_entry_sidecar_mut(r.index).is_ok() {
                applied += 1;
            } else if let Some(entry) = self.catalog.entries.get_mut(r.index) {
                entry.meta.recipe = before;
                entry.meta.history.pop();
                skipped += 1;
            }
        }
        (applied, skipped)
    }
}

/// `Image → Smart Adjustments` submenu (reference + apply to current photo / filtered session).
pub fn smart_adjustments_menu(s: &AppState) -> rune::MenuItem<AppState> {
    use rune::MenuItem;
    let has_ref = s.smart.reference.is_some();
    let idle = !s.smart.batch_running;
    let ref_label = s.smart.reference.as_ref().map_or_else(
        || "No Reference Set".to_owned(),
        |r| format!("Reference: {}", r.name),
    );
    MenuItem::submenu(
        "Smart Adjustments",
        [
            MenuItem::new("Set as Smart Reference", |s: &mut AppState, tx| {
                s.set_smart_reference_tx(tx)
            })
            .id("image-smart-set-reference"),
            MenuItem::new(ref_label, |_s: &mut AppState, _tx| {})
                .id("image-smart-reference-label")
                .enabled(false),
            MenuItem::new("Clear Smart Reference", |s: &mut AppState, tx| {
                s.clear_smart_reference_tx(tx)
            })
            .id("image-smart-clear-reference")
            .enabled(has_ref),
            MenuItem::separator(),
            MenuItem::new("Match Exposure", |s: &mut AppState, tx| {
                s.apply_smart_adjustments_tx(false, tx)
            })
            .id("image-smart-apply-exposure")
            .enabled(has_ref),
            MenuItem::new("Match Exposure & White Balance", |s: &mut AppState, tx| {
                s.apply_smart_adjustments_tx(true, tx)
            })
            .id("image-smart-apply-exposure-wb")
            .enabled(has_ref),
            MenuItem::separator(),
            MenuItem::new(
                "Apply Smart Adjustments to Selection (Filtered Photos)",
                |s: &mut AppState, tx| s.apply_smart_adjustments_to_session_tx(false, tx),
            )
            .id("image-smart-apply-session")
            .enabled(has_ref && idle),
            MenuItem::new(
                "Apply Smart Adjustments + WB to Selection (Filtered Photos)",
                |s: &mut AppState, tx| s.apply_smart_adjustments_to_session_tx(true, tx),
            )
            .id("image-smart-apply-session-wb")
            .enabled(has_ref && idle),
        ],
    )
    .id("image-smart-submenu")
    .menu("Image")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smart_reference_and_apply_roundtrip_with_undo() {
        let mut s = AppState::default();
        let before = s.recipe.clone();
        assert!(!s.apply_smart_adjustments(false), "no reference yet");
        assert!(s.set_smart_reference());
        // Darken the live photo, then match it back to the reference.
        let mut darker = s.recipe.clone();
        darker.exposure -= 1.0;
        s.commit_recipe_change(darker, "darken");
        assert!(s.apply_smart_adjustments(false));
        assert!((s.recipe.exposure - before.exposure).abs() < 0.02);
        assert!(s.recipe.preset_name.is_none());
    }
}
