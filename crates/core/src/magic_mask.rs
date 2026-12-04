//! Capture One 16.x-style **Magic Brush**: click a seed point and select the region of similar
//! colour (CIEDE2000 ΔE tolerance in CIE L\*a\*b\*), either as a contiguous flood fill or a
//! global colour select, rasterised into a `512×512` mask tile.
//!
//! Like AI masks, the result is baked once on the CPU into a [`MaskShape::RasterMask`] so the GPU
//! viewer (`shaders/develop.wgsl`) and every CPU export (`crates/decode/src/export.rs`) sample the
//! very same atlas bytes (bit-exact parity). The seed/tolerance parameters are persisted in
//! [`LayerMaskItem::source`] so CLI/MCP can re-create the mask deterministically from the image:
//! the same [`MaskGuide`] + [`MagicMaskParams`] always yields the same bytes.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use crate::CoreError;
use crate::analysis::ciede2000;
use crate::layers::{
    AdjustmentLayer, BrushDab, LAYER_MASK_TILE_SIZE, LayerMaskItem, MAX_BRUSH_DABS_PER_MASK,
    MaskCombineOp, MaskShape,
};
use crate::mask_refine::RefineParams;

/// Magic Brush ΔE00 tolerance bounds (`1..=100`).
pub const MAGIC_TOLERANCE_RANGE: (f32, f32) = (1.0, 100.0);
/// Default Magic Brush ΔE00 tolerance.
pub const MAGIC_DEFAULT_TOLERANCE: f32 = 12.0;

/// Parametric record of how a mask item was generated or refined, so CLI/MCP/GUI can explain and
/// reproduce it. Purely informational for rendering (the baked raster is authoritative).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MaskProvenance {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub magic: Option<MagicMaskParams>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refine: Option<RefineParams>,
    /// Edge-aware Auto Mask brush record (tolerance + every dab painted into this raster).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_brush: Option<AutoBrushRecord>,
}

/// Parametric record of Auto Mask brush dabs painted into a raster mask item.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AutoBrushRecord {
    /// CIEDE2000 similarity tolerance used for every dab.
    pub tolerance: f32,
    /// Dabs in paint order (capped at `MAX_BRUSH_DABS_PER_MASK`).
    #[serde(default)]
    pub dabs: Vec<BrushDab>,
}

/// Magic Brush parameters.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MagicMaskParams {
    /// Seed point in normalized source-image UV (`0..=1`).
    pub seed: [f32; 2],
    /// CIEDE2000 colour-difference tolerance (`1..=100`).
    pub tolerance: f32,
    /// `true` = contiguous flood fill from the seed; `false` = global colour select.
    #[serde(default = "default_true")]
    pub contiguous: bool,
}

const fn default_true() -> bool {
    true
}

impl Default for MagicMaskParams {
    fn default() -> Self {
        Self {
            seed: [0.5, 0.5],
            tolerance: MAGIC_DEFAULT_TOLERANCE,
            contiguous: true,
        }
    }
}

impl MagicMaskParams {
    pub fn sanitized(self) -> Self {
        let c01 = |v: f32| {
            if v.is_finite() {
                v.clamp(0.0, 1.0)
            } else {
                0.5
            }
        };
        let (lo, hi) = MAGIC_TOLERANCE_RANGE;
        Self {
            seed: [c01(self.seed[0]), c01(self.seed[1])],
            tolerance: if self.tolerance.is_finite() {
                self.tolerance.clamp(lo, hi)
            } else {
                MAGIC_DEFAULT_TOLERANCE
            },
            contiguous: self.contiguous,
        }
    }
}

/// Downscaled `size × size` CIE L\*a\*b\* (D65) guide grid of the *source* (pre-develop, scene
/// linear sRGB) image in normalized UV space, used by Magic Brush and Refine Mask.
#[derive(Clone, Debug, PartialEq)]
pub struct MaskGuide {
    pub size: usize,
    /// Row-major Lab triples (`L` in `0..=100`).
    pub lab: Vec<[f32; 3]>,
}

/// Converts scene-linear sRGB (D65) to CIE L\*a\*b\* (negatives/non-finite clamp to `0`).
pub fn linear_srgb_to_lab(rgb: [f32; 3]) -> [f32; 3] {
    let c = |v: f32| if v.is_finite() { v.max(0.0) } else { 0.0 };
    let (r, g, b) = (c(rgb[0]), c(rgb[1]), c(rgb[2]));
    let x = (0.412_456_4 * r + 0.357_576_1 * g + 0.180_437_5 * b) / 0.950_47;
    let y = 0.212_672_9 * r + 0.715_152_2 * g + 0.072_175_0 * b;
    let z = (0.019_333_9 * r + 0.119_192 * g + 0.950_304_1 * b) / 1.088_83;
    fn f(t: f32) -> f32 {
        const D: f32 = 6.0 / 29.0;
        if t > D * D * D {
            t.cbrt()
        } else {
            t / (3.0 * D * D) + 4.0 / 29.0
        }
    }
    let (fx, fy, fz) = (f(x), f(y), f(z));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

impl MaskGuide {
    /// Box-averages a `width × height` scene-linear RGB image (read through `pixel(x, y)`) into a
    /// `size × size` Lab grid. Deterministic for a given source image.
    pub fn from_linear_rgb(
        width: usize,
        height: usize,
        size: usize,
        pixel: impl Fn(usize, usize) -> [f32; 3],
    ) -> Self {
        let size = size.max(1);
        let mut lab = vec![[0.0_f32; 3]; size * size];
        if width == 0 || height == 0 {
            return Self { size, lab };
        }
        for gy in 0..size {
            let y0 = gy * height / size;
            let y1 = ((gy + 1) * height / size).max(y0 + 1).min(height);
            for gx in 0..size {
                let x0 = gx * width / size;
                let x1 = ((gx + 1) * width / size).max(x0 + 1).min(width);
                let mut acc = [0.0_f64; 3];
                for y in y0..y1 {
                    for x in x0..x1 {
                        let p = pixel(x, y);
                        for k in 0..3 {
                            acc[k] += if p[k].is_finite() {
                                p[k].max(0.0) as f64
                            } else {
                                0.0
                            };
                        }
                    }
                }
                let n = ((y1 - y0) * (x1 - x0)) as f64;
                lab[gy * size + gx] = linear_srgb_to_lab([
                    (acc[0] / n) as f32,
                    (acc[1] / n) as f32,
                    (acc[2] / n) as f32,
                ]);
            }
        }
        Self { size, lab }
    }

    /// Nearest-cell Lab lookup at normalized UV.
    #[inline]
    pub fn cell_index(&self, u: f32, v: f32) -> usize {
        let s = self.size;
        let x = ((u.clamp(0.0, 1.0) * (s - 1) as f32).round() as usize).min(s - 1);
        let y = ((v.clamp(0.0, 1.0) * (s - 1) as f32).round() as usize).min(s - 1);
        y * s + x
    }

    /// Resampled `out × out` luminance (`L / 100`, `0..=1`) grid at mask-tile texel centres.
    pub fn luma_grid(&self, out: usize) -> Vec<f32> {
        let denom = (out.max(2) - 1) as f32;
        let mut g = vec![0.0_f32; out * out];
        for y in 0..out {
            for x in 0..out {
                let i = self.cell_index(x as f32 / denom, y as f32 / denom);
                g[y * out + x] = (self.lab[i][0] / 100.0).clamp(0.0, 1.0);
            }
        }
        g
    }

    /// Mean Lab over the 3×3 cell neighbourhood of `uv` (robust seed colour).
    pub fn seed_lab(&self, uv: [f32; 2]) -> [f32; 3] {
        let s = self.size as isize;
        let c = self.cell_index(uv[0], uv[1]) as isize;
        let (cx, cy) = (c % s, c / s);
        let mut acc = [0.0_f32; 3];
        let mut n = 0.0_f32;
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (x, y) = ((cx + dx).clamp(0, s - 1), (cy + dy).clamp(0, s - 1));
                let p = self.lab[(y * s + x) as usize];
                for k in 0..3 {
                    acc[k] += p[k];
                }
                n += 1.0;
            }
        }
        [acc[0] / n, acc[1] / n, acc[2] / n]
    }
}

#[inline]
fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Computes the Magic Brush selection as `LAYER_MASK_TILE_SIZE²` R8 bytes. Pixels within
/// `0.8·tol` ΔE00 of the seed colour are fully selected, fading smoothly to `0` at `1.2·tol`.
/// With `contiguous`, only cells 4-connected to the seed through non-zero weights are kept.
pub fn compute_magic_mask(guide: &MaskGuide, params: MagicMaskParams) -> Vec<u8> {
    let p = params.sanitized();
    let out = LAYER_MASK_TILE_SIZE;
    let denom = (out - 1) as f32;
    let seed = guide.seed_lab(p.seed);
    let (lo, hi) = (p.tolerance * 0.8, p.tolerance * 1.2);

    // Weight per guide cell (computed once per cell; reused for every output texel).
    let cell_w: Vec<f32> = guide
        .lab
        .iter()
        .map(|&lab| 1.0 - smoothstep(lo, hi, ciede2000(seed, lab)))
        .collect();

    let mut w = vec![0.0_f32; out * out];
    for y in 0..out {
        for x in 0..out {
            w[y * out + x] = cell_w[guide.cell_index(x as f32 / denom, y as f32 / denom)];
        }
    }

    if p.contiguous {
        let sx = ((p.seed[0] * denom).round() as usize).min(out - 1);
        let sy = ((p.seed[1] * denom).round() as usize).min(out - 1);
        let mut keep = vec![false; out * out];
        let mut q = VecDeque::new();
        let s = sy * out + sx;
        keep[s] = true;
        q.push_back(s);
        while let Some(i) = q.pop_front() {
            let (x, y) = (i % out, i / out);
            let mut visit = |j: usize| {
                if !keep[j] && w[j] > 0.0 {
                    keep[j] = true;
                    q.push_back(j);
                }
            };
            if x > 0 {
                visit(i - 1);
            }
            if x + 1 < out {
                visit(i + 1);
            }
            if y > 0 {
                visit(i - out);
            }
            if y + 1 < out {
                visit(i + out);
            }
        }
        for (v, k) in w.iter_mut().zip(&keep) {
            if !*k {
                *v = 0.0;
            }
        }
        // The seed texel is always selected.
        w[s] = w[s].max(1.0);
    }
    w.iter()
        .map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
        .collect()
}

/// Builds a ready-to-push Magic Brush [`LayerMaskItem`] (`Add` or `Subtract`).
pub fn magic_mask_item(
    guide: &MaskGuide,
    params: MagicMaskParams,
    subtract: bool,
    feather: f32,
) -> LayerMaskItem {
    let p = params.sanitized();
    let bytes = compute_magic_mask(guide, p);
    let size = LAYER_MASK_TILE_SIZE as u32;
    let mut item = LayerMaskItem::new(MaskShape::from_raster_u8(size, size, &bytes));
    item.op = if subtract {
        MaskCombineOp::Subtract
    } else {
        MaskCombineOp::Add
    };
    item.feather = crate::mask_refine::sanitize_feather(feather);
    item.source = Some(MaskProvenance {
        magic: Some(p),
        refine: None,
        auto_brush: None,
    });
    item
}

/// Upper bound on the dab × texel evaluations one Auto Mask request may cost (≈ 64 dabs that
/// each cover the whole mask tile). Each evaluation is a CIEDE2000 colour difference, so the
/// cap keeps a single MCP / CLI / GUI request well under a second instead of ~10 s.
pub const MAX_AUTO_BRUSH_TEXELS: usize = 64 * LAYER_MASK_TILE_SIZE * LAYER_MASK_TILE_SIZE;

/// Dab × texel evaluations `dabs` would cost (sum of each sanitized dab's clipped bounding box).
pub fn auto_brush_cost(dabs: &[BrushDab]) -> usize {
    let denom = (LAYER_MASK_TILE_SIZE - 1) as f32;
    dabs.iter()
        .map(|d| d.sanitized())
        .map(|d| {
            let span = |c: f32| {
                let a = ((c - d.radius) * denom).floor().max(0.0) as usize;
                let b = ((c + d.radius) * denom).ceil().min(denom) as usize;
                b.saturating_sub(a) + 1
            };
            span(d.x) * span(d.y)
        })
        .fold(0usize, usize::saturating_add)
}

/// Rejects an untrusted (CLI / MCP) Auto Mask request whose cost exceeds
/// [`MAX_AUTO_BRUSH_TEXELS`]. The GUI does not call this: a user's own drag is never dropped.
pub fn validate_auto_brush_budget(dabs: &[BrushDab]) -> Result<(), CoreError> {
    let cost = auto_brush_cost(dabs);
    if cost > MAX_AUTO_BRUSH_TEXELS {
        return Err(CoreError::Validation(format!(
            "Auto Mask request covers {cost} dab×texel evaluations (limit {MAX_AUTO_BRUSH_TEXELS}, about 64 full-frame dabs); send fewer or smaller dabs per call"
        )));
    }
    Ok(())
}

/// `true` when the CIEDE2000 lightness term alone, `|ΔL'| / S_L`, exceeds `bound`. The full
/// ΔE00² is that term squared plus a chroma/hue quadratic form that is never negative
/// (`|R_T| ≤ 2`, so `ΔC² + ΔH² + R_T·ΔC·ΔH ≥ (|ΔC| − |ΔH|)²`), making this an exact lower bound.
#[inline]
fn lightness_alone_exceeds(a: [f32; 3], b: [f32; 3], bound: f64) -> bool {
    let (l1, l2) = (f64::from(a[0]), f64::from(b[0]));
    let d_l = (l2 - l1).abs();
    if d_l <= bound {
        return false;
    }
    let l50_sq = (0.5 * (l1 + l2) - 50.0).powi(2);
    let s_l = 1.0 + (0.015 * l50_sq) / (20.0 + l50_sq).sqrt();
    d_l / s_l > bound
}

/// Paints edge-aware **Auto Mask** brush dabs into a `LAYER_MASK_TILE_SIZE²` `f32` raster:
/// each dab's falloff weight is multiplied by the colour similarity (CIEDE2000 vs the Lab colour
/// under the dab centre, full within `0.8·tol`, zero beyond `1.2·tol`), then composited exactly
/// like regular brush dabs (`erase` multiplies down). Deterministic for a given guide.
pub fn paint_auto_brush(raster: &mut [f32], guide: &MaskGuide, dabs: &[BrushDab], tolerance: f32) {
    let n = LAYER_MASK_TILE_SIZE;
    if raster.len() != n * n {
        return;
    }
    let tol = MagicMaskParams {
        tolerance,
        ..MagicMaskParams::default()
    }
    .sanitized()
    .tolerance;
    let (lo, hi) = (tol * 0.8, tol * 1.2);
    // Margin keeps the lightness early-out exact despite f64→f32 rounding in `ciede2000`.
    let skip_above = f64::from(hi) * (1.0 + 1e-4) + 1e-4;
    let denom = (n - 1) as f32;
    // (dab, centre Lab, x0, x1, y0, y1, inner radius), prepared once in paint order.
    type PreparedDab = (BrushDab, [f32; 3], usize, usize, usize, usize, f32);
    let prep: Vec<PreparedDab> = dabs
        .iter()
        .map(|d| d.sanitized())
        .map(|d| {
            let center = guide.seed_lab([d.x, d.y]);
            let x0 = ((d.x - d.radius) * denom).floor().max(0.0) as usize;
            let x1 = ((d.x + d.radius) * denom).ceil().min(denom) as usize;
            let y0 = ((d.y - d.radius) * denom).floor().max(0.0) as usize;
            let y1 = ((d.y + d.radius) * denom).ceil().min(denom) as usize;
            (d, center, x0, x1, y0, y1, d.radius * d.hardness)
        })
        .collect();
    // Row-major: every texel still receives the dabs in paint order, so splitting the rows
    // across threads is bit-identical to the sequential dab-major loop (CIEDE2000 per texel
    // dominates: ~90 s single-threaded for 1024 maximum-radius dabs).
    let paint_rows = |first_row: usize, rows: &mut [f32]| {
        for (ry, row) in rows.chunks_mut(n).enumerate() {
            let y = first_row + ry;
            let v = y as f32 / denom;
            for &(d, center, x0, x1, y0, y1, inner) in &prep {
                if y < y0 || y > y1 {
                    continue;
                }
                for (x, acc) in row.iter_mut().enumerate().take(x1 + 1).skip(x0) {
                    let u = x as f32 / denom;
                    let dist = (u - d.x).hypot(v - d.y);
                    if dist >= d.radius {
                        continue;
                    }
                    let lab = guide.lab[guide.cell_index(u, v)];
                    let sim = if lightness_alone_exceeds(center, lab, skip_above) {
                        // Exact: ΔE00 ≥ |ΔL'|/S_L ≥ hi, so `smoothstep` saturates and sim is 0.
                        0.0
                    } else {
                        1.0 - smoothstep(lo, hi, ciede2000(center, lab))
                    };
                    let w = (1.0 - smoothstep(inner, d.radius, dist)) * d.opacity * sim;
                    if d.erase {
                        *acc *= 1.0 - w;
                    } else {
                        *acc = 1.0 - (1.0 - *acc) * (1.0 - w);
                    }
                }
            }
        }
    };
    let threads = std::thread::available_parallelism()
        .map_or(1, |t| t.get())
        .clamp(1, 16);
    if threads == 1 || prep.len() < 2 {
        paint_rows(0, raster);
        return;
    }
    let band = n.div_ceil(threads);
    std::thread::scope(|s| {
        for (i, chunk) in raster.chunks_mut(band * n).enumerate() {
            let paint = &paint_rows;
            s.spawn(move || paint(i * band, chunk));
        }
    });
}

/// Applies Auto Mask brush `dabs` to `layer`: paints into the layer's existing Auto Mask raster
/// item (last one with `source.auto_brush`) or appends a new one. Returns the mask index.
pub fn apply_auto_brush(
    layer: &mut AdjustmentLayer,
    guide: &MaskGuide,
    dabs: &[BrushDab],
    tolerance: f32,
) -> Result<usize, CoreError> {
    let n = LAYER_MASK_TILE_SIZE;
    // Record the tolerance actually used (a raw NaN would serialise as `null` and corrupt the
    // sidecar on reload).
    let tolerance = MagicMaskParams {
        tolerance,
        ..MagicMaskParams::default()
    }
    .sanitized()
    .tolerance;
    let existing = layer.masks.iter().rposition(|m| {
        matches!(m.shape, MaskShape::RasterMask { .. })
            && m.source.as_ref().is_some_and(|p| p.auto_brush.is_some())
    });
    let idx = match existing {
        Some(i) => i,
        None => {
            if layer.masks.len() >= crate::layers::MAX_MASKS_PER_LAYER {
                return Err(CoreError::Validation(format!(
                    "Layer already has the maximum {} masks",
                    crate::layers::MAX_MASKS_PER_LAYER
                )));
            }
            let mut item = LayerMaskItem::new(MaskShape::from_raster_u8(
                n as u32,
                n as u32,
                &vec![0; n * n],
            ));
            item.source = Some(MaskProvenance {
                auto_brush: Some(AutoBrushRecord {
                    tolerance,
                    dabs: Vec::new(),
                }),
                ..MaskProvenance::default()
            });
            layer.masks.push(item);
            layer.masks.len() - 1
        }
    };
    let item = &mut layer.masks[idx];
    let mut raster = crate::mask_refine::rasterize_mask_shape(&item.shape, n)
        .unwrap_or_else(|| vec![0.0; n * n]);
    paint_auto_brush(&mut raster, guide, dabs, tolerance);
    let bytes: Vec<u8> = raster
        .iter()
        .map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
        .collect();
    item.shape = MaskShape::from_raster_u8(n as u32, n as u32, &bytes);
    let prov = item.source.get_or_insert_with(MaskProvenance::default);
    let rec = prov.auto_brush.get_or_insert_with(AutoBrushRecord::default);
    rec.tolerance = tolerance;
    let room = MAX_BRUSH_DABS_PER_MASK.saturating_sub(rec.dabs.len());
    rec.dabs
        .extend(dabs.iter().take(room).map(|d| d.sanitized()));
    Ok(idx)
}

/// Capture One **Copy Mask From**: replaces `layers[dst]`'s masks with an exact (editable) copy
/// of `layers[src]`'s masks. With `invert`, the target's layer-level inversion becomes the
/// opposite of the source's, so the copied mask is the exact complement (including live Luma
/// Range items, which an item-wise invert could not express).
pub fn copy_layer_mask(
    layers: &mut [AdjustmentLayer],
    src: usize,
    dst: usize,
    invert: bool,
) -> Result<(), CoreError> {
    if src >= layers.len() || dst >= layers.len() {
        return Err(CoreError::Validation(format!(
            "Layer index out of range (src {src}, dst {dst}, have {})",
            layers.len()
        )));
    }
    if src == dst {
        return Err(CoreError::Validation(
            "Source and destination layers must differ".to_owned(),
        ));
    }
    let masks = layers[src].masks.clone();
    let inverted = layers[src].inverted ^ invert;
    layers[dst].masks = masks;
    layers[dst].inverted = inverted;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::bake_layer_mask_atlas;

    /// Synthetic scene: left half red, right half blue, with a second red patch in the right
    /// half (disconnected from the left red region by blue).
    fn scene() -> MaskGuide {
        let (w, h) = (200usize, 100usize);
        MaskGuide::from_linear_rgb(w, h, 128, |x, y| {
            let red = x < 100 || ((150..180).contains(&x) && (40..60).contains(&y));
            if red {
                [0.6, 0.05, 0.04]
            } else {
                [0.03, 0.06, 0.5]
            }
        })
    }

    #[test]
    fn lab_conversion_reference_values() {
        let white = linear_srgb_to_lab([1.0, 1.0, 1.0]);
        assert!((white[0] - 100.0).abs() < 0.05, "{white:?}");
        assert!(white[1].abs() < 0.05 && white[2].abs() < 0.05);
        let black = linear_srgb_to_lab([0.0, 0.0, 0.0]);
        assert!(black[0].abs() < 1e-4);
    }

    #[test]
    fn magic_contiguous_vs_global() {
        let g = scene();
        let seed = MagicMaskParams {
            seed: [0.2, 0.5],
            tolerance: 10.0,
            contiguous: true,
        };
        let n = LAYER_MASK_TILE_SIZE;
        let at = |m: &[u8], u: f32, v: f32| {
            let d = (n - 1) as f32;
            m[(v * d).round() as usize * n + (u * d).round() as usize]
        };
        let cont = compute_magic_mask(&g, seed);
        assert_eq!(at(&cont, 0.2, 0.5), 255);
        assert_eq!(at(&cont, 0.6, 0.2), 0, "blue must not be selected");
        assert_eq!(
            at(&cont, 0.82, 0.5),
            0,
            "disconnected red patch excluded when contiguous"
        );

        let global = compute_magic_mask(
            &g,
            MagicMaskParams {
                contiguous: false,
                ..seed
            },
        );
        assert_eq!(
            at(&global, 0.82, 0.5),
            255,
            "global select picks the red patch"
        );
        assert_eq!(at(&global, 0.6, 0.2), 0);
        // Deterministic.
        assert_eq!(
            global,
            compute_magic_mask(
                &g,
                MagicMaskParams {
                    contiguous: false,
                    ..seed
                }
            )
        );
    }

    #[test]
    fn magic_item_bakes_into_atlas_with_subtract_and_feather() {
        let g = scene();
        let mut layer = AdjustmentLayer::new_filled("l", "Fill");
        let item = magic_mask_item(
            &g,
            MagicMaskParams {
                seed: [0.2, 0.5],
                tolerance: 10.0,
                contiguous: false,
            },
            true,
            0.0,
        );
        assert_eq!(item.op, MaskCombineOp::Subtract);
        assert!(item.source.as_ref().unwrap().magic.is_some());
        layer.masks.push(item.clone());
        let atlas = bake_layer_mask_atlas(&[layer.clone()]);
        assert!(atlas.sample_tile(0, 0.2, 0.5) < 0.01, "red subtracted");
        assert!(atlas.sample_tile(0, 0.6, 0.2) > 0.99, "blue kept");

        // Feather softens the boundary at x = 0.5 but leaves interiors intact.
        layer.masks[1].feather = 0.03;
        let soft = bake_layer_mask_atlas(&[layer]);
        let edge = soft.sample_tile(0, 0.5, 0.2);
        assert!(edge > 0.15 && edge < 0.85, "edge={edge}");
        assert!(soft.sample_tile(0, 0.05, 0.2) < 0.02);
        assert!(soft.sample_tile(0, 0.7, 0.2) > 0.98);
    }

    #[test]
    fn auto_brush_respects_colour_edge() {
        let g = scene(); // red left half, blue right half (edge at u = 0.5)
        let mut layer = AdjustmentLayer::new("a", "A");
        let dab = BrushDab {
            x: 0.49,
            y: 0.2,
            radius: 0.1,
            hardness: 0.8,
            opacity: 1.0,
            erase: false,
        };
        let idx = apply_auto_brush(&mut layer, &g, &[dab], 10.0).unwrap();
        assert_eq!(idx, 0);
        let atlas = bake_layer_mask_atlas(std::slice::from_ref(&layer));
        assert!(
            atlas.sample_tile(0, 0.45, 0.2) > 0.95,
            "same colour painted"
        );
        assert!(
            atlas.sample_tile(0, 0.55, 0.2) < 0.02,
            "across the edge stays clear"
        );
        // Second stroke appends into the same item; erase removes.
        let erase = BrushDab { erase: true, ..dab };
        assert_eq!(apply_auto_brush(&mut layer, &g, &[erase], 10.0).unwrap(), 0);
        assert_eq!(layer.masks.len(), 1);
        let rec = layer.masks[0]
            .source
            .as_ref()
            .unwrap()
            .auto_brush
            .clone()
            .unwrap();
        assert_eq!(rec.dabs.len(), 2);
        let atlas = bake_layer_mask_atlas(&[layer]);
        assert!(atlas.sample_tile(0, 0.45, 0.2) < 0.05);
    }

    /// Straight-line reference of the Auto Mask paint loop (dab-major, single thread).
    fn paint_auto_brush_reference(
        raster: &mut [f32],
        guide: &MaskGuide,
        dabs: &[BrushDab],
        tol: f32,
    ) {
        let n = LAYER_MASK_TILE_SIZE;
        let (lo, hi) = (tol * 0.8, tol * 1.2);
        let denom = (n - 1) as f32;
        for d in dabs.iter().map(|d| d.sanitized()) {
            let center = guide.seed_lab([d.x, d.y]);
            let x0 = ((d.x - d.radius) * denom).floor().max(0.0) as usize;
            let x1 = ((d.x + d.radius) * denom).ceil().min(denom) as usize;
            let y0 = ((d.y - d.radius) * denom).floor().max(0.0) as usize;
            let y1 = ((d.y + d.radius) * denom).ceil().min(denom) as usize;
            let inner = d.radius * d.hardness;
            for y in y0..=y1 {
                let v = y as f32 / denom;
                for x in x0..=x1 {
                    let u = x as f32 / denom;
                    let dist = (u - d.x).hypot(v - d.y);
                    if dist >= d.radius {
                        continue;
                    }
                    let lab = guide.lab[guide.cell_index(u, v)];
                    let sim = 1.0 - smoothstep(lo, hi, ciede2000(center, lab));
                    let w = (1.0 - smoothstep(inner, d.radius, dist)) * d.opacity * sim;
                    let acc = &mut raster[y * n + x];
                    if d.erase {
                        *acc *= 1.0 - w;
                    } else {
                        *acc = 1.0 - (1.0 - *acc) * (1.0 - w);
                    }
                }
            }
        }
    }

    #[test]
    fn auto_brush_large_dabs_are_bounded_and_bit_identical() {
        // 64 maximum-radius dabs used to take ~5.6 s single-threaded (a legal 1024-dab
        // MCP / CLI / GUI-drag request ≈ 90 s, on the UI thread for the GUI).
        let g = MaskGuide::from_linear_rgb(64, 64, LAYER_MASK_TILE_SIZE, |x, y| {
            [x as f32 / 64.0, y as f32 / 64.0, 0.3]
        });
        let dabs: Vec<BrushDab> = (0..64)
            .map(|i| BrushDab {
                x: 0.3 + 0.006 * i as f32,
                y: 0.6 - 0.004 * i as f32,
                radius: 0.5,
                hardness: 0.4,
                opacity: 0.8,
                erase: i % 5 == 4,
            })
            .collect();
        let n = LAYER_MASK_TILE_SIZE;
        let t = std::time::Instant::now();
        let mut fast = vec![0.0_f32; n * n];
        paint_auto_brush(&mut fast, &g, &dabs, 25.0);
        let elapsed = t.elapsed();
        let t = std::time::Instant::now();
        let mut want = vec![0.0_f32; n * n];
        paint_auto_brush_reference(&mut want, &g, &dabs, 25.0);
        let reference = t.elapsed();
        assert!(
            fast.iter()
                .zip(&want)
                .all(|(a, b)| a.to_bits() == b.to_bits()),
            "parallel paint must be bit-identical to the sequential reference"
        );
        // Wall-clock speedup assertions flake under parallel `cargo nextest` on shared
        // CI runners where other test binaries saturate all vCPUs; keep the strict
        // speedup guard for local runs while always verifying bit-identity everywhere.
        if std::env::var_os("CI").is_none()
            && std::thread::available_parallelism().map_or(1, |p| p.get()) >= 4
        {
            assert!(
                elapsed.as_secs_f32() < 0.6 * reference.as_secs_f32(),
                "64 max dabs took {elapsed:?} (sequential reference {reference:?})"
            );
        }
    }

    #[test]
    fn lightness_early_out_is_exact_and_budget_bounds_requests() {
        // Wide lightness range so the early-out triggers, on a realistic full-size guide.
        let g = MaskGuide::from_linear_rgb(256, 256, LAYER_MASK_TILE_SIZE, |x, y| {
            let t = ((x + y) as f32 / 512.0).powf(2.2);
            [
                t,
                t * 0.8 + 0.05 * (y % 7) as f32,
                0.2 + 0.3 * (x % 5) as f32 / 5.0,
            ]
        });
        let dabs: Vec<BrushDab> = (0..16)
            .map(|i| BrushDab {
                x: 0.1 + 0.05 * i as f32,
                y: 0.5,
                radius: 0.3,
                hardness: 0.5,
                opacity: 0.9,
                erase: i % 4 == 3,
            })
            .collect();
        let n = LAYER_MASK_TILE_SIZE;
        for tol in [1.0, 10.0, 40.0] {
            let mut fast = vec![0.25_f32; n * n];
            paint_auto_brush(&mut fast, &g, &dabs, tol);
            let mut want = vec![0.25_f32; n * n];
            paint_auto_brush_reference(&mut want, &g, &dabs, tol);
            assert!(
                fast.iter()
                    .zip(&want)
                    .all(|(a, b)| a.to_bits() == b.to_bits()),
                "early-out must be bit-identical at tolerance {tol}"
            );
        }

        let full = BrushDab {
            x: 0.5,
            y: 0.5,
            radius: 0.5,
            hardness: 0.5,
            opacity: 1.0,
            erase: false,
        };
        assert!(validate_auto_brush_budget(&vec![full; 64]).is_ok());
        assert!(validate_auto_brush_budget(&vec![full; 65]).is_err());
        let small = BrushDab {
            radius: 0.02,
            ..full
        };
        assert!(validate_auto_brush_budget(&vec![small; MAX_BRUSH_DABS_PER_MASK]).is_ok());
    }

    #[test]
    fn auto_brush_records_sanitized_tolerance_so_sidecar_round_trips() {
        // A non-finite / out-of-range tolerance used to be stored verbatim in the provenance
        // record: NaN serialises as JSON `null`, which then fails to deserialise (corrupt sidecar).
        let g = scene();
        let dab = BrushDab {
            x: 0.3,
            y: 0.3,
            radius: 0.05,
            hardness: 0.5,
            opacity: 1.0,
            erase: false,
        };
        for (tol, want) in [
            (f32::NAN, MAGIC_DEFAULT_TOLERANCE),
            (f32::INFINITY, MAGIC_DEFAULT_TOLERANCE),
            (1e9, MAGIC_TOLERANCE_RANGE.1),
            (-4.0, MAGIC_TOLERANCE_RANGE.0),
        ] {
            let mut layer = AdjustmentLayer::new("a", "A");
            apply_auto_brush(&mut layer, &g, &[dab], tol).unwrap();
            let rec = layer.masks[0].source.as_ref().unwrap().auto_brush.clone();
            assert_eq!(rec.unwrap().tolerance, want, "tolerance {tol}");
            let json = serde_json::to_string(&layer).unwrap();
            let back: AdjustmentLayer = serde_json::from_str(&json).expect("sidecar round-trip");
            assert_eq!(back.masks.len(), 1);
        }
    }

    #[test]
    fn copy_mask_from_and_invert() {
        let mut layers = vec![
            AdjustmentLayer::new_with_mask(
                "a",
                "A",
                MaskShape::RadialGradient {
                    center: [0.5, 0.5],
                    radius: [0.2, 0.2],
                    angle_deg: 0.0,
                    feather: 0.2,
                },
            ),
            AdjustmentLayer::new("b", "B"),
        ];
        copy_layer_mask(&mut layers, 0, 1, false).unwrap();
        assert_eq!(layers[1].masks, layers[0].masks);
        let a = bake_layer_mask_atlas(&layers);
        let w0 = a.evaluate_layer_mask_raw(0, 0.5, 0.5, 0.5, layers[0].inverted);
        let w1 = a.evaluate_layer_mask_raw(1, 0.5, 0.5, 0.5, layers[1].inverted);
        assert!((w0 - w1).abs() < 1e-6);

        copy_layer_mask(&mut layers, 0, 1, true).unwrap();
        let a = bake_layer_mask_atlas(&layers);
        for (u, v) in [(0.5, 0.5), (0.1, 0.1), (0.62, 0.5)] {
            let w0 = a.evaluate_layer_mask_raw(0, u, v, 0.5, layers[0].inverted);
            let w1 = a.evaluate_layer_mask_raw(1, u, v, 0.5, layers[1].inverted);
            assert!((w0 + w1 - 1.0).abs() < 1e-6, "complement at ({u},{v})");
        }
        assert!(copy_layer_mask(&mut layers, 0, 0, false).is_err());
        assert!(copy_layer_mask(&mut layers, 0, 9, false).is_err());
    }

    #[test]
    fn refine_snaps_radial_mask_to_image_edge() {
        let g = scene(); // hard red/blue edge at u = 0.5
        let item = LayerMaskItem::new(MaskShape::LinearGradient {
            start: [0.44, 0.5],
            end: [0.56, 0.5],
            feather: 1.0,
        });
        let refined = crate::mask_refine::refine_mask_item(
            &item,
            &g,
            RefineParams {
                radius: 16.0,
                epsilon: 1e-4,
            },
        )
        .unwrap();
        assert!(matches!(refined.shape, MaskShape::RasterMask { .. }));
        assert!(refined.source.as_ref().unwrap().refine.is_some());
        let before =
            bake_layer_mask_atlas(&[AdjustmentLayer::new_with_mask("x", "x", item.shape.clone())]);
        let mut l = AdjustmentLayer::new("y", "y");
        l.masks.push(refined);
        let after = bake_layer_mask_atlas(&[l]);
        let jump = |a: &crate::layers::LayerMaskAtlas| {
            a.sample_tile(0, 0.49, 0.2) - a.sample_tile(0, 0.51, 0.2)
        };
        assert!(
            jump(&after) > jump(&before) * 1.5,
            "before={} after={}",
            jump(&before),
            jump(&after)
        );
        // Luma Range cannot be refined.
        let luma = LayerMaskItem::new(MaskShape::LumaRange {
            low: 0.2,
            high: 0.8,
            low_falloff: 0.1,
            high_falloff: 0.1,
        });
        assert!(crate::mask_refine::refine_mask_item(&luma, &g, RefineParams::default()).is_err());
    }
}
