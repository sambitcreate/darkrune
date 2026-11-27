//! Capture One-style "Process Recipe" output stages layered on top of the shared export path
//! (`crate::export`): embedded ICC output profiles, plus the output-scaling, output-sharpening
//! and image-watermark stages.
//!
//! `export.rs` calls into this module through single-line hooks so the core develop/export
//! pipeline stays untouched.

use std::path::Path;

use rayon::prelude::*;
use rune_editor_core::export_output::{
    ImageWatermark, OutputScale, OutputSharpenMode, WatermarkPosition, print_sharpen_sigma_px,
};

use crate::DecodeError;
use crate::export::{ExportColorSpace, ExportOptions};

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

/// Maximum logo watermark file size (64 MiB).
pub const MAX_LOGO_BYTES: u64 = 64 * 1024 * 1024;
/// Maximum logo watermark pixel count (50 MP).
pub const MAX_LOGO_PIXELS: u64 = 50_000_000;
/// Raster extensions accepted for logo watermarks.
pub const LOGO_EXTENSIONS: [&str; 4] = ["png", "jpg", "jpeg", "webp"];

/// Validates a logo watermark path: non-empty, allowed raster extension, existing regular file
/// within [`MAX_LOGO_BYTES`], and never the source photo itself (path or file identity).
pub fn validate_logo_path(path: &Path, source: Option<&Path>) -> Result<(), DecodeError> {
    validate_logo_path_with_limit(path, source, MAX_LOGO_BYTES)
}

fn validate_logo_path_with_limit(
    path: &Path,
    source: Option<&Path>,
    max_bytes: u64,
) -> Result<(), DecodeError> {
    if path.as_os_str().is_empty() {
        return Err(DecodeError::InvalidPath(
            "Logo watermark path is empty".to_owned(),
        ));
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if !LOGO_EXTENSIONS.contains(&ext.as_str()) {
        return Err(DecodeError::InvalidPath(format!(
            "Logo watermark '{}' must be a .png, .jpg, .jpeg, or .webp raster",
            path.display()
        )));
    }
    let meta = std::fs::metadata(path).map_err(|e| {
        DecodeError::InvalidPath(format!(
            "Logo watermark '{}' is not readable: {e}",
            path.display()
        ))
    })?;
    if !meta.is_file() {
        return Err(DecodeError::InvalidPath(format!(
            "Logo watermark '{}' is not a regular file",
            path.display()
        )));
    }
    if meta.len() > max_bytes {
        return Err(DecodeError::InvalidPath(format!(
            "Logo watermark '{}' is {} bytes (limit {max_bytes})",
            path.display(),
            meta.len()
        )));
    }
    if let Some(src) = source {
        let same_identity = {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                std::fs::metadata(src)
                    .map(|m| m.dev() == meta.dev() && m.ino() == meta.ino())
                    .unwrap_or(false)
            }
            #[cfg(not(unix))]
            {
                false
            }
        };
        let same_path = match (std::fs::canonicalize(src), std::fs::canonicalize(path)) {
            (Ok(a), Ok(b)) => a == b,
            _ => src == path,
        };
        if same_identity || same_path {
            return Err(DecodeError::InvalidPath(
                "Logo watermark cannot be the source photo being exported".to_owned(),
            ));
        }
    }
    Ok(())
}

/// Validates the logo watermark of `options` (when active) before any file is written.
pub fn validate_logo_options(
    options: &ExportOptions,
    source: Option<&Path>,
) -> Result<(), DecodeError> {
    if options.logo_watermark.is_active() {
        validate_logo_path(&options.logo_watermark.path, source)?;
    }
    Ok(())
}

/// Decoded logo watermark ready for compositing (straight-alpha sRGB 8-bit RGBA).
pub(crate) struct LoadedLogo {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    wm: ImageWatermark,
}

/// Loads and validates the active logo watermark of `options` (`None` when inactive).
pub(crate) fn load_logo(
    options: &ExportOptions,
    source: Option<&Path>,
) -> Result<Option<LoadedLogo>, DecodeError> {
    load_logo_with_limits(options, source, MAX_LOGO_BYTES, MAX_LOGO_PIXELS)
}

fn load_logo_with_limits(
    options: &ExportOptions,
    source: Option<&Path>,
    max_bytes: u64,
    max_pixels: u64,
) -> Result<Option<LoadedLogo>, DecodeError> {
    let wm = options.logo_watermark.sanitized();
    if !wm.is_active() {
        return Ok(None);
    }
    validate_logo_path_with_limit(&wm.path, source, max_bytes)?;
    let image_err = |source| DecodeError::Image {
        path: wm.path.clone(),
        source,
    };
    let io_err = |source| DecodeError::Io {
        path: wm.path.clone(),
        source,
    };
    let open = || -> Result<image::ImageReader<std::io::BufReader<std::fs::File>>, DecodeError> {
        let reader = image::ImageReader::open(&wm.path)
            .map_err(io_err)?
            .with_guessed_format()
            .map_err(io_err)?;
        match reader.format() {
            Some(image::ImageFormat::Png | image::ImageFormat::Jpeg | image::ImageFormat::WebP) => {
                Ok(reader)
            }
            _ => Err(DecodeError::InvalidPath(format!(
                "Logo watermark '{}' is not a PNG, JPEG, or WebP image",
                wm.path.display()
            ))),
        }
    };
    let (w, h) = open()?.into_dimensions().map_err(image_err)?;
    if w == 0 || h == 0 || w as u64 * h as u64 > max_pixels {
        return Err(DecodeError::InvalidPath(format!(
            "Logo watermark '{}' is {w}×{h} (limit {max_pixels} pixels)",
            wm.path.display()
        )));
    }
    let mut reader = open()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(w);
    limits.max_image_height = Some(h);
    limits.max_alloc = Some(max_pixels.saturating_mul(16).max(1 << 20));
    reader.limits(limits);
    let rgba = reader.decode().map_err(image_err)?.to_rgba8();
    Ok(Some(LoadedLogo {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
        wm,
    }))
}

fn srgb8_to_linear_lut() -> &'static [f32; 256] {
    static LUT: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    LUT.get_or_init(|| {
        let mut t = [0.0f32; 256];
        for (i, v) in t.iter_mut().enumerate() {
            *v = crate::icc_embed::srgb_decode(i as f32 / 255.0);
        }
        t
    })
}

/// Separable tent-filter taps (area-averaging when downscaling, bilinear when upscaling).
fn tent_taps(src_len: usize, dst_len: usize) -> Vec<Vec<(usize, f32)>> {
    let scale = src_len as f32 / dst_len.max(1) as f32;
    let support = scale.max(1.0);
    (0..dst_len)
        .map(|i| {
            let center = (i as f32 + 0.5) * scale - 0.5;
            let lo = (center - support).floor().max(0.0) as usize;
            let hi = ((center + support).ceil() as usize).min(src_len - 1);
            let mut taps: Vec<(usize, f32)> = (lo..=hi)
                .filter_map(|si| {
                    let wgt = 1.0 - (si as f32 - center).abs() / support;
                    (wgt > 0.0).then_some((si, wgt))
                })
                .collect();
            let sum: f32 = taps.iter().map(|t| t.1).sum();
            if sum > 0.0 {
                for t in &mut taps {
                    t.1 /= sum;
                }
            } else {
                let nearest = (center.round().max(0.0) as usize).min(src_len - 1);
                taps = vec![(nearest, 1.0)];
            }
            taps
        })
        .collect()
}

/// Resamples straight-alpha sRGB8 RGBA into premultiplied linear-light `[r, g, b, a]`.
fn resample_logo_premul_linear(logo: &LoadedLogo, tw: usize, th: usize) -> Vec<[f32; 4]> {
    let (lw, lh) = (logo.width as usize, logo.height as usize);
    let lut = srgb8_to_linear_lut();
    let xt = tent_taps(lw, tw);
    let yt = tent_taps(lh, th);
    let mut horiz = vec![[0.0f32; 4]; tw * lh];
    horiz
        .par_chunks_exact_mut(tw)
        .enumerate()
        .for_each(|(y, row)| {
            let base = y * lw * 4;
            for (x, out) in row.iter_mut().enumerate() {
                let mut acc = [0.0f32; 4];
                for &(sx, wgt) in &xt[x] {
                    let p = &logo.rgba[base + sx * 4..base + sx * 4 + 4];
                    let a = p[3] as f32 / 255.0;
                    acc[0] += lut[p[0] as usize] * a * wgt;
                    acc[1] += lut[p[1] as usize] * a * wgt;
                    acc[2] += lut[p[2] as usize] * a * wgt;
                    acc[3] += a * wgt;
                }
                *out = acc;
            }
        });
    let mut out = vec![[0.0f32; 4]; tw * th];
    out.par_chunks_exact_mut(tw)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, dst) in row.iter_mut().enumerate() {
                let mut acc = [0.0f32; 4];
                for &(sy, wgt) in &yt[y] {
                    let p = horiz[sy * tw + x];
                    for c in 0..4 {
                        acc[c] += p[c] * wgt;
                    }
                }
                *dst = acc.map(|v| v.max(0.0));
            }
        });
    out
}

/// Composites a loaded logo onto an encoded output buffer (`cs` transfer + gamut) using
/// premultiplied-alpha "over" blending in linear light.
pub(crate) fn composite_logo(
    buf: &mut [[f32; 3]],
    width: usize,
    height: usize,
    logo: &LoadedLogo,
    cs: ExportColorSpace,
) {
    if width == 0 || height == 0 || logo.width == 0 || logo.height == 0 {
        return;
    }
    let wm = &logo.wm;
    let out_long = width.max(height) as f32;
    let logo_long = logo.width.max(logo.height) as f32;
    let f = (wm.scale / 100.0 * out_long / logo_long).max(1e-6);
    let tw = ((logo.width as f32 * f).round() as usize).clamp(1, width * 2);
    let th = ((logo.height as f32 * f).round() as usize).clamp(1, height * 2);
    let premul = resample_logo_premul_linear(logo, tw, th);

    let mx = (width as f32 * 0.035).round() as isize;
    let my = (height as f32 * 0.035).round() as isize;
    let (w, h, tw_i, th_i) = (width as isize, height as isize, tw as isize, th as isize);
    let (bx, by) = match wm.position {
        WatermarkPosition::BottomRight => (w - tw_i - mx, h - th_i - my),
        WatermarkPosition::BottomLeft => (mx, h - th_i - my),
        WatermarkPosition::TopRight => (w - tw_i - mx, my),
        WatermarkPosition::TopLeft => (mx, my),
        WatermarkPosition::Center => ((w - tw_i) / 2, (h - th_i) / 2),
    };
    let ox = bx + (wm.offset_x / 100.0 * width as f32).round() as isize;
    let oy = by + (wm.offset_y / 100.0 * height as f32).round() as isize;
    let opacity = wm.opacity;

    for ly in 0..th_i {
        let py = oy + ly;
        if py < 0 || py >= h {
            continue;
        }
        for lx in 0..tw_i {
            let px = ox + lx;
            if px < 0 || px >= w {
                continue;
            }
            let p = premul[(ly * tw_i + lx) as usize];
            let a = (p[3] * opacity).clamp(0.0, 1.0);
            if a <= 1e-5 {
                continue;
            }
            let lin_srgb = [p[0] * opacity, p[1] * opacity, p[2] * opacity];
            let col = match cs {
                ExportColorSpace::Srgb => lin_srgb,
                ExportColorSpace::DisplayP3 => crate::export::linear_srgb_to_display_p3(lin_srgb),
                ExportColorSpace::AdobeRgb => crate::icc_embed::linear_srgb_to_adobe_rgb(lin_srgb),
            };
            let idx = py as usize * width + px as usize;
            let dst = buf[idx];
            let mut out = [0.0f32; 3];
            for c in 0..3 {
                let d = crate::icc_embed::decode_output_trc(cs, dst[c]);
                out[c] = crate::icc_embed::encode_output_trc(cs, col[c] + d * (1.0 - a));
            }
            buf[idx] = out;
        }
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
            (ExportFormat::Psd8, "psd"),
            (ExportFormat::Psd16, "psd"),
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
                    ExportFormat::Psd8 | ExportFormat::Psd16 => {
                        crate::psd::psd_find_image_resource(&bytes, crate::psd::PSD_RESOURCE_ICC)
                    }
                };
                assert_eq!(
                    icc.as_deref(),
                    Some(output_icc_profile(cs)),
                    "{cs:?} {format:?} embedded profile"
                );
                if matches!(format, ExportFormat::Psd8 | ExportFormat::Psd16) {
                    let d = crate::psd::decode_psd(&bytes)
                        .unwrap_or_else(|e| panic!("{cs:?} {format:?} re-decode: {e}"));
                    assert_eq!((d.width, d.height), (40, 24));
                    continue;
                }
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

    fn write_logo(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
        // 20×10 logo: left half opaque pure red, right half fully transparent.
        let mut img = image::RgbaImage::new(20, 10);
        for (x, _, p) in img.enumerate_pixels_mut() {
            *p = if x < 10 {
                image::Rgba([255, 0, 0, 255])
            } else {
                image::Rgba([0, 255, 0, 0])
            };
        }
        let path = dir.join(name);
        img.save(&path).unwrap();
        path
    }

    fn solid_gray(w: u32, h: u32) -> crate::LinearImage {
        let mut img = gradient_image(w, h);
        for (i, v) in img.rgba16f.iter_mut().enumerate() {
            if i % 4 != 3 {
                *v = half::f16::from_f32(0.18);
            }
        }
        img
    }

    #[test]
    fn logo_watermark_composites_premultiplied_in_linear_light() {
        use rune_editor_core::export_output::{ImageWatermark, WatermarkPosition};
        let dir = temp_dir("logo");
        let logo_path = write_logo(&dir, "logo.png");
        let img = solid_gray(200, 100);
        let render = |wm: ImageWatermark, cs| {
            let opts = ExportOptions {
                logo_watermark: wm,
                color_space: cs,
                format: ExportFormat::Png16,
                ..ExportOptions::default()
            };
            let dest = dir.join(format!("out_{}.png", std::process::id()));
            let _ = std::fs::remove_file(&dest);
            export_image_with_options(&img, &DevelopRecipe::default(), &dest, &opts).unwrap();
            image::open(&dest).unwrap().to_rgb16()
        };
        let base = ImageWatermark {
            enabled: true,
            path: logo_path.clone(),
            opacity: 1.0,
            scale: 20.0,
            position: WatermarkPosition::TopLeft,
            ..ImageWatermark::default()
        };
        let plain = render(ImageWatermark::default(), ExportColorSpace::Srgb);
        let marked = render(base.clone(), ExportColorSpace::Srgb);
        // Logo long edge = 20% of 200 = 40 px → 40×20 at margin (7, 4).
        let red = marked.get_pixel(7 + 5, 4 + 10);
        assert!(
            red[0] > 60_000 && red[1] < 2_000 && red[2] < 2_000,
            "opaque half: {red:?}"
        );
        // Transparent half and untouched areas keep the photo.
        assert_eq!(
            marked.get_pixel(7 + 35, 4 + 10),
            plain.get_pixel(7 + 35, 4 + 10)
        );
        assert_eq!(marked.get_pixel(150, 80), plain.get_pixel(150, 80));
        // Half opacity blends in linear light: result ≈ encode(0.5·1 + 0.5·lin(gray)).
        let half = render(
            ImageWatermark {
                opacity: 0.5,
                ..base.clone()
            },
            ExportColorSpace::Srgb,
        );
        let g = plain.get_pixel(12, 14)[0] as f32 / 65535.0;
        let expect = rune_editor_core::linear_to_srgb(0.5 + 0.5 * crate::icc_embed::srgb_decode(g));
        let got = half.get_pixel(12, 14)[0] as f32 / 65535.0;
        assert!((got - expect).abs() < 2e-3, "{got} vs {expect}");
        // X/Y offsets move the logo.
        let shifted = render(
            ImageWatermark {
                offset_x: 25.0,
                ..base.clone()
            },
            ExportColorSpace::Srgb,
        );
        assert_eq!(shifted.get_pixel(12, 14), plain.get_pixel(12, 14));
        assert!(shifted.get_pixel(12 + 50, 14)[0] > 60_000);
        // Adobe RGB output encodes sRGB red at its Adobe RGB coordinates (R < 1).
        let adobe = render(base, ExportColorSpace::AdobeRgb);
        let ar = adobe.get_pixel(12, 14);
        let expect_r = crate::icc_embed::adobe_rgb_encode(0.715_125_6);
        assert!((ar[0] as f32 / 65535.0 - expect_r).abs() < 2e-3, "{ar:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn logo_watermark_validation_rejects_unsafe_inputs() {
        use super::{load_logo_with_limits, validate_logo_path};
        use rune_editor_core::export_output::ImageWatermark;
        let dir = temp_dir("logo_bad");
        let logo = write_logo(&dir, "logo.png");
        assert!(validate_logo_path(&logo, None).is_ok());
        assert!(validate_logo_path(&dir.join("missing.png"), None).is_err());
        let as_dir = dir.join("folder.png");
        std::fs::create_dir_all(&as_dir).unwrap();
        assert!(validate_logo_path(&as_dir, None).is_err());
        let txt = dir.join("notes.txt");
        std::fs::write(&txt, b"hello").unwrap();
        assert!(validate_logo_path(&txt, None).is_err());
        let raw = dir.join("photo.cr3");
        std::fs::write(&raw, b"raw").unwrap();
        assert!(validate_logo_path(&raw, None).is_err());
        // Never the source photo, even through a different spelling of the path.
        let src_alias = dir.join(".").join("logo.png");
        assert!(validate_logo_path(&logo, Some(&src_alias)).is_err());
        // Content sniffing: a text file renamed to .png is rejected at decode.
        let fake = dir.join("fake.png");
        std::fs::write(&fake, b"definitely not a png").unwrap();
        let opts = |p: &std::path::Path| ExportOptions {
            logo_watermark: ImageWatermark {
                enabled: true,
                path: p.to_path_buf(),
                ..ImageWatermark::default()
            },
            ..ExportOptions::default()
        };
        assert!(load_logo_with_limits(&opts(&fake), None, 1 << 20, 1 << 20).is_err());
        // Size caps.
        assert!(load_logo_with_limits(&opts(&logo), None, 10, 1 << 20).is_err());
        assert!(load_logo_with_limits(&opts(&logo), None, 1 << 20, 100).is_err());
        assert!(
            load_logo_with_limits(&opts(&logo), None, 1 << 20, 1 << 20)
                .unwrap()
                .is_some()
        );
        // Failing validation aborts the export before any file is written.
        let dest = dir.join("never.jpg");
        let err = export_image_with_options(
            &gradient_image(16, 16),
            &DevelopRecipe::default(),
            &dest,
            &opts(&txt),
        );
        assert!(err.is_err() && !dest.exists());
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
