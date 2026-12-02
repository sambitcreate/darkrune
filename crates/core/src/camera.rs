//! Interactive photo viewport camera, cursor-anchored zoom transform, and magnetic snap detents.
//!
//! All camera math matches `fs_main` in `shaders/develop.wgsl` and `shaders/creative_compose.wgsl`
//! as well as [`crate::geometry::GeometryParams::viewport_to_oriented_uv`].

use serde::{Deserialize, Serialize};

/// Minimum viewport zoom multiplier (`25%` of fit).
pub const MIN_ZOOM: f32 = 0.25;

/// Maximum viewport zoom multiplier (`1600%` of fit).
pub const MAX_ZOOM: f32 = 16.0;

/// Magnetic snap detent stops (`100%` Fit, `150%`, `200%`) matching the top toolbar `Fit | 150% | 200%`.
pub const ZOOM_DETENTS: [f32; 3] = [1.0, 1.5, 2.0];

/// Musical keyboard zoom ladder (`⌘+` / `⌘-`), passing cleanly through `Fit` (`1.0`), `150%`, and `200%`.
pub const ZOOM_STEP_LADDER: [f32; 13] = [
    0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0, 12.0, 16.0,
];

/// Tight tolerance for highlighting a toolbar/menu detent pill (`±1%`).
pub const ZOOM_DETENT_MATCH_EPS: f32 = 0.01;

/// Log-zoom proximity capture threshold (`ln(z / d).abs() <= 0.055`, i.e. `±5.5%`–`5.7%`).
pub const ZOOM_DETENT_CAPTURE_LOG: f32 = 0.055;

/// Symmetric log-zoom sticky hold resistance before smooth breakaway (`~±8.9%`).
pub const ZOOM_DETENT_HOLD_LOG: f32 = 0.085;

/// Log-zoom distance past a released detent before it re-arms for proximity capture (`~±7.8%`).
pub const ZOOM_DETENT_REARM_LOG: f32 = 0.075;

const fn default_one() -> f32 {
    1.0
}

const fn default_loupe_uv() -> [f32; 2] {
    [0.5, 0.5]
}

const fn default_loupe_zoom() -> f32 {
    2.5
}

const fn default_loupe_radius_px() -> f32 {
    96.0
}

const fn default_view_color_range() -> i32 {
    -1
}

const fn default_split_pos() -> f32 {
    0.5
}

/// Returns the maximum normalized pan magnitude `|pan.x|, |pan.y|` permitted at `zoom`.
///
/// Properties:
/// - `zoom <= 1.0` => `0.0` (centers the photo cleanly at Fit and below).
/// - `zoom in (1.0, MAX_ZOOM]` => `zoom - 1.0 <= limit < zoom`, so:
///   1. Cursor-anchored zooming from Fit (`zoom = 1.0, pan = [0, 0]`) around any cursor in `[0, 1]^2`
///      is never clipped (preserving exact pixel invariance).
///   2. The photo always covers the viewport center and never flies off-screen even at `16.0×`.
///   3. `limit -> 0.0` continuously as `zoom -> 1.0+` with no abrupt jump.
#[inline]
pub fn pan_limit_for_zoom(zoom: f32) -> f32 {
    if !zoom.is_finite() || zoom <= 1.0 {
        0.0
    } else {
        ((zoom - 1.0) * 1.15).min(zoom * 0.95)
    }
}

/// Interactive camera/viewport transform state for the central darkroom canvas.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewportCamera {
    /// Zoom multiplier relative to fit-to-viewport (`1.0` = Fit, `0.25..=16.0`).
    #[serde(default = "default_one")]
    pub zoom: f32,
    /// Pan offset in normalized viewport units (`pan_px = pan * slot_size * 0.5`).
    #[serde(default)]
    pub pan: [f32; 2],
    /// View rotation in degrees (`-180.0..=180.0`).
    #[serde(default)]
    pub rotation_deg: f32,
    /// Whether Before/After comparison is enabled.
    #[serde(default)]
    pub split_compare: bool,
    /// Horizontal split divider position in `[0.0, 1.0]` (`0.5` = center).
    #[serde(default = "default_split_pos")]
    pub split_pos: f32,
    /// Momentary full-canvas "Before" preview (hold `\`).
    #[serde(default)]
    pub show_original: bool,
    /// Highlight (red) & shadow (blue) clipping diagnostic overlay.
    #[serde(default)]
    pub exposure_warning: bool,
    /// Real-time green acutance focus mask overlay.
    #[serde(default)]
    pub focus_mask: bool,
    /// Interactive crop framing mode (shows full uncropped frame with dimmed outer mask & grid).
    #[serde(default)]
    pub crop_mode: bool,
    /// Shows the recipe's composition grid overlay even outside Crop mode (toggled from Overlays ▾ or Composition Grid).
    #[serde(default)]
    pub grid_overlay_always: bool,
    /// Transient `View Selected Color Range` mask preview (`-1` = off, `0..=3` = Advanced slice, `4` = Skin Tone).
    #[serde(default = "default_view_color_range")]
    pub view_color_range: i32,
    /// Enables the 120Hz circular GPU Loupe magnifier overlay.
    #[serde(default)]
    pub loupe_enabled: bool,
    /// Loupe center in viewport slot UV coordinates (`[0.0, 1.0]^2`).
    #[serde(default = "default_loupe_uv")]
    pub loupe_uv: [f32; 2],
    /// Optical magnification factor inside the Loupe lens (`1.25..=16.0`, default `2.5`).
    #[serde(default = "default_loupe_zoom")]
    pub loupe_zoom: f32,
    /// Loupe circle radius in viewport device pixels (`24.0..=320.0`, default `96.0`).
    #[serde(default = "default_loupe_radius_px")]
    pub loupe_radius_px: f32,
    /// Mask overlay display mode (`0` = Off, `1` = Red Rubylith overlay, `2` = Grayscale mask).
    #[serde(default)]
    pub mask_overlay_mode: i32,
    /// Active adjustment layer index for mask overlay visualization (`-1` = none, `0..8`).
    #[serde(default = "default_view_color_range")]
    pub active_layer_index: i32,
    /// Viewer-only soft proofing (View → Proof Profile; never affects exports).
    #[serde(default)]
    pub soft_proof: crate::soft_proof::SoftProofSettings,
}

impl Default for ViewportCamera {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            pan: [0.0, 0.0],
            rotation_deg: 0.0,
            split_compare: false,
            split_pos: 0.5,
            show_original: false,
            exposure_warning: false,
            focus_mask: false,
            crop_mode: false,
            grid_overlay_always: false,
            view_color_range: -1,
            loupe_enabled: false,
            loupe_uv: default_loupe_uv(),
            loupe_zoom: default_loupe_zoom(),
            loupe_radius_px: default_loupe_radius_px(),
            mask_overlay_mode: 0,
            active_layer_index: -1,
            soft_proof: crate::soft_proof::SoftProofSettings::default(),
        }
    }
}

impl ViewportCamera {
    pub fn reset(&mut self) {
        self.zoom = 1.0;
        self.pan = [0.0, 0.0];
        self.rotation_deg = 0.0;
    }

    /// Clamps `pan` cleanly to [`pan_limit_for_zoom`], resetting to `[0.0, 0.0]` at `zoom <= 1.0`.
    pub fn clamp_pan(&mut self) {
        let limit = pan_limit_for_zoom(self.zoom);
        if limit <= 0.0 {
            self.pan = [0.0, 0.0];
        } else {
            self.pan[0] = self.pan[0].clamp(-limit, limit);
            self.pan[1] = self.pan[1].clamp(-limit, limit);
        }
    }

    /// Sets `zoom` to `target_zoom` (clamped to `[MIN_ZOOM, MAX_ZOOM]`) while adjusting `pan`
    /// so the exact photo pixel under `anchor_slot_uv` (`[0, 1]^2` in viewport-relative coords)
    /// stays stationary on screen.
    ///
    /// Derivation from `shaders/develop.wgsl` (`fs_main`):
    /// ```text
    /// p_slot   = ((u - 0.5) - 0.5 * pan) * slot_size
    /// p_rot    = R(-rot) * p_slot
    /// frame_uv = p_rot / (fitted_size * zoom) + 0.5
    /// ```
    /// Holding `frame_uv` invariant while changing `z_old -> z_new` (with linear `R(-rot)` and
    /// positive `fitted_size`, `slot_size` cancelling out identically) yields:
    /// ```text
    /// a       = 2 * (u - 0.5)
    /// pan_new = a - (z_new / z_old) * (a - pan_old)
    /// ```
    /// Exact for arbitrary `rotation_deg`, crop, `rotate_90`, `pad = 28.0`, and slot aspect ratio.
    pub fn zoom_to_at(&mut self, target_zoom: f32, anchor_slot_uv: [f32; 2]) {
        if !target_zoom.is_finite() {
            return;
        }
        let z_old = self.zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        let z_new = target_zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        if z_new <= 1.0 {
            self.zoom = z_new;
            self.pan = [0.0, 0.0];
            return;
        }
        let ux = if anchor_slot_uv[0].is_finite() {
            anchor_slot_uv[0].clamp(0.0, 1.0)
        } else {
            0.5
        };
        let uy = if anchor_slot_uv[1].is_finite() {
            anchor_slot_uv[1].clamp(0.0, 1.0)
        } else {
            0.5
        };
        let ax = (ux - 0.5) * 2.0;
        let ay = (uy - 0.5) * 2.0;
        let ratio = z_new / z_old;
        self.pan[0] = ax - ratio * (ax - self.pan[0]);
        self.pan[1] = ay - ratio * (ay - self.pan[1]);
        self.zoom = z_new;
        self.clamp_pan();
    }

    /// Multiplies `zoom` by `factor` around `anchor_slot_uv` (`[0, 1]^2`).
    pub fn zoom_by_at(&mut self, factor: f32, anchor_slot_uv: [f32; 2]) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let mut target = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        if (target - 1.0).abs() < 0.015 {
            target = 1.0;
        }
        self.zoom_to_at(target, anchor_slot_uv);
    }

    /// Multiplies `zoom` by `factor` anchored at the viewport center `[0.5, 0.5]`.
    pub fn zoom_by(&mut self, factor: f32) {
        self.zoom_by_at(factor, [0.5, 0.5]);
    }

    pub fn pan_by(&mut self, dx_norm: f32, dy_norm: f32) {
        if !dx_norm.is_finite() || !dy_norm.is_finite() {
            return;
        }
        self.pan[0] += dx_norm;
        self.pan[1] += dy_norm;
        self.clamp_pan();
    }

    /// Returns the index into [`ZOOM_DETENTS`] (`0` = Fit `1.0`, `1` = `150%`, `2` = `200%`)
    /// when `self.zoom` is at that detent, or `None` at intermediate zoom levels.
    pub fn active_zoom_detent(&self) -> Option<usize> {
        ZOOM_DETENTS
            .iter()
            .position(|&d| (self.zoom - d).abs() <= ZOOM_DETENT_MATCH_EPS)
    }

    /// Computes the next keyboard zoom stop along [`ZOOM_STEP_LADDER`].
    pub fn next_zoom_step(current_zoom: f32, zoom_in: bool) -> f32 {
        let z = current_zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        if zoom_in {
            let threshold = z * 1.005;
            ZOOM_STEP_LADDER
                .iter()
                .copied()
                .find(|&stop| stop > threshold)
                .unwrap_or(MAX_ZOOM)
        } else {
            let threshold = z / 1.005;
            ZOOM_STEP_LADDER
                .iter()
                .copied()
                .rev()
                .find(|&stop| stop < threshold)
                .unwrap_or(MIN_ZOOM)
        }
    }
}

/// Result of one continuous zoom step through [`ZoomDetentState`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoomDetentStep {
    /// Displayed zoom to apply to [`ViewportCamera::zoom_to_at`].
    pub zoom: f32,
    /// `Some(detent)` ONLY on the transition frame where a detent (`1.0`, `1.5`, or `2.0`) is
    /// newly captured — callers fire `Haptic::Selection` once when this is `Some`.
    pub entered_detent: Option<f32>,
    /// `Some(detent)` while magnetically held on a detent.
    pub active_detent: Option<f32>,
}

/// Magnetic snap detent state machine for continuous trackpad pinch and scroll-wheel zoom gestures.
///
/// Maintains an underlying continuous zoom accumulator with symmetric hysteresis at `1.0` (`Fit`),
/// `1.5` (`150%`), and `2.0` (`200%`):
/// - Approaching within `±5.5%` (or crossing a detent in a fast/wheel step) snaps displayed zoom
///   to the exact detent and signals `entered_detent = Some(d)` once.
/// - Continuing within the `±8.9%` resistance band holds cleanly on `d` with zero chatter and
///   zero repeated haptics.
/// - Pushing past the breakaway threshold releases smoothly from `d` (applying only the excess
///   beyond the hold band so there is no visual jump) and arms a hysteresis guard so the gesture
///   does not immediately re-capture `d` while moving away.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoomDetentState {
    raw_zoom: f32,
    last_output_zoom: f32,
    locked_detent: Option<f32>,
    hold_accum_log: f32,
    released_detent: Option<f32>,
}

impl Default for ZoomDetentState {
    fn default() -> Self {
        Self {
            raw_zoom: 1.0,
            last_output_zoom: 1.0,
            locked_detent: None,
            hold_accum_log: 0.0,
            released_detent: Some(1.0),
        }
    }
}

impl ZoomDetentState {
    #[inline]
    fn exact_detent(zoom: f32) -> Option<f32> {
        ZOOM_DETENTS.into_iter().find(|&d| (zoom - d).abs() <= 1e-3)
    }

    /// Resets gesture state to match an external zoom level (toolbar click, keyboard shortcut,
    /// double-click, photo switch, or start/end of a trackpad pinch).
    pub fn sync_external(&mut self, zoom: f32) {
        let z = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        self.raw_zoom = z;
        self.last_output_zoom = z;
        self.locked_detent = None;
        self.hold_accum_log = 0.0;
        self.released_detent = Self::exact_detent(z);
    }

    /// Marks the start of a new continuous zoom gesture (`GesturePhase::Began`).
    pub fn begin_gesture(&mut self, current_zoom: f32) {
        self.sync_external(current_zoom);
    }

    /// Marks the end of a continuous zoom gesture (`GesturePhase::Ended`).
    pub fn end_gesture(&mut self, current_zoom: f32) {
        self.sync_external(current_zoom);
    }

    /// Returns the detent currently holding the gesture, if any.
    pub fn locked_detent(&self) -> Option<f32> {
        self.locked_detent
    }

    /// Advances the continuous zoom gesture by multiplicative `factor` (`> 0`).
    pub fn step(&mut self, current_zoom: f32, factor: f32) -> ZoomDetentStep {
        let cur = current_zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        if !factor.is_finite() || factor <= 0.0 {
            return ZoomDetentStep {
                zoom: cur,
                entered_detent: None,
                active_detent: self.locked_detent,
            };
        }

        // Self-heal if `camera.zoom` was mutated externally without calling `sync_external`.
        if (self.last_output_zoom - cur).abs() > 1e-3 {
            self.sync_external(cur);
        }

        let d_log = factor.ln();
        if d_log.abs() <= 1e-7 {
            return ZoomDetentStep {
                zoom: cur,
                entered_detent: None,
                active_detent: self.locked_detent,
            };
        }

        if let Some(d) = self.locked_detent {
            self.hold_accum_log += d_log;
            if self.hold_accum_log.abs() <= ZOOM_DETENT_HOLD_LOG {
                self.raw_zoom = (d * self.hold_accum_log.exp()).clamp(MIN_ZOOM, MAX_ZOOM);
                self.last_output_zoom = d;
                return ZoomDetentStep {
                    zoom: d,
                    entered_detent: None,
                    active_detent: Some(d),
                };
            }

            // Smooth breakaway: apply only the excess past the hold band so zoom glides out of `d`
            // without a jump.
            let excess = self.hold_accum_log - self.hold_accum_log.signum() * ZOOM_DETENT_HOLD_LOG;
            let next = (d * excess.exp()).clamp(MIN_ZOOM, MAX_ZOOM);
            self.locked_detent = None;
            self.hold_accum_log = 0.0;
            self.released_detent = Some(d);

            // Handle extreme single-frame steps that break out of `d` and immediately cross/reach
            // another detent `d2 != d`.
            if let Some(d2) = Self::find_capture_detent(d, next, Some(d), false) {
                self.locked_detent = Some(d2);
                self.released_detent = None;
                self.raw_zoom = d2;
                self.last_output_zoom = d2;
                return ZoomDetentStep {
                    zoom: d2,
                    entered_detent: Some(d2),
                    active_detent: Some(d2),
                };
            }

            if (next / d).ln().abs() > ZOOM_DETENT_REARM_LOG {
                self.released_detent = None;
            }
            self.raw_zoom = next;
            self.last_output_zoom = next;
            return ZoomDetentStep {
                zoom: next,
                entered_detent: None,
                active_detent: None,
            };
        }

        let prev = self.raw_zoom;
        let candidate = (prev * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        if let Some(rd) = self.released_detent
            && (candidate / rd).ln().abs() > ZOOM_DETENT_REARM_LOG
        {
            self.released_detent = None;
        }

        if let Some(d) = Self::find_capture_detent(prev, candidate, self.released_detent, true) {
            self.locked_detent = Some(d);
            self.hold_accum_log = 0.0;
            self.released_detent = None;
            self.raw_zoom = d;
            self.last_output_zoom = d;
            return ZoomDetentStep {
                zoom: d,
                entered_detent: Some(d),
                active_detent: Some(d),
            };
        }

        self.raw_zoom = candidate;
        self.last_output_zoom = candidate;
        ZoomDetentStep {
            zoom: candidate,
            entered_detent: None,
            active_detent: None,
        }
    }

    /// Finds the nearest magnetic detent captured while moving from `prev` to `candidate`.
    fn find_capture_detent(
        prev: f32,
        candidate: f32,
        released: Option<f32>,
        allow_released_cross: bool,
    ) -> Option<f32> {
        let mut best: Option<(f32, f32)> = None;
        for d in ZOOM_DETENTS {
            let is_released = released.is_some_and(|r| (r - d).abs() < 1e-4);
            let crossed = (prev < d && candidate >= d) || (prev > d && candidate <= d);
            let prev_dist = (prev / d).ln().abs();
            let cand_dist = (candidate / d).ln().abs();
            let approaching = cand_dist < prev_dist;
            let captured = if crossed {
                !is_released || allow_released_cross
            } else {
                !is_released && approaching && cand_dist <= ZOOM_DETENT_CAPTURE_LOG
            };
            if captured {
                let travel = (d / prev).ln().abs();
                if best.is_none_or(|(_, best_travel)| travel < best_travel) {
                    best = Some((d, travel));
                }
            }
        }
        best.map(|(d, _)| d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::GeometryParams;

    /// Verifies exact pixel invariance against `GeometryParams::viewport_to_oriented_uv` (the CPU
    /// twin of `shaders/develop.wgsl` including `pad = 28.0`, `slot_size`, `view_rotation`, crop,
    /// and 90° rotation).
    fn assert_cursor_anchor_invariant(
        geo: &GeometryParams,
        slot_size: [f32; 2],
        src_size: [u32; 2],
        start_cam: ViewportCamera,
        anchor_uv: [f32; 2],
        target_zoom: f32,
    ) {
        let before_ori = geo.viewport_to_oriented_uv(anchor_uv, slot_size, src_size, &start_cam);
        let before_src = geo.viewport_to_source_uv(anchor_uv, slot_size, src_size, &start_cam);

        let mut after_cam = start_cam;
        after_cam.zoom_to_at(target_zoom, anchor_uv);
        assert!(
            (after_cam.zoom - target_zoom.clamp(MIN_ZOOM, MAX_ZOOM)).abs() < 1e-6,
            "zoom did not reach target"
        );

        let after_ori = geo.viewport_to_oriented_uv(anchor_uv, slot_size, src_size, &after_cam);
        let after_src = geo.viewport_to_source_uv(anchor_uv, slot_size, src_size, &after_cam);

        let du = (after_ori[0] - before_ori[0]).abs();
        let dv = (after_ori[1] - before_ori[1]).abs();
        assert!(
            du < 1e-4 && dv < 1e-4,
            "oriented UV drifted under cursor {anchor_uv:?}: before={before_ori:?} after={after_ori:?} (rot={}, z={}->{})",
            start_cam.rotation_deg,
            start_cam.zoom,
            target_zoom
        );
        if let (Some(b), Some(a)) = (before_src, after_src) {
            assert!(
                (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4,
                "source UV drifted under cursor {anchor_uv:?}: before={b:?} after={a:?}"
            );
        }
    }

    #[test]
    fn cursor_anchored_zoom_is_exact_upright_and_rotated() {
        let slot_size = [1440.0, 960.0];
        let src_size = [6000, 4000];
        let anchors = [
            [0.5, 0.5],
            [0.25, 0.30],
            [0.78, 0.68],
            [0.12, 0.85],
            [0.88, 0.18],
        ];
        let rotations = [0.0_f32, 27.5, -45.0, 90.0, -132.0];

        // 1. Upright & rotated uncropped photo: zoom in from 1.0 -> 1.5 -> 2.0 -> 4.0 and back to 1.5.
        let geo_default = GeometryParams::default();
        for &rot in &rotations {
            for &anchor in &anchors {
                let mut cam = ViewportCamera {
                    rotation_deg: rot,
                    ..ViewportCamera::default()
                };
                assert_cursor_anchor_invariant(&geo_default, slot_size, src_size, cam, anchor, 1.5);
                cam.zoom_to_at(1.5, anchor);
                assert_cursor_anchor_invariant(&geo_default, slot_size, src_size, cam, anchor, 2.0);
                cam.zoom_to_at(2.0, anchor);
                assert_cursor_anchor_invariant(&geo_default, slot_size, src_size, cam, anchor, 4.0);
                cam.zoom_to_at(4.0, anchor);
                // Zooming back out while keeping pan inside the clamp limit preserves the exact pixel.
                assert_cursor_anchor_invariant(&geo_default, slot_size, src_size, cam, anchor, 2.0);
                cam.zoom_to_at(2.0, anchor);
                assert_cursor_anchor_invariant(&geo_default, slot_size, src_size, cam, anchor, 1.5);
            }
        }

        // 2. Cropped + 90° rotated + straightened photo in non-square slot.
        let geo_cropped = GeometryParams {
            crop: [0.12, 0.08, 0.72, 0.64],
            rotate_90: 1,
            straighten_deg: 4.5,
            ..GeometryParams::default()
        };
        for &rot in &[0.0_f32, -33.0, 61.5] {
            let cam = ViewportCamera {
                zoom: 1.25,
                pan: [0.15, -0.10],
                rotation_deg: rot,
                ..ViewportCamera::default()
            };
            assert_cursor_anchor_invariant(
                &geo_cropped,
                [1280.0, 720.0],
                src_size,
                cam,
                [0.64, 0.38],
                2.5,
            );
            assert_cursor_anchor_invariant(
                &geo_cropped,
                [1280.0, 720.0],
                src_size,
                cam,
                [0.32, 0.71],
                1.5,
            );
        }
    }

    #[test]
    fn zoom_resets_pan_at_fit_and_clamps_without_flying_offscreen() {
        let mut cam = ViewportCamera::default();
        cam.zoom_to_at(3.0, [0.9, 0.1]);
        assert!(cam.pan[0].abs() > 0.5 && cam.pan[1].abs() > 0.5);

        // Returning to Fit (1.0) resets pan cleanly to [0.0, 0.0].
        cam.zoom_to_at(1.0, [0.9, 0.1]);
        assert_eq!(cam.zoom, 1.0);
        assert_eq!(cam.pan, [0.0, 0.0]);

        // Zooming below 1.0 also keeps pan centered at [0.0, 0.0].
        cam.zoom_to_at(2.0, [0.2, 0.8]);
        cam.zoom_to_at(0.75, [0.2, 0.8]);
        assert_eq!(cam.zoom, 0.75);
        assert_eq!(cam.pan, [0.0, 0.0]);

        // Extreme pan attempts never push the photo off-screen (limit < zoom at all zooms).
        for z in [1.05_f32, 1.5, 2.0, 4.0, 16.0] {
            let mut c = ViewportCamera {
                zoom: z,
                ..ViewportCamera::default()
            };
            c.pan_by(100.0, -100.0);
            assert!(
                c.pan[0] < z && c.pan[1] > -z,
                "pan exceeded photo half-extent at zoom {z}: {:?}",
                c.pan
            );
            assert!(
                c.pan[0] >= (z - 1.0) - 1e-5,
                "pan limit must permit unclipped edge reach at zoom {z}: {:?}",
                c.pan
            );
        }
    }

    #[test]
    fn magnetic_detents_capture_hold_breakaway_and_fire_haptic_once() {
        let mut detent = ZoomDetentState::default();
        let mut cam = ViewportCamera::default();
        detent.begin_gesture(cam.zoom);

        let mut entered_150 = 0usize;
        let mut entered_200 = 0usize;
        let mut held_150_frames = 0usize;
        let mut held_200_frames = 0usize;
        let mut prev_zoom = cam.zoom;

        // Continuously pinch in from 1.0 -> ~2.6 in fine 1.5% steps.
        for _ in 0..110 {
            let step = detent.step(cam.zoom, 1.015);
            if step.entered_detent == Some(1.5) {
                entered_150 += 1;
            }
            if step.entered_detent == Some(2.0) {
                entered_200 += 1;
            }
            if (step.zoom - 1.5).abs() < 1e-6 {
                held_150_frames += 1;
            }
            if (step.zoom - 2.0).abs() < 1e-6 {
                held_200_frames += 1;
            }
            // Verify breakaway is smooth with no huge visual jump.
            if (prev_zoom - 1.5).abs() < 1e-6 && step.zoom > 1.5 {
                assert!(
                    step.zoom < 1.55,
                    "breakaway from 1.5 jumped too far: {}",
                    step.zoom
                );
            }
            if (prev_zoom - 2.0).abs() < 1e-6 && step.zoom > 2.0 {
                assert!(
                    step.zoom < 2.06,
                    "breakaway from 2.0 jumped too far: {}",
                    step.zoom
                );
            }
            prev_zoom = step.zoom;
            cam.zoom_to_at(step.zoom, [0.65, 0.35]);
        }

        assert_eq!(entered_150, 1, "150% haptic must fire exactly once");
        assert_eq!(entered_200, 1, "200% haptic must fire exactly once");
        assert!(
            held_150_frames >= 5,
            "expected sticky hold frames at 150%, got {held_150_frames}"
        );
        assert!(
            held_200_frames >= 5,
            "expected sticky hold frames at 200%, got {held_200_frames}"
        );
        assert!(
            cam.zoom > 2.3,
            "expected clean breakaway past 200%, got {}",
            cam.zoom
        );

        // Now pinch back OUT from >2.3 -> 0.85 and verify 2.0, 1.5, and 1.0 each snap once and
        // pan resets at 1.0.
        let mut back_200 = 0usize;
        let mut back_150 = 0usize;
        let mut back_100 = 0usize;
        let mut pan_at_100 = None;
        for _ in 0..140 {
            let step = detent.step(cam.zoom, 1.0 / 1.015);
            if step.entered_detent == Some(2.0) {
                back_200 += 1;
            }
            if step.entered_detent == Some(1.5) {
                back_150 += 1;
            }
            if step.entered_detent == Some(1.0) {
                back_100 += 1;
            }
            cam.zoom_to_at(step.zoom, [0.65, 0.35]);
            if (cam.zoom - 1.0).abs() < 1e-6 {
                pan_at_100 = Some(cam.pan);
            }
        }
        assert_eq!(back_200, 1, "200% detent must capture once on zoom-out");
        assert_eq!(back_150, 1, "150% detent must capture once on zoom-out");
        assert_eq!(back_100, 1, "100% Fit detent must capture once on zoom-out");
        assert_eq!(
            pan_at_100,
            Some([0.0, 0.0]),
            "pan must reset to [0,0] on Fit detent"
        );
    }

    #[test]
    fn magnetic_detent_holds_without_chatter_and_handles_notched_wheel() {
        // 1. Wiggling inside the hold band produces zero chatter and zero extra haptics.
        let mut detent = ZoomDetentState::default();
        detent.begin_gesture(1.38);
        let capture = detent.step(1.38, 1.05); // 1.449 -> within 5.5% of 1.5
        assert_eq!(capture.zoom, 1.5);
        assert_eq!(capture.entered_detent, Some(1.5));

        for &f in &[1.02, 0.98, 1.03, 0.97, 1.01, 0.99] {
            let s = detent.step(1.5, f);
            assert_eq!(s.zoom, 1.5, "wiggle should remain cleanly on detent");
            assert_eq!(s.entered_detent, None, "must never spam haptic while held");
        }

        // 2. Notched mouse wheel (+20% per tick) captures crossed detent and exits on next tick.
        let mut wheel_detent = ZoomDetentState::default();
        wheel_detent.begin_gesture(1.35);
        let s1 = wheel_detent.step(1.35, 1.20); // crosses 1.5 (1.35 -> 1.62)
        assert_eq!(s1.zoom, 1.5);
        assert_eq!(s1.entered_detent, Some(1.5));
        let s2 = wheel_detent.step(1.5, 1.20); // +0.1823 > HOLD_LOG -> breaks away cleanly
        assert!(s2.zoom > 1.55 && s2.zoom < 1.80, "got {}", s2.zoom);
        assert_eq!(s2.entered_detent, None);
    }

    #[test]
    fn starting_gesture_at_fit_responds_immediately_without_spurious_haptic() {
        let mut detent = ZoomDetentState::default();
        detent.begin_gesture(1.0);
        let s = detent.step(1.0, 1.02);
        assert!((s.zoom - 1.02).abs() < 1e-5, "got {}", s.zoom);
        assert_eq!(s.entered_detent, None);
    }

    #[test]
    fn active_zoom_detent_and_keyboard_ladder_are_exact() {
        let mut cam = ViewportCamera::default();
        assert_eq!(cam.active_zoom_detent(), Some(0));
        cam.zoom = 1.25;
        assert_eq!(cam.active_zoom_detent(), None);
        cam.zoom = 1.42;
        assert_eq!(cam.active_zoom_detent(), None);
        cam.zoom = 1.5;
        assert_eq!(cam.active_zoom_detent(), Some(1));
        cam.zoom = 1.65;
        assert_eq!(cam.active_zoom_detent(), None);
        cam.zoom = 2.0;
        assert_eq!(cam.active_zoom_detent(), Some(2));
        cam.zoom = 2.15;
        assert_eq!(cam.active_zoom_detent(), None);

        // Keyboard zoom ladder steps cleanly through 1.0 -> 1.25 -> 1.5 -> 2.0 and back.
        assert_eq!(ViewportCamera::next_zoom_step(1.0, true), 1.25);
        assert_eq!(ViewportCamera::next_zoom_step(1.25, true), 1.5);
        assert_eq!(ViewportCamera::next_zoom_step(1.5, true), 2.0);
        assert_eq!(ViewportCamera::next_zoom_step(2.0, false), 1.5);
        assert_eq!(ViewportCamera::next_zoom_step(1.5, false), 1.25);
        assert_eq!(ViewportCamera::next_zoom_step(1.25, false), 1.0);
    }
}
