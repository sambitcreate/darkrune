//! GUI hooks for Smart Adjustments & Auto Analysis (2026-11 parity wave).
//!
//! All pixel statistics come from `rune_editor_core::smart` / `auto_adjust`; this module only
//! routes results through the normal `commit_recipe_change` mutation path (undo history,
//! `preset_name` clearing, dirty tracking) and persists catalog sidecars for batch targets.

use std::path::PathBuf;

use rune::Tx;
use rune_editor_core::{
    DevelopRecipe, EditActor, RecipePatch,
    auto_adjust::{AnalysisImage, AutoAdjustSettings, AutoTool, run_auto_tools},
    recipe_field_diffs,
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
    /// Persisted Configurable Auto Adjust checklist (`⌘L`).
    pub auto_settings: AutoAdjustSettings,
}

impl SmartUiState {
    pub fn with_auto_settings(auto_settings: AutoAdjustSettings) -> Self {
        Self {
            auto_settings: auto_settings.sanitized(),
            ..Self::default()
        }
    }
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

    /// Runs `tools` on the current photo through the shared core Auto Adjust runner.
    pub fn run_auto_tools_on_current(&mut self, tools: &[AutoTool], label: &str) -> bool {
        if tools.is_empty() {
            self.status_message =
                Some("Auto Adjust checklist is empty — enable tools under Configure".to_owned());
            return false;
        }
        let analysis = AnalysisImage {
            width: self.image.width,
            height: self.image.height,
            rgba16f: &self.image.rgba16f,
        };
        let settings = self.smart.auto_settings.clone();
        let out = run_auto_tools(
            tools,
            &self.image.histogram_proxy,
            Some(&analysis),
            &self.recipe,
            &settings,
        );
        let mut next = self.recipe.clone();
        let dims = Some([self.image.width, self.image.height]);
        if out.applied.is_empty() || out.patch.apply_to(&mut next, dims).is_err() {
            let reason = out
                .skipped
                .first()
                .map_or("nothing to adjust".to_owned(), |(t, r)| {
                    format!("{}: {r}", t.label())
                });
            self.status_message = Some(format!("{label}: {reason}"));
            return false;
        }
        next.preset_name = None;
        let mut msg = format!(
            "{label} ({})",
            out.applied
                .iter()
                .map(|t| t.label())
                .collect::<Vec<_>>()
                .join(", ")
        );
        if let Some(st) = out.straighten {
            msg.push_str(&format!(" · Straighten {:+.2}°", st.straighten_deg));
        }
        if !out.skipped.is_empty() {
            msg.push_str(&format!(" · {} skipped", out.skipped.len()));
        }
        self.commit_recipe_change(next, msg);
        true
    }

    /// `⌘L` — Auto Adjust with the persisted checklist.
    pub fn run_auto_adjust_tx(&mut self, tx: &mut Tx) {
        let tools = self.smart.auto_settings.tools.clone();
        self.run_auto_tools_on_current(&tools, "Auto Adjust");
        self.sync_window_state(tx);
    }

    /// Runs a single auto tool (e.g. the crop panel's `Auto Rotate` / `Auto Keystone` buttons).
    pub fn run_single_auto_tool_tx(&mut self, tool: AutoTool, tx: &mut Tx) {
        self.run_auto_tools_on_current(&[tool], &format!("Auto {}", tool.label()));
        self.sync_window_state(tx);
    }

    /// Toggles a tool in the Auto Adjust checklist and persists `settings.json`.
    pub fn toggle_auto_tool_tx(&mut self, tool: AutoTool, tx: &mut Tx) {
        let on = self.smart.auto_settings.toggle(tool);
        self.save_app_settings();
        self.status_message = Some(format!(
            "Auto Adjust: {} {}",
            tool.label(),
            if on { "enabled" } else { "disabled" }
        ));
        self.sync_window_state(tx);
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

/// `Image → Configurable Auto Adjust` submenu: `⌘L`, Auto Rotate / Keystone, and the
/// persisted checklist of tools `⌘L` runs.
pub fn auto_adjust_menu(s: &AppState) -> rune::MenuItem<AppState> {
    use rune::MenuItem;
    let settings = &s.smart.auto_settings;
    // `MenuItem::new` takes plain `fn` pointers, so each checklist entry needs its own
    // non-capturing closure.
    macro_rules! toggle {
        ($tool:expr) => {
            MenuItem::new($tool.label(), |s: &mut AppState, tx| {
                s.toggle_auto_tool_tx($tool, tx)
            })
            .id(format!("image-auto-config-{}", $tool.slug()))
            .checked(settings.contains($tool))
        };
    }
    const _: () = assert!(
        AutoTool::ALL.len() == 7,
        "checklist must list every AutoTool"
    );
    let checklist = [
        toggle!(AutoTool::Wb),
        toggle!(AutoTool::Exposure),
        toggle!(AutoTool::Hdr),
        toggle!(AutoTool::Contrast),
        toggle!(AutoTool::Levels),
        toggle!(AutoTool::Rotate),
        toggle!(AutoTool::Keystone),
    ];
    let shortcut: rune::Shortcut = "cmd+l".parse().expect("valid menu shortcut");
    MenuItem::submenu(
        "Configurable Auto Adjust",
        [
            MenuItem::new("Auto Adjust", |s: &mut AppState, tx| {
                s.run_auto_adjust_tx(tx)
            })
            .id("image-auto-adjust")
            .key_equivalent(shortcut),
            MenuItem::new("Auto Rotate (Straighten)", |s: &mut AppState, tx| {
                s.run_single_auto_tool_tx(AutoTool::Rotate, tx)
            })
            .id("image-auto-rotate"),
            MenuItem::new("Auto Keystone", |s: &mut AppState, tx| {
                s.run_single_auto_tool_tx(AutoTool::Keystone, tx)
            })
            .id("image-auto-keystone"),
            MenuItem::separator(),
            MenuItem::submenu("Auto Adjust Checklist", checklist).id("image-auto-config-submenu"),
        ],
    )
    .id("image-auto-adjust-submenu")
    .menu("Image")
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

    #[test]
    fn auto_adjust_settings_roundtrip_through_settings_json() {
        use crate::state::PersistedAppSettings;
        let mut persisted = PersistedAppSettings::default();
        persisted.auto_adjust.toggle(AutoTool::Keystone);
        persisted.auto_adjust.toggle(AutoTool::Wb);
        persisted.auto_adjust.levels_clip_bps = 25;
        let json = persisted.to_json_pretty();
        // An invalid document would fall back to defaults and fail the equality below.
        let back = PersistedAppSettings::from_json_str(&json, persisted.mcp.clone());
        assert_eq!(back, persisted);
        // Legacy settings without `auto_adjust` keep loading with C1 defaults.
        let legacy =
            PersistedAppSettings::from_json_str(r#"{"enabled": false}"#, Default::default());
        assert_eq!(legacy.auto_adjust, AutoAdjustSettings::default());
    }

    #[test]
    fn auto_adjust_runs_checklist_through_undoable_commit() {
        let mut s = AppState::default();
        s.smart.auto_settings.tools.clear();
        assert!(!s.run_auto_tools_on_current(&[], "Auto Adjust"));
        let before = s.recipe.clone();
        assert!(s.run_auto_tools_on_current(&[AutoTool::Wb, AutoTool::Levels], "Auto Adjust"));
        assert_ne!(s.recipe, before);
        assert!(s.recipe.preset_name.is_none());
        assert!(s.history.can_undo());
        // Geometry tools report a reason instead of silently succeeding on line-free scenes.
        let mut flat = (*s.image).clone();
        let gray = flat.rgba16f[flat.rgba16f.len() / 2];
        flat.rgba16f.iter_mut().for_each(|v| *v = gray);
        s.image = std::sync::Arc::new(flat);
        assert!(!s.run_auto_tools_on_current(&[AutoTool::Rotate], "Auto Rotate"));
        assert!(
            s.status_message
                .as_deref()
                .unwrap_or("")
                .contains("no dominant")
        );
    }
}
