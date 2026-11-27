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
    for ch in 0..3 {
        let lo = v[a][ch].min(v[b][ch]);
        let hi = v[a][ch].max(v[b][ch]);
        v[a][ch] = lo;
        v[b][ch] = hi;
    }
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
            for i in 1..8 {
                for ch in 0..3 {
                    assert!(v[i - 1][ch] <= v[i][ch], "mask {mask:#x} not sorted");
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
    fn nr_details_neutral_at_zero() {
        assert_eq!(nr_details_luma_params(0.0), (1.0, 1.0));
        let (s, m) = nr_details_luma_params(1.0);
        assert!(s < 0.31 && m < 0.56);
    }
}
