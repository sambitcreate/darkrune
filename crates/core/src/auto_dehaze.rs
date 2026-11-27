//! Auto Dehaze — dark-channel-prior haze estimation solved against the real `dehaze` stage.
//!
//! The estimator emits an ordinary `dehaze` value (no new pixel stage). The haze density is the
//! perceptual median of the normalised dark channel (He et al. 2009) of the image **as it enters
//! the Dehaze stage** (stages 1–4: WB / exposure / tones / contrast / Levels). Density between a
//! typical haze-free photo and dense fog maps linearly onto the `0..=1` slider; the reported
//! after-metric is measured through `color_science::apply_dehaze` (GPU ↔ CPU parity with
//! `shaders/develop.wgsl`).

use serde::{Deserialize, Serialize};

use crate::{DevelopRecipe, auto_adjust::AnalysisImage, color_science::apply_dehaze};

/// Longest edge of the analysis grid (dark channel statistics are scale-robust).
const GRID_EDGE: usize = 192;
/// Dark-channel window radius in grid cells (`7×7` ≈ 3.6 % of the long edge).
const WINDOW_R: usize = 3;
/// Perceptual (gamma 2.2) median dark channel at or below which a photo is haze-free.
pub const HAZE_FREE_DARK_CHANNEL: f32 = 0.32;
/// Perceptual median dark channel of dense fog (maps to `dehaze = 1`).
pub const DENSE_FOG_DARK_CHANNEL: f32 = 0.75;

/// Auto Dehaze estimate.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DehazeEstimate {
    /// Absolute `dehaze` value to apply (`0..=1`).
    pub dehaze: f32,
    /// Perceptual median normalised dark channel before / after the estimated dehaze.
    pub haze_before: f32,
    pub haze_after: f32,
    /// Estimated atmospheric light (linear RGB, entering the Dehaze stage).
    pub airlight: [f32; 3],
    /// `true` when the haze density is at or beyond dense fog (`dehaze` clamped to 1).
    pub clamped: bool,
}

/// Recipe containing only the stages evaluated before Dehaze (1–4).
fn pre_dehaze_recipe(r: &DevelopRecipe) -> DevelopRecipe {
    DevelopRecipe {
        processing_mode: r.processing_mode,
        film_negative: r.film_negative,
        camera_profile: r.camera_profile.clone(),
        profile_strength: r.profile_strength,
        wb_preset: r.wb_preset,
        temperature: r.temperature,
        tint: r.tint,
        exposure: r.exposure,
        brightness: r.brightness,
        contrast: r.contrast,
        highlights: r.highlights,
        shadows: r.shadows,
        whites: r.whites,
        blacks: r.blacks,
        levels: r.levels,
        ..DevelopRecipe::default()
    }
}

struct HazeGrid {
    w: usize,
    h: usize,
    rgb: Vec<[f32; 3]>,
}

fn sample_grid(img: &AnalysisImage, recipe: &DevelopRecipe) -> Option<HazeGrid> {
    let (sw, sh) = (img.width as usize, img.height as usize);
    let need = sw.checked_mul(sh)?.checked_mul(4)?;
    if sw < 8 || sh < 8 || img.rgba16f.len() < need {
        return None;
    }
    let scale = (GRID_EDGE as f32 / sw.max(sh) as f32).min(1.0);
    let w = ((sw as f32 * scale).round() as usize).clamp(8, GRID_EDGE);
    let h = ((sh as f32 * scale).round() as usize).clamp(8, GRID_EDGE);
    let compiled = pre_dehaze_recipe(recipe).compile();
    let mut rgb = Vec::with_capacity(w * h);
    for y in 0..h {
        let sy = ((y as f32 + 0.5) * sh as f32 / h as f32) as usize;
        for x in 0..w {
            let sx = ((x as f32 + 0.5) * sw as f32 / w as f32) as usize;
            let i = (sy.min(sh - 1) * sw + sx.min(sw - 1)) * 4;
            let raw = [0, 1, 2].map(|c| {
                let v = img.rgba16f[i + c].to_f32();
                if v.is_finite() { v.max(0.0) } else { 0.0 }
            });
            let lin = compiled.evaluate_pre_advanced_color_linear(raw);
            rgb.push(lin.map(|c| if c.is_finite() { c.max(0.0) } else { 0.0 }));
        }
    }
    Some(HazeGrid { w, h, rgb })
}

/// Separable `(2R+1)²` minimum filter.
fn min_filter(w: usize, h: usize, src: &[f32]) -> Vec<f32> {
    let mut tmp = vec![0.0; w * h];
    for y in 0..h {
        for x in 0..w {
            let (x0, x1) = (x.saturating_sub(WINDOW_R), (x + WINDOW_R).min(w - 1));
            tmp[y * w + x] = src[y * w + x0..=y * w + x1]
                .iter()
                .copied()
                .fold(f32::INFINITY, f32::min);
        }
    }
    let mut out = vec![0.0; w * h];
    for y in 0..h {
        let (y0, y1) = (y.saturating_sub(WINDOW_R), (y + WINDOW_R).min(h - 1));
        for x in 0..w {
            out[y * w + x] = (y0..=y1)
                .map(|yy| tmp[yy * w + x])
                .fold(f32::INFINITY, f32::min);
        }
    }
    out
}

fn median(mut v: Vec<f32>) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    let mid = v.len() / 2;
    *v.select_nth_unstable_by(mid, f32::total_cmp).1
}

/// Perceptual median of the dark channel of `rgb / norm`.
fn haze_metric(g: &HazeGrid, rgb: &[[f32; 3]], norm: f32) -> f32 {
    let a = norm.max(1e-4);
    let dark: Vec<f32> = rgb
        .iter()
        .map(|p| (p[0].min(p[1]).min(p[2]) / a).clamp(0.0, 1.0))
        .collect();
    let dc = min_filter(g.w, g.h, &dark);
    median(dc).powf(1.0 / 2.2)
}

/// Estimates the `dehaze` value for the photo's dark-channel haze density (`0` when clear).
/// Returns `None` for flat / empty images where the prior is meaningless.
pub fn auto_dehaze(img: &AnalysisImage, recipe: &DevelopRecipe) -> Option<DehazeEstimate> {
    let g = sample_grid(img, recipe)?;
    let luma = |p: &[f32; 3]| 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];

    // Flat frames (uniform fog, black frames) carry no dark-channel structure.
    let lumas: Vec<f32> = g.rgb.iter().map(luma).collect();
    let n = lumas.len() as f32;
    let mean = lumas.iter().sum::<f32>() / n;
    let var = lumas.iter().map(|l| (l - mean) * (l - mean)).sum::<f32>() / n;
    if mean < 1e-3 || var.sqrt() / mean < 0.03 {
        return None;
    }

    // Atmospheric light: mean colour of the brightest 0.5 % of the dark channel.
    let mins: Vec<f32> = g.rgb.iter().map(|p| p[0].min(p[1]).min(p[2])).collect();
    let dc = min_filter(g.w, g.h, &mins);
    let mut order: Vec<usize> = (0..dc.len()).collect();
    order.sort_unstable_by(|&a, &b| dc[b].total_cmp(&dc[a]));
    let top = (order.len() / 200).max(1);
    let mut airlight = [0.0_f32; 3];
    for &i in &order[..top] {
        for (acc, c) in airlight.iter_mut().zip(g.rgb[i]) {
            *acc += c / top as f32;
        }
    }
    if airlight.iter().any(|c| !c.is_finite())
        || airlight.iter().copied().fold(0.0, f32::max) < 1e-3
    {
        return None;
    }

    // Normalise by the brighter of the airlight and the scene's p99 brightest channel so a
    // colourful clear scene (whose "airlight" is just its brightest dark patch) is not misread.
    let mut maxes: Vec<f32> = g.rgb.iter().map(|p| p[0].max(p[1]).max(p[2])).collect();
    let p99 = ((maxes.len() * 99) / 100).min(maxes.len() - 1);
    let bright = *maxes.select_nth_unstable_by(p99, f32::total_cmp).1;
    let norm = airlight.iter().copied().fold(bright, f32::max);
    let metric_at = |d: f32| -> f32 {
        if d <= 0.0 {
            return haze_metric(&g, &g.rgb, norm);
        }
        let out: Vec<[f32; 3]> = g.rgb.iter().map(|&p| apply_dehaze(p, d)).collect();
        let [r, gg, b] = apply_dehaze([norm; 3], d);
        haze_metric(&g, &out, r.max(gg).max(b))
    };

    let before = metric_at(0.0);
    let density =
        (before - HAZE_FREE_DARK_CHANNEL) / (DENSE_FOG_DARK_CHANNEL - HAZE_FREE_DARK_CHANNEL);
    let clamped = density >= 1.0;
    let dehaze = (density.clamp(0.0, 1.0) * 100.0).round() / 100.0;
    let after = metric_at(dehaze);
    Some(DehazeEstimate {
        dehaze,
        haze_before: before,
        haze_after: after,
        airlight,
        clamped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use half::f16;

    /// Colourful, shadow-rich synthetic scene (saturated patches + dark gaps).
    fn scene(w: u32, h: u32) -> Vec<[f32; 3]> {
        let palette = [
            [0.55, 0.06, 0.03],
            [0.04, 0.35, 0.06],
            [0.03, 0.08, 0.50],
            [0.60, 0.45, 0.02],
            [0.02, 0.02, 0.02],
            [0.40, 0.03, 0.35],
        ];
        let mut px = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                let cell = ((x / 24) + 3 * (y / 24)) as usize % palette.len();
                let shade = 0.6 + 0.4 * ((x as f32 * 0.07).sin() * (y as f32 * 0.05).cos()).abs();
                px.push(palette[cell].map(|c| c * shade));
            }
        }
        px
    }

    fn hazed(px: &[[f32; 3]], t: f32) -> Vec<[f32; 3]> {
        let a = [0.78, 0.80, 0.84];
        px.iter()
            .map(|p| [0, 1, 2].map(|c| p[c] * t + a[c] * (1.0 - t)))
            .collect()
    }

    fn rgba(px: &[[f32; 3]]) -> Vec<f16> {
        px.iter()
            .flat_map(|p| [p[0], p[1], p[2], 1.0])
            .map(f16::from_f32)
            .collect()
    }

    fn estimate(px: &[[f32; 3]], w: u32, h: u32, recipe: &DevelopRecipe) -> Option<DehazeEstimate> {
        let buf = rgba(px);
        auto_dehaze(
            &AnalysisImage {
                width: w,
                height: h,
                rgba16f: &buf,
            },
            recipe,
        )
    }

    #[test]
    fn clear_scene_needs_no_dehaze() {
        let (w, h) = (240, 160);
        let est = estimate(&scene(w, h), w, h, &DevelopRecipe::default()).expect("estimate");
        assert_eq!(est.dehaze, 0.0, "{est:?}");
        assert!(est.haze_before <= HAZE_FREE_DARK_CHANNEL, "{est:?}");
    }

    #[test]
    fn hazy_scene_gets_monotonic_dehaze_that_lowers_the_dark_channel() {
        let (w, h) = (240, 160);
        let clear = scene(w, h);
        let r = DevelopRecipe::default();
        let light = estimate(&hazed(&clear, 0.85), w, h, &r).expect("light haze");
        let heavy = estimate(&hazed(&clear, 0.6), w, h, &r).expect("heavy haze");
        assert!(light.dehaze > 0.05, "{light:?}");
        assert!(heavy.dehaze > light.dehaze, "{light:?} vs {heavy:?}");
        for est in [light, heavy] {
            assert!(est.haze_after < est.haze_before, "{est:?}");
            assert!((0.0..=1.0).contains(&est.dehaze));
            assert!(est.airlight.iter().all(|c| *c > 0.1), "{est:?}");
        }
        // Exposure upstream of Dehaze is honoured (the metric is exposure-normalised).
        let brighter = DevelopRecipe {
            exposure: 0.5,
            ..DevelopRecipe::default()
        };
        let lit = estimate(&hazed(&clear, 0.85), w, h, &brighter).expect("exposed");
        assert!(
            (lit.dehaze - light.dehaze).abs() < 0.12,
            "{lit:?} vs {light:?}"
        );
    }

    #[test]
    fn flat_or_invalid_frames_are_rejected() {
        let flat = vec![[0.7, 0.7, 0.72]; 64 * 64];
        assert!(estimate(&flat, 64, 64, &DevelopRecipe::default()).is_none());
        let black = vec![[0.0; 3]; 64 * 64];
        assert!(estimate(&black, 64, 64, &DevelopRecipe::default()).is_none());
        let short = rgba(&flat[..10]);
        assert!(
            auto_dehaze(
                &AnalysisImage {
                    width: 64,
                    height: 64,
                    rgba16f: &short,
                },
                &DevelopRecipe::default(),
            )
            .is_none()
        );
    }
}
