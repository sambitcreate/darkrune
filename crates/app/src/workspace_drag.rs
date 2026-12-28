//! iOS-style jiggle kinematics and live-swap unequal-extent drag-to-reorder engine
//! for customizable inspector cards and toolbar items.

use std::f64::consts::TAU;

use darkrune_core::{ToolbarItemId, WorkspaceLayoutConfig};
use rune::{Haptic, Tx};

use super::{ActiveInspectorPanel, reorder_vec};
use crate::state::AppState;

const DRAG_DEADZONE_PT: f32 = 4.0;

/// Target currently being dragged in Edit Mode.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum WorkspaceDragTarget {
    InspectorCard {
        panel: ActiveInspectorPanel,
        index: usize,
        id: String,
    },
    ToolbarItem {
        cluster_right: bool,
        index: usize,
        id: String,
    },
}

impl WorkspaceDragTarget {
    pub fn id(&self) -> &str {
        match self {
            Self::InspectorCard { id, .. } | Self::ToolbarItem { id, .. } => id.as_str(),
        }
    }

    pub fn is_toolbar(&self) -> bool {
        matches!(self, Self::ToolbarItem { .. })
    }
}

/// Active live-swap drag state for cards or toolbar items during Edit Mode.
/// Tracks live post-swap item extents so unequal-height cards and unequal-width
/// toolbar pills swap without visual teleportation.
#[derive(Clone, Debug)]
pub struct WorkspaceDragState {
    pub target: WorkspaceDragTarget,
    pub(crate) initial_config_snapshot: WorkspaceLayoutConfig,
    pub current_index: usize,
    pub active: bool,
    pub anchor_axis: f32,
    pub visual_delta: f32,
    pub list_origin: f32,
    pub slot_gap: f32,
    pub slot_extents: Vec<f32>,
}

impl WorkspaceDragState {
    pub fn slot_span(&self, idx: usize) -> (f32, f32) {
        let mut cursor = self.list_origin;
        for (i, &ext) in self.slot_extents.iter().enumerate() {
            let end = cursor + ext;
            if i == idx {
                return (cursor, end);
            }
            cursor = end + self.slot_gap;
        }
        (self.anchor_axis, self.anchor_axis)
    }
}

/// Instantaneous iOS-style jiggle transform offset for a single tile or card.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct JigglePose {
    pub angle_rad: f32,
    pub dx: f32,
    pub dy: f32,
}

/// Stable 64-bit FNV-1a seed from an element key for staggered jiggle phase/frequency.
pub fn jiggle_seed(key: &str) -> u64 {
    key.as_bytes()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, &b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        })
}

/// Computes staggered iOS-style jiggle pose around ~3.55 Hz with golden-ratio phase spread
/// and ±5% per-item frequency detune. Returns zero pose when `t <= 0.0`.
fn jiggle_pose(t: f64, item_seed: u64, max_deg: f32, sway_x: f32, sway_y: f32) -> JigglePose {
    if t <= 0.0 || !t.is_finite() {
        return JigglePose::default();
    }
    let phase = ((item_seed & 0xFFFF) as f64) * 2.399_963_229_728_653;
    let mixed = item_seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 53;
    let detune = 1.0 + ((mixed as f64 / 2047.0) - 0.5) * 0.10;
    let omega = TAU * 3.55 * detune;
    let wave = (t * omega + phase).sin() as f32;
    let sway = (t * omega * 0.5 + phase * 1.37).cos() as f32;
    JigglePose {
        angle_rad: wave * max_deg.to_radians(),
        dx: wave * sway_x,
        dy: sway * sway_y,
    }
}

/// Seconds a jiggle holds full strength after the last [`Jiggle::kick`].
const JIGGLE_HOLD_SECS: f64 = 2.0;
/// Seconds to fade in from rest, and back to rest once the hold is over.
const JIGGLE_ATTACK_SECS: f32 = 0.18;
const JIGGLE_RELEASE_SECS: f32 = 0.7;
/// Frame spacing while jiggling (60 Hz; one cycle lasts about 280 ms).
const JIGGLE_FRAME: std::time::Duration = std::time::Duration::from_millis(16);

/// Edit Mode's jiggle: a burst that says "these can be moved", then settles so a window left in
/// Edit Mode draws nothing. Entering Edit Mode, editing the layout, changing panels, closing a
/// picker and focusing the window each start it again.
#[derive(Clone, Copy, Debug, Default)]
pub struct Jiggle {
    kicked: bool,
    hold_until: f64,
    last: Option<f64>,
    gain: f32,
    /// Bumped with every pose change; part of the inspector and toolbar region keys.
    pub tick: u64,
    /// The system's Reduce Motion setting, refreshed by the compositor.
    pub reduced_motion: bool,
}

impl Jiggle {
    /// Starts (or extends) the burst at the next [`Self::step`].
    pub fn kick(&mut self) {
        self.kicked = true;
    }

    /// Back to rest at once, forgetting any pending kick.
    pub fn stop(&mut self) {
        self.kicked = false;
        self.hold_until = 0.0;
        self.last = None;
        self.gain = 0.0;
    }

    /// Advances to clock `t`. Returns whether the pose changed, and when to step again
    /// (`None` once settled, so nothing wakes the window).
    pub fn step(&mut self, t: f64, allowed: bool) -> (bool, Option<std::time::Duration>) {
        if !allowed || self.reduced_motion || !t.is_finite() {
            let moved = self.gain > 0.0;
            self.stop();
            self.tick = self.tick.wrapping_add(u64::from(moved));
            return (moved, None);
        }
        if std::mem::take(&mut self.kicked) {
            self.hold_until = t + JIGGLE_HOLD_SECS;
        }
        let holding = t < self.hold_until;
        if !holding && self.gain <= 0.0 {
            self.last = None;
            return (false, None);
        }
        let dt = self.last.map_or(0.016, |l| (t - l).clamp(0.001, 0.1)) as f32;
        self.last = Some(t);
        self.gain = if holding {
            (self.gain + dt / JIGGLE_ATTACK_SECS).min(1.0)
        } else {
            (self.gain - dt / JIGGLE_RELEASE_SECS).max(0.0)
        };
        self.tick = self.tick.wrapping_add(1);
        (true, (self.gain > 0.0).then_some(JIGGLE_FRAME))
    }

    /// This frame's pose for one item (see [`jiggle_pose`]); zero at rest.
    pub fn pose(&self, item_seed: u64, max_deg: f32, sway_x: f32, sway_y: f32) -> JigglePose {
        match self.last {
            Some(t) if self.gain > 0.0 => {
                let g = self.gain * self.gain * (3.0 - 2.0 * self.gain);
                jiggle_pose(t, item_seed, max_deg * g, sway_x * g, sway_y * g)
            }
            _ => JigglePose::default(),
        }
    }
}

impl AppState {
    pub(super) fn toolbar_cluster_mut(&mut self, right_cluster: bool) -> &mut Vec<ToolbarItemId> {
        if right_cluster {
            &mut self.workspace.config.toolbar_right
        } else {
            &mut self.workspace.config.toolbar_center
        }
    }

    #[cfg(test)]
    pub fn move_toolbar_item_tx(
        &mut self,
        right_cluster: bool,
        from: usize,
        to: usize,
        tx: &mut Tx,
    ) {
        if reorder_vec(self.toolbar_cluster_mut(right_cluster), from, to) {
            self.commit_ws(true, true, tx);
        }
    }

    pub fn remove_toolbar_item_tx(&mut self, right_cluster: bool, idx: usize, tx: &mut Tx) {
        let cluster = self.toolbar_cluster_mut(right_cluster);
        if idx < cluster.len() {
            cluster.remove(idx);
            self.workspace.drag = None;
            self.commit_ws(true, true, tx);
        }
    }

    pub fn add_toolbar_item_tx(
        &mut self,
        right_cluster: bool,
        mut item: ToolbarItemId,
        tx: &mut Tx,
    ) {
        if let ToolbarItemId::CustomAction { ref mut button } = item {
            let existing_ids: Vec<String> = self
                .workspace
                .config
                .toolbar_center
                .iter()
                .chain(&self.workspace.config.toolbar_right)
                .filter_map(|it| match it {
                    ToolbarItemId::CustomAction { button: b } => Some(b.id.clone()),
                    _ => None,
                })
                .collect();
            let trimmed = button.id.trim().to_owned();
            if trimmed.is_empty() || existing_ids.iter().any(|e| e == &trimmed) {
                button.id = self
                    .workspace
                    .next_unique_id_avoiding("tb-act", |id| existing_ids.iter().any(|e| e == id));
            } else {
                button.id = trimmed;
            }
        } else {
            let key = item.item_key();
            if self
                .workspace
                .config
                .toolbar_center
                .iter()
                .chain(&self.workspace.config.toolbar_right)
                .any(|e| e.item_key() == key)
            {
                return;
            }
        }
        self.toolbar_cluster_mut(right_cluster).push(item);
        self.commit_ws(true, true, tx);
    }

    pub fn reset_toolbar_tx(&mut self, tx: &mut Tx) {
        self.workspace.config.toolbar_center = ToolbarItemId::default_center();
        self.workspace.config.toolbar_right = ToolbarItemId::default_right();
        self.workspace.drag = None;
        self.commit_ws(true, true, tx);
    }

    pub fn start_workspace_drag(&mut self, target: WorkspaceDragTarget) {
        let (order, start_index, vertical) = match &target {
            WorkspaceDragTarget::InspectorCard { panel, index, .. } => {
                (self.workspace.panel_item_keys(panel), *index, true)
            }
            WorkspaceDragTarget::ToolbarItem {
                cluster_right,
                index,
                ..
            } => (
                self.workspace.toolbar_cluster_keys(*cluster_right),
                *index,
                false,
            ),
        };
        if start_index >= order.len() {
            return;
        }
        let rects = self.workspace.item_rects.borrow();
        let raw_spans: Vec<Option<(f32, f32)>> = order
            .iter()
            .map(|k| {
                rects.get(k).and_then(|r| {
                    let (a, ext) = if vertical { (r[1], r[3]) } else { (r[0], r[2]) };
                    (ext > 1.0).then_some((a, a + ext))
                })
            })
            .collect();
        drop(rects);

        let (sum_ext, valid_cnt) = raw_spans
            .iter()
            .flatten()
            .fold((0.0_f32, 0_usize), |(s, c), &(a, b)| (s + (b - a), c + 1));
        let avg_ext = if valid_cnt > 0 {
            sum_ext / valid_cnt as f32
        } else if vertical {
            96.0
        } else {
            72.0
        };
        let slot_extents: Vec<f32> = raw_spans
            .iter()
            .map(|sp| sp.map_or(avg_ext, |(a, b)| (b - a).max(8.0)))
            .collect();

        let slot_gap = raw_spans
            .windows(2)
            .find_map(|w| match (w[0], w[1]) {
                (Some((_, e0)), Some((s1, _))) if s1 >= e0 => Some((s1 - e0).clamp(0.0, 32.0)),
                _ => None,
            })
            .unwrap_or(if vertical { 12.0 } else { 6.0 });

        let list_origin = raw_spans
            .iter()
            .enumerate()
            .find_map(|(idx, sp)| {
                let (start, _) = (*sp)?;
                let preceding: f32 = slot_extents[..idx].iter().map(|&e| e + slot_gap).sum();
                Some(start - preceding)
            })
            .unwrap_or(0.0);

        let mut drag = WorkspaceDragState {
            target,
            initial_config_snapshot: self.workspace.config.clone(),
            current_index: start_index,
            active: false,
            anchor_axis: 0.0,
            visual_delta: 0.0,
            list_origin,
            slot_gap,
            slot_extents,
        };
        let (a, b) = drag.slot_span(start_index);
        drag.anchor_axis = 0.5 * (a + b);
        self.workspace.drag = Some(drag);
    }

    pub fn update_workspace_drag_tx(&mut self, delta_axis: f32, tx: &mut Tx) {
        let Some(drag) = self.workspace.drag.as_mut() else {
            return;
        };
        if !drag.active {
            if delta_axis.abs() < DRAG_DEADZONE_PT {
                return;
            }
            drag.active = true;
            if self.appearance.haptics {
                tx.haptic(Haptic::Selection);
            }
        }
        let len = drag.slot_extents.len();
        let orig_idx = drag.current_index;
        let mut target_idx = orig_idx;
        let drag_pos = drag.anchor_axis + delta_axis;
        if len > 1 {
            while target_idx > 0 {
                let (pa, pb) = drag.slot_span(target_idx - 1);
                if drag_pos < 0.5 * (pa + pb) {
                    drag.slot_extents.swap(target_idx, target_idx - 1);
                    target_idx -= 1;
                } else {
                    break;
                }
            }
            while target_idx + 1 < len {
                let (na, nb) = drag.slot_span(target_idx + 1);
                if drag_pos > 0.5 * (na + nb) {
                    drag.slot_extents.swap(target_idx, target_idx + 1);
                    target_idx += 1;
                } else {
                    break;
                }
            }
        }
        let (ca, cb) = drag.slot_span(target_idx);
        let cur_mid = 0.5 * (ca + cb);
        drag.visual_delta = delta_axis - (cur_mid - drag.anchor_axis);
        let target_clone = drag.target.clone();
        let is_tb = target_clone.is_toolbar();
        if target_idx != orig_idx {
            drag.current_index = target_idx;
            let swapped = match &target_clone {
                WorkspaceDragTarget::InspectorCard { panel, .. } => {
                    self.move_panel_item_in_config(panel, orig_idx, target_idx)
                }
                WorkspaceDragTarget::ToolbarItem { cluster_right, .. } => reorder_vec(
                    self.toolbar_cluster_mut(*cluster_right),
                    orig_idx,
                    target_idx,
                ),
            };
            if swapped {
                if self.appearance.haptics {
                    tx.haptic(Haptic::Selection);
                }
                self.workspace.layout_rev = self.workspace.layout_rev.wrapping_add(1);
            }
        }
        if is_tb {
            self.bump_chrome_rev();
        } else {
            self.bump_inspector_rev();
        }
    }

    pub fn end_workspace_drag_tx(&mut self, cancelled: bool, tx: &mut Tx) {
        let Some(drag) = self.workspace.drag.take() else {
            return;
        };
        let changed = !cancelled && self.workspace.config != drag.initial_config_snapshot;
        if cancelled {
            self.workspace.config = drag.initial_config_snapshot;
        }
        if drag.active || changed || cancelled {
            self.commit_ws(changed, false, tx);
        }
    }
}
