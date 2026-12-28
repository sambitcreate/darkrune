//! Extended Step 0 spatial-detail and optics helpers (Capture One 16.9 parity wave, 2026-11).
//!
//! Every function here is mirrored 1:1 in `shaders/develop.wgsl` and evaluated by the CPU export
//! path in `crates/decode/src/export.rs`, so GPU previews and CPU exports agree within `< 2e-3`.
//!
//! - [`single_pixel_suppress`]: NR `Single Pixel` hot/dead impulse suppression (median-of-8).
//! - [`nr_details_luma_params`]: NR `Details` luminance-detail preservation coefficients.

use crate::DevelopRecipe;

#[inline]
fn clamp01(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// GLSL/WGSL-identical Hermite `smoothstep`.
#[inline]
pub fn smoothstep_f32(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Offset in rendered pixels of a spatial-detail tap `native_px` native pixels from the centre,
/// when one native pixel covers `scale` (0..=1) rendered pixels.
///
/// Interpolating towards a neighbour closer than one pixel answers linearly with distance, while
/// the detail left after downscaling falls off quadratically. Squaring the sub-pixel part makes
/// sharpening, structure and noise reduction fade out in small renders exactly as they do when
/// the full-size result is scaled down.
#[inline]
pub fn detail_tap_offset(native_px: f32, scale: f32) -> f32 {
    let d = native_px * scale;
    let full = native_px.min(1.0);
    if d < full { d * d / full } else { d }
}

#[inline]
fn luma709(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

/// Packs the extended noise-reduction / moiré controls into the `detail_nr` WGSL uniform:
/// `[nr_details, nr_single_pixel, moire_amount, moire_pattern]`.
pub fn detail_nr_uniform(recipe: &DevelopRecipe) -> [f32; 4] {
    [
        clamp01(recipe.nr_details),
        clamp01(recipe.nr_single_pixel),
        clamp01(recipe.moire_amount),
        if recipe.moire_pattern.is_finite() {
            recipe.moire_pattern.clamp(0.0, 1.0)
        } else {
            0.5
        },
    ]
}

/// Packs the lens-optics extensions into the `optics_ext` WGSL uniform:
/// `[sharpness_falloff, diffraction, hide_distorted_zoom, keystone_skew]`.
pub fn optics_ext_uniform(recipe: &DevelopRecipe, image_size: [u32; 2]) -> [f32; 4] {
    let lens = recipe.lens.sanitized();
    [
        lens.sharpness_falloff,
        lens.diffraction,
        lens.hide_distorted_zoom(image_size[0], image_size[1]),
        recipe.geometry.sanitized_keystone_skew(),
    ]
}

/// Lens sharpening gains `(fine, mid)` for `Sharpness Falloff` (radially weighted from the
/// optical centre in oriented-frame UV, like `light_falloff`) + `Diffraction Correction`.
#[inline]
pub fn lens_sharpen_amounts(
    sharpness_falloff: f32,
    diffraction: f32,
    ori_uv: [f32; 2],
) -> (f32, f32) {
    let lcx = (ori_uv[0] - 0.5) * 2.0;
    let lcy = (ori_uv[1] - 0.5) * 2.0;
    let radial = smoothstep_f32(0.10, 1.60, lcx * lcx + lcy * lcy);
    (
        diffraction * 0.85 + sharpness_falloff * radial * 1.10,
        diffraction * 0.30 + sharpness_falloff * radial * 0.55,
    )
}

/// Applies the two-scale (1px / 2px diagonal) deconvolution-style lens sharpening as a
/// luminance-ratio gain (hue-preserving), matching `shaders/develop.wgsl`.
#[inline]
pub fn lens_sharpen_apply(rgb: [f32; 3], y_b1: f32, y_b2: f32, fine: f32, mid: f32) -> [f32; 3] {
    let y_c = luma709(rgb);
    let delta = (y_c - y_b1) * fine + (y_b1 - y_b2) * mid;
    let rel = (delta / y_c.max(0.02)).clamp(-0.5, 0.5);
    let gain = (1.0 + rel).max(0.0);
    [rgb[0] * gain, rgb[1] * gain, rgb[2] * gain]
}

/// Packs the reconstruction extensions into the `recon_ext` WGSL uniform:
/// `[highlight_recovery, 0.0, 0.0, 0.0]`.
pub fn recon_ext_uniform(recipe: &DevelopRecipe) -> [f32; 4] {
    [clamp01(recipe.highlight_recovery), 0.0, 0.0, 0.0]
}

/// Highlight reconstruction cardinal ring radius in full-resolution pixels (diagonals at 2px).
pub const HIGHLIGHT_RECON_RADIUS_PX: f32 = 3.0;

#[inline]
fn clipness(v: f32) -> f32 {
    smoothstep_f32(0.90, 0.99, v)
}

/// RAW highlight reconstruction. Channels approaching the sensor clip (`0.90..0.99` of white)
/// are rebuilt as `Y * chroma`, where `chroma` is the luma-normalised colour of the unclipped ring
/// neighbours (neutral prior when none) and `Y` is the least-squares fit of that chroma to the
/// pixel's still-reliable channels. Clipped channels are only ever raised (ratio-preserving).
pub fn highlight_reconstruct(center: [f32; 3], ring: &[[f32; 3]; 8], amount: f32) -> [f32; 3] {
    let amount = clamp01(amount);
    if amount <= 0.001 {
        return center;
    }
    let mc = [
        1.0 - clipness(center[0]),
        1.0 - clipness(center[1]),
        1.0 - clipness(center[2]),
    ];
    if mc[0].min(mc[1]).min(mc[2]) >= 0.999 {
        return center;
    }
    let mut sum = [0.05f32; 3];
    let mut sum_w = 0.05f32;
    for s in ring {
        let ys = luma709(*s).max(1e-3);
        let w = 1.0 - clipness(s[0].max(s[1]).max(s[2]));
        for ch in 0..3 {
            sum[ch] += (s[ch] / ys) * w;
        }
        sum_w += w;
    }
    let cn = [sum[0] / sum_w, sum[1] / sum_w, sum[2] / sum_w];
    let denom = mc[0] * cn[0] * cn[0] + mc[1] * cn[1] * cn[1] + mc[2] * cn[2] * cn[2];
    let max_c = center[0].max(center[1]).max(center[2]);
    let max_cn = cn[0].max(cn[1]).max(cn[2]).max(1e-3);
    let y = if denom > 1e-4 {
        (mc[0] * cn[0] * center[0] + mc[1] * cn[1] * center[1] + mc[2] * cn[2] * center[2]) / denom
    } else {
        max_c / max_cn
    };
    let mut out = center;
    for ch in 0..3 {
        let rec = cn[ch] * y;
        out[ch] = center[ch] + (rec - center[ch]).max(0.0) * (1.0 - mc[ch]) * amount;
    }
    out
}

/// Moiré chroma low-pass tap radius in full-resolution pixels for `pattern` (`0..=1` -> `2..=8`).
#[inline]
pub fn moire_radius_px(pattern: f32) -> f32 {
    2.0 + 6.0 * pattern
}

/// Bilateral luminance-similarity exponent `0.5 / 0.12^2` for the Moiré chroma low-pass.
pub const MOIRE_LUMA_INV_2S2: f32 = 34.722_22;

/// Moiré `Amount`: blends the pixel's luminance-normalised chroma towards the bilateral ring
/// average of its neighbours' normalised chroma, gated so only high-frequency colour deviation
/// (aliasing) is smoothed. Luminance is preserved because normalised chroma has unit luma.
pub fn moire_suppress(center: [f32; 3], ring: &[[f32; 3]; 8], amount: f32) -> [f32; 3] {
    let amount = clamp01(amount);
    if amount <= 0.001 {
        return center;
    }
    let y_c = luma709(center).max(1e-3);
    let sc = y_c.sqrt();
    let cn_c = [center[0] / y_c, center[1] / y_c, center[2] / y_c];
    let mut sum = cn_c;
    let mut sum_w = 1.0f32;
    for s in ring {
        let ys = luma709(*s).max(1e-3);
        let dl = ys.sqrt() - sc;
        let w = (-(dl * dl) * MOIRE_LUMA_INV_2S2).exp();
        for ch in 0..3 {
            sum[ch] += (s[ch] / ys) * w;
        }
        sum_w += w;
    }
    let avg = [sum[0] / sum_w, sum[1] / sum_w, sum[2] / sum_w];
    let dx = cn_c[0] - avg[0];
    let dy = cn_c[1] - avg[1];
    let dz = cn_c[2] - avg[2];
    let hf = (dx * dx + dy * dy + dz * dz).sqrt();
    let k = amount * smoothstep_f32(0.03, 0.12, hf);
    [
        (center[0] + (avg[0] - cn_c[0]) * k * y_c).max(0.0),
        (center[1] + (avg[1] - cn_c[1]) * k * y_c).max(0.0),
        (center[2] + (avg[2] - cn_c[2]) * k * y_c).max(0.0),
    ]
}

/// Returns `(range_sigma_scale, luma_mix_scale)` for NR `Details`: higher values tighten the
/// bilateral luminance range kernel and ease the luminance blend so fine texture survives while
/// chroma noise reduction is unaffected. `(1.0, 1.0)` at `details == 0`.
#[inline]
pub fn nr_details_luma_params(details: f32) -> (f32, f32) {
    let d = clamp01(details);
    (1.0 - 0.7 * d, 1.0 - 0.45 * d)
}

#[inline]
fn cas(v: &mut [[f32; 3]; 8], a: usize, b: usize) {
    let va = v[a];
    let vb = v[b];
    v[a] = [va[0].min(vb[0]), va[1].min(vb[1]), va[2].min(vb[2])];
    v[b] = [va[0].max(vb[0]), va[1].max(vb[1]), va[2].max(vb[2])];
}

/// Optimal 19-comparator sorting network for 8 elements, applied independently per channel
/// (mirrors the component-wise `min`/`max` network in `shaders/develop.wgsl`).
pub const SORT8_NETWORK: [(usize, usize); 19] = [
    (0, 2),
    (1, 3),
    (4, 6),
    (5, 7),
    (0, 4),
    (1, 5),
    (2, 6),
    (3, 7),
    (0, 1),
    (2, 3),
    (4, 5),
    (6, 7),
    (2, 4),
    (3, 5),
    (1, 4),
    (3, 6),
    (1, 2),
    (3, 4),
    (5, 6),
];

/// Sorts 8 RGB samples per channel in ascending order.
pub fn sort8_per_channel(v: &mut [[f32; 3]; 8]) {
    for (a, b) in SORT8_NETWORK {
        cas(v, a, b);
    }
}

/// NR `Single Pixel`: replaces an isolated hot/dead/impulse pixel with the per-channel median of
/// its 8 neighbours. A pixel is only touched when it lies outside the neighbourhood's per-channel
/// `[min, max]` envelope by more than a sensitivity threshold that falls as `amount` rises, so
/// genuine edges and textures (which always sit inside their neighbours' envelope) are preserved.
pub fn single_pixel_suppress(center: [f32; 3], neighbours: [[f32; 3]; 8], amount: f32) -> [f32; 3] {
    let amount = clamp01(amount);
    if amount <= 0.001 {
        return center;
    }
    let mut s = neighbours;
    sort8_per_channel(&mut s);
    let lo = s[0];
    let hi = s[7];
    let med = [
        (s[3][0] + s[4][0]) * 0.5,
        (s[3][1] + s[4][1]) * 0.5,
        (s[3][2] + s[4][2]) * 0.5,
    ];
    let mut over = 0.0f32;
    for ch in 0..3 {
        let o = (center[ch] - hi[ch]).max(0.0) + (lo[ch] - center[ch]).max(0.0);
        over = over.max(o);
    }
    let excess = over / (luma709(med).max(0.0) + 0.02);
    let thr = 1.2 + (0.08 - 1.2) * amount;
    let k = smoothstep_f32(thr, thr * 1.5 + 0.02, excess);
    [
        center[0] + (med[0] - center[0]) * k,
        center[1] + (med[1] - center[1]) * k,
        center[2] + (med[2] - center[2]) * k,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sort8_network_sorts_all_binary_inputs() {
        // 0-1 principle: a comparator network sorts every input iff it sorts all 2^n binary inputs.
        for mask in 0u32..256 {
            let mut v = [[0.0f32; 3]; 8];
            for (i, px) in v.iter_mut().enumerate() {
                let b = ((mask >> i) & 1) as f32;
                *px = [b, 1.0 - b, b];
            }
            sort8_per_channel(&mut v);
            for pair in v.windows(2) {
                for (&lo, &hi) in pair[0].iter().zip(pair[1].iter()) {
                    assert!(lo <= hi, "mask {mask:#x} not sorted");
                }
            }
        }
    }

    #[test]
    fn single_pixel_removes_hot_pixel_but_keeps_edges() {
        let n = [[0.2, 0.2, 0.2]; 8];
        let hot = single_pixel_suppress([3.0, 0.2, 0.2], n, 0.5);
        assert!(
            (hot[0] - 0.2).abs() < 1e-4,
            "hot red pixel should be replaced: {hot:?}"
        );
        let dead = single_pixel_suppress([0.0, 0.0, 0.0], n, 0.8);
        assert!(
            (dead[1] - 0.2).abs() < 1e-4,
            "dead pixel should be filled: {dead:?}"
        );

        // A step edge: centre equals half of its neighbours -> inside envelope -> untouched.
        let mut edge = [[0.1, 0.1, 0.1]; 8];
        for px in edge.iter_mut().take(4) {
            *px = [0.6, 0.6, 0.6];
        }
        let kept = single_pixel_suppress([0.6, 0.6, 0.6], edge, 1.0);
        assert_eq!(kept, [0.6, 0.6, 0.6]);

        // Zero amount is an exact bypass.
        assert_eq!(
            single_pixel_suppress([3.0, 0.2, 0.2], n, 0.0),
            [3.0, 0.2, 0.2]
        );
    }

    #[test]
    fn moire_smooths_chroma_and_preserves_luma() {
        // Alternating magenta/green chroma around a neutral grey centre of equal luma.
        let c = [0.35, 0.17, 0.35];
        let mut ring = [[0.15, 0.23, 0.15]; 8];
        for (i, px) in ring.iter_mut().enumerate() {
            if i % 2 == 0 {
                *px = [0.25, 0.20, 0.25];
            }
        }
        let out = moire_suppress(c, &ring, 1.0);
        let y_in = luma709(c);
        let y_out = luma709(out);
        assert!(
            (y_in - y_out).abs() < 1e-4,
            "luma must be untouched: {y_in} vs {y_out}"
        );
        let chroma_in = (c[0] - c[1]).abs();
        let chroma_out = (out[0] - out[1]).abs();
        assert!(
            chroma_out < chroma_in * 0.7,
            "chroma aliasing should drop: {chroma_in} -> {chroma_out}"
        );
        assert_eq!(moire_suppress(c, &ring, 0.0), c);
    }

    #[test]
    fn hide_distorted_zoom_hides_empty_corners() {
        let lens = crate::LensParams {
            distortion: 0.9,
            hide_distorted: true,
            ..crate::LensParams::default()
        };
        let z = lens.hide_distorted_zoom(1600, 1000);
        assert!(z < 1.0 && z > 0.7, "expected a mild zoom, got {z}");
        for uv in [
            [0.0, 0.0],
            [1.0, 0.0],
            [0.0, 1.0],
            [1.0, 1.0],
            [0.5, 0.0],
            [1.0, 0.5],
        ] {
            let s = lens.distort_source_uv(uv, 1600, 1000);
            assert!(
                (-1e-5..=1.0 + 1e-5).contains(&s[0]) && (-1e-5..=1.0 + 1e-5).contains(&s[1]),
                "corner {uv:?} maps outside source: {s:?}"
            );
        }
        // Without the toggle the same corner falls outside (empty border visible).
        let off = crate::LensParams {
            hide_distorted: false,
            ..lens
        };
        let s = off.distort_source_uv([0.0, 0.0], 1600, 1000);
        assert!(s[0] < 0.0 || s[1] < 0.0);
        // Barrel side and disabled toggle never zoom.
        let neg = crate::LensParams {
            distortion: -0.8,
            ..lens
        };
        assert_eq!(neg.hide_distorted_zoom(1600, 1000), 1.0);
        assert_eq!(off.hide_distorted_zoom(1600, 1000), 1.0);
    }

    #[test]
    fn lens_sharpen_is_radial_and_neutral_at_zero() {
        let (f0, m0) = lens_sharpen_amounts(0.0, 0.0, [0.0, 0.0]);
        assert_eq!((f0, m0), (0.0, 0.0));
        let (fc, _) = lens_sharpen_amounts(1.0, 0.0, [0.5, 0.5]);
        let (fe, _) = lens_sharpen_amounts(1.0, 0.0, [0.0, 0.0]);
        assert!(fc.abs() < 1e-6 && fe > 1.0, "centre {fc} vs corner {fe}");
        let out = lens_sharpen_apply([0.3, 0.3, 0.3], 0.25, 0.22, 0.8, 0.3);
        assert!(out[0] > 0.3);
    }

    /// GUI ↔ CLI ↔ MCP surface check: every new id is discoverable in the descriptor registry,
    /// settable through `set_param_by_str` (`dr edit --set`, MCP `set`) and through the typed
    /// `RecipePatch` (`dr edit --patch`, MCP `patch`), and round-trips via `recipe_to_patch`.
    #[test]
    fn develop_tools_ids_reach_all_surfaces() {
        use crate::registry::{all_param_descriptors, get_scalar_by_path, set_param_by_str};
        let ids: &[(&str, &str)] = &[
            ("nr_details", "0.4"),
            ("nr_single_pixel", "0.3"),
            ("highlight_recovery", "0.8"),
            ("moire_amount", "0.6"),
            ("moire_pattern", "0.2"),
            ("lens.sharpness_falloff", "0.5"),
            ("lens.diffraction", "0.35"),
            ("lens.hide_distorted", "true"),
            ("geometry.keystone_skew", "-0.45"),
        ];
        let descriptors = all_param_descriptors();
        let mut r = DevelopRecipe::default();
        for (id, v) in ids {
            assert!(
                descriptors.iter().any(|d| d.id == *id),
                "`{id}` missing from dr schema / MCP descriptors"
            );
            set_param_by_str(&mut r, id, v, false, None).unwrap();
            let got = get_scalar_by_path(&r, id).unwrap();
            let want = if *v == "true" {
                1.0
            } else {
                v.parse::<f32>().unwrap()
            };
            assert!((got - want).abs() < 1e-6, "{id}: {got} != {want}");
        }
        assert!(set_param_by_str(&mut r, "lens.diffraction", "1.5", false, None).is_err());

        let patch: crate::RecipePatch = serde_json::from_value(serde_json::json!({
            "nr_details": 0.4,
            "nr_single_pixel": 0.3,
            "highlight_recovery": 0.8,
            "moire_amount": 0.6,
            "moire_pattern": 0.2,
            "lens": { "sharpness_falloff": 0.5, "diffraction": 0.35, "hide_distorted": true },
            "geometry": { "keystone_skew": -0.45 }
        }))
        .unwrap();
        let mut p = DevelopRecipe::default();
        patch.apply_to(&mut p, None).unwrap();
        assert_eq!(p, r);
        let rt = crate::recipe_to_sparse_patch(&r);
        let mut q = DevelopRecipe::default();
        rt.apply_to(&mut q, None).unwrap();
        assert_eq!(q, r);
    }

    #[test]
    fn keystone_skew_shears_without_empty_corners() {
        let geo = crate::GeometryParams {
            keystone_skew: 1.0,
            keystone_vertical: 0.4,
            keystone_amount: 1.0,
            ..crate::GeometryParams::default()
        };
        assert!(!geo.is_keystone_identity() && !geo.is_identity());
        for (ou, ov) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
            let [u, v] = geo.apply_keystone_uv(ou, ov);
            assert!(
                (-1e-5..=1.0 + 1e-5).contains(&u) && (-1e-5..=1.0 + 1e-5).contains(&v),
                "corner ({ou},{ov}) -> ({u},{v}) leaves the source"
            );
        }
        // Shear: top and bottom edge midpoints shift horizontally in opposite directions.
        let skew_only = crate::GeometryParams {
            keystone_skew: 0.8,
            ..crate::GeometryParams::default()
        };
        let top = skew_only.apply_keystone_uv(0.5, 0.0);
        let bottom = skew_only.apply_keystone_uv(0.5, 1.0);
        assert!(
            top[0] < 0.5 && bottom[0] > 0.5,
            "top {top:?} bottom {bottom:?}"
        );
        assert_eq!(skew_only.apply_keystone_uv(0.5, 0.5), [0.5, 0.5]);
    }

    #[test]
    fn crop_custom_ratio_and_switch_orientation() {
        use crate::{CropAspect, GeometryParams, format_crop_ratio, parse_crop_ratio_str};
        assert_eq!(parse_crop_ratio_str("7:5"), Some([7.0, 5.0]));
        assert_eq!(parse_crop_ratio_str(" 1.85 : 1 "), Some([1.85, 1.0]));
        assert_eq!(parse_crop_ratio_str("16x10"), Some([16.0, 10.0]));
        assert_eq!(parse_crop_ratio_str("0:5"), None);
        assert_eq!(parse_crop_ratio_str("100:1"), None);
        assert_eq!(parse_crop_ratio_str("nan:1"), None);
        assert_eq!(format_crop_ratio([7.0, 5.0]), "7:5");
        assert_eq!(format_crop_ratio([1.85, 1.0]), "1.85:1");

        let (w, h) = (6000u32, 4000u32);
        let px_ratio = |g: &GeometryParams| {
            let [_, _, cw, ch] = g.sanitized_crop();
            (cw * w as f32) / (ch * h as f32)
        };
        let mut g = GeometryParams::default();
        g.set_custom_ratio([7.0, 5.0], w, h);
        assert_eq!(g.aspect_preset, CropAspect::Custom);
        assert!(
            (px_ratio(&g) - 1.4).abs() < 1e-3,
            "7:5 crop, got {}",
            px_ratio(&g)
        );

        // Switch: 7:5 landscape -> 5:7 portrait, centred, inside the frame.
        g.switch_crop_orientation(w, h);
        assert_eq!(g.custom_ratio, [5.0, 7.0]);
        assert!(
            (px_ratio(&g) - 5.0 / 7.0).abs() < 1e-3,
            "got {}",
            px_ratio(&g)
        );
        let [x, y, cw, ch] = g.sanitized_crop();
        assert!(x >= 0.0 && y >= 0.0 && x + cw <= 1.0 + 1e-6 && y + ch <= 1.0 + 1e-6);
        assert!(((x + cw * 0.5) - 0.5).abs() < 1e-3 && ((y + ch * 0.5) - 0.5).abs() < 1e-3);
        // Switching back restores landscape.
        g.switch_crop_orientation(w, h);
        assert!((px_ratio(&g) - 1.4).abs() < 1e-3);

        // Fixed preset 3:2 becomes Custom 2:3.
        let mut p = GeometryParams::default();
        p.apply_aspect_preset(CropAspect::ThreeTwo, w, h);
        p.switch_crop_orientation(w, h);
        assert_eq!(
            (p.aspect_preset, p.custom_ratio),
            (CropAspect::Custom, [2.0, 3.0])
        );
        assert!((px_ratio(&p) - 2.0 / 3.0).abs() < 1e-3);

        // Free crop swaps its pixel extents.
        let mut f = GeometryParams {
            crop: [0.1, 0.1, 0.4, 0.3],
            ..GeometryParams::default()
        };
        let before = px_ratio(&f);
        f.switch_crop_orientation(w, h);
        assert_eq!(f.aspect_preset, CropAspect::Free);
        assert!((px_ratio(&f) - 1.0 / before).abs() < 1e-3);

        // CLI `--set` / `--crop-ratio` / `--aspect 7:5` and MCP patch surfaces.
        use crate::registry::set_param_by_str;
        let mut r = DevelopRecipe::default();
        set_param_by_str(&mut r, "geometry.aspect_preset", "7:5", false, Some([w, h])).unwrap();
        assert_eq!(r.geometry.aspect_preset, CropAspect::Custom);
        set_param_by_str(&mut r, "crop_ratio", "4:5", false, Some([w, h])).unwrap();
        assert_eq!(r.geometry.custom_ratio, [4.0, 5.0]);
        set_param_by_str(
            &mut r,
            "geometry.switch_orientation",
            "true",
            false,
            Some([w, h]),
        )
        .unwrap();
        assert_eq!(r.geometry.custom_ratio, [5.0, 4.0]);
        assert!(
            set_param_by_str(&mut r, "geometry.switch_orientation", "true", false, None).is_err()
        );
        assert!(set_param_by_str(&mut r, "geometry.custom_ratio", "abc", false, None).is_err());

        let patch: crate::RecipePatch = serde_json::from_value(serde_json::json!({
            "geometry": { "custom_ratio": [7.0, 5.0], "switch_orientation": true }
        }))
        .unwrap();
        let mut m = DevelopRecipe::default();
        patch.apply_to(&mut m, Some([w, h])).unwrap();
        assert_eq!(m.geometry.custom_ratio, [5.0, 7.0]);
        assert!((px_ratio(&m.geometry) - 5.0 / 7.0).abs() < 1e-3);
        let bad: crate::RecipePatch =
            serde_json::from_value(serde_json::json!({"geometry": {"custom_ratio": [0.0, 5.0]}}))
                .unwrap();
        assert!(bad.apply_to(&mut m, Some([w, h])).is_err());
        // Old sidecars without the new fields still load.
        let legacy: GeometryParams = serde_json::from_str(r#"{"crop":[0,0,1,1]}"#).unwrap();
        assert_eq!(legacy.custom_ratio, [3.0, 2.0]);
        assert_eq!(legacy.keystone_skew, 0.0);
    }

    /// Regression: `Switch Orientation` on the `Original` preset of a >10k px frame (e.g. a
    /// 100 MP medium-format capture) must keep the swapped ratio instead of storing raw pixel
    /// dimensions that `sanitized_custom_ratio` rejects (silently falling back to 3:2).
    #[test]
    fn switch_orientation_original_preset_survives_high_resolution_frames() {
        use crate::{CropAspect, DevelopRecipe, GeometryParams};
        let (w, h) = (11_648u32, 8_736u32);
        let mut g = GeometryParams::default();
        g.apply_aspect_preset(CropAspect::Original, w, h);
        g.switch_crop_orientation(w, h);
        assert_eq!(g.aspect_preset, CropAspect::Custom);
        let portrait = h as f32 / w as f32;
        let ratio = g.aspect_ratio(w as f32 / h as f32).unwrap();
        assert!((ratio - portrait).abs() < 1e-3, "ratio {ratio}");
        // Persisted (sanitized) recipes and re-applied presets keep the portrait ratio.
        let clean = DevelopRecipe {
            geometry: g,
            ..DevelopRecipe::default()
        }
        .sanitized();
        let ratio = clean.geometry.aspect_ratio(w as f32 / h as f32).unwrap();
        assert!((ratio - portrait).abs() < 1e-3, "sanitized ratio {ratio}");
        let mut again = clean.geometry;
        again.apply_aspect_preset(again.aspect_preset, w, h);
        let [_, _, cw, ch] = again.sanitized_crop();
        let px = (cw * w as f32) / (ch * h as f32);
        assert!((px - portrait).abs() < 1e-3, "re-applied crop ratio {px}");
    }

    #[test]
    fn highlight_reconstruct_rebuilds_clipped_channel_from_neighbour_ratio() {
        // Warm neighbours (R:G:B = 1.6:1:0.7 relative); centre has R clipped at 1.0.
        let ring = [[0.64, 0.40, 0.28]; 8];
        let centre = [1.0, 0.80, 0.56];
        let out = highlight_reconstruct(centre, &ring, 1.0);
        assert!(
            out[0] > 1.2,
            "clipped red should be reconstructed above white: {out:?}"
        );
        assert!((out[1] - 0.80).abs() < 1e-5 && (out[2] - 0.56).abs() < 1e-5);
        assert!(
            (out[0] / out[1] - 1.6).abs() < 0.05,
            "ratio preserved: {out:?}"
        );
        // Unclipped pixels and zero amount are exact bypasses.
        assert_eq!(
            highlight_reconstruct([0.5, 0.4, 0.3], &ring, 1.0),
            [0.5, 0.4, 0.3]
        );
        assert_eq!(highlight_reconstruct(centre, &ring, 0.0), centre);
        // Fully blown pixel never darkens.
        let blown = highlight_reconstruct([1.0, 1.0, 1.0], &ring, 1.0);
        assert!(blown.iter().all(|&c| c >= 1.0 - 1e-6), "{blown:?}");
    }

    #[test]
    fn nr_details_neutral_at_zero() {
        assert_eq!(nr_details_luma_params(0.0), (1.0, 1.0));
        let (s, m) = nr_details_luma_params(1.0);
        assert!(s < 0.31 && m < 0.56);
    }
}
