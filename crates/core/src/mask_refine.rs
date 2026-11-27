//! Capture One-style **Refine Mask** (edge-aware guided filter) and per-mask **Feather**
//! (Gaussian blur) operating on `LAYER_MASK_TILE_SIZE²` (`512×512`) mask rasters.
//!
//! GPU ↔ CPU parity is guaranteed by construction: refinement is baked once on the CPU into a
//! [`MaskShape::RasterMask`] (exactly like AI masks), and feathering is applied inside
//! [`crate::layers::bake_layer_mask_atlas`], whose atlas is sampled identically by
//! `shaders/develop.wgsl` and `crates/decode/src/export.rs`.

use serde::{Deserialize, Serialize};

use crate::CoreError;
use crate::layers::{LAYER_MASK_TILE_SIZE, LayerMaskItem, MaskShape, evaluate_spatial_mask_shape};
use crate::magic_mask::MaskGuide;

/// Maximum per-mask feather (Gaussian sigma as a fraction of the image edge, `0.1` = 10%).
pub const MAX_MASK_FEATHER: f32 = 0.1;
/// Guided-filter radius bounds in mask-tile pixels (`512` px tile).
pub const REFINE_RADIUS_RANGE: (f32, f32) = (1.0, 32.0);
/// Guided-filter epsilon (edge-preservation regulariser) bounds on a `0..=1` luminance guide.
pub const REFINE_EPSILON_RANGE: (f32, f32) = (1e-5, 0.25);

/// Parameters of an edge-aware guided-filter mask refinement (He, Sun & Tang 2010).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RefineParams {
    /// Window radius in `512`-px mask-tile pixels (`1..=32`).
    pub radius: f32,
    /// Regulariser `ε` on the `0..=1` luminance guide (`1e-5..=0.25`); smaller = snappier edges.
    pub epsilon: f32,
}

impl Default for RefineParams {
    fn default() -> Self {
        Self {
            radius: 8.0,
            epsilon: 0.01,
        }
    }
}

impl RefineParams {
    pub fn sanitized(self) -> Self {
        let d = Self::default();
        let f = |v: f32, def: f32, (lo, hi): (f32, f32)| {
            if v.is_finite() { v.clamp(lo, hi) } else { def }
        };
        Self {
            radius: f(self.radius, d.radius, REFINE_RADIUS_RANGE),
            epsilon: f(self.epsilon, d.epsilon, REFINE_EPSILON_RANGE),
        }
    }
}

/// Clamps a feather amount into `0..=MAX_MASK_FEATHER` (non-finite → `0`).
#[inline]
pub fn sanitize_feather(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, MAX_MASK_FEATHER)
    } else {
        0.0
    }
}

/// Rasterises a spatial [`MaskShape`] (pre-inversion) into a `size × size` `f32` buffer sampled at
/// texel centres `u = x / (size - 1)` exactly like the atlas bake. Returns `None` for `LumaRange`
/// (a live per-pixel mask that has no fixed spatial raster).
pub fn rasterize_mask_shape(shape: &MaskShape, size: usize) -> Option<Vec<f32>> {
    if matches!(shape, MaskShape::LumaRange { .. }) || size == 0 {
        return None;
    }
    let denom = (size.max(2) - 1) as f32;
    let mut out = vec![0.0_f32; size * size];
    if let MaskShape::RasterMask { .. } = shape {
        // Decode once (never per pixel); undecodable rasters bake to an empty mask.
        let Some((rw, rh, bytes)) = shape.decode_raster_u8() else {
            return Some(out);
        };
        let (w, h) = (rw as usize, rh as usize);
        for y in 0..size {
            let v = y as f32 / denom;
            for x in 0..size {
                let u = x as f32 / denom;
                out[y * size + x] = bilinear_u8(&bytes, w, h, u, v);
            }
        }
        return Some(out);
    }
    for y in 0..size {
        let v = y as f32 / denom;
        for x in 0..size {
            let u = x as f32 / denom;
            out[y * size + x] = evaluate_spatial_mask_shape(shape, u, v);
        }
    }
    Some(out)
}

#[inline]
fn bilinear_u8(bytes: &[u8], w: usize, h: usize, u: f32, v: f32) -> f32 {
    if w == 0 || h == 0 || bytes.len() < w * h {
        return 0.0;
    }
    let fx = u.clamp(0.0, 1.0) * (w - 1) as f32;
    let fy = v.clamp(0.0, 1.0) * (h - 1) as f32;
    let x0 = fx.floor() as usize;
    let y0 = fy.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let tx = fx - x0 as f32;
    let ty = fy - y0 as f32;
    let g = |x: usize, y: usize| bytes[y * w + x] as f32 * (1.0 / 255.0);
    let a = g(x0, y0) + (g(x1, y0) - g(x0, y0)) * tx;
    let b = g(x0, y1) + (g(x1, y1) - g(x0, y1)) * tx;
    (a + (b - a) * ty).clamp(0.0, 1.0)
}

/// Mean box filter of radius `r` (window `(2r+1)²`, clamped & renormalised at borders) via a
/// summed-area table in `f64` (O(N) regardless of radius).
pub fn box_mean(src: &[f32], size: usize, r: usize) -> Vec<f32> {
    let n = size;
    let stride = n + 1;
    let mut sat = vec![0.0_f64; stride * stride];
    for y in 0..n {
        let mut row = 0.0_f64;
        for x in 0..n {
            row += src[y * n + x] as f64;
            sat[(y + 1) * stride + (x + 1)] = sat[y * stride + (x + 1)] + row;
        }
    }
    let mut out = vec![0.0_f32; n * n];
    for y in 0..n {
        let y0 = y.saturating_sub(r);
        let y1 = (y + r + 1).min(n);
        for x in 0..n {
            let x0 = x.saturating_sub(r);
            let x1 = (x + r + 1).min(n);
            let s = sat[y1 * stride + x1] - sat[y0 * stride + x1] - sat[y1 * stride + x0]
                + sat[y0 * stride + x0];
            let area = ((y1 - y0) * (x1 - x0)) as f64;
            out[y * n + x] = (s / area) as f32;
        }
    }
    out
}

/// Approximates a Gaussian blur of standard deviation `sigma_px` with three successive box
/// filters (Kovesi / Kutskir "boxes for Gauss"). Deterministic, O(N) per pass.
pub fn gaussian_blur(src: &[f32], size: usize, sigma_px: f32) -> Vec<f32> {
    if !(sigma_px.is_finite() && sigma_px > 0.05) || size == 0 {
        return src.to_vec();
    }
    let s = sigma_px as f64;
    let n_boxes = 3.0_f64;
    let w_ideal = (12.0 * s * s / n_boxes + 1.0).sqrt();
    let mut wl = w_ideal.floor() as i64;
    if wl % 2 == 0 {
        wl -= 1;
    }
    let wu = wl + 2;
    let m_ideal =
        (12.0 * s * s - n_boxes * (wl * wl) as f64 - 4.0 * n_boxes * wl as f64 - 3.0 * n_boxes)
            / (-4.0 * wl as f64 - 4.0);
    let m = m_ideal.round() as i64;
    let mut buf = src.to_vec();
    for i in 0..3 {
        let w = if i < m { wl } else { wu };
        let r = ((w.max(1) - 1) / 2) as usize;
        if r > 0 {
            buf = box_mean(&buf, size, r);
        }
    }
    buf
}

/// Feather (Gaussian blur) of a `LAYER_MASK_TILE_SIZE²` mask tile by `feather` (fraction of the
/// image edge, `0..=MAX_MASK_FEATHER`).
pub fn feather_tile(src: &[f32], size: usize, feather: f32) -> Vec<f32> {
    let f = sanitize_feather(feather);
    if f <= 0.0 {
        return src.to_vec();
    }
    let sigma = f * (size.max(2) - 1) as f32;
    let mut out = gaussian_blur(src, size, sigma);
    for v in &mut out {
        *v = v.clamp(0.0, 1.0);
    }
    out
}

/// Edge-aware guided filter (He et al.) of mask `p` against luminance guide `guide` (`0..=1`).
pub fn guided_filter(p: &[f32], guide: &[f32], size: usize, params: RefineParams) -> Vec<f32> {
    let prm = params.sanitized();
    let r = prm.radius.round().max(1.0) as usize;
    let eps = prm.epsilon;
    let n = size * size;
    let ip: Vec<f32> = (0..n).map(|i| guide[i] * p[i]).collect();
    let ii: Vec<f32> = (0..n).map(|i| guide[i] * guide[i]).collect();
    let mean_i = box_mean(guide, size, r);
    let mean_p = box_mean(p, size, r);
    let corr_ip = box_mean(&ip, size, r);
    let corr_ii = box_mean(&ii, size, r);
    let mut a = vec![0.0_f32; n];
    let mut b = vec![0.0_f32; n];
    for i in 0..n {
        let var_i = (corr_ii[i] - mean_i[i] * mean_i[i]).max(0.0);
        let cov_ip = corr_ip[i] - mean_i[i] * mean_p[i];
        a[i] = cov_ip / (var_i + eps);
        b[i] = mean_p[i] - a[i] * mean_i[i];
    }
    let mean_a = box_mean(&a, size, r);
    let mean_b = box_mean(&b, size, r);
    (0..n)
        .map(|i| (mean_a[i] * guide[i] + mean_b[i]).clamp(0.0, 1.0))
        .collect()
}

/// Refines a spatial mask item against the image luminance guide, returning a new item whose
/// shape is a baked `512×512` [`MaskShape::RasterMask`] (Capture One "Refine Mask" converts to a
/// pixel mask too). Combine op, inversion, enabled flag and feather are preserved; provenance
/// records the refinement parameters so the operation is reproducible from CLI/MCP.
pub fn refine_mask_item(
    item: &LayerMaskItem,
    guide: &MaskGuide,
    params: RefineParams,
) -> Result<LayerMaskItem, CoreError> {
    let size = LAYER_MASK_TILE_SIZE;
    let p = rasterize_mask_shape(&item.shape, size).ok_or_else(|| {
        CoreError::Validation(
            "Luma Range masks are live per-pixel masks and cannot be refined".to_owned(),
        )
    })?;
    let luma = guide.luma_grid(size);
    let q = guided_filter(&p, &luma, size, params);
    let bytes: Vec<u8> = q.iter().map(|v| (v * 255.0).round() as u8).collect();
    let mut out = item.clone();
    out.shape = MaskShape::from_raster_u8(size as u32, size as u32, &bytes);
    let mut prov = out.source.clone().unwrap_or_default();
    prov.refine = Some(params.sanitized());
    out.source = Some(prov);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn box_mean_and_gaussian_preserve_constant_and_mass() {
        let n = 64;
        let c = vec![0.4_f32; n * n];
        assert!(box_mean(&c, n, 5).iter().all(|v| (v - 0.4).abs() < 1e-6));
        assert!(
            gaussian_blur(&c, n, 6.0)
                .iter()
                .all(|v| (v - 0.4).abs() < 1e-5)
        );
        // Step edge gets softened symmetrically.
        let step: Vec<f32> = (0..n * n)
            .map(|i| if i % n < n / 2 { 1.0 } else { 0.0 })
            .collect();
        let blurred = feather_tile(&step, n, 0.05);
        let mid = blurred[10 * n + n / 2];
        assert!(mid > 0.2 && mid < 0.8, "mid={mid}");
        assert!(blurred[10 * n] > 0.99);
        assert!(blurred[10 * n + n - 1] < 0.01);
    }

    #[test]
    fn guided_filter_snaps_soft_mask_to_guide_edge() {
        let n = 64;
        // Guide: sharp vertical edge at x = 40. Mask: blurry edge centred at x = 32.
        let guide: Vec<f32> = (0..n * n)
            .map(|i| if i % n < 40 { 0.9 } else { 0.1 })
            .collect();
        let p: Vec<f32> = (0..n * n)
            .map(|i| {
                let x = (i % n) as f32;
                (1.0 - (x - 24.0) / 16.0).clamp(0.0, 1.0)
            })
            .collect();
        let q = guided_filter(
            &p,
            &guide,
            n,
            RefineParams {
                radius: 12.0,
                epsilon: 1e-4,
            },
        );
        // Across the guide edge the refined mask must jump far more than the input did.
        let row = 30 * n;
        let jump_in = p[row + 39] - p[row + 40];
        let jump_out = q[row + 39] - q[row + 40];
        assert!(jump_out > jump_in * 3.0, "in={jump_in} out={jump_out}");
        assert!(q.iter().all(|v| (0.0..=1.0).contains(v)));
    }

    #[test]
    fn refine_params_sanitize() {
        let p = RefineParams {
            radius: 1e9,
            epsilon: f32::NAN,
        }
        .sanitized();
        assert_eq!(p.radius, 32.0);
        assert_eq!(p.epsilon, RefineParams::default().epsilon);
        assert_eq!(sanitize_feather(f32::INFINITY), 0.0);
        assert_eq!(sanitize_feather(5.0), MAX_MASK_FEATHER);
    }
}
