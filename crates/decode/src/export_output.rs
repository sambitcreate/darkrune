//! Capture One-style "Process Recipe" output stages layered on top of the shared export path
//! (`crate::export`): embedded ICC output profiles, plus the output-scaling, output-sharpening
//! and image-watermark stages.
//!
//! `export.rs` calls into this module through single-line hooks so the core develop/export
//! pipeline stays untouched.

use std::path::Path;

use rayon::prelude::*;
use rune_editor_core::export_output::{OutputScale, OutputSharpenMode, print_sharpen_sigma_px};

use crate::DecodeError;
use crate::export::ExportOptions;

/// Resolves the exported pixel size for a `w × h` (geometry-cropped) frame.
///
/// [`OutputScale::Original`] preserves the legacy `max_edge` long-edge cap (downscale only) so
/// existing recipes, CLI flags, and MCP calls behave exactly as before.
pub(crate) fn resolve_output_size(w: u32, h: u32, options: &ExportOptions) -> (u32, u32) {
    match options.scale {
        OutputScale::Original => match options.max_edge {
            Some(limit) => crate::raw::fit_dimensions(w, h, limit.max(1)),
            None => (w.max(1), h.max(1)),
        },
        scale => scale.target_size(w, h, options.allow_upscale),
    }
}

/// Merges top-level (CLI flag / MCP argument) output options into a multi-recipe spec without
/// clobbering values the recipe set explicitly: scaling is inherited only when the recipe keeps
/// its original size, Print/Off sharpening only when the recipe uses the default Screen mode,
/// `embed_icc: false` always propagates, and a logo watermark fills an inactive one.
pub fn inherit_output_options(base: &ExportOptions, recipe: &mut ExportOptions) {
    if base.scale != OutputScale::Original
        && recipe.scale == OutputScale::Original
        && recipe.max_edge.is_none()
    {
        recipe.scale = base.scale;
        recipe.allow_upscale = base.allow_upscale;
    }
    if base.sharpen_mode != OutputSharpenMode::Screen
        && recipe.sharpen_mode == OutputSharpenMode::Screen
    {
        recipe.sharpen_mode = base.sharpen_mode;
        recipe.print_viewing_distance_cm = base.print_viewing_distance_cm;
        recipe.print_ppi = base.print_ppi;
        if base.sharpen_mode == OutputSharpenMode::Print && recipe.output_sharpen <= 0.001 {
            recipe.output_sharpen = base.output_sharpen;
        }
    }
    if !base.embed_icc {
        recipe.embed_icc = false;
    }
    if base.logo_watermark.is_active() && !recipe.logo_watermark.is_active() {
        recipe.logo_watermark = base.logo_watermark.clone();
    }
}

/// Effective post-resize output sharpening stage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum OutputSharpen {
    None,
    /// Legacy fixed 3×3 Gaussian unsharp mask (`amount` in `0..=1`).
    Screen(f32),
    /// Viewing-distance-driven Gaussian unsharp mask.
    Print {
        amount: f32,
        sigma: f32,
    },
}

pub(crate) fn effective_sharpen(options: &ExportOptions) -> OutputSharpen {
    let amount = if options.output_sharpen.is_finite() {
        options.output_sharpen.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if amount <= 0.001 {
        return OutputSharpen::None;
    }
    match options.sharpen_mode {
        OutputSharpenMode::Off => OutputSharpen::None,
        OutputSharpenMode::Screen => OutputSharpen::Screen(amount),
        OutputSharpenMode::Print => OutputSharpen::Print {
            amount,
            sigma: print_sharpen_sigma_px(options.print_viewing_distance_cm, options.print_ppi),
        },
    }
}

/// Dispatches the output sharpening stage on an encoded `[0, 1]` RGB buffer.
pub(crate) fn apply_output_sharpen(
    src: &[[f32; 3]],
    w: usize,
    h: usize,
    stage: OutputSharpen,
    screen: impl Fn(&[[f32; 3]], usize, usize, f32) -> Vec<[f32; 3]>,
) -> Vec<[f32; 3]> {
    match stage {
        OutputSharpen::None => src.to_vec(),
        OutputSharpen::Screen(amount) => screen(src, w, h, amount),
        OutputSharpen::Print { amount, sigma } => print_sharpen_buffer(src, w, h, amount, sigma),
    }
}

fn gaussian_kernel(sigma: f32) -> Vec<f32> {
    let sigma = sigma.clamp(0.3, 4.0);
    let radius = (sigma * 3.0).ceil() as isize;
    let mut k: Vec<f32> = (-radius..=radius)
        .map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp())
        .collect();
    let sum: f32 = k.iter().sum();
    for v in &mut k {
        *v /= sum;
    }
    k
}

/// Print output sharpening: separable Gaussian unsharp mask (sigma from viewing distance + ppi)
/// with a soft noise threshold, compensating for ink spread / paper diffusion.
pub(crate) fn print_sharpen_buffer(
    src: &[[f32; 3]],
    w: usize,
    h: usize,
    amount: f32,
    sigma: f32,
) -> Vec<[f32; 3]> {
    if w == 0 || h == 0 {
        return src.to_vec();
    }
    let kernel = gaussian_kernel(sigma);
    let r = (kernel.len() / 2) as isize;
    let gain = amount.clamp(0.0, 1.0) * 1.6;
    const THRESHOLD: f32 = 0.004;

    let mut horiz = vec![[0.0f32; 3]; w * h];
    horiz
        .par_chunks_exact_mut(w)
        .enumerate()
        .for_each(|(y, row)| {
            let base = y * w;
            for (x, out) in row.iter_mut().enumerate() {
                let mut acc = [0.0f32; 3];
                for (ki, kw) in kernel.iter().enumerate() {
                    let sx = (x as isize + ki as isize - r).clamp(0, w as isize - 1) as usize;
                    let p = src[base + sx];
                    acc[0] += p[0] * kw;
                    acc[1] += p[1] * kw;
                    acc[2] += p[2] * kw;
                }
                *out = acc;
            }
        });

    let mut out = vec![[0.0f32; 3]; w * h];
    out.par_chunks_exact_mut(w)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, dst) in row.iter_mut().enumerate() {
                let mut blur = [0.0f32; 3];
                for (ki, kw) in kernel.iter().enumerate() {
                    let sy = (y as isize + ki as isize - r).clamp(0, h as isize - 1) as usize;
                    let p = horiz[sy * w + x];
                    blur[0] += p[0] * kw;
                    blur[1] += p[1] * kw;
                    blur[2] += p[2] * kw;
                }
                let c = src[y * w + x];
                let mut res = [0.0f32; 3];
                for ch in 0..3 {
                    let d = c[ch] - blur[ch];
                    let t = (d.abs() / (2.0 * THRESHOLD)).min(1.0);
                    let soft = t * t * (3.0 - 2.0 * t);
                    res[ch] = (c[ch] + d * gain * soft).clamp(0.0, 1.0);
                }
                *dst = res;
            }
        });
    out
}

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
    fn scaling_modes_drive_exported_dimensions_and_keep_legacy_max_edge() {
        use rune_editor_core::export_output::OutputScale;
        let img = gradient_image(120, 80);
        let dims = |opts: ExportOptions| {
            let (w, h, _) =
                crate::export::render_developed_srgb_f32(&img, &DevelopRecipe::default(), &opts)
                    .unwrap();
            (w, h)
        };
        // Legacy `max_edge` (scale = Original) is unchanged.
        assert_eq!(
            dims(ExportOptions {
                max_edge: Some(60),
                ..ExportOptions::default()
            }),
            (60, 40)
        );
        let with = |scale, up| ExportOptions {
            scale,
            allow_upscale: up,
            ..ExportOptions::default()
        };
        assert_eq!(
            dims(with(OutputScale::Percent { percent: 25.0 }, false)),
            (30, 20)
        );
        assert_eq!(
            dims(with(OutputScale::Width { width: 90 }, false)),
            (90, 60)
        );
        assert_eq!(
            dims(with(OutputScale::Height { height: 40 }, false)),
            (60, 40)
        );
        assert_eq!(
            dims(with(OutputScale::ShortEdge { pixels: 20 }, false)),
            (30, 20)
        );
        assert_eq!(
            dims(with(
                OutputScale::Dimensions {
                    width: 50,
                    height: 50
                },
                false
            )),
            (50, 33)
        );
        // Never upscales unless allowed.
        assert_eq!(
            dims(with(OutputScale::Width { width: 240 }, false)),
            (120, 80)
        );
        assert_eq!(
            dims(with(OutputScale::Width { width: 240 }, true)),
            (240, 160)
        );
        // Written files match.
        let dir = temp_dir("scale");
        let dest = dir.join("w.png");
        let opts = ExportOptions {
            format: ExportFormat::Png8,
            ..with(OutputScale::LongEdge { pixels: 48 }, false)
        };
        export_image_with_options(&img, &DevelopRecipe::default(), &dest, &opts).unwrap();
        let decoded = image::open(&dest).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (48, 32));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn print_sharpening_raises_edge_contrast_and_respects_off() {
        use super::{OutputSharpen, effective_sharpen, print_sharpen_buffer};
        use rune_editor_core::export_output::OutputSharpenMode;
        // Vertical step edge.
        let (w, h) = (16usize, 4usize);
        let src: Vec<[f32; 3]> = (0..w * h)
            .map(|i| if i % w < w / 2 { [0.3; 3] } else { [0.7; 3] })
            .collect();
        let out = print_sharpen_buffer(&src, w, h, 0.8, 1.0);
        let row = &out[w..2 * w];
        assert!(
            row[w / 2 - 1][0] < 0.3 - 0.02,
            "dark side undershoots: {:?}",
            row[w / 2 - 1]
        );
        assert!(
            row[w / 2][0] > 0.7 + 0.02,
            "bright side overshoots: {:?}",
            row[w / 2]
        );
        // Flat regions stay untouched.
        assert!((row[0][0] - 0.3).abs() < 1e-6 && (row[w - 1][0] - 0.7).abs() < 1e-6);
        // Flat field is unchanged (no noise amplification).
        let flat = vec![[0.5f32; 3]; 64];
        assert!(
            print_sharpen_buffer(&flat, 8, 8, 1.0, 2.0)
                .iter()
                .all(|p| (p[0] - 0.5).abs() < 1e-6)
        );

        let base = ExportOptions {
            output_sharpen: 0.5,
            ..ExportOptions::default()
        };
        assert_eq!(effective_sharpen(&base), OutputSharpen::Screen(0.5));
        let off = ExportOptions {
            sharpen_mode: OutputSharpenMode::Off,
            ..base.clone()
        };
        assert_eq!(effective_sharpen(&off), OutputSharpen::None);
        let print = ExportOptions {
            sharpen_mode: OutputSharpenMode::Print,
            print_viewing_distance_cm: 100.0,
            ..base.clone()
        };
        match effective_sharpen(&print) {
            OutputSharpen::Print { amount, sigma } => {
                assert_eq!(amount, 0.5);
                assert!(sigma > 1.5, "{sigma}");
            }
            other => panic!("{other:?}"),
        }
        // Full export path: print sharpening changes pixels vs. off.
        let img = gradient_image(32, 32);
        let mut opts_a = print.clone();
        opts_a.format = ExportFormat::Png16;
        let dir = temp_dir("print");
        let a = dir.join("a.png");
        let b = dir.join("b.png");
        export_image_with_options(&img, &DevelopRecipe::default(), &a, &opts_a).unwrap();
        let mut opts_b = opts_a.clone();
        opts_b.sharpen_mode = OutputSharpenMode::Off;
        export_image_with_options(&img, &DevelopRecipe::default(), &b, &opts_b).unwrap();
        assert_ne!(std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_recipe_json_without_new_fields_still_loads() {
        let json = r#"{"format":{"jpeg":{"quality":80}},"max_edge":1024,"output_sharpen":0.3}"#;
        let opts: ExportOptions = serde_json::from_str(json).unwrap();
        assert_eq!(opts.max_edge, Some(1024));
        assert!(opts.embed_icc);
        assert_eq!(opts.print_ppi, 300);
        assert_eq!(
            opts.sharpen_mode,
            rune_editor_core::export_output::OutputSharpenMode::Screen
        );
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
