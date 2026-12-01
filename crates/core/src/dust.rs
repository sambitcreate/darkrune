//! Auto Dust Removal (Capture One 16.2+ "Remove Dust"): finds sensor-dust shadows — small,
//! low-contrast, roughly circular darkened blobs on smooth regions — and turns them into the
//! existing Spot Heal stamps ([`HealSpot`]), so GPU ↔ CPU parity comes for free from the heal
//! pipeline. Shared by the GUI "Remove Dust" button (⌥O), `dr heal auto-dust`, and MCP
//! `darkrune_cull_assist` `detect_dust` / `copy_dust`.
//!
//! Detection runs on a linear luminance plane (dust attenuates light multiplicatively, so the
//! relative darkening `(background − pixel) / background` is exposure independent):
//!
//! 1. Difference of Gaussians: `D = (G_bg − G_fine) / G_bg` with σ_fine ≈ 0.8 px, σ_bg ≈ 10 px.
//! 2. Local maxima of `D` above the contrast floor become candidates.
//! 3. Each candidate is region-grown (`D ≥ ½·peak`) and gated on size, circularity (second
//!    moments), contrast ceiling (real dark objects are rejected), and smoothness of the
//!    surrounding annulus (dust on sky/studio backdrops, not on texture or edges).
//! 4. The best `max_spots` (by contrast × circularity / ring texture) become heal stamps whose
//!    donor `source` is picked from 8 directions as the smoothest, best-matching patch.

use serde::{Deserialize, Serialize};

use crate::{HealMode, HealSpot, MAX_HEAL_SPOTS};

/// Long edge (px) of the luminance plane dust detection runs on.
pub const DUST_EDGE: u32 = 1600;
/// ID prefix of heal stamps created by Auto Dust Removal (used by `copy_dust` / re-runs).
pub const DUST_ID_PREFIX: &str = "dust-";
/// Default sensitivity (`0..=1`).
pub const DEFAULT_SENSITIVITY: f32 = 0.5;

const FINE_SIGMA: f32 = 0.8;
const BG_SIGMA: f32 = 10.0;
const MAX_RADIUS_PX: f32 = 28.0;
const MIN_RADIUS_PX: f32 = 1.0;
const MAX_CONTRAST: f32 = 0.35;
const MAX_CANDIDATES: usize = 4000;

/// Detection options (untrusted inputs are clamped by [`DustOptions::sanitized`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DustOptions {
    /// `0` = only obvious spots, `1` = faint spots too (more false positives).
    pub sensitivity: f32,
    /// Maximum spots to return (`1..=MAX_HEAL_SPOTS`).
    pub max_spots: usize,
}

impl Default for DustOptions {
    fn default() -> Self {
        Self {
            sensitivity: DEFAULT_SENSITIVITY,
            max_spots: MAX_HEAL_SPOTS,
        }
    }
}

impl DustOptions {
    pub fn sanitized(self) -> Self {
        Self {
            sensitivity: if self.sensitivity.is_finite() {
                self.sensitivity.clamp(0.0, 1.0)
            } else {
                DEFAULT_SENSITIVITY
            },
            max_spots: self.max_spots.clamp(1, MAX_HEAL_SPOTS),
        }
    }

    fn min_contrast(self) -> f32 {
        lerp(0.03, 0.006, self.sensitivity)
    }
    fn max_ring_texture(self) -> f32 {
        lerp(0.006, 0.022, self.sensitivity)
    }
    fn min_circularity(self) -> f32 {
        lerp(0.55, 0.3, self.sensitivity)
    }
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// One detected dust spot (UV in the analysed image, radius normalised to its min dimension —
/// the same conventions as [`HealSpot`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DustSpot {
    pub center: [f32; 2],
    /// Heal stamp radius (covers the blob plus a soft margin), min-dimension normalised.
    pub radius: f32,
    /// Peak relative darkening (`0.05` = 5% darker than its surroundings).
    pub contrast: f32,
    /// Second-moment roundness `0..=1` (1 = circle).
    pub circularity: f32,
    /// Coefficient of variation of the surrounding annulus (lower = smoother).
    pub ring_texture: f32,
    pub score: f32,
    /// Suggested donor patch centre (UV).
    pub source: [f32; 2],
}

impl DustSpot {
    /// Converts to a Spot Heal stamp with id `dust-<n>`.
    pub fn to_heal_spot(&self, n: usize) -> HealSpot {
        HealSpot {
            id: format!("{DUST_ID_PREFIX}{n}"),
            target: self.center,
            source: self.source,
            radius: self.radius,
            feather: 0.5,
            opacity: 1.0,
            mode: HealMode::Heal,
        }
        .sanitized()
    }
}

/// Approximate Gaussian blur via 3 running-sum box passes per axis (O(n) per pass).
fn gauss_blur(src: &[f32], w: usize, h: usize, sigma: f32) -> Vec<f32> {
    // Box radii for 3 passes (Kovesi, "Fast almost-Gaussian filtering").
    let n = 3.0f32;
    let wi = ((12.0 * sigma * sigma / n) + 1.0).sqrt().floor();
    let wl = if (wi as i32) % 2 == 0 { wi - 1.0 } else { wi };
    let wu = wl + 2.0;
    let m =
        ((12.0 * sigma * sigma - n * wl * wl - 4.0 * n * wl - 3.0 * n) / (-4.0 * wl - 4.0)).round();
    let mut buf = src.to_vec();
    let mut tmp = vec![0.0f32; w * h];
    for i in 0..3 {
        let size = if (i as f32) < m { wl } else { wu };
        let r = ((size - 1.0) / 2.0).max(0.0) as usize;
        if r == 0 {
            continue;
        }
        box_h(&buf, &mut tmp, w, h, r);
        box_v(&tmp, &mut buf, w, h, r);
    }
    buf
}

fn box_h(src: &[f32], dst: &mut [f32], w: usize, h: usize, r: usize) {
    let norm = 1.0 / (2 * r + 1) as f32;
    for y in 0..h {
        let row = &src[y * w..(y + 1) * w];
        let at = |x: isize| row[x.clamp(0, w as isize - 1) as usize];
        let mut acc: f32 = (-(r as isize)..=r as isize).map(at).sum();
        for x in 0..w {
            dst[y * w + x] = acc * norm;
            acc += at(x as isize + r as isize + 1) - at(x as isize - r as isize);
        }
    }
}

fn box_v(src: &[f32], dst: &mut [f32], w: usize, h: usize, r: usize) {
    let norm = 1.0 / (2 * r + 1) as f32;
    for x in 0..w {
        let at = |y: isize| src[(y.clamp(0, h as isize - 1) as usize) * w + x];
        let mut acc: f32 = (-(r as isize)..=r as isize).map(at).sum();
        for y in 0..h {
            dst[y * w + x] = acc * norm;
            acc += at(y as isize + r as isize + 1) - at(y as isize - r as isize);
        }
    }
}

/// Mean & coefficient of variation of `img` over an annulus `[r0, r1]` around `(cx, cy)`.
fn ring_stats(
    img: &[f32],
    w: usize,
    h: usize,
    cx: f32,
    cy: f32,
    r0: f32,
    r1: f32,
) -> Option<(f32, f32, f32)> {
    let (x0, x1) = (
        (cx - r1).floor().max(0.0) as usize,
        ((cx + r1).ceil() as usize).min(w - 1),
    );
    let (y0, y1) = (
        (cy - r1).floor().max(0.0) as usize,
        ((cy + r1).ceil() as usize).min(h - 1),
    );
    let (mut s, mut sq, mut n, mut mn) = (0.0f64, 0.0f64, 0u32, f32::INFINITY);
    for y in y0..=y1 {
        for x in x0..=x1 {
            let d = (x as f32 - cx).hypot(y as f32 - cy);
            if d >= r0 && d <= r1 {
                let v = img[y * w + x];
                s += v as f64;
                sq += (v as f64) * (v as f64);
                n += 1;
                mn = mn.min(v);
            }
        }
    }
    if n < 8 {
        return None;
    }
    let mean = s / n as f64;
    if mean <= 1e-6 {
        return None;
    }
    let var = (sq / n as f64 - mean * mean).max(0.0);
    Some((mean as f32, (var.sqrt() / mean) as f32, mn))
}

/// Detects dust spots on a linear luminance plane (`w × h`). Results are sorted by score
/// (best first) and capped at `opts.max_spots`.
pub fn detect_dust(luma: &[f32], w: usize, h: usize, opts: DustOptions) -> Vec<DustSpot> {
    let opts = opts.sanitized();
    if w < 32 || h < 32 || luma.len() < w * h {
        return Vec::new();
    }
    let clean: Vec<f32> = luma[..w * h]
        .iter()
        .map(|&v| if v.is_finite() { v.max(0.0) } else { 0.0 })
        .collect();
    let fine = gauss_blur(&clean, w, h, FINE_SIGMA);
    let bg = gauss_blur(&clean, w, h, BG_SIGMA);
    let dark: Vec<f32> = (0..w * h)
        .map(|i| {
            let b = bg[i];
            if b > 1e-4 {
                ((b - fine[i]) / b).max(0.0)
            } else {
                0.0
            }
        })
        .collect();

    let c_min = opts.min_contrast();
    let mut cands: Vec<(usize, usize, f32)> = Vec::new();
    for y in 2..h - 2 {
        for x in 2..w - 2 {
            let v = dark[y * w + x];
            if v < c_min || v > MAX_CONTRAST {
                continue;
            }
            let mut is_max = true;
            'n: for dy in -2isize..=2 {
                for dx in -2isize..=2 {
                    if (dx, dy) == (0, 0) {
                        continue;
                    }
                    let j = (y as isize + dy) as usize * w + (x as isize + dx) as usize;
                    if dark[j] > v || (dark[j] == v && j < y * w + x) {
                        is_max = false;
                        break 'n;
                    }
                }
            }
            if is_max {
                cands.push((x, y, v));
            }
        }
    }
    cands.sort_by(|a, b| b.2.total_cmp(&a.2));
    cands.truncate(MAX_CANDIDATES);

    let min_dim = w.min(h) as f32;
    let mut claimed = vec![false; w * h];
    let mut spots: Vec<(DustSpot, f32)> = Vec::new(); // (spot, blob radius px)
    let max_area = (std::f32::consts::PI * MAX_RADIUS_PX * MAX_RADIUS_PX) as usize;
    let mut stack: Vec<usize> = Vec::new();
    let mut region: Vec<usize> = Vec::new();
    for &(cx, cy, peak) in &cands {
        if claimed[cy * w + cx] {
            continue;
        }
        // Region grow over D ≥ ½·peak within a bounded window.
        let thr = peak * 0.5;
        region.clear();
        stack.clear();
        stack.push(cy * w + cx);
        claimed[cy * w + cx] = true;
        let mut overflow = false;
        while let Some(i) = stack.pop() {
            region.push(i);
            if region.len() > max_area {
                overflow = true;
                break;
            }
            let (x, y) = (i % w, i / w);
            for (nx, ny) in [
                (x.wrapping_sub(1), y),
                (x + 1, y),
                (x, y.wrapping_sub(1)),
                (x, y + 1),
            ] {
                if nx >= w || ny >= h {
                    continue;
                }
                let j = ny * w + nx;
                if !claimed[j] && dark[j] >= thr {
                    claimed[j] = true;
                    stack.push(j);
                }
            }
        }
        if overflow {
            // Large dark structure: claim nothing more here, never a dust spot.
            continue;
        }
        let area = region.len() as f32;
        let r_eq = (area / std::f32::consts::PI).sqrt();
        if !(MIN_RADIUS_PX..=MAX_RADIUS_PX).contains(&r_eq) || peak > MAX_CONTRAST {
            continue;
        }
        let (mut mx, mut my) = (0.0f32, 0.0f32);
        for &i in &region {
            mx += (i % w) as f32;
            my += (i / w) as f32;
        }
        mx /= area;
        my /= area;
        let (mut cxx, mut cyy, mut cxy) = (0.0f32, 0.0f32, 0.0f32);
        for &i in &region {
            let dx = (i % w) as f32 - mx;
            let dy = (i / w) as f32 - my;
            cxx += dx * dx;
            cyy += dy * dy;
            cxy += dx * dy;
        }
        let (cxx, cyy, cxy) = (cxx / area, cyy / area, cxy / area);
        let tr = cxx + cyy;
        let disc = ((cxx - cyy).powi(2) + 4.0 * cxy * cxy).sqrt();
        let (l1, l2) = ((tr + disc) * 0.5, (tr - disc) * 0.5);
        let circularity = if l1 > 1e-6 {
            (l2.max(0.0) / l1).sqrt()
        } else {
            1.0
        };
        if circularity < opts.min_circularity() {
            continue;
        }
        // Surrounding annulus must be smooth and brighter than the blob core.
        let r_outer_blob = r_eq * 1.6 + 1.5;
        let Some((ring_mean, ring_cv, ring_min)) = ring_stats(
            &fine,
            w,
            h,
            mx,
            my,
            r_outer_blob + 1.0,
            r_outer_blob * 2.0 + 4.0,
        ) else {
            continue;
        };
        let core = fine[cy * w + cx];
        let contrast = ((ring_mean - core) / ring_mean).max(0.0);
        if ring_cv > opts.max_ring_texture() || ring_min <= core || contrast < c_min * 0.8 {
            continue;
        }
        let score = contrast * circularity / (ring_cv + 0.004);
        let heal_r_px = r_outer_blob + 1.0;
        spots.push((
            DustSpot {
                center: [(mx + 0.5) / w as f32, (my + 0.5) / h as f32],
                radius: (heal_r_px / min_dim).clamp(0.002, 0.25),
                contrast,
                circularity,
                ring_texture: ring_cv,
                score,
                source: [0.0, 0.0],
            },
            heal_r_px,
        ));
    }
    spots.sort_by(|a, b| b.0.score.total_cmp(&a.0.score));
    spots.truncate(opts.max_spots);

    // Donor selection: smoothest well-matched patch in 8 directions avoiding other spots.
    let centers_px: Vec<(f32, f32, f32)> = spots
        .iter()
        .map(|(s, r)| {
            (
                s.center[0] * w as f32 - 0.5,
                s.center[1] * h as f32 - 0.5,
                *r,
            )
        })
        .collect();
    for (k, (spot, r)) in spots.iter_mut().enumerate() {
        let (cx, cy, _) = centers_px[k];
        let ring = ring_stats(&fine, w, h, cx, cy, *r, *r * 2.0 + 2.0).map(|t| t.0);
        let mut best: Option<(f32, f32, f32)> = None;
        for dist_mul in [2.6f32, 3.6] {
            for dir in 0..8 {
                let a = dir as f32 * std::f32::consts::FRAC_PI_4;
                let sx = cx + a.cos() * *r * dist_mul;
                let sy = cy + a.sin() * *r * dist_mul;
                if sx < *r || sy < *r || sx > w as f32 - 1.0 - *r || sy > h as f32 - 1.0 - *r {
                    continue;
                }
                let overlaps = centers_px
                    .iter()
                    .enumerate()
                    .any(|(j, &(ox, oy, or))| j != k && (sx - ox).hypot(sy - oy) < *r + or + 1.0);
                if overlaps {
                    continue;
                }
                let Some((m, cv, _)) = ring_stats(&fine, w, h, sx, sy, 0.0, *r) else {
                    continue;
                };
                let mismatch = ring.map(|rm| ((m - rm) / rm).abs()).unwrap_or(0.0);
                let cost = cv + mismatch;
                if best.is_none_or(|b| cost < b.2) {
                    best = Some((sx, sy, cost));
                }
            }
            if best.is_some() {
                break;
            }
        }
        spot.source = match best {
            Some((sx, sy, _)) => [(sx + 0.5) / w as f32, (sy + 0.5) / h as f32],
            None => HealSpot::auto_source_for_target(spot.center, spot.radius),
        };
    }
    spots.into_iter().map(|(s, _)| s).collect()
}

/// Merges detected dust into `existing` heal stamps: previous `dust-*` stamps are replaced,
/// manual stamps are kept, and spots overlapping a manual stamp are skipped. The result never
/// exceeds [`MAX_HEAL_SPOTS`]. Returns `(new heal list, number of dust stamps added)`.
pub fn merge_dust_into_heal_spots(
    existing: &[HealSpot],
    dust: &[HealSpot],
) -> (Vec<HealSpot>, usize) {
    let mut out: Vec<HealSpot> = existing
        .iter()
        .filter(|s| !s.id.starts_with(DUST_ID_PREFIX))
        .cloned()
        .collect();
    let manual = out.clone();
    let mut added = 0usize;
    for (n, d) in dust.iter().enumerate() {
        if out.len() >= MAX_HEAL_SPOTS {
            break;
        }
        let d = d.sanitized();
        let overlaps = manual.iter().any(|m| {
            (m.target[0] - d.target[0]).hypot(m.target[1] - d.target[1]) < (m.radius + d.radius)
        });
        if overlaps {
            continue;
        }
        out.push(HealSpot {
            id: format!("{DUST_ID_PREFIX}{}", n + 1),
            ..d
        });
        added += 1;
    }
    (out, added)
}

/// Dust stamps (id prefix `dust-`) of a heal list — what "Copy dust spots" propagates.
pub fn dust_stamps(spots: &[HealSpot]) -> Vec<HealSpot> {
    spots
        .iter()
        .filter(|s| s.id.starts_with(DUST_ID_PREFIX))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Lcg(u32);
    impl Lcg {
        fn next(&mut self) -> f32 {
            self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
            (self.0 >> 8) as f32 / (1u32 << 24) as f32
        }
    }

    /// Smooth gradient "sky" with synthetic dust, a textured block, and a thin dark line.
    fn synthetic(dust: &[(f32, f32, f32, f32)]) -> (Vec<f32>, usize, usize) {
        let (w, h) = (960usize, 640usize);
        let mut rng = Lcg(42);
        let mut img = vec![0.0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                let base = 0.25 + 0.35 * x as f32 / w as f32 + 0.08 * y as f32 / h as f32;
                img[y * w + x] = base * (1.0 + (rng.next() - 0.5) * 0.006);
            }
        }
        // Textured block (foliage-like) in the bottom-left.
        for y in 480..620 {
            for x in 20..260 {
                img[y * w + x] *= 0.55 + 0.9 * rng.next();
            }
        }
        // Thin dark power line across the top.
        for x in 0..w {
            let y = 60 + x / 40;
            img[y * w + x] *= 0.9;
        }
        for &(cx, cy, r, c) in dust {
            for y in 0..h {
                for x in 0..w {
                    let d2 = (x as f32 - cx).powi(2) + (y as f32 - cy).powi(2);
                    let att = c * (-d2 / (2.0 * (r * 0.6).powi(2))).exp();
                    img[y * w + x] *= 1.0 - att;
                }
            }
        }
        (img, w, h)
    }

    const DUST: [(f32, f32, f32, f32); 8] = [
        (150.0, 200.0, 4.0, 0.06),
        (420.0, 160.0, 7.0, 0.05),
        (700.0, 220.0, 10.0, 0.08),
        (860.0, 400.0, 5.0, 0.04),
        (520.0, 420.0, 12.0, 0.06),
        (330.0, 330.0, 3.0, 0.10),
        (620.0, 560.0, 6.0, 0.05),
        (880.0, 120.0, 8.0, 0.07),
    ];

    #[test]
    fn detects_synthetic_dust_with_high_recall_and_precision() {
        let (img, w, h) = synthetic(&DUST);
        let spots = detect_dust(&img, w, h, DustOptions::default());
        let hit = |s: &DustSpot, d: &(f32, f32, f32, f32)| {
            let sx = s.center[0] * w as f32;
            let sy = s.center[1] * h as f32;
            (sx - d.0).hypot(sy - d.1) <= d.2.max(3.0)
        };
        let recalled = DUST
            .iter()
            .filter(|d| spots.iter().any(|s| hit(s, d)))
            .count();
        let true_pos = spots
            .iter()
            .filter(|s| DUST.iter().any(|d| hit(s, d)))
            .count();
        assert!(recalled >= 7, "recall {recalled}/8: {spots:#?}");
        assert!(
            true_pos as f32 / spots.len().max(1) as f32 >= 0.9,
            "precision {true_pos}/{}: {spots:#?}",
            spots.len()
        );
        for s in &spots {
            // Donor must not sit on another dust spot and stays inside the frame.
            assert!(!DUST.iter().any(|d| {
                let (sx, sy) = (s.source[0] * w as f32, s.source[1] * h as f32);
                (sx - d.0).hypot(sy - d.1) < d.2
            }));
            assert!(s.radius > 0.002 && s.radius < 0.1);
        }
    }

    #[test]
    fn clean_gradient_yields_no_spots_and_options_clamp() {
        let (img, w, h) = synthetic(&[]);
        assert!(detect_dust(&img, w, h, DustOptions::default()).is_empty());
        let o = DustOptions {
            sensitivity: f32::NAN,
            max_spots: 999,
        }
        .sanitized();
        assert_eq!(o.sensitivity, DEFAULT_SENSITIVITY);
        assert_eq!(o.max_spots, MAX_HEAL_SPOTS);
        assert!(detect_dust(&[0.5; 100], 10, 10, o).is_empty());
    }

    #[test]
    fn max_spots_caps_and_low_sensitivity_drops_faint_spots() {
        let (img, w, h) = synthetic(&DUST);
        let capped = detect_dust(
            &img,
            w,
            h,
            DustOptions {
                max_spots: 3,
                ..Default::default()
            },
        );
        assert_eq!(capped.len(), 3);
        let strict = detect_dust(
            &img,
            w,
            h,
            DustOptions {
                sensitivity: 0.0,
                ..Default::default()
            },
        );
        let loose = detect_dust(
            &img,
            w,
            h,
            DustOptions {
                sensitivity: 1.0,
                ..Default::default()
            },
        );
        assert!(strict.len() <= loose.len());
    }

    #[test]
    fn merge_replaces_previous_dust_and_respects_manual_stamps() {
        let manual = HealSpot {
            id: "spot-1".to_owned(),
            target: [0.5, 0.5],
            source: [0.6, 0.5],
            radius: 0.03,
            feather: 0.4,
            opacity: 1.0,
            mode: HealMode::Clone,
        };
        let old_dust = HealSpot {
            id: "dust-1".to_owned(),
            target: [0.1, 0.1],
            ..manual.clone()
        };
        let d = |x: f32| DustSpot {
            center: [x, 0.2],
            radius: 0.01,
            contrast: 0.05,
            circularity: 0.9,
            ring_texture: 0.005,
            score: 1.0,
            source: [x + 0.05, 0.2],
        };
        let fresh: Vec<HealSpot> = [d(0.3), d(0.5), d(0.7)]
            .iter()
            .enumerate()
            .map(|(i, s)| s.to_heal_spot(i + 1))
            .collect();
        // A dust stamp on top of the manual stamp is skipped.
        let mut overlapping = fresh.clone();
        overlapping.push(HealSpot {
            target: [0.505, 0.5],
            ..fresh[0].clone()
        });
        let (merged, added) = merge_dust_into_heal_spots(&[manual.clone(), old_dust], &overlapping);
        assert_eq!(added, 3);
        assert_eq!(merged.len(), 4);
        assert_eq!(merged[0], manual);
        assert!(merged[1..].iter().all(|s| s.id.starts_with(DUST_ID_PREFIX)));
        assert_eq!(dust_stamps(&merged).len(), 3);
        // Capacity is never exceeded.
        let many: Vec<HealSpot> = (0..40)
            .map(|i| d(0.02 * i as f32).to_heal_spot(i))
            .collect();
        let (full, _) = merge_dust_into_heal_spots(&[manual], &many);
        assert_eq!(full.len(), MAX_HEAL_SPOTS);
    }
}
