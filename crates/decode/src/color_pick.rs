//! Shared eyedropper sampling for colour tools (Normalize) across `rd` and MCP.

use rune_editor_core::DevelopRecipe;

use crate::LinearImage;
use crate::export::sample_raw_linear_rgb_at_uv;

/// Averages a `(2r+1)²` patch of raw pre-grade linear samples around normalised cropped /
/// oriented `(u, v)` (one source pixel apart), skipping samples outside the image. Returns
/// `None` when nothing valid was sampled.
pub fn sample_raw_patch_at_uv(
    image: &LinearImage,
    u: f32,
    v: f32,
    recipe: &DevelopRecipe,
    radius: i32,
) -> Option<[f32; 3]> {
    let r = radius.clamp(0, 8);
    let du = 1.0 / image.width.max(1) as f32;
    let dv = 1.0 / image.height.max(1) as f32;
    let mut acc = [0.0_f64; 3];
    let mut n = 0u32;
    for dy in -r..=r {
        for dx in -r..=r {
            let su = (u + dx as f32 * du).clamp(0.0, 1.0);
            let sv = (v + dy as f32 * dv).clamp(0.0, 1.0);
            let px = sample_raw_linear_rgb_at_uv(image, su, sv, recipe);
            if px == [0.0; 3] || !px.iter().all(|c| c.is_finite()) {
                continue;
            }
            for c in 0..3 {
                acc[c] += px[c] as f64;
            }
            n += 1;
        }
    }
    (n > 0).then(|| acc.map(|a| (a / n as f64) as f32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export_output::test_support::gradient_image;

    #[test]
    fn patch_average_is_close_to_point_sample() {
        let img = gradient_image(32, 32);
        let r = DevelopRecipe::default();
        let p = sample_raw_patch_at_uv(&img, 0.5, 0.5, &r, 1).unwrap();
        let c = sample_raw_linear_rgb_at_uv(&img, 0.5, 0.5, &r);
        for ch in 0..3 {
            assert!((p[ch] - c[ch]).abs() < 0.01, "{p:?} vs {c:?}");
        }
    }
}
