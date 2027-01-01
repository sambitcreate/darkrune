//! Runtime lifecycle helpers on `AppState`:
//! - Zero-rebuild 120 Hz split-pane resize (`Live<f32>` + `rune_kit::headless::split_drag`)
//! - Bounded active-session memory trim (`App::on_active_trim`)
//! - Quiet atomic dirty-sidecar flush (`on_visibility(false)`, `on_power`, pre-quit / `fast_exit`)

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use darkrune_core::{InspectorSide, PhotoMeta};
use darkrune_decode::LinearImage;
use rune::{Drag, Phase, Tx};
use rune_kit::headless::split_drag::{
    self, DragDirection, SplitDragConfig, SplitDragEffect, SplitDragEvent,
};

use crate::state::{
    AppState, MAX_PREFETCH_CACHE_BYTES, MAX_PREFETCH_CACHE_ENTRIES, RailResizeState,
};
use crate::tokens::size;

fn split_drag_config(direction: DragDirection) -> SplitDragConfig {
    SplitDragConfig::points()
        .direction(direction)
        .epsilon(0.0)
        .ignore_multi_click(true)
}

impl AppState {
    /// Drives the inspector resize divider via `split_drag` + `Live<f32>` with zero view rebuilds
    /// during `Phase::Move` (`tx.live_only()`), ignoring multi-click presses (`clicks > 1`),
    /// restoring cleanly on `Cancel`, and committing once on `Phase::Up`.
    pub(crate) fn step_inspector_split_drag(&mut self, d: &Drag, tx: &mut Tx) {
        let dir = match self.workspace.config.inspector_side {
            InspectorSide::Left => DragDirection::Forward,
            InspectorSide::Right => DragDirection::Reversed,
        };
        let cfg = split_drag_config(dir);
        let mut st = self.inspector_split_drag.get();
        let event = match d.phase {
            Phase::Down => SplitDragEvent::press_clicks(
                0.0,
                self.inspector_w
                    .clamp(size::INSPECTOR_MIN_W, size::INSPECTOR_MAX_W),
                size::INSPECTOR_MIN_W,
                size::INSPECTOR_MAX_W,
                d.clicks,
            ),
            Phase::Move => SplitDragEvent::Moved { position: d.dx },
            Phase::Up => {
                if d.cancelled() {
                    SplitDragEvent::Cancel
                } else {
                    SplitDragEvent::Release
                }
            }
        };
        let effects = split_drag::step(&mut st, event, &cfg);
        self.inspector_split_drag.set(st);

        match d.phase {
            Phase::Down => {
                if st.is_active() {
                    let clamped = self
                        .inspector_w
                        .clamp(size::INSPECTOR_MIN_W, size::INSPECTOR_MAX_W);
                    self.inspector_live_w.set(clamped);
                    self.rail_resize = RailResizeState::Inspector {
                        start_w: self.inspector_w,
                    };
                } else {
                    tx.live_only();
                }
            }
            Phase::Move => {
                if let Some(v) = effects.live() {
                    self.inspector_live_w.set(v);
                }
                tx.live_only();
            }
            Phase::Up => {
                if let Some(eff) = effects.effect {
                    match eff {
                        SplitDragEffect::Cancel { restore: v, .. } => {
                            let clamped = v.clamp(size::INSPECTOR_MIN_W, size::INSPECTOR_MAX_W);
                            self.inspector_w = clamped;
                            self.inspector_live_w.set(clamped);
                            self.bump_inspector_rev();
                        }
                        SplitDragEffect::Commit { value: v, .. }
                        | SplitDragEffect::UpdateLive(v)
                        | SplitDragEffect::Reset { value: v } => {
                            let clamped = v.clamp(size::INSPECTOR_MIN_W, size::INSPECTOR_MAX_W);
                            if (clamped - self.inspector_w).abs() > 0.25 {
                                self.inspector_w = clamped;
                                self.bump_inspector_rev();
                            }
                            self.inspector_live_w.set(clamped);
                        }
                    }
                }
                self.rail_resize = RailResizeState::Idle;
            }
        }
    }

    /// Drives the filmstrip resize divider via `split_drag` + `Live<f32>` with zero view rebuilds
    /// during `Phase::Move` (`tx.live_only()`).
    pub(crate) fn step_filmstrip_split_drag(&mut self, d: &Drag, tx: &mut Tx) {
        let cfg = split_drag_config(DragDirection::Reversed);
        let mut st = self.filmstrip_split_drag.get();
        let event = match d.phase {
            Phase::Down => SplitDragEvent::press_clicks(
                0.0,
                self.filmstrip_h
                    .clamp(size::FILMSTRIP_MIN_H, size::FILMSTRIP_MAX_H),
                size::FILMSTRIP_MIN_H,
                size::FILMSTRIP_MAX_H,
                d.clicks,
            ),
            Phase::Move => SplitDragEvent::Moved { position: d.dy },
            Phase::Up => {
                if d.cancelled() {
                    SplitDragEvent::Cancel
                } else {
                    SplitDragEvent::Release
                }
            }
        };
        let effects = split_drag::step(&mut st, event, &cfg);
        self.filmstrip_split_drag.set(st);

        match d.phase {
            Phase::Down => {
                if st.is_active() {
                    let clamped = self
                        .filmstrip_h
                        .clamp(size::FILMSTRIP_MIN_H, size::FILMSTRIP_MAX_H);
                    self.filmstrip_live_h.set(clamped);
                    self.rail_resize = RailResizeState::Filmstrip {
                        start_h: self.filmstrip_h,
                    };
                } else {
                    tx.live_only();
                }
            }
            Phase::Move => {
                if let Some(v) = effects.live() {
                    self.filmstrip_live_h.set(v);
                }
                tx.live_only();
            }
            Phase::Up => {
                if let Some(eff) = effects.effect {
                    match eff {
                        SplitDragEffect::Cancel { restore: v, .. } => {
                            let clamped = v.clamp(size::FILMSTRIP_MIN_H, size::FILMSTRIP_MAX_H);
                            self.filmstrip_h = clamped;
                            self.filmstrip_live_h.set(clamped);
                            self.bump_filmstrip_rev();
                        }
                        SplitDragEffect::Commit { value: v, .. }
                        | SplitDragEffect::UpdateLive(v)
                        | SplitDragEffect::Reset { value: v } => {
                            let clamped = v.clamp(size::FILMSTRIP_MIN_H, size::FILMSTRIP_MAX_H);
                            if (clamped - self.filmstrip_h).abs() > 0.25 {
                                self.filmstrip_h = clamped;
                                self.bump_filmstrip_rev();
                            }
                            self.filmstrip_live_h.set(clamped);
                        }
                    }
                }
                self.rail_resize = RailResizeState::Idle;
            }
        }
    }

    /// Bounded active-session cache trim invoked by Rune's `App::on_active_trim` during sustained
    /// interactive sessions (keeps active +/- 1 prefetched neighbors and offloads evicted buffers).
    pub(crate) fn on_active_trim(&mut self) -> bool {
        let mut keep: HashSet<PathBuf> = HashSet::new();
        if let Some(active) = self.catalog.active_index {
            for offset in [-1isize, 1isize] {
                if let Some(n) = active.checked_add_signed(offset)
                    && let Some(entry) = self.catalog.entries.get(n)
                {
                    keep.insert(entry.path.clone());
                }
            }
        }
        keep = keep.into_iter().take(MAX_PREFETCH_CACHE_ENTRIES).collect();

        let mut evicted: Vec<Arc<LinearImage>> = Vec::new();
        if let Ok(mut cache) = self.prefetch_cache.lock() {
            let stale: Vec<PathBuf> = cache
                .keys()
                .filter(|path| !keep.contains(*path))
                .cloned()
                .collect();
            for path in stale {
                if let Some(removed) = cache.remove(&path) {
                    evicted.push(removed);
                }
            }
            let mut total_bytes: usize = cache
                .values()
                .map(|img| img.rgba16f.len() * std::mem::size_of::<half::f16>())
                .sum();
            while total_bytes > MAX_PREFETCH_CACHE_BYTES && !cache.is_empty() {
                if let Some(victim) = cache.keys().next().cloned() {
                    if let Some(removed) = cache.remove(&victim) {
                        total_bytes = total_bytes.saturating_sub(
                            removed.rgba16f.len() * std::mem::size_of::<half::f16>(),
                        );
                        evicted.push(removed);
                    }
                } else {
                    break;
                }
            }
            if let Ok(mut modes) = self.prefetch_modes.lock() {
                modes.retain(|path, _| cache.contains_key(path));
            }
        }
        let reclaimed = !evicted.is_empty();
        if reclaimed {
            crate::drop_off_ui::drop_off_ui(evicted);
        }
        reclaimed
    }

    /// Atomically flushes the active photo's dirty develop recipe to its `.darkrune-edit.json`
    /// sidecar without emitting status/toast noise. Safe to call from `on_visibility(false)`,
    /// `on_power`, and right before quit/`fast_exit`.
    pub(crate) fn flush_dirty_sidecar_quiet(&mut self) -> bool {
        if self.demo_mode || self.ephemeral_scene || !self.is_dirty() {
            return false;
        }
        let Some(path) = self.image.source_path.as_deref() else {
            return false;
        };
        if self
            .catalog
            .active_entry()
            .is_some_and(|e| e.sidecar_corrupt)
        {
            return false;
        }
        let mut meta = self
            .catalog
            .active_meta()
            .cloned()
            .map(|mut m| {
                m.recipe = self.recipe.clone();
                m
            })
            .unwrap_or_else(|| PhotoMeta {
                recipe: self.recipe.clone(),
                ..PhotoMeta::default()
            });
        let diffs = darkrune_core::recipe_field_diffs(&self.saved_recipe, &self.recipe);
        if !diffs.is_empty() {
            meta.push_history(
                darkrune_core::EditActor::Human,
                format!("Auto-save ({} field(s))", diffs.len()),
                diffs,
                Some(self.saved_recipe.clone()),
            );
        }
        if meta.save_sidecar_in_place(path).is_ok() {
            if let Some(active) = self.catalog.active_meta_mut() {
                *active = meta;
            }
            self.saved_recipe = self.recipe.clone();
            true
        } else {
            false
        }
    }

    /// Quietly flushes a dirty sidecar and synchronizes UI revisions, toolbar `"Edited"` badge,
    /// macOS document-edited dot, and native menus when a save occurs.
    pub(crate) fn flush_dirty_sidecar_quiet_tx(&mut self, tx: &mut Tx) -> bool {
        if self.flush_dirty_sidecar_quiet() {
            self.bump_all_ui_revs();
            self.sync_window_state(tx);
            true
        } else {
            false
        }
    }

    /// Applies CLI launch arguments (from startup `extra_args` or `App::on_open_args` forwarded
    /// by `single_instance_with`) by resolving relative paths against `cwd`, opening the photo
    /// or folder, and honoring `--slideshow`.
    pub(crate) fn apply_launch_args_tx(
        &mut self,
        args: &[String],
        cwd: Option<&std::path::Path>,
        tx: &mut Tx,
    ) -> bool {
        let (target_path, slideshow_interval) = parse_launch_target_and_slideshow(args, cwd);
        let mut changed = false;
        if let Some(path) = target_path {
            if path.is_dir() {
                self.open_folder_tx(path, tx);
            } else {
                self.open_image_path_tx(path, tx);
            }
            changed = true;
        }
        if let Some(interval) = slideshow_interval {
            self.start_slideshow_tx(interval, tx);
            changed = true;
        }
        changed
    }
}

/// Parses a target photo/folder path (resolving relative paths against `cwd`) and optional
/// `--slideshow` interval from CLI arguments shared by startup and `App::on_open_args`.
pub(crate) fn parse_launch_target_and_slideshow(
    args: &[String],
    cwd: Option<&std::path::Path>,
) -> (Option<PathBuf>, Option<f32>) {
    let slideshow_interval = crate::slideshow::parse_launch_args(args);
    let mut skip_next = false;
    let mut target_path = None;
    for arg in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if matches!(arg.as_str(), "--scene" | "--snap") {
            skip_next = true;
            continue;
        }
        if arg.starts_with('-') {
            continue;
        }
        let raw = PathBuf::from(arg);
        let candidate = if raw.is_absolute() {
            raw
        } else if let Some(base) = cwd {
            base.join(raw)
        } else {
            raw
        };
        if candidate.exists() {
            target_path = Some(candidate);
            break;
        }
    }
    (target_path, slideshow_interval)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Env;

    #[test]
    fn split_drag_ignores_multiclick_updates_live_only_and_cancels_cleanly() {
        let mut rt = rune::Runtime::new(
            AppState::default(),
            crate::view,
            size::WINDOW_DEFAULT,
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        let initial_w = rt.state.inspector_w;
        assert_eq!(rt.state.inspector_live_w.get(), initial_w);

        // Double-click press (clicks = 2) must be ignored by split_drag.
        let mut st = rt.state.inspector_split_drag.get();
        let cfg = split_drag_config(DragDirection::Forward);
        let _ = split_drag::step(
            &mut st,
            SplitDragEvent::press_clicks(
                0.0,
                initial_w,
                size::INSPECTOR_MIN_W,
                size::INSPECTOR_MAX_W,
                2,
            ),
            &cfg,
        );
        assert!(st.is_idle(), "clicks > 1 must be ignored");

        // Single-click press + move updates live value; cancel restores initial_w.
        let _ = split_drag::step(
            &mut st,
            SplitDragEvent::press_clicks(
                0.0,
                initial_w,
                size::INSPECTOR_MIN_W,
                size::INSPECTOR_MAX_W,
                1,
            ),
            &cfg,
        );
        assert!(st.is_active());
        let move_effs = split_drag::step(&mut st, SplitDragEvent::Moved { position: 60.0 }, &cfg);
        assert!(
            move_effs
                .live()
                .is_some_and(|v| (v - (initial_w + 60.0)).abs() < 0.01)
        );
        let cancel_effs = split_drag::step(&mut st, SplitDragEvent::Cancel, &cfg);
        assert!(matches!(
            cancel_effs.effect,
            Some(SplitDragEffect::Cancel { restore, .. }) if (restore - initial_w).abs() < 0.01
        ));
        assert!(st.is_idle());
    }

    #[test]
    fn parse_launch_args_resolves_relative_paths_and_slideshow_interval() {
        let dir =
            std::env::temp_dir().join(format!("darkrune_launch_args_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let photo = dir.join("sample.jpg");
        std::fs::write(&photo, b"stub").expect("write stub photo");

        let args = vec![
            "--slideshow".to_owned(),
            "--slideshow-interval=4".to_owned(),
            "sample.jpg".to_owned(),
        ];
        let (path, interval) = parse_launch_target_and_slideshow(&args, Some(&dir));
        assert_eq!(path.as_deref(), Some(photo.as_path()));
        assert_eq!(interval, Some(4.0));

        // Missing file returns None path while preserving slideshow flag + interval.
        let args_only = vec![
            "--slideshow".to_owned(),
            "--slideshow-interval=2.5".to_owned(),
            "nonexistent.arw".to_owned(),
        ];
        let (path2, interval2) = parse_launch_target_and_slideshow(&args_only, Some(&dir));
        assert!(path2.is_none());
        assert_eq!(interval2, Some(2.5));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
