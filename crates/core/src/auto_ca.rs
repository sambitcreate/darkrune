//! Auto CA Analyze — lateral chromatic aberration estimation solved against the real
//! `lens.chromatic_aberration` model (no new pixel stage).
//!
//! The lens stage (`crates/decode/src/export.rs::sample_bilinear_rgba16f_lens`, mirrored in
//! `shaders/develop.wgsl`) samples red at `0.5 + d·(1 + k)` and blue at `0.5 + d·(1 − k)` around
//! the frame centre, with `k = chromatic_aberration · 0.008`. This module searches the radial
//! scale that best aligns red and blue edges to green (zero-mean normalised cross-correlation
//! over high-gradient pixels), then converts the two scales to one slider value.

use serde::{Deserialize, Serialize};

use crate::auto_adjust::AnalysisImage;

/// `lens.chromatic_aberration` = `1` corresponds to this radial scale offset.
pub const CA_SCALE_PER_UNIT: f32 = 0.008;
/// Edge samples used for the correlation search (bounds runtime on large buffers).
const MAX_SAMPLES: usize = 60_000;
/// Minimum peak correlation for a channel to be trusted.
const MIN_NCC: f32 = 0.6;

/// Auto CA Analyze estimate.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CaEstimate {
    /// Absolute `lens.chromatic_aberration` value to apply (`-1..=1`).
    pub chromatic_aberration: f32,
    /// Best red / blue radial sampling scale relative to green (`1.0` = aligned).
    pub red_scale: f32,
    pub blue_scale: f32,
    /// Peak zero-mean NCC of red / blue against green at the best scale.
    pub red_ncc: f32,
    pub blue_ncc: f32,
    pub edge_samples: usize,
    /// `true` when the measured fringing exceeds the slider range.
    pub clamped: bool,
}

struct Sampler<'a> {
    img: &'a AnalysisImage<'a>,
}

impl Sampler<'_> {
    fn texel(&self, x: usize, y: usize, c: usize) -> f32 {
        let v = self.img.rgba16f[(y * self.img.width as usize + x) * 4 + c].to_f32();
        if v.is_finite() { v.max(0.0) } else { 0.0 }
    }

    /// Bilinear channel `c` at source UV, perceptual (`sqrt`) so edges weigh evenly.
    fn at(&self, u: f32, v: f32, c: usize) -> f32 {
        let (w, h) = (self.img.width as usize, self.img.height as usize);
        let fx = (u * w as f32 - 0.5).clamp(0.0, (w - 1) as f32);
        let fy = (v * h as f32 - 0.5).clamp(0.0, (h - 1) as f32);
        let (x0, y0) = (fx.floor() as usize, fy.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
        let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
        let a = self.texel(x0, y0, c) * (1.0 - tx) + self.texel(x1, y0, c) * tx;
        let b = self.texel(x0, y1, c) * (1.0 - tx) + self.texel(x1, y1, c) * tx;
        (a * (1.0 - ty) + b * ty).sqrt()
    }
}

/// Zero-mean normalised cross-correlation.
fn ncc(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len() as f32;
    let (ma, mb) = (a.iter().sum::<f32>() / n, b.iter().sum::<f32>() / n);
    let (mut sab, mut saa, mut sbb) = (0.0_f32, 0.0_f32, 0.0_f32);
    for (x, y) in a.iter().zip(b) {
        let (dx, dy) = (x - ma, y - mb);
        sab += dx * dy;
        saa += dx * dx;
        sbb += dy * dy;
    }
    if saa <= 1e-12 || sbb <= 1e-12 {
        0.0
    } else {
        sab / (saa * sbb).sqrt()
    }
}

/// Best radial scale for channel `c` against green over the sample points, with parabolic
/// sub-step refinement. Returns `(scale, peak_ncc)`.
fn best_scale(s: &Sampler, pts: &[[f32; 2]], green: &[f32], c: usize) -> (f32, f32) {
    // Coarse-to-fine search over ±1.5 slider units of radial scale.
    let range = 1.5 * CA_SCALE_PER_UNIT;
    let score = |scale: f32| -> f32 {
        let ch: Vec<f32> = pts
            .iter()
            .map(|&[u, v]| s.at(0.5 + (u - 0.5) * scale, 0.5 + (v - 0.5) * scale, c))
            .collect();
        ncc(&ch, green)
    };
    let mut center = 1.0_f32;
    let mut step = range / 12.0;
    let mut best = (center, score(center));
    for _ in 0..3 {
        let mut local = best;
        for i in -12..=12 {
            let sc = center + i as f32 * step;
            if (sc - 1.0).abs() > range + 1e-6 {
                continue;
            }
            let v = score(sc);
            if v > local.1 {
                local = (sc, v);
            }
        }
        best = local;
        center = best.0;
        step /= 6.0;
    }
    // Parabolic refinement around the final step.
    let (l, r) = (score(center - step), score(center + step));
    let denom = l - 2.0 * best.1 + r;
    if denom < -1e-9 {
        let off = (0.5 * (l - r) / denom).clamp(-1.0, 1.0);
        center += off * step;
    }
    (center, best.1)
}

/// Estimates `lens.chromatic_aberration` from lateral red/blue fringing in the source buffer.
/// Returns `None` when there are too few edges or the colour channels are not edge-correlated.
pub fn auto_ca(img: &AnalysisImage) -> Option<CaEstimate> {
    let (w, h) = (img.width as usize, img.height as usize);
    let need = w.checked_mul(h)?.checked_mul(4)?;
    if w < 32 || h < 32 || img.rgba16f.len() < need {
        return None;
    }
    let s = Sampler { img };

    // Candidate edge pixels: strong green gradient, radial component dominant, away from the
    // centre (lateral CA vanishes there) and the border (search window must stay inside).
    let stride = ((w * h) as f32 / (4.0 * MAX_SAMPLES as f32))
        .sqrt()
        .max(1.0) as usize;
    let mut cand: Vec<(f32, [f32; 2])> = Vec::new();
    let margin = (w.max(h) / 40).max(2);
    for y in (margin..h - margin).step_by(stride) {
        for x in (margin..w - margin).step_by(stride) {
            let g = |xx: usize, yy: usize| s.texel(xx, yy, 1).sqrt();
            let gx = g(x + 1, y) - g(x - 1, y);
            let gy = g(x, y + 1) - g(x, y - 1);
            let mag = (gx * gx + gy * gy).sqrt();
            // Pixel corners: green is then bilinear-blurred like the rescaled red/blue samples,
            // which removes the interpolation bias toward `scale = 1`.
            let (u, v) = ((x as f32 + 1.0) / w as f32, (y as f32 + 1.0) / h as f32);
            let (du, dv) = ((u - 0.5) * w as f32, (v - 0.5) * h as f32);
            let rad = (du * du + dv * dv).sqrt();
            if rad < 0.25 * 0.5 * w.max(h) as f32 || mag < 0.04 {
                continue;
            }
            let radial = (gx * du + gy * dv).abs() / (mag * rad);
            if radial > 0.5 {
                cand.push((mag * radial, [u, v]));
            }
        }
    }
    if cand.len() < 200 {
        return None;
    }
    cand.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
    cand.truncate(MAX_SAMPLES);
    let pts: Vec<[f32; 2]> = cand.iter().map(|c| c.1).collect();
    let green: Vec<f32> = pts.iter().map(|&[u, v]| s.at(u, v, 1)).collect();

    let (red_scale, red_ncc) = best_scale(&s, &pts, &green, 0);
    let (blue_scale, blue_ncc) = best_scale(&s, &pts, &green, 2);
    // `1 + k` aligns red, `1 − k` aligns blue; average the trusted channels.
    let mut ks = Vec::with_capacity(2);
    if red_ncc >= MIN_NCC {
        ks.push(red_scale - 1.0);
    }
    if blue_ncc >= MIN_NCC {
        ks.push(1.0 - blue_scale);
    }
    if ks.is_empty() {
        return None;
    }
    let k = ks.iter().sum::<f32>() / ks.len() as f32;
    let raw = k / CA_SCALE_PER_UNIT;
    let clamped = raw.abs() > 1.0;
    let chromatic_aberration = (raw.clamp(-1.0, 1.0) * 100.0).round() / 100.0;
    Some(CaEstimate {
        chromatic_aberration,
        red_scale,
        blue_scale,
        red_ncc,
        blue_ncc,
        edge_samples: pts.len(),
        clamped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use half::f16;

    /// Grey radial-and-tangential pattern with soft edges; red/blue rendered magnified by
    /// `m_r` / `m_b` about the centre (lateral CA).
    fn fringed(w: u32, h: u32, m_r: f32, m_b: f32) -> Vec<f16> {
        let pattern = |u: f32, v: f32| -> f32 {
            let (x, y) = ((u - 0.5) * w as f32, (v - 0.5) * h as f32);
            let r = (x * x + y * y).sqrt();
            let a = y.atan2(x);
            let rings = (r * 0.11).sin();
            let spokes = (a * 12.0).sin();
            let t = (2.5 * rings * spokes.signum()).tanh();
            0.05 + 0.6 * (0.5 + 0.5 * t)
        };
        let mut buf = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let u = (x as f32 + 0.5) / w as f32;
                let v = (y as f32 + 0.5) / h as f32;
                let at = |m: f32| pattern(0.5 + (u - 0.5) / m, 0.5 + (v - 0.5) / m);
                buf.extend([at(m_r), at(1.0), at(m_b), 1.0].map(f16::from_f32));
            }
        }
        buf
    }

    fn run(w: u32, h: u32, buf: &[f16]) -> Option<CaEstimate> {
        auto_ca(&AnalysisImage {
            width: w,
            height: h,
            rgba16f: buf,
        })
    }

    #[test]
    fn recovers_lateral_ca_sign_and_magnitude() {
        let (w, h) = (480, 320);
        for want in [0.5_f32, -0.35] {
            let k = want * CA_SCALE_PER_UNIT;
            let buf = fringed(w, h, 1.0 + k, 1.0 - k);
            let est = run(w, h, &buf).expect("estimate");
            assert!(
                (est.chromatic_aberration - want).abs() < 0.05,
                "want {want}: {est:?}"
            );
            assert!(est.red_ncc > 0.9 && est.blue_ncc > 0.9, "{est:?}");
        }
    }

    #[test]
    fn aligned_channels_need_no_correction() {
        let (w, h) = (480, 320);
        let est = run(w, h, &fringed(w, h, 1.0, 1.0)).expect("estimate");
        assert!(est.chromatic_aberration.abs() < 0.05, "{est:?}");
        assert!(!est.clamped);
    }

    #[test]
    fn flat_and_undersized_frames_are_rejected() {
        let flat = vec![f16::from_f32(0.4); 128 * 96 * 4];
        assert!(run(128, 96, &flat).is_none());
        assert!(run(128, 96, &flat[..100]).is_none());
        assert!(run(16, 16, &flat[..16 * 16 * 4]).is_none());
    }
}
