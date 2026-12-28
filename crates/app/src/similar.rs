//! Browser "Group Similar" (Capture One culling): near-duplicate stacks computed by the shared
//! `darkrune_decode::similarity_scan` (dHash + capture-time proximity), shown as stack badges
//! on grid / filmstrip cards. Collapsed stacks show only their first frame; clicking the badge
//! expands or collapses the stack.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

use darkrune_core::similarity::SimilarityOptions;
use darkrune_decode::similarity_scan::{fingerprint_photos, group_fingerprints};
use rune::{El, Tx, row, text};
use rune_kit::Kit;

use crate::state::AppState;
use crate::tokens::{self, border, color, space, ty};
use crate::ui::StudioSwitch;

/// GUI state for Group Similar (one field on `AppState`).
#[derive(Default)]
pub struct SimilarUi {
    pub enabled: bool,
    pub computing: bool,
    /// Stacks of catalog paths (≥ 2 members; first = representative).
    pub stacks: Vec<Vec<PathBuf>>,
    /// O(1) lookup index: `path -> (stack index, position within stack, stack length)`.
    index_by_path: HashMap<PathBuf, (usize, usize, usize)>,
    /// Indices into `stacks` that are expanded (ordered for zero-alloc region hashing).
    pub expanded: BTreeSet<usize>,
    /// Bumped on every (re)compute so stale background results are dropped.
    pub generation: u64,
}

impl SimilarUi {
    /// `(stack index, position within stack, stack length)` for `path` in O(1).
    pub fn stack_of(&self, path: &std::path::Path) -> Option<(usize, usize, usize)> {
        if let Some(&hit) = self.index_by_path.get(path) {
            return Some(hit);
        }
        if self.index_by_path.is_empty() && !self.stacks.is_empty() {
            return self.stacks.iter().enumerate().find_map(|(si, st)| {
                st.iter()
                    .position(|p| p == path)
                    .map(|pos| (si, pos, st.len()))
            });
        }
        None
    }

    pub fn rebuild_index(&mut self) {
        self.index_by_path.clear();
        for (si, st) in self.stacks.iter().enumerate() {
            let len = st.len();
            for (pos, p) in st.iter().enumerate() {
                self.index_by_path.insert(p.clone(), (si, pos, len));
            }
        }
    }
}

/// Hides non-representative members of collapsed stacks (no-op when Group Similar is off).
pub fn collapse_visible(s: &AppState, visible: Vec<usize>) -> Vec<usize> {
    if !s.similar.enabled || s.similar.stacks.is_empty() {
        return visible;
    }
    visible
        .into_iter()
        .filter(|&idx| {
            let Some(entry) = s.catalog.entries.get(idx) else {
                return false;
            };
            match s.similar.stack_of(&entry.path) {
                Some((si, pos, _)) => pos == 0 || s.similar.expanded.contains(&si),
                None => true,
            }
        })
        .collect()
}

/// Header toggle for the grid browser.
pub fn group_similar_toggle(s: &AppState, k: &Kit) -> El {
    let label = if s.similar.computing {
        "Grouping…".to_owned()
    } else if s.similar.enabled {
        format!("Group Similar · {}", s.similar.stacks.len())
    } else {
        "Group Similar".to_owned()
    };
    let theme = tokens::active_theme();
    row()
        .key("grid-group-similar")
        .items_center()
        .gap(space::SM)
        .child(text(label).font(ty::caption(k)).color(theme.ink_muted))
        .child(
            StudioSwitch::new(
                "sw-group-similar",
                "Group similar frames into stacks",
                s.similar.enabled,
            )
            .on_toggle(|s: &mut AppState, tx| s.toggle_group_similar_tx(tx))
            .build(theme),
        )
}

/// Stack badge (`▣ n` / `n/len`) pinned bottom-right on a card; click toggles expansion.
pub fn stack_badge(s: &AppState, k: &Kit, idx: usize) -> Option<El> {
    if !s.similar.enabled {
        return None;
    }
    let entry = s.catalog.entries.get(idx)?;
    let (si, pos, len) = s.similar.stack_of(&entry.path)?;
    let expanded = s.similar.expanded.contains(&si);
    let label = if expanded {
        format!("{}/{len}", pos + 1)
    } else {
        format!("▣ {len}")
    };
    let theme = tokens::active_theme();
    Some(
        row()
            .key(format!("stack-badge-{idx}"))
            .role("button")
            .label(if expanded {
                format!("Collapse stack of {len} similar frames")
            } else {
                format!("Expand stack of {len} similar frames")
            })
            .focusable(true)
            .pin(None, None, Some(space::SM), Some(space::SM))
            .px(space::TIGHT)
            .py(space::MICRO)
            .radius(theme.thumb_radius)
            .continuous_corners()
            .fill(color::hud_surface_strong(k))
            .border(
                border::HAIRLINE,
                if expanded {
                    theme.accent
                } else {
                    theme.border_strong
                },
            )
            .child(text(label).font(ty::badge_label(k)).color(theme.ink))
            .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                if !s.similar.expanded.remove(&si) {
                    s.similar.expanded.insert(si);
                }
                s.sync_window_state(tx);
            }),
    )
}

fn compute_stacks(paths: &[PathBuf]) -> Vec<Vec<PathBuf>> {
    let fps = fingerprint_photos(paths);
    group_fingerprints(&fps, &SimilarityOptions::default())
        .into_iter()
        .map(|st| st.members)
        .collect()
}

impl AppState {
    /// Applies computed stacks (dropping results from a superseded generation).
    pub fn apply_similar_stacks(&mut self, generation: u64, stacks: Vec<Vec<PathBuf>>) {
        if generation != self.similar.generation || !self.similar.enabled {
            return;
        }
        self.similar.computing = false;
        self.similar.expanded.clear();
        let grouped: usize = stacks.iter().map(Vec::len).sum();
        self.status_message = Some(format!(
            "Group Similar: {} stack(s) covering {grouped} photo(s)",
            stacks.len()
        ));
        self.similar.stacks = stacks;
        self.similar.rebuild_index();
    }

    /// Recomputes stacks for every on-disk photo in the session (background when possible).
    pub fn recompute_similar_stacks(&mut self, tx: Option<&mut Tx>) {
        self.similar.generation = self.similar.generation.wrapping_add(1);
        let generation = self.similar.generation;
        let paths: Vec<PathBuf> = self
            .catalog
            .entries
            .iter()
            .map(|e| e.path.clone())
            .filter(|p| p.is_file())
            .collect();
        self.similar.computing = true;
        match (self.app_handle.clone(), tx) {
            (Some(handle), Some(tx)) => {
                self.sync_window_state(tx);
                std::thread::spawn(move || {
                    let stacks = compute_stacks(&paths);
                    handle.update_if(move |s, tx| {
                        s.apply_similar_stacks(generation, stacks);
                        s.sync_window_state(tx);
                        true
                    });
                });
            }
            (_, tx) => {
                let stacks = compute_stacks(&paths);
                self.apply_similar_stacks(generation, stacks);
                if let Some(tx) = tx {
                    self.sync_window_state(tx);
                }
            }
        }
    }

    pub fn toggle_group_similar_tx(&mut self, tx: &mut Tx) {
        self.similar.enabled = !self.similar.enabled;
        if self.similar.enabled {
            self.recompute_similar_stacks(Some(tx));
        } else {
            self.similar.computing = false;
            self.similar.stacks.clear();
            self.similar.index_by_path.clear();
            self.similar.expanded.clear();
            self.sync_window_state(tx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use darkrune_core::SessionEntry;

    #[test]
    fn stacks_collapse_and_expand_in_visible_list() {
        let root = std::env::temp_dir().join(format!("rune-gui-similar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut paths = Vec::new();
        for (name, kind) in [("a.png", 0u8), ("b.png", 1), ("c.png", 0), ("d.png", 2)] {
            let p = root.join(name);
            image::RgbImage::from_fn(64, 48, |x, y| {
                let v = match kind {
                    0 => (x * 4) as u8,
                    1 => 255 - (x * 4) as u8,
                    _ => {
                        if (x / 8 + y / 8).is_multiple_of(2) {
                            10
                        } else {
                            240
                        }
                    }
                };
                image::Rgb([v, v, v])
            })
            .save(&p)
            .unwrap();
            paths.push(p);
        }
        let mut s = AppState::default();
        s.catalog.entries = paths
            .iter()
            .map(|p| SessionEntry::new(p.clone(), Default::default()))
            .collect();
        s.similar.enabled = true;
        s.recompute_similar_stacks(None);
        assert!(!s.similar.computing);
        assert_eq!(
            s.similar.stacks,
            vec![vec![paths[0].clone(), paths[2].clone()]]
        );
        assert_eq!(collapse_visible(&s, vec![0, 1, 2, 3]), vec![0, 1, 3]);
        s.similar.expanded.insert(0);
        assert_eq!(collapse_visible(&s, vec![0, 1, 2, 3]), vec![0, 1, 2, 3]);
        // Stale generation results are ignored.
        s.apply_similar_stacks(s.similar.generation.wrapping_sub(1), Vec::new());
        assert_eq!(s.similar.stacks.len(), 1);
        s.similar.enabled = false;
        assert_eq!(collapse_visible(&s, vec![0, 1, 2, 3]), vec![0, 1, 2, 3]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
