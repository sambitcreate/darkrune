//! Builds the deterministic `512×512` CIE Lab [`MaskGuide`] used by Magic Brush and Refine Mask
//! from a decoded [`LinearImage`] (scene-linear, pre-develop), shared by GUI, `rd` CLI and MCP.

use rune_editor_core::layers::LAYER_MASK_TILE_SIZE;
use rune_editor_core::magic_mask::MaskGuide;

use crate::LinearImage;

/// Box-averages `img` into a `LAYER_MASK_TILE_SIZE²` Lab guide grid in normalized UV space.
/// Returns a black guide for an empty/invalid buffer.
pub fn mask_guide_from_image(img: &LinearImage) -> MaskGuide {
    let (w, h) = (img.width as usize, img.height as usize);
    if !img.has_valid_buffer() {
        return MaskGuide::from_linear_rgb(0, 0, LAYER_MASK_TILE_SIZE, |_, _| [0.0; 3]);
    }
    let px = &img.rgba16f;
    MaskGuide::from_linear_rgb(w, h, LAYER_MASK_TILE_SIZE, |x, y| {
        let i = (y * w + x) * 4;
        [px[i].to_f32(), px[i + 1].to_f32(), px[i + 2].to_f32()]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guide_from_synthetic_image_is_deterministic_and_sized() {
        let img = crate::export_output::test_support::gradient_image(64, 48);
        let a = mask_guide_from_image(&img);
        let b = mask_guide_from_image(&img);
        assert_eq!(a.size, LAYER_MASK_TILE_SIZE);
        assert_eq!(a.lab.len(), LAYER_MASK_TILE_SIZE * LAYER_MASK_TILE_SIZE);
        assert_eq!(a, b);
    }
}
