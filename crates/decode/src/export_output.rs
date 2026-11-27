//! Capture One-style "Process Recipe" output stages layered on top of the shared export path
//! (`crate::export`): embedded ICC output profiles, plus the output-scaling, output-sharpening
//! and image-watermark stages.
//!
//! `export.rs` calls into this module through single-line hooks so the core develop/export
//! pipeline stays untouched.

use std::path::Path;

use crate::DecodeError;
use crate::export::ExportOptions;

/// Post-encode finishing hook: injects the ICC output profile (when `options.embed_icc`) into
/// the encoded container bytes before the atomic temp-file write.
pub(crate) fn finish_encoded(
    encoded: Vec<u8>,
    options: &ExportOptions,
    dest: &Path,
) -> Result<Vec<u8>, DecodeError> {
    if !options.embed_icc {
        return Ok(encoded);
    }
    crate::icc_embed::embed_icc_profile(&encoded, options.format, options.color_space)
        .map_err(|e| DecodeError::InvalidBuffer(format!("{} ({})", e, dest.display())))
}

#[cfg(test)]
pub(crate) mod test_support {
    use half::f16;

    use crate::LinearImage;

    /// Deterministic linear-light gradient test image.
    pub(crate) fn gradient_image(w: u32, h: u32) -> LinearImage {
        let mut rgba16f = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let u = x as f32 / w.max(2).saturating_sub(1) as f32;
                let v = y as f32 / h.max(2).saturating_sub(1) as f32;
                rgba16f.push(f16::from_f32(0.02 + 0.6 * u));
                rgba16f.push(f16::from_f32(0.05 + 0.4 * v));
                rgba16f.push(f16::from_f32(0.18));
                rgba16f.push(f16::from_f32(1.0));
            }
        }
        LinearImage {
            width: w,
            height: h,
            rgba16f,
            histogram_proxy: vec![[0.2, 0.2, 0.2]; 16],
            display_name: "gradient.tif".to_owned(),
            source_path: None,
            format_label: "TIFF".to_owned(),
            exif: None,
            camera_calibration: None,
        }
    }

    pub(crate) fn temp_dir(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "rune_export_output_{tag}_{}_{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        dir
    }
}

#[cfg(test)]
mod tests {
    use rune_editor_core::DevelopRecipe;

    use super::test_support::{gradient_image, temp_dir};
    use crate::container;
    use crate::export::{ExportColorSpace, ExportFormat, ExportOptions, export_image_with_options};
    use crate::icc_embed::{self, TIFF_TAG_ICC, output_icc_profile};

    #[test]
    fn every_format_embeds_icc_and_still_decodes() {
        let img = gradient_image(40, 24);
        let dir = temp_dir("icc");
        let formats = [
            (ExportFormat::Jpeg { quality: 90 }, "jpg"),
            (ExportFormat::Png8, "png"),
            (ExportFormat::Png16, "png"),
            (ExportFormat::Tiff16, "tif"),
            (ExportFormat::WebP, "webp"),
        ];
        for cs in ExportColorSpace::ALL {
            for (i, (format, ext)) in formats.iter().enumerate() {
                let dest = dir.join(format!("out_{}_{i}.{ext}", cs.cli_slug()));
                let opts = ExportOptions {
                    format: *format,
                    color_space: cs,
                    strip_metadata: true,
                    ..ExportOptions::default()
                };
                export_image_with_options(&img, &DevelopRecipe::default(), &dest, &opts)
                    .unwrap_or_else(|e| panic!("{cs:?} {format:?}: {e}"));
                let bytes = std::fs::read(&dest).unwrap();
                let icc = match format {
                    ExportFormat::Jpeg { .. } => icc_embed::jpeg_extract_icc(&bytes),
                    ExportFormat::Png8 | ExportFormat::Png16 => icc_embed::png_extract_icc(&bytes),
                    ExportFormat::Tiff16 => {
                        container::tiff_read_ifd0_tag(&bytes, TIFF_TAG_ICC).unwrap()
                    }
                    ExportFormat::WebP => container::webp_find_chunk(&bytes, *b"ICCP").unwrap(),
                };
                assert_eq!(
                    icc.as_deref(),
                    Some(output_icc_profile(cs)),
                    "{cs:?} {format:?} embedded profile"
                );
                let decoded = image::load_from_memory(&bytes)
                    .unwrap_or_else(|e| panic!("{cs:?} {format:?} re-decode: {e}"));
                assert_eq!((decoded.width(), decoded.height()), (40, 24));
            }
        }
        // `embed_icc: false` writes a bare container.
        let dest = dir.join("bare.jpg");
        let opts = ExportOptions {
            embed_icc: false,
            ..ExportOptions::default()
        };
        export_image_with_options(&img, &DevelopRecipe::default(), &dest, &opts).unwrap();
        assert!(icc_embed::jpeg_extract_icc(&std::fs::read(&dest).unwrap()).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn adobe_rgb_export_encodes_wider_gamut_values() {
        let img = gradient_image(8, 8);
        let render = |cs| {
            crate::export::render_developed_srgb_f32(
                &img,
                &DevelopRecipe::default(),
                &ExportOptions {
                    color_space: cs,
                    ..ExportOptions::default()
                },
            )
            .unwrap()
            .2
        };
        let srgb = render(ExportColorSpace::Srgb);
        let adobe = render(ExportColorSpace::AdobeRgb);
        // Saturated red-ish corner: Adobe RGB needs less red drive than sRGB for the same color.
        let px = 7;
        assert!(
            adobe[px][0] < srgb[px][0],
            "{:?} vs {:?}",
            adobe[px],
            srgb[px]
        );
        // Round-tripping Adobe RGB back to linear sRGB recovers the sRGB render (< 2e-3).
        let to_lin = crate::icc_embed::srgb_decode;
        for (a, s) in adobe.iter().zip(&srgb) {
            let la = a.map(crate::icc_embed::adobe_rgb_decode);
            // Inverse of linear_srgb_to_adobe_rgb.
            let g = la[1];
            let r = (la[0] - 0.284_874_4 * g) / 0.715_125_6;
            let b = (la[2] - 0.041_161_9 * g) / 0.958_838_1;
            for (got, want) in [r, g, b].iter().zip(s.map(to_lin)) {
                assert!((got - want).abs() < 2e-3, "{got} vs {want}");
            }
        }
    }
}
