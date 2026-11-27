//! Soft-proofed previews through the shared CPU export path (`rd preview --proof`, MCP
//! `rune_preview_photo` `proof`).
//!
//! The develop render is produced by [`crate::export::render_developed_srgb_f32`] (the same
//! pipeline as every export), then the viewer-only proof stage
//! [`rune_editor_core::soft_proof::apply_soft_proof`] — the CPU twin of `apply_soft_proof` in
//! `shaders/develop.wgsl` — is applied per pixel at `f32` precision before 8/16-bit encoding.
//! The result is always written as an **sRGB display simulation** of the proof target: the file
//! shows what the GUI viewer shows with View → Proof Profile enabled. Proofing never changes the
//! recipe or regular exports.

use std::path::Path;

use image::ExtendedColorType;
use image::codecs::jpeg::JpegEncoder;
use rune_editor_core::DevelopRecipe;
use rune_editor_core::soft_proof::{SoftProofSettings, apply_soft_proof_srgb_buffer};

use crate::export::{ExportColorSpace, ExportFormat, ExportOptions};
use crate::{DecodeError, LinearImage};

/// Summary of a proofed render.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProofRenderStats {
    pub width: u32,
    pub height: u32,
    /// Percentage (`0..=100`) of pixels outside the proof gamut.
    pub out_of_gamut_pct: f32,
}

/// Renders `image` through the full export pipeline and applies the soft-proof stage, returning
/// the encoded-sRGB `[0, 1]` buffer and stats. `options.color_space` is forced to sRGB.
pub fn render_proofed_srgb_f32(
    image: &LinearImage,
    recipe: &DevelopRecipe,
    options: &ExportOptions,
    proof: &SoftProofSettings,
) -> Result<(Vec<[f32; 3]>, ProofRenderStats), DecodeError> {
    let opts = ExportOptions {
        color_space: ExportColorSpace::Srgb,
        ..options.clone()
    };
    let (w, h, mut px) = crate::export::render_developed_srgb_f32(image, recipe, &opts)?;
    let frac = apply_soft_proof_srgb_buffer(&mut px, proof);
    Ok((
        px,
        ProofRenderStats {
            width: w,
            height: h,
            out_of_gamut_pct: frac * 100.0,
        },
    ))
}

/// Renders a soft-proofed preview and writes it atomically to `dest` (temp dotfile, `sync_all`,
/// `rename`), refusing source/RAW destinations via [`crate::guard_not_source`] when the image
/// has a source path. Overwrite policy is the caller's responsibility.
pub fn export_proofed_preview(
    image: &LinearImage,
    recipe: &DevelopRecipe,
    dest: &Path,
    options: &ExportOptions,
    proof: &SoftProofSettings,
) -> Result<ProofRenderStats, DecodeError> {
    if let Some(src) = image.source_path.as_deref() {
        crate::guard_not_source(src, dest)?;
    }
    let opts = ExportOptions {
        color_space: ExportColorSpace::Srgb,
        ..options.clone()
    };
    let (px, stats) = render_proofed_srgb_f32(image, recipe, &opts, proof)?;
    crate::contact_sheet::write_encoded_rgb_atomic(dest, stats.width, stats.height, &px, &opts)?;
    Ok(stats)
}

/// In-memory JPEG variant used for MCP inline previews.
pub fn proofed_preview_jpeg_vec(
    image: &LinearImage,
    recipe: &DevelopRecipe,
    max_edge: u32,
    quality: u8,
    proof: &SoftProofSettings,
) -> Result<(Vec<u8>, ProofRenderStats), DecodeError> {
    let quality = quality.clamp(1, 100);
    let options = ExportOptions {
        format: ExportFormat::Jpeg { quality },
        max_edge: (max_edge > 0).then_some(max_edge),
        respect_crop: true,
        output_sharpen: 0.0,
        ..ExportOptions::default()
    };
    let (px, stats) = render_proofed_srgb_f32(image, recipe, &options, proof)?;
    let rgb8: Vec<u8> = px
        .iter()
        .flat_map(|p| p.map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8))
        .collect();
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, quality)
        .encode(&rgb8, stats.width, stats.height, ExtendedColorType::Rgb8)
        .map_err(|source| DecodeError::Image {
            path: image
                .source_path
                .clone()
                .unwrap_or_else(|| image.display_name.clone().into()),
            source,
        })?;
    Ok((out, stats))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export_output::test_support::{gradient_image, temp_dir};
    use rune_editor_core::soft_proof::ProofProfile;

    fn cmyk(warn: bool) -> SoftProofSettings {
        SoftProofSettings {
            profile: ProofProfile::Cmyk,
            gamut_warning: warn,
            ink_limit_pct: 240.0,
        }
    }

    #[test]
    fn proof_off_matches_plain_export_render_and_cmyk_changes_it() {
        let img = gradient_image(48, 32);
        let recipe = DevelopRecipe {
            saturation: 0.6,
            ..DevelopRecipe::default()
        };
        let opts = ExportOptions::default();
        let (_, _, plain) = crate::export::render_developed_srgb_f32(&img, &recipe, &opts).unwrap();
        let (off, st) =
            render_proofed_srgb_f32(&img, &recipe, &opts, &SoftProofSettings::default()).unwrap();
        assert_eq!(off, plain);
        assert_eq!(st.out_of_gamut_pct, 0.0);
        let (proofed, st) = render_proofed_srgb_f32(&img, &recipe, &opts, &cmyk(false)).unwrap();
        assert_ne!(proofed, plain);
        assert_eq!((st.width, st.height), (48, 32));
        // Paper white: nothing in a print proof is brighter than the simulated paper.
        let paper = rune_editor_core::soft_proof::PAPER_WHITE;
        assert!(proofed.iter().all(|p| p[0] <= paper[0] + 1e-4));
    }

    #[test]
    fn proofed_preview_is_written_atomically_and_jpeg_vec_decodes() {
        let img = gradient_image(40, 24);
        let dir = temp_dir("soft_proof_export");
        let dest = dir.join("proof.png");
        let opts = ExportOptions {
            format: ExportFormat::Png8,
            ..ExportOptions::default()
        };
        let stats =
            export_proofed_preview(&img, &DevelopRecipe::default(), &dest, &opts, &cmyk(true))
                .unwrap();
        assert!(dest.exists());
        let decoded = image::open(&dest).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (40, 24));
        assert!(stats.out_of_gamut_pct >= 0.0 && stats.out_of_gamut_pct <= 100.0);
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with('.'))
            .collect();
        assert!(leftovers.is_empty(), "no temp dotfiles left behind");
        let (jpeg, st) =
            proofed_preview_jpeg_vec(&img, &DevelopRecipe::default(), 32, 80, &cmyk(false))
                .unwrap();
        assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);
        assert!(st.width <= 32 && st.height <= 32);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
