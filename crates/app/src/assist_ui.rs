//! AI Assisted Review & Auto Dust Removal GUI (2026-11 parity wave 2).
//!
//! - Browser header "AI Review" switch: scores every on-disk session photo in the background
//!   with the shared `darkrune_decode::cull_assist` (same numbers as `dr cull --score` and
//!   MCP `darkrune_cull_assist`), shows `blur` / `soft` / `motion` / `eyes closed` / `clipped`
//!   badges on grid & filmstrip cards, offers "Sort: Sharpness", and "Reject blurry < 25"
//!   (writes Reject flags through the normal catalog flag + sidecar path; "Undo reject"
//!   restores the previous flags).
//! - Heal & Clone card "Remove Dust (⌥O)": detects sensor dust on the active photo and adds
//!   `dust-*` Spot Heal stamps via `commit_recipe_change` (⌘Z undoable), and "Copy Dust →"
//!   propagates those stamps to the other photos visible in the browser.

use std::collections::HashMap;
use std::path::PathBuf;

use darkrune_core::CullFlag;
use darkrune_core::cull_score::{CullScore, DEFAULT_REJECT_THRESHOLD, SharpnessVerdict};
use darkrune_core::dust::{DustOptions, dust_stamps, merge_dust_into_heal_spots};
use darkrune_decode::cull_assist::{detect_dust_in_image, score_photos};
use rune::{El, LiveRegion, Tx, row, text};
use rune_kit::Kit;

use crate::state::AppState;
use crate::tokens::{self, border, color, space, ty, with_disabled_cursor};
use crate::ui::{StudioButton, StudioButtonVariant, StudioSwitch};

/// GUI state for AI Review (one field on `AppState`).
pub struct AssistUi {
    pub enabled: bool,
    pub computing: bool,
    pub scores: HashMap<PathBuf, CullScore>,
    pub sort_by_sharpness: bool,
    pub reject_threshold: f32,
    /// Flags replaced by the last "Reject blurry" (for "Undo reject").
    pub last_auto_reject: Vec<(PathBuf, CullFlag)>,
    /// Bumped on every (re)compute so stale background results are dropped.
    pub generation: u64,
}

impl Default for AssistUi {
    fn default() -> Self {
        Self {
            enabled: false,
            computing: false,
            scores: HashMap::new(),
            sort_by_sharpness: false,
            reject_threshold: DEFAULT_REJECT_THRESHOLD,
            last_auto_reject: Vec::new(),
            generation: 0,
        }
    }
}

/// Re-orders `visible` sharpest-first when AI Review sorting is on (unscored photos last).
pub fn sort_visible(s: &AppState, visible: Vec<usize>) -> Vec<usize> {
    if !s.assist.enabled || !s.assist.sort_by_sharpness {
        return visible;
    }
    let refs: Vec<Option<&CullScore>> = visible
        .iter()
        .map(|&i| {
            s.catalog
                .entries
                .get(i)
                .and_then(|e| s.assist.scores.get(&e.path))
        })
        .collect();
    darkrune_core::cull_score::sort_by_sharpness(&refs)
        .into_iter()
        .map(|k| visible[k])
        .collect()
}

fn header_btn(label: String, disabled: bool) -> StudioButton {
    StudioButton::new(label)
        .variant(StudioButtonVariant::Secondary)
        .compact(true)
        .disabled(disabled)
}

/// Grid browser header switch: AI Review on/off.
pub fn assist_header(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let label = if s.assist.computing {
        "Reviewing…".to_owned()
    } else {
        "AI Review".to_owned()
    };
    row()
        .key("grid-ai-review")
        .items_center()
        .gap(space::SM)
        .child(text(label).font(ty::caption(k)).color(theme.ink_muted))
        .child(
            StudioSwitch::new(
                "grid-ai-review-switch",
                "AI Review: score focus, blur and closed eyes",
                s.assist.enabled,
            )
            .on_toggle(|s: &mut AppState, tx| s.toggle_ai_review_tx(tx))
            .build(theme),
        )
}

/// Second-row browser controls shown while AI Review is on: sort, auto-reject, undo.
pub fn assist_actions(s: &AppState, _k: &Kit) -> Option<El> {
    if !s.assist.enabled {
        return None;
    }
    let theme = tokens::active_theme();
    let reject_disabled = s.assist.computing || s.assist.scores.is_empty();
    let mut r = row().key("grid-ai-actions").items_center().gap(space::SM);
    {
        r = r
            .child(with_disabled_cursor(
                header_btn(
                    if s.assist.sort_by_sharpness {
                        "Sort: Sharpness".to_owned()
                    } else {
                        "Sort: Name".to_owned()
                    },
                    s.assist.computing,
                )
                .on_press_tx(|s: &mut AppState, tx| {
                    s.assist.sort_by_sharpness = !s.assist.sort_by_sharpness;
                    s.sync_window_state(tx);
                })
                .build(theme),
                s.assist.computing,
            ))
            .child(with_disabled_cursor(
                header_btn(
                    format!("Reject blurry < {:.0}", s.assist.reject_threshold),
                    reject_disabled,
                )
                .on_press_tx(|s: &mut AppState, tx| s.auto_reject_blurry_tx(tx))
                .build(theme),
                reject_disabled,
            ));
        if !s.assist.last_auto_reject.is_empty() {
            r = r.child(
                header_btn("Undo reject".to_owned(), false)
                    .on_press_tx(|s: &mut AppState, tx| s.undo_auto_reject_tx(tx))
                    .build(theme),
            );
        }
    }
    Some(r)
}

/// Warning badge (`blur 12`, `soft 31`, `eyes closed`, …) pinned top-left on a card.
pub fn score_badge(s: &AppState, k: &Kit, idx: usize) -> Option<El> {
    if !s.assist.enabled {
        return None;
    }
    let entry = s.catalog.entries.get(idx)?;
    let score = s.assist.scores.get(&entry.path)?;
    let badges = score.badges();
    if badges.is_empty() {
        return None;
    }
    let theme = tokens::active_theme();
    let eff = score.effective_sharpness();
    let label = badges
        .iter()
        .map(|b| match *b {
            "blur" | "soft" => format!("{b} {eff:.0}"),
            other => other.to_owned(),
        })
        .collect::<Vec<_>>()
        .join(" · ");
    let severe = SharpnessVerdict::from_score(eff) == SharpnessVerdict::Blurry
        || score.eyes_closed == Some(true);
    Some(
        row()
            .key(format!("ai-badge-{idx}"))
            .label(format!("AI review warning: {label}"))
            // Top-left, right of the color-tag dot (pin order: left, top, right, bottom).
            .pin(
                Some(space::SM * 2.0 + crate::tokens::size::COLOR_TAG_DOT + 2.0),
                Some(space::SM),
                None,
                None,
            )
            .px(space::TIGHT)
            .py(space::MICRO)
            .radius(theme.thumb_radius)
            .continuous_corners()
            .fill(color::hud_surface_strong(k))
            .border(
                border::HAIRLINE,
                if severe {
                    theme.accent
                } else {
                    theme.border_strong
                },
            )
            .child(text(label).font(ty::badge_label(k)).color(theme.ink)),
    )
}

/// Heal & Clone card row: "Remove Dust (⌥O)" and "Copy Dust → N".
pub fn dust_row(s: &AppState, _k: &Kit) -> El {
    let theme = tokens::active_theme();
    let dust_count = dust_stamps(&s.recipe.heal_spots).len();
    let targets = s.dust_copy_targets().len();
    let copy_disabled = dust_count == 0 || targets == 0 || s.demo_mode;
    row()
        .key("heal-dust-row")
        .w_full()
        .gap(space::SM)
        .child(
            StudioButton::new("Remove Dust (⌥O)")
                .variant(StudioButtonVariant::Secondary)
                .compact(true)
                .on_press_tx(|s: &mut AppState, tx| s.remove_dust_tx(tx))
                .build(theme),
        )
        .child(with_disabled_cursor(
            StudioButton::new(format!("Copy Dust → {targets}"))
                .variant(StudioButtonVariant::Secondary)
                .compact(true)
                .disabled(copy_disabled)
                .on_press_tx(|s: &mut AppState, tx| s.copy_dust_to_visible_tx(tx))
                .build(theme),
            copy_disabled,
        ))
}

/// Headless `--scene ai-review`: seeds display-only scores on the (non-file) demo catalog.
pub fn seed_demo_scores(s: &mut AppState) {
    use darkrune_core::cull_score::{FaceDetection, FaceEyes, NormRect};
    s.assist.enabled = true;
    let demo = [(92.0, None), (31.0, None), (12.0, None), (88.0, Some(true))];
    for (entry, (sharp, closed)) in s.catalog.entries.iter().zip(demo.iter().cycle()) {
        let faces = closed
            .map(|c| {
                let ear = if c { 0.1 } else { 0.4 };
                vec![FaceEyes {
                    bbox: NormRect {
                        x: 0.4,
                        y: 0.2,
                        w: 0.2,
                        h: 0.25,
                    },
                    left_ear: Some(ear),
                    right_ear: Some(ear),
                    eyes_closed: Some(c),
                    confidence: 1.0,
                }]
            })
            .unwrap_or_default();
        let score = CullScore {
            sharpness: *sharp,
            global_sharpness: *sharp,
            subject_sharpness: None,
            subject_source: None,
            verdict: SharpnessVerdict::from_score(*sharp),
            motion_blur: false,
            coherence: 0.1,
            motion_angle_deg: None,
            highlights_clipped_pct: 0.0,
            shadows_clipped_pct: 0.0,
            exposure_flags: Vec::new(),
            face_detection: FaceDetection::Ok,
            eyes_closed: *closed,
            faces,
        };
        s.assist.scores.insert(entry.path.clone(), score);
    }
    s.status_message = Some("AI Review • focus, blur & closed-eyes badges".to_owned());
}

impl AppState {
    /// Applies background scores (dropping results from a superseded generation).
    pub fn apply_assist_scores(&mut self, generation: u64, scores: Vec<(PathBuf, CullScore)>) {
        if generation != self.assist.generation || !self.assist.enabled {
            return;
        }
        self.assist.computing = false;
        let flagged = scores
            .iter()
            .filter(|(_, s)| !s.badges().is_empty())
            .count();
        self.status_message = Some(format!(
            "AI Review: scored {} photo(s), {flagged} with warnings",
            scores.len()
        ));
        self.assist.scores = scores.into_iter().collect();
    }

    /// Scores every on-disk session photo (background when an app handle exists).
    pub fn recompute_assist_scores(&mut self, tx: Option<&mut Tx>) {
        self.assist.generation = self.assist.generation.wrapping_add(1);
        let generation = self.assist.generation;
        let paths: Vec<PathBuf> = self
            .catalog
            .entries
            .iter()
            .map(|e| e.path.clone())
            .filter(|p| p.is_file())
            .collect();
        self.assist.computing = true;
        let run = move || -> Vec<(PathBuf, CullScore)> {
            score_photos(&paths)
                .into_iter()
                .filter_map(|ps| ps.score.map(|s| (ps.path, s)))
                .collect()
        };
        match (self.app_handle.clone(), tx) {
            (Some(handle), Some(tx)) => {
                self.sync_window_state(tx);
                std::thread::spawn(move || {
                    let scores = run();
                    handle.update_if(move |s, tx| {
                        s.apply_assist_scores(generation, scores);
                        s.sync_window_state(tx);
                        true
                    });
                });
            }
            (_, tx) => {
                let scores = run();
                self.apply_assist_scores(generation, scores);
                if let Some(tx) = tx {
                    self.sync_window_state(tx);
                }
            }
        }
    }

    pub fn toggle_ai_review_tx(&mut self, tx: &mut Tx) {
        self.assist.enabled = !self.assist.enabled;
        if self.assist.enabled {
            self.recompute_assist_scores(Some(tx));
        } else {
            self.assist.computing = false;
            self.assist.scores.clear();
            self.sync_window_state(tx);
        }
    }

    /// Flags every scored photo below the threshold as Reject (normal flag + sidecar path).
    pub fn auto_reject_blurry(&mut self) -> usize {
        let threshold = self.assist.reject_threshold;
        let mut changed = Vec::new();
        for idx in 0..self.catalog.entries.len() {
            let entry = &self.catalog.entries[idx];
            let Some(score) = self.assist.scores.get(&entry.path) else {
                continue;
            };
            if !score.should_reject(threshold, false) || entry.meta.flag == CullFlag::Reject {
                continue;
            }
            let prev = entry.meta.flag;
            let path = entry.path.clone();
            if self.catalog.set_flag(idx, CullFlag::Reject) {
                if !self.demo_mode {
                    let _ = self.catalog.save_entry_sidecar_mut(idx);
                }
                changed.push((path, prev));
            }
        }
        let n = changed.len();
        self.assist.last_auto_reject = changed;
        n
    }

    pub fn auto_reject_blurry_tx(&mut self, tx: &mut Tx) {
        let n = self.auto_reject_blurry();
        let msg = format!(
            "Rejected {n} blurry photo(s) below sharpness {:.0}",
            self.assist.reject_threshold
        );
        self.status_message = Some(msg.clone());
        self.sync_window_state(tx);
        tx.announce(msg, LiveRegion::Polite);
    }

    /// Restores the flags replaced by the last auto-reject.
    pub fn undo_auto_reject(&mut self) -> usize {
        let prev = std::mem::take(&mut self.assist.last_auto_reject);
        let mut n = 0;
        for (path, flag) in prev {
            if let Some(idx) = self.catalog.entries.iter().position(|e| e.path == path)
                && self.catalog.set_flag(idx, flag)
            {
                if !self.demo_mode {
                    let _ = self.catalog.save_entry_sidecar_mut(idx);
                }
                n += 1;
            }
        }
        n
    }

    pub fn undo_auto_reject_tx(&mut self, tx: &mut Tx) {
        let n = self.undo_auto_reject();
        self.status_message = Some(format!("Restored flags on {n} photo(s)"));
        self.sync_window_state(tx);
    }

    /// Detects dust on the active image and adds `dust-*` heal stamps (⌘Z undoable).
    pub fn remove_dust(&mut self) -> usize {
        let dust = detect_dust_in_image(&self.image, DustOptions::default());
        let stamps: Vec<_> = dust
            .iter()
            .enumerate()
            .map(|(i, d)| d.to_heal_spot(i + 1))
            .collect();
        let (merged, added) = merge_dust_into_heal_spots(&self.recipe.heal_spots, &stamps);
        let mut next = self.recipe.clone();
        next.heal_spots = merged;
        next.preset_name = None;
        let msg = if added == 0 {
            "Remove Dust: no dust spots found".to_owned()
        } else {
            format!("Remove Dust: healed {added} dust spot(s)")
        };
        self.commit_recipe_change(next, msg.clone());
        self.status_message = Some(msg);
        added
    }

    pub fn remove_dust_tx(&mut self, tx: &mut Tx) {
        self.remove_dust();
        let msg = self.status_message.clone().unwrap_or_default();
        self.sync_window_state(tx);
        tx.announce(msg, LiveRegion::Polite);
    }

    /// Catalog indices that "Copy Dust" targets: visible browser photos except the active one.
    pub fn dust_copy_targets(&self) -> Vec<usize> {
        let active = self.catalog.active_index;
        self.catalog
            .filtered_indices()
            .into_iter()
            .filter(|&i| Some(i) != active)
            .collect()
    }

    /// Count of "Copy Dust" targets without allocating a second filtered `Vec`.
    pub fn dust_copy_targets_count(&self) -> usize {
        let active = self.catalog.active_index;
        self.catalog
            .filtered_indices()
            .into_iter()
            .filter(|&i| Some(i) != active)
            .count()
    }

    /// Copies the active photo's `dust-*` stamps to every other visible photo's sidecar.
    pub fn copy_dust_to_visible(&mut self) -> usize {
        let stamps = dust_stamps(&self.recipe.heal_spots);
        if stamps.is_empty() || self.demo_mode {
            return 0;
        }
        let mut n = 0;
        for idx in self.dust_copy_targets() {
            let Some(entry) = self.catalog.entries.get_mut(idx) else {
                continue;
            };
            let before = entry.meta.recipe.clone();
            let (merged, _) = merge_dust_into_heal_spots(&entry.meta.recipe.heal_spots, &stamps);
            entry.meta.recipe.heal_spots = merged;
            let diffs = darkrune_core::recipe_field_diffs(&before, &entry.meta.recipe);
            if diffs.is_empty() {
                continue;
            }
            entry.meta.recipe.preset_name = None;
            entry.meta.push_history(
                darkrune_core::EditActor::Human,
                "Copy dust spots".to_owned(),
                diffs,
                Some(before),
            );
            if self.catalog.save_entry_sidecar_mut(idx).is_ok() {
                n += 1;
            }
        }
        n
    }

    pub fn copy_dust_to_visible_tx(&mut self, tx: &mut Tx) {
        let n = self.copy_dust_to_visible();
        self.status_message = Some(format!("Copied dust spots to {n} photo(s)"));
        self.sync_window_state(tx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use darkrune_core::SessionEntry;

    #[test]
    fn scores_sort_and_auto_reject_roundtrip() {
        let root = std::env::temp_dir().join(format!("rune-gui-assist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut paths = Vec::new();
        for (name, textured) in [("flat.png", false), ("sharp.png", true)] {
            let p = root.join(name);
            image::RgbImage::from_fn(160, 120, |x, y| {
                let v = if textured && (x / 2 + y / 2) % 2 == 0 {
                    150
                } else {
                    110
                };
                image::Rgb([v, v, v])
            })
            .save(&p)
            .unwrap();
            paths.push(p);
        }
        let mut s = AppState {
            demo_mode: false,
            ..AppState::default()
        };
        s.catalog.entries = paths
            .iter()
            .map(|p| SessionEntry::new(p.clone(), Default::default()))
            .collect();
        s.assist.enabled = true;
        s.recompute_assist_scores(None);
        assert!(!s.assist.computing);
        assert_eq!(s.assist.scores.len(), 2);
        assert_eq!(sort_visible(&s, vec![0, 1]), vec![0, 1]);
        s.assist.sort_by_sharpness = true;
        assert_eq!(sort_visible(&s, vec![0, 1]), vec![1, 0]);

        assert_eq!(s.auto_reject_blurry(), 1);
        assert_eq!(s.catalog.entries[0].meta.flag, CullFlag::Reject);
        assert_eq!(s.catalog.entries[1].meta.flag, CullFlag::None);
        let on_disk = darkrune_core::PhotoMeta::load_sidecar(&paths[0])
            .unwrap()
            .unwrap();
        assert_eq!(on_disk.flag, CullFlag::Reject);
        assert_eq!(s.undo_auto_reject(), 1);
        assert_eq!(s.catalog.entries[0].meta.flag, CullFlag::None);
        // Stale generations are ignored.
        s.apply_assist_scores(s.assist.generation.wrapping_sub(1), Vec::new());
        assert_eq!(s.assist.scores.len(), 2);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn remove_dust_adds_undoable_stamps_and_copies_to_visible() {
        let root = std::env::temp_dir().join(format!("rune-gui-dust-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let dusty = root.join("dusty.png");
        image::RgbImage::from_fn(800, 500, |x, y| {
            let d2 = (x as f32 - 300.0).powi(2) + (y as f32 - 200.0).powi(2);
            let v = (0.3 + 0.2 * x as f32 / 800.0)
                * (1.0 - 0.07 * (-d2 / (2.0 * 3.6f32.powi(2))).exp());
            let g = (v.powf(1.0 / 2.2) * 255.0).round() as u8;
            image::Rgb([g, g, g])
        })
        .save(&dusty)
        .unwrap();
        let mut s = AppState {
            image: std::sync::Arc::new(darkrune_decode::load_file_proxy(&dusty, None).unwrap()),
            ..AppState::default()
        };
        s.recipe.heal_spots.clear();
        assert_eq!(s.remove_dust(), 1);
        assert_eq!(s.recipe.heal_spots.len(), 1);
        assert!(s.recipe.heal_spots[0].id.starts_with("dust-"));
        // Re-running replaces (never duplicates) dust stamps.
        assert_eq!(s.remove_dust(), 1);
        assert_eq!(s.recipe.heal_spots.len(), 1);
        s.undo();
        s.undo();
        assert!(s.recipe.heal_spots.is_empty());

        // Copy Dust → other visible on-disk photos.
        let paths: Vec<PathBuf> = ["a.png", "b.png"].iter().map(|n| root.join(n)).collect();
        for p in &paths {
            image::RgbImage::new(16, 16).save(p).unwrap();
        }
        s.demo_mode = false;
        s.catalog.entries = paths
            .iter()
            .map(|p| darkrune_core::SessionEntry::new(p.clone(), Default::default()))
            .collect();
        s.catalog.active_index = Some(0);
        s.remove_dust();
        assert_eq!(s.dust_copy_targets(), vec![1]);
        assert_eq!(s.copy_dust_to_visible(), 1);
        let b = darkrune_core::PhotoMeta::load_sidecar(&paths[1])
            .unwrap()
            .unwrap();
        assert_eq!(b.recipe.heal_spots, s.recipe.heal_spots);
        assert_eq!(b.history.len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }
}
