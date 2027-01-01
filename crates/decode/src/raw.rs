//! Camera RAW, ProRAW, HEIC, and raster photo decoding into scene-referred linear `Rgba16Float`.
//!
//! Decoding uses a two-tier architecture:
//! - **Tier 1 (macOS):** Apple's native `CIRAWFilter` (CoreImage) + `ImageIO` for hardware-accelerated
//!   RAW, ProRAW, DNG, and HEIC/HEIF decoding directly into `kCIFormatRGBAh` extended linear sRGB,
//!   with native `scaleFactor` proxy decoding for sub-second interactive editing.
//! - **Tier 2 (Cross-platform fallback):** Pure-Rust `rawler` decoding with camera white balance,
//!   black/white level normalization, CFA demosaicing (PPG / X-Trans / bilinear fallback), and
//!   linear camera-to-sRGB calibration.

use std::path::Path;

use darkrune_core::{CameraCalibration, srgb_to_linear};
use half::f16;
use rayon::prelude::*;

use crate::{DecodeError, LinearImage, build_histogram_proxy};

/// Controls how Apple `CIRAWFilter` renders camera RAW files on macOS.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RawDecodeMode {
    /// True scene-referred linear RAW decode (`boostAmount = 0.0`, `localToneMapAmount = 0.0`,
    /// `contrastAmount = 0.0`) so Darkrune's `FilmCurve` and 3D camera profile LUT are never double-applied.
    #[default]
    Linear,
    /// Apple Native RAW rendering preserving `CIRAWFilter`'s default photographic tone boost (`apple_raw`).
    AppleNativeBoost,
}

/// Decoded linear image paired with its exact pre-downscale upright native dimensions
/// and whether `max_edge` downscaling occurred during decode.
#[derive(Debug, Clone)]
pub struct DecodedImageInfo {
    pub image: LinearImage,
    pub native_width: u32,
    pub native_height: u32,
    pub was_downscaled: bool,
}

/// Camera RAW & high-efficiency container extensions handled by the RAW / native OS decoder tier.
pub const RAW_EXTENSIONS: &[&str] = &[
    "dng", "cr2", "cr3", "nef", "arw", "raf", "orf", "rw2", "pef", "srw", "heic", "heif",
];

/// Standard raster photo extensions supported natively across all platforms.
pub const RASTER_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "tif", "tiff", "webp"];

/// All supported photo extensions (lowercase, without leading dot).
pub const SUPPORTED_EXTENSIONS: &[&str] = &[
    "dng", "cr2", "cr3", "nef", "arw", "raf", "orf", "rw2", "pef", "srw", "heic", "heif", "jpg",
    "jpeg", "png", "tif", "tiff", "webp",
];

/// Returns `true` if `path` has a supported photo file extension (case-insensitive).
pub fn is_supported_photo(path: &Path) -> bool {
    let Some(ext) = extension_lowercase(path) else {
        return false;
    };
    SUPPORTED_EXTENSIONS.iter().any(|&e| e == ext)
}

/// Returns `true` if `path` has a Camera RAW or HEIC/HEIF extension (case-insensitive).
pub fn is_raw_extension(path: &Path) -> bool {
    let Some(ext) = extension_lowercase(path) else {
        return false;
    };
    RAW_EXTENSIONS.iter().any(|&e| e == ext)
}

pub(crate) fn is_heif_extension(path: &Path) -> bool {
    matches!(extension_lowercase(path).as_deref(), Some("heic" | "heif"))
}

pub(crate) fn extension_lowercase(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
}

/// Fast header-only dimension probe (`[width, height]` in upright oriented pixels)
/// with zero pixel decoding (`<1ms` on macOS via `ImageIO`).
///
/// Respects EXIF orientation transpose (`5..=8`), falling back cleanly to
/// `image::image_dimensions` and `rawler` dummy header probing.
pub fn probe_image_dimensions(path: &Path) -> Result<[u32; 2], DecodeError> {
    if !path.exists() {
        return Err(DecodeError::Io {
            path: path.to_path_buf(),
            source: std::io::Error::new(std::io::ErrorKind::NotFound, "Image file not found"),
        });
    }

    #[cfg(target_os = "macos")]
    {
        if let Ok(dims) = macos::probe_imageio_dimensions(path) {
            return Ok(dims);
        }
    }

    if !is_raw_extension(path)
        && let Ok((w, h)) = image::image_dimensions(path)
        && w > 0
        && h > 0
    {
        return Ok([w, h]);
    }

    if is_raw_extension(path)
        && !is_heif_extension(path)
        && let Ok(dims) = probe_rawler_dimensions(path)
    {
        return Ok(dims);
    }

    // Last-resort raster probe (handles misnamed files).
    let (w, h) = image::image_dimensions(path).map_err(|source| DecodeError::Image {
        path: path.to_path_buf(),
        source,
    })?;
    if w == 0 || h == 0 {
        return Err(DecodeError::EmptyDimensions(w, h));
    }
    Ok([w, h])
}

fn probe_rawler_dimensions(path: &Path) -> Result<[u32; 2], DecodeError> {
    use rawler::decoders::RawDecodeParams;
    use rawler::rawsource::RawSource;

    let raw_source = RawSource::new(path).map_err(|source| DecodeError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let decoder = rawler::get_decoder(&raw_source).map_err(|e| DecodeError::Raw {
        path: path.to_path_buf(),
        message: e.to_string(),
    })?;
    let raw_img = decoder
        .raw_image(&raw_source, &RawDecodeParams::default(), true)
        .map_err(|e| DecodeError::Raw {
            path: path.to_path_buf(),
            message: e.to_string(),
        })?;
    let w = raw_img.width as u32;
    let h = raw_img.height as u32;
    if w == 0 || h == 0 {
        return Err(DecodeError::EmptyDimensions(w, h));
    }
    let (transpose, _, _) = raw_img.orientation.to_flips();
    if transpose { Ok([h, w]) } else { Ok([w, h]) }
}

/// Decodes a photo file from disk into scene-referred linear `Rgba16Float`,
/// optionally scaling the longest edge to `max_edge` for fast interactive editing proxies.
///
/// Uses true linear RAW decoding ([`RawDecodeMode::Linear`]) so Darkrune's `FilmCurve` and
/// 3D camera profile LUT do not double-apply an OS tone curve.
pub fn load_file_proxy(path: &Path, max_edge: Option<u32>) -> Result<LinearImage, DecodeError> {
    load_file_proxy_with_mode(path, max_edge, RawDecodeMode::Linear)
}

/// Decodes a photo file from disk into scene-referred linear `Rgba16Float` with an explicit
/// [`RawDecodeMode`] (`Linear` default, or `AppleNativeBoost` for Apple Native RAW rendering).
pub fn load_file_proxy_with_mode(
    path: &Path,
    max_edge: Option<u32>,
    mode: RawDecodeMode,
) -> Result<LinearImage, DecodeError> {
    load_file_with_options_info(path, max_edge, mode).map(|info| info.image)
}

/// Decodes a photo file from disk into scene-referred linear `Rgba16Float` with explicit
/// `max_edge` and [`RawDecodeMode`] options.
pub fn load_file_with_options(
    path: &Path,
    max_edge: Option<u32>,
    mode: RawDecodeMode,
) -> Result<LinearImage, DecodeError> {
    load_file_with_options_info(path, max_edge, mode).map(|info| info.image)
}

/// Decodes a photo file from disk into scene-referred linear `Rgba16Float`, returning the
/// exact pre-downscale upright native dimensions and whether `max_edge` downscaling occurred
/// across all decode paths (macOS CoreImage RAW/ImageIO, `rawler`, and raster `image`).
pub fn load_file_with_options_info(
    path: &Path,
    max_edge: Option<u32>,
    mode: RawDecodeMode,
) -> Result<DecodedImageInfo, DecodeError> {
    let mut info = decode_with_options_info(path, max_edge.map(|m| m.max(1)), mode)?;
    info.image.clear_non_finite();
    Ok(info)
}

fn decode_with_options_info(
    path: &Path,
    max_edge: Option<u32>,
    mode: RawDecodeMode,
) -> Result<DecodedImageInfo, DecodeError> {
    if is_raw_extension(path) {
        return decode_raw_or_heif_info(path, max_edge, mode);
    }

    #[cfg(target_os = "macos")]
    {
        decode_raster_image_info(path, max_edge).or_else(|raster_err| {
            // Gracefully handle misnamed HEIC/RAW files on macOS via CoreImage before failing.
            macos::decode_coreimage_linear_with_mode_info(path, max_edge, false, mode)
                .map_err(|_| raster_err)
        })
    }

    #[cfg(not(target_os = "macos"))]
    {
        decode_raster_image_info(path, max_edge)
    }
}

fn decode_raw_or_heif_info(
    path: &Path,
    max_edge: Option<u32>,
    mode: RawDecodeMode,
) -> Result<DecodedImageInfo, DecodeError> {
    let is_heif = is_heif_extension(path);

    // Tier 1: Apple native CoreImage (CIRAWFilter for RAW/ProRAW, CIImage for HEIC/HEIF).
    #[cfg(target_os = "macos")]
    {
        match macos::decode_coreimage_linear_with_mode_info(path, max_edge, !is_heif, mode) {
            Ok(info) => Ok(info),
            Err(macos_err) => {
                if is_heif {
                    return Err(macos_err);
                }
                // Fall through to Tier 2 pure-Rust rawler decoder for unrecognized cameras.
                decode_rawler_linear_info(path, max_edge).map_err(|rawler_err| DecodeError::Raw {
                    path: path.to_path_buf(),
                    message: format!(
                        "macOS CoreImage failed ({macos_err}); rawler fallback failed ({rawler_err})"
                    ),
                })
            }
        }
    }

    // Tier 2: Pure-Rust rawler fallback on non-macOS platforms.
    #[cfg(not(target_os = "macos"))]
    {
        let _ = mode;
        if is_heif {
            return Err(DecodeError::Raw {
                path: path.to_path_buf(),
                message: "HEIC/HEIF decoding requires macOS CoreImage/ImageIO".to_owned(),
            });
        }
        decode_rawler_linear_info(path, max_edge)
    }
}

fn decode_raster_image_info(
    path: &Path,
    max_edge: Option<u32>,
) -> Result<DecodedImageInfo, DecodeError> {
    use image::{DynamicImage, ImageDecoder, ImageReader, metadata::Orientation};

    let reader = ImageReader::open(path)
        .map_err(|source| DecodeError::Io {
            path: path.to_path_buf(),
            source,
        })?
        .with_guessed_format()
        .map_err(|source| DecodeError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    let mut decoder = reader.into_decoder().map_err(|source| DecodeError::Image {
        path: path.to_path_buf(),
        source,
    })?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut dyn_img = DynamicImage::from_decoder(decoder).map_err(|source| DecodeError::Image {
        path: path.to_path_buf(),
        source,
    })?;
    if orientation != Orientation::NoTransforms {
        dyn_img.apply_orientation(orientation);
    }

    let (orig_w, orig_h) = (dyn_img.width(), dyn_img.height());
    if orig_w == 0 || orig_h == 0 {
        return Err(DecodeError::EmptyDimensions(orig_w, orig_h));
    }

    if let Some(limit) = max_edge
        && orig_w.max(orig_h) > limit
    {
        dyn_img = dyn_img.resize(limit, limit, image::imageops::FilterType::Triangle);
    }

    let (width, height, rgba16f) = dynamic_image_to_linear_rgba16f(dyn_img)?;
    let was_downscaled = width < orig_w || height < orig_h;

    let histogram_proxy = build_histogram_proxy(&rgba16f, width, height);
    let display_name = file_display_name(path);
    let ext = file_ext_upper(path);
    let exif = crate::exif::extract_exif_from_path(path);

    Ok(DecodedImageInfo {
        image: LinearImage {
            width,
            height,
            rgba16f,
            histogram_proxy,
            display_name,
            source_path: Some(path.to_path_buf()),
            format_label: format!("{ext} • 16-bit Linear FP16"),
            exif,
            camera_calibration: None,
        },
        native_width: orig_w,
        native_height: orig_h,
        was_downscaled,
    })
}

fn srgb_u8_to_linear_f16_lut() -> &'static [f16; 256] {
    static LUT: std::sync::OnceLock<[f16; 256]> = std::sync::OnceLock::new();
    LUT.get_or_init(|| std::array::from_fn(|i| f16::from_f32(srgb_to_linear(i as f32 / 255.0))))
}

fn u8_to_alpha_f16_lut() -> &'static [f16; 256] {
    static LUT: std::sync::OnceLock<[f16; 256]> = std::sync::OnceLock::new();
    LUT.get_or_init(|| std::array::from_fn(|i| f16::from_f32(i as f32 / 255.0)))
}

/// Converts any `image::DynamicImage` directly into scene-referred linear `Rgba16Float` row-by-row
/// in parallel without allocating an intermediate full-resolution `Rgba32F` buffer (`-960 MB` @ 60MP).
fn dynamic_image_to_linear_rgba16f(
    dyn_img: image::DynamicImage,
) -> Result<(u32, u32, Vec<f16>), DecodeError> {
    use image::{DynamicImage, GenericImageView};

    let (width, height) = (dyn_img.width(), dyn_img.height());
    if width == 0 || height == 0 {
        return Err(DecodeError::EmptyDimensions(width, height));
    }
    let w = width as usize;
    let h = height as usize;
    let elem_count = w
        .checked_mul(h)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| DecodeError::InvalidBuffer("Raster image dimensions overflow".to_owned()))?;
    let mut rgba16f = vec![f16::ZERO; elem_count];
    let dst_row_stride = w * 4;

    match dyn_img {
        DynamicImage::ImageRgb8(img) => {
            let lin = srgb_u8_to_linear_f16_lut();
            rgba16f
                .par_chunks_exact_mut(dst_row_stride)
                .zip(img.as_raw().par_chunks_exact(w * 3))
                .for_each(|(dst_row, src_row)| {
                    for (dst, src) in dst_row
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(src_row.as_chunks::<3>().0)
                    {
                        dst[0] = lin[src[0] as usize];
                        dst[1] = lin[src[1] as usize];
                        dst[2] = lin[src[2] as usize];
                        dst[3] = f16::ONE;
                    }
                });
        }
        DynamicImage::ImageRgba8(img) => {
            let lin = srgb_u8_to_linear_f16_lut();
            let alpha = u8_to_alpha_f16_lut();
            rgba16f
                .par_chunks_exact_mut(dst_row_stride)
                .zip(img.as_raw().par_chunks_exact(w * 4))
                .for_each(|(dst_row, src_row)| {
                    for (dst, src) in dst_row
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(src_row.as_chunks::<4>().0)
                    {
                        dst[0] = lin[src[0] as usize];
                        dst[1] = lin[src[1] as usize];
                        dst[2] = lin[src[2] as usize];
                        dst[3] = alpha[src[3] as usize];
                    }
                });
        }
        DynamicImage::ImageLuma8(img) => {
            let lin = srgb_u8_to_linear_f16_lut();
            rgba16f
                .par_chunks_exact_mut(dst_row_stride)
                .zip(img.as_raw().par_chunks_exact(w))
                .for_each(|(dst_row, src_row)| {
                    for (dst, &v) in dst_row
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(src_row.iter())
                    {
                        let l = lin[v as usize];
                        dst[0] = l;
                        dst[1] = l;
                        dst[2] = l;
                        dst[3] = f16::ONE;
                    }
                });
        }
        DynamicImage::ImageLumaA8(img) => {
            let lin = srgb_u8_to_linear_f16_lut();
            let alpha = u8_to_alpha_f16_lut();
            rgba16f
                .par_chunks_exact_mut(dst_row_stride)
                .zip(img.as_raw().par_chunks_exact(w * 2))
                .for_each(|(dst_row, src_row)| {
                    for (dst, src) in dst_row
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(src_row.as_chunks::<2>().0)
                    {
                        let l = lin[src[0] as usize];
                        dst[0] = l;
                        dst[1] = l;
                        dst[2] = l;
                        dst[3] = alpha[src[1] as usize];
                    }
                });
        }
        DynamicImage::ImageRgb16(img) => {
            rgba16f
                .par_chunks_exact_mut(dst_row_stride)
                .zip(img.as_raw().par_chunks_exact(w * 3))
                .for_each(|(dst_row, src_row)| {
                    for (dst, src) in dst_row
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(src_row.as_chunks::<3>().0)
                    {
                        dst[0] = f16::from_f32(srgb_to_linear(src[0] as f32 / 65535.0));
                        dst[1] = f16::from_f32(srgb_to_linear(src[1] as f32 / 65535.0));
                        dst[2] = f16::from_f32(srgb_to_linear(src[2] as f32 / 65535.0));
                        dst[3] = f16::ONE;
                    }
                });
        }
        DynamicImage::ImageRgba16(img) => {
            rgba16f
                .par_chunks_exact_mut(dst_row_stride)
                .zip(img.as_raw().par_chunks_exact(w * 4))
                .for_each(|(dst_row, src_row)| {
                    for (dst, src) in dst_row
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(src_row.as_chunks::<4>().0)
                    {
                        dst[0] = f16::from_f32(srgb_to_linear(src[0] as f32 / 65535.0));
                        dst[1] = f16::from_f32(srgb_to_linear(src[1] as f32 / 65535.0));
                        dst[2] = f16::from_f32(srgb_to_linear(src[2] as f32 / 65535.0));
                        dst[3] = f16::from_f32(src[3] as f32 / 65535.0);
                    }
                });
        }
        DynamicImage::ImageLuma16(img) => {
            rgba16f
                .par_chunks_exact_mut(dst_row_stride)
                .zip(img.as_raw().par_chunks_exact(w))
                .for_each(|(dst_row, src_row)| {
                    for (dst, &v) in dst_row
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(src_row.iter())
                    {
                        let l = f16::from_f32(srgb_to_linear(v as f32 / 65535.0));
                        dst[0] = l;
                        dst[1] = l;
                        dst[2] = l;
                        dst[3] = f16::ONE;
                    }
                });
        }
        DynamicImage::ImageLumaA16(img) => {
            rgba16f
                .par_chunks_exact_mut(dst_row_stride)
                .zip(img.as_raw().par_chunks_exact(w * 2))
                .for_each(|(dst_row, src_row)| {
                    for (dst, src) in dst_row
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(src_row.as_chunks::<2>().0)
                    {
                        let l = f16::from_f32(srgb_to_linear(src[0] as f32 / 65535.0));
                        dst[0] = l;
                        dst[1] = l;
                        dst[2] = l;
                        dst[3] = f16::from_f32(src[1] as f32 / 65535.0);
                    }
                });
        }
        DynamicImage::ImageRgb32F(img) => {
            rgba16f
                .par_chunks_exact_mut(dst_row_stride)
                .zip(img.as_raw().par_chunks_exact(w * 3))
                .for_each(|(dst_row, src_row)| {
                    for (dst, src) in dst_row
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(src_row.as_chunks::<3>().0)
                    {
                        dst[0] = f16::from_f32(srgb_to_linear(src[0]));
                        dst[1] = f16::from_f32(srgb_to_linear(src[1]));
                        dst[2] = f16::from_f32(srgb_to_linear(src[2]));
                        dst[3] = f16::ONE;
                    }
                });
        }
        DynamicImage::ImageRgba32F(img) => {
            rgba16f
                .par_chunks_exact_mut(dst_row_stride)
                .zip(img.as_raw().par_chunks_exact(w * 4))
                .for_each(|(dst_row, src_row)| {
                    for (dst, src) in dst_row
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(src_row.as_chunks::<4>().0)
                    {
                        dst[0] = f16::from_f32(srgb_to_linear(src[0]));
                        dst[1] = f16::from_f32(srgb_to_linear(src[1]));
                        dst[2] = f16::from_f32(srgb_to_linear(src[2]));
                        dst[3] = f16::from_f32(src[3].clamp(0.0, 1.0));
                    }
                });
        }
        other => {
            let lin = srgb_u8_to_linear_f16_lut();
            let alpha = u8_to_alpha_f16_lut();
            rgba16f
                .par_chunks_exact_mut(dst_row_stride)
                .enumerate()
                .for_each(|(y, dst_row)| {
                    for (x, dst) in dst_row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                        let px = other.get_pixel(x as u32, y as u32);
                        dst[0] = lin[px[0] as usize];
                        dst[1] = lin[px[1] as usize];
                        dst[2] = lin[px[2] as usize];
                        dst[3] = alpha[px[3] as usize];
                    }
                });
        }
    }

    Ok((width, height, rgba16f))
}

/// Extracts dual-illuminant [`CameraCalibration`] metadata (`make`, `model`, `D65` & `StdA`
/// color matrices, and normalized `as_shot_wb`) from a `rawler::RawImage`.
pub(crate) fn extract_camera_calibration_from_rawler(
    raw_img: &rawler::RawImage,
) -> Option<CameraCalibration> {
    use rawler::imgop::xyz::Illuminant;

    let make = if !raw_img.clean_make.trim().is_empty() {
        raw_img.clean_make.trim().to_owned()
    } else {
        raw_img.make.trim().to_owned()
    };
    let model = if !raw_img.clean_model.trim().is_empty() {
        raw_img.clean_model.trim().to_owned()
    } else {
        raw_img.model.trim().to_owned()
    };

    let to_mat9 = |flat: &[f32]| -> Option<[f32; 9]> {
        if flat.len() < 9 {
            return None;
        }
        let mut m = [0.0_f32; 9];
        m.copy_from_slice(&flat[..9]);
        if m.iter().all(|v| v.is_finite()) && m.iter().any(|v| v.abs() > 1e-6) {
            Some(m)
        } else {
            None
        }
    };

    let matrix_d65 = raw_img
        .color_matrix
        .get(&Illuminant::D65)
        .and_then(|v| to_mat9(v))
        .or_else(|| {
            raw_img
                .color_matrix
                .get(&Illuminant::D50)
                .and_then(|v| to_mat9(v))
        })
        .or_else(|| {
            raw_img
                .color_matrix
                .get(&Illuminant::Daylight)
                .and_then(|v| to_mat9(v))
        })
        .or_else(|| {
            let m = [
                raw_img.xyz_to_cam[0][0],
                raw_img.xyz_to_cam[0][1],
                raw_img.xyz_to_cam[0][2],
                raw_img.xyz_to_cam[1][0],
                raw_img.xyz_to_cam[1][1],
                raw_img.xyz_to_cam[1][2],
                raw_img.xyz_to_cam[2][0],
                raw_img.xyz_to_cam[2][1],
                raw_img.xyz_to_cam[2][2],
            ];
            to_mat9(&m)
        });

    let matrix_std_a = raw_img
        .color_matrix
        .get(&Illuminant::A)
        .and_then(|v| to_mat9(v))
        .or_else(|| {
            raw_img
                .color_matrix
                .get(&Illuminant::Tungsten)
                .and_then(|v| to_mat9(v))
        });

    let as_shot_wb = if raw_img.wb_coeffs[0].is_finite()
        && raw_img.wb_coeffs[1].is_finite()
        && raw_img.wb_coeffs[2].is_finite()
        && raw_img.wb_coeffs[0] > 0.0
        && raw_img.wb_coeffs[1] > 0.0
        && raw_img.wb_coeffs[2] > 0.0
    {
        let g = raw_img.wb_coeffs[1];
        Some([raw_img.wb_coeffs[0] / g, 1.0, raw_img.wb_coeffs[2] / g])
    } else {
        None
    };

    if make.is_empty()
        && model.is_empty()
        && matrix_d65.is_none()
        && matrix_std_a.is_none()
        && as_shot_wb.is_none()
    {
        return None;
    }

    Some(CameraCalibration {
        make,
        model,
        matrix_d65,
        matrix_std_a,
        as_shot_wb,
    })
}

/// Fast header-only RAW camera calibration probe via `rawler` dummy decode.
///
/// Returns `None` cleanly for non-RAW files or unrecognized containers.
pub fn extract_raw_camera_calibration(path: &Path) -> Option<CameraCalibration> {
    use rawler::decoders::RawDecodeParams;
    use rawler::rawsource::RawSource;

    if !is_raw_extension(path) || is_heif_extension(path) {
        return None;
    }
    let raw_source = RawSource::new(path).ok()?;
    let decoder = rawler::get_decoder(&raw_source).ok()?;
    let raw_img = decoder
        .raw_image(&raw_source, &RawDecodeParams::default(), true)
        .ok()?;
    extract_camera_calibration_from_rawler(&raw_img)
}

/// Tier 2 cross-platform RAW decoder built on pure-Rust `rawler`.
pub(crate) fn decode_rawler_linear(
    path: &Path,
    max_edge: Option<u32>,
) -> Result<LinearImage, DecodeError> {
    decode_rawler_linear_info(path, max_edge).map(|info| info.image)
}

/// Tier 2 cross-platform RAW decoder built on pure-Rust `rawler`, preserving exact
/// upright pre-downscale native dimensions and downscale status.
pub(crate) fn decode_rawler_linear_info(
    path: &Path,
    max_edge: Option<u32>,
) -> Result<DecodedImageInfo, DecodeError> {
    use rawler::decoders::RawDecodeParams;
    use rawler::imgop::develop::{Intermediate, ProcessingStep, RawDevelop};
    use rawler::rawsource::RawSource;

    let raw_source = RawSource::new(path).map_err(|source| DecodeError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let decoder = rawler::get_decoder(&raw_source).map_err(|e| DecodeError::Raw {
        path: path.to_path_buf(),
        message: e.to_string(),
    })?;
    let raw_img = decoder
        .raw_image(&raw_source, &RawDecodeParams::default(), false)
        .map_err(|e| DecodeError::Raw {
            path: path.to_path_buf(),
            message: e.to_string(),
        })?;

    if raw_img.width == 0 || raw_img.height == 0 {
        return Err(DecodeError::EmptyDimensions(
            raw_img.width as u32,
            raw_img.height as u32,
        ));
    }

    // Develop to scene-referred linear RGB (deliberately excluding `ProcessingStep::SRgb`).
    // Avoid `CropActiveArea` if Fuji rotation is active (rawler requires rotation first).
    let mut steps = vec![ProcessingStep::Rescale, ProcessingStep::Demosaic];
    if raw_img.fuji_rotation_width.is_some() {
        steps.push(ProcessingStep::FujiRotate);
    } else {
        steps.push(ProcessingStep::CropActiveArea);
    }
    steps.extend_from_slice(&[
        ProcessingStep::WhiteBalance,
        ProcessingStep::Calibrate,
        ProcessingStep::CropDefault,
    ]);

    let developed = RawDevelop::new_with(&steps).develop_intermediate(&raw_img);

    let (mut width, mut height, mut linear_rgb): (u32, u32, Vec<[f32; 3]>) = match developed {
        Ok(Intermediate::ThreeColor(img)) => {
            let dim = img.dim();
            (dim.w as u32, dim.h as u32, img.data)
        }
        Ok(Intermediate::Monochrome(img)) => {
            let dim = img.dim();
            let rgb = img.data.into_iter().map(|v| [v, v, v]).collect();
            (dim.w as u32, dim.h as u32, rgb)
        }
        Ok(Intermediate::FourColor(img)) => {
            let dim = img.dim();
            let rgb = img
                .data
                .into_iter()
                .map(|p| [p[0], 0.5 * (p[1] + p[3]), p[2]])
                .collect();
            (dim.w as u32, dim.h as u32, rgb)
        }
        Err(_) => demosaic_bayer_bilinear_linear(&raw_img)?,
    };

    if width == 0 || height == 0 {
        return Err(DecodeError::EmptyDimensions(width, height));
    }

    // Apply EXIF orientation so the decoded RAW stands upright (zero-copy for Normal/Unknown).
    let (ow, oh, oriented) = apply_orientation_rgb(width, height, linear_rgb, raw_img.orientation);
    width = ow;
    height = oh;
    linear_rgb = oriented;
    let native_width = width;
    let native_height = height;

    // Optional proxy downscaling in linear light.
    if let Some(limit) = max_edge
        && width.max(height) > limit
    {
        let (dw, dh, scaled) = downsample_linear_rgb(&linear_rgb, width, height, limit);
        width = dw;
        height = dh;
        linear_rgb = scaled;
    }
    let was_downscaled = width < native_width || height < native_height;

    let mut rgba16f = vec![f16::ZERO; (width as usize) * (height as usize) * 4];
    rgba16f
        .par_chunks_exact_mut(4)
        .zip(linear_rgb.par_iter())
        .for_each(|(dst, &[r, g, b])| {
            dst[0] = f16::from_f32(sanitize_linear(r));
            dst[1] = f16::from_f32(sanitize_linear(g));
            dst[2] = f16::from_f32(sanitize_linear(b));
            dst[3] = f16::ONE;
        });

    let histogram_proxy = build_histogram_proxy(&rgba16f, width, height);
    let display_name = file_display_name(path);
    let ext = file_ext_upper(path);
    let exif = crate::exif::extract_exif_from_path(path);
    let camera_calibration = extract_camera_calibration_from_rawler(&raw_img);

    Ok(DecodedImageInfo {
        image: LinearImage {
            width,
            height,
            rgba16f,
            histogram_proxy,
            display_name,
            source_path: Some(path.to_path_buf()),
            format_label: format!("{ext} • RAW Linear FP16"),
            exif,
            camera_calibration,
        },
        native_width,
        native_height,
        was_downscaled,
    })
}

/// Bilinear Bayer/CFA demosaic + black-level & white-balance normalization fallback
/// for any RAW sensor buffer where full `RawDevelop` cannot run.
pub(crate) fn demosaic_bayer_bilinear_linear(
    raw: &rawler::RawImage,
) -> Result<(u32, u32, Vec<[f32; 3]>), DecodeError> {
    let w = raw.width;
    let h = raw.height;
    if w == 0 || h == 0 {
        return Err(DecodeError::EmptyDimensions(w as u32, h as u32));
    }

    let samples = raw.data.as_f32();
    let black = &raw.blacklevel.levels;
    let white = &raw.whitelevel.0;

    // Normalize white-balance multipliers so green sits near 1.0.
    let wb_g = if raw.wb_coeffs[1].is_finite() && raw.wb_coeffs[1] > 0.0 {
        raw.wb_coeffs[1]
    } else {
        1.0
    };
    let wb = [
        if raw.wb_coeffs[0].is_finite() && raw.wb_coeffs[0] > 0.0 {
            raw.wb_coeffs[0] / wb_g
        } else {
            1.0
        },
        1.0,
        if raw.wb_coeffs[2].is_finite() && raw.wb_coeffs[2] > 0.0 {
            raw.wb_coeffs[2] / wb_g
        } else {
            1.0
        },
    ];

    if raw.cpp >= 3 {
        let mut out = Vec::with_capacity(w * h);
        for px in samples.chunks_exact(raw.cpp) {
            let mut rgb = [0.0f32; 3];
            for c in 0..3 {
                let b = black.get(c).map(|r| r.as_f32()).unwrap_or(0.0);
                let wh = white.get(c).copied().unwrap_or(65535) as f32;
                let denom = (wh - b).max(1.0);
                rgb[c] = (((px[c] - b) / denom) * wb[c]).max(0.0);
            }
            out.push(rgb);
        }
        return Ok((w as u32, h as u32, out));
    }

    let cfa = match &raw.photometric {
        rawler::rawimage::RawPhotometricInterpretation::Cfa(cfg) => Some(cfg.cfa.clone()),
        _ => None,
    };

    let mut normalized = vec![0.0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let idx = y * w + x;
            let color = cfa.as_ref().map(|c| c.color_at(y, x)).unwrap_or(0).min(3);
            let b = black
                .get(color)
                .or_else(|| black.first())
                .map(|r| r.as_f32())
                .unwrap_or(0.0);
            let wh = white
                .get(color)
                .or_else(|| white.first())
                .copied()
                .unwrap_or(65535) as f32;
            let denom = (wh - b).max(1.0);
            normalized[idx] = ((samples[idx] - b) / denom).max(0.0);
        }
    }

    Ok((
        w as u32,
        h as u32,
        bilinear_demosaic_plane(&normalized, w, h, cfa.as_ref(), wb),
    ))
}

/// Pure bilinear demosaic over a normalized 1-channel CFA plane (also directly unit-tested).
pub(crate) fn bilinear_demosaic_plane(
    plane: &[f32],
    w: usize,
    h: usize,
    cfa: Option<&rawler::CFA>,
    wb: [f32; 3],
) -> Vec<[f32; 3]> {
    let Some(cfa) = cfa else {
        return plane
            .iter()
            .map(|&v| [v * wb[0], v * wb[1], v * wb[2]])
            .collect();
    };

    let mut out = vec![[0.0f32; 3]; w * h];
    out.par_chunks_exact_mut(w)
        .enumerate()
        .for_each(|(y, row)| {
            let y0 = y.saturating_sub(1);
            let y1 = (y + 1).min(h - 1);
            for (x, dst) in row.iter_mut().enumerate() {
                let x0 = x.saturating_sub(1);
                let x1 = (x + 1).min(w - 1);

                let mut sums = [0.0f32; 3];
                let mut counts = [0u32; 3];

                for ny in y0..=y1 {
                    for nx in x0..=x1 {
                        let c = cfa.color_at(ny, nx);
                        // Map Bayer R=0, G=1, B=2, E/G2=3 -> RGB indices 0..3.
                        let ch = match c {
                            0 => 0,
                            1 | 3 => 1,
                            2 => 2,
                            _ => 1,
                        };
                        sums[ch] += plane[ny * w + nx];
                        counts[ch] += 1;
                    }
                }

                let center_c = cfa.color_at(y, x);
                let center_ch = match center_c {
                    0 => 0,
                    1 | 3 => 1,
                    2 => 2,
                    _ => 1,
                };
                let center_val = plane[y * w + x];

                let mut rgb = [0.0f32; 3];
                for ch in 0..3 {
                    let v = if ch == center_ch {
                        center_val
                    } else if counts[ch] > 0 {
                        sums[ch] / counts[ch] as f32
                    } else {
                        center_val
                    };
                    rgb[ch] = (v * wb[ch]).max(0.0);
                }
                *dst = rgb;
            }
        });
    out
}

fn apply_orientation_rgb(
    width: u32,
    height: u32,
    pixels: Vec<[f32; 3]>,
    orientation: rawler::Orientation,
) -> (u32, u32, Vec<[f32; 3]>) {
    use rawler::Orientation;

    if matches!(orientation, Orientation::Normal | Orientation::Unknown) {
        return (width, height, pixels);
    }

    let w = width as usize;
    let h = height as usize;
    let (transpose, flip_x, flip_y) = orientation.to_flips();
    let (out_w, out_h) = if transpose { (h, w) } else { (w, h) };
    let mut out = vec![[0.0f32; 3]; out_w * out_h];

    for y in 0..h {
        let sy = if flip_y { h - 1 - y } else { y };
        for x in 0..w {
            let sx = if flip_x { w - 1 - x } else { x };
            let src = pixels[sy * w + sx];
            let (dx, dy) = if transpose { (y, x) } else { (x, y) };
            out[dy * out_w + dx] = src;
        }
    }

    (out_w as u32, out_h as u32, out)
}

/// Area-averaging linear-light downscaler preserving aspect ratio.
pub(crate) fn downsample_linear_rgb(
    src: &[[f32; 3]],
    src_w: u32,
    src_h: u32,
    max_edge: u32,
) -> (u32, u32, Vec<[f32; 3]>) {
    let (dst_w, dst_h) = fit_dimensions(src_w, src_h, max_edge);
    if dst_w == src_w && dst_h == src_h {
        return (src_w, src_h, src.to_vec());
    }

    let sw = src_w as usize;
    let sh = src_h as usize;
    let dw = dst_w as usize;
    let dh = dst_h as usize;
    let mut dst = vec![[0.0f32; 3]; dw * dh];

    dst.par_chunks_exact_mut(dw)
        .enumerate()
        .for_each(|(dy, row)| {
            let y0 = (dy * sh) / dh;
            let y1 = (((dy + 1) * sh) / dh).max(y0 + 1).min(sh);
            for (dx, pixel) in row.iter_mut().enumerate() {
                let x0 = (dx * sw) / dw;
                let x1 = (((dx + 1) * sw) / dw).max(x0 + 1).min(sw);

                let mut acc = [0.0f32; 3];
                let mut n = 0u32;
                for sy in y0..y1 {
                    let base = sy * sw;
                    for sx in x0..x1 {
                        let p = src[base + sx];
                        acc[0] += p[0];
                        acc[1] += p[1];
                        acc[2] += p[2];
                        n += 1;
                    }
                }
                let inv = 1.0 / n.max(1) as f32;
                *pixel = [acc[0] * inv, acc[1] * inv, acc[2] * inv];
            }
        });

    (dst_w, dst_h, dst)
}

pub(crate) fn fit_dimensions(width: u32, height: u32, max_edge: u32) -> (u32, u32) {
    let max_edge = max_edge.max(1);
    let longest = width.max(height);
    if longest <= max_edge || width == 0 || height == 0 {
        return (width.max(1), height.max(1));
    }
    let scale = max_edge as f64 / longest as f64;
    let w = ((width as f64 * scale).round() as u32).max(1);
    let h = ((height as f64 * scale).round() as u32).max(1);
    (w, h)
}

#[inline]
pub(crate) fn sanitize_linear(v: f32) -> f32 {
    if v.is_finite() { v.max(0.0) } else { 0.0 }
}

pub(crate) fn file_display_name(path: &Path) -> String {
    path.file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Untitled".to_owned())
}

pub(crate) fn file_ext_upper(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_uppercase())
        .unwrap_or_else(|| "IMAGE".to_owned())
}

/// Reclaims any cached CoreImage intermediate GPU/IOSurface buffers held by the shared
/// decode context on macOS (no-op on other platforms or if no decode has run yet).
pub fn clear_core_image_caches() {
    #[cfg(target_os = "macos")]
    macos::clear_ci_caches();
}

#[cfg(target_os = "macos")]
#[allow(clippy::undocumented_unsafe_blocks)]
pub(crate) mod macos {
    use std::ffi::c_void;
    use std::path::Path;
    use std::ptr::NonNull;
    use std::sync::OnceLock;

    use half::f16;
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::AnyObject;
    use objc2::sel;
    use objc2_core_foundation::{
        CFDictionary, CFNumber, CFString, CFType, CFURL, CGAffineTransform, CGPoint, CGRect, CGSize,
    };
    use objc2_core_graphics::{CGColorSpace, kCGColorSpaceExtendedLinearSRGB};
    use objc2_core_image::{
        CIContext, CIImage, CIRAWFilter, kCIContextCacheIntermediates,
        kCIContextUseSoftwareRenderer, kCIFormatRGBAh, kCIImageApplyOrientationProperty,
    };
    use objc2_foundation::{NSDictionary, NSNumber, NSObjectProtocol, NSString, NSURL};
    use objc2_image_io::{
        CGImageSource, kCGImagePropertyOrientation, kCGImagePropertyPixelHeight,
        kCGImagePropertyPixelWidth, kCGImagePropertyTIFFDictionary,
    };

    use super::{
        DecodedImageInfo, RawDecodeMode, extract_raw_camera_calibration, file_display_name,
        file_ext_upper, sanitize_linear,
    };
    use crate::{DecodeError, LinearImage, build_histogram_proxy};

    /// Maximum single-axis dimension accepted from CoreImage to prevent runaway allocations.
    const MAX_RENDER_DIM: usize = 32_768;

    /// Thread-safe wrapper around Apple's `CIContext`.
    struct SharedCIContext(Retained<CIContext>);

    // SAFETY: Apple documents `CIContext` as immutable and thread-safe for concurrent
    // `render:toBitmap:rowBytes:bounds:format:colorSpace:` and `clearCaches` invocations.
    unsafe impl Send for SharedCIContext {}
    unsafe impl Sync for SharedCIContext {}

    static SHARED_CI_CONTEXT: OnceLock<SharedCIContext> = OnceLock::new();

    fn shared_ci_context() -> &'static CIContext {
        &SHARED_CI_CONTEXT
            .get_or_init(|| {
                autoreleasepool(|_| {
                    let no = NSNumber::new_bool(false);
                    let no_obj: &AnyObject = no.as_ref();
                    // Disable intermediate IOSurface caching (`kCIContextCacheIntermediates = false`)
                    // while keeping GPU hardware decoding (`kCIContextUseSoftwareRenderer = false`)
                    // so multi-hundred-MB RAW demosaic intermediates are never retained across decodes.
                    let keys =
                        unsafe { [kCIContextCacheIntermediates, kCIContextUseSoftwareRenderer] };
                    let vals = [no_obj, no_obj];
                    let options = NSDictionary::from_slices(&keys, &vals);
                    SharedCIContext(unsafe { CIContext::contextWithOptions(Some(&options)) })
                })
            })
            .0
    }

    pub(crate) fn clear_ci_caches() {
        if let Some(ctx) = SHARED_CI_CONTEXT.get() {
            autoreleasepool(|_| unsafe {
                ctx.0.clearCaches();
            });
        }
    }

    /// Header-only `<1ms` dimension probe via `ImageIO::CGImageSourceCopyPropertiesAtIndex`,
    /// respecting EXIF orientation transpose (`5..=8`).
    pub(crate) fn probe_imageio_dimensions(path: &Path) -> Result<[u32; 2], DecodeError> {
        let abs_path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(path))
                .unwrap_or_else(|_| path.to_path_buf())
        };

        autoreleasepool(|_| {
            let cf_url = CFURL::from_file_path(&abs_path).ok_or_else(|| DecodeError::Raw {
                path: path.to_path_buf(),
                message: "Failed to construct CFURL for dimension probe".to_owned(),
            })?;
            let source = unsafe { CGImageSource::with_url(&cf_url, None) }.ok_or_else(|| {
                DecodeError::Raw {
                    path: path.to_path_buf(),
                    message: "CGImageSourceCreateWithURL returned null".to_owned(),
                }
            })?;
            let props =
                unsafe { source.properties_at_index(0, None) }.ok_or_else(|| DecodeError::Raw {
                    path: path.to_path_buf(),
                    message: "CGImageSourceCopyPropertiesAtIndex returned null".to_owned(),
                })?;

            let w = dict_get_i64(&props, unsafe { kCGImagePropertyPixelWidth }).unwrap_or(0);
            let h = dict_get_i64(&props, unsafe { kCGImagePropertyPixelHeight }).unwrap_or(0);
            if w <= 0 || h <= 0 || w > u32::MAX as i64 || h > u32::MAX as i64 {
                return Err(DecodeError::EmptyDimensions(
                    w.max(0) as u32,
                    h.max(0) as u32,
                ));
            }

            let orientation = dict_get_i64(&props, unsafe { kCGImagePropertyOrientation })
                .or_else(|| {
                    let tiff = dict_get_raw(&props, unsafe { kCGImagePropertyTIFFDictionary })?
                        .downcast_ref::<CFDictionary>()?;
                    let key = CFString::from_static_str("Orientation");
                    dict_get_i64(tiff, &key)
                })
                .unwrap_or(1);

            if (5..=8).contains(&orientation) {
                Ok([h as u32, w as u32])
            } else {
                Ok([w as u32, h as u32])
            }
        })
    }

    fn dict_get_raw<'a>(dict: &'a CFDictionary, key: &CFString) -> Option<&'a CFType> {
        let key_ptr: *const CFString = key;
        let val = unsafe { dict.value(key_ptr.cast::<c_void>()) };
        if val.is_null() {
            None
        } else {
            // SAFETY: ImageIO property dictionaries hold CFType values borrowed for `dict`'s lifetime.
            Some(unsafe { &*val.cast::<CFType>() })
        }
    }

    fn dict_get_i64(dict: &CFDictionary, key: &CFString) -> Option<i64> {
        dict_get_raw(dict, key)?
            .downcast_ref::<CFNumber>()?
            .as_i64()
    }

    /// Decodes a RAW, ProRAW, HEIC, or raster file into scene-referred linear `Rgba16Float`
    /// using Apple's native `CIRAWFilter` / `CoreImage` pipeline in true linear mode.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn decode_coreimage_linear(
        path: &Path,
        max_edge: Option<u32>,
        try_raw_filter: bool,
    ) -> Result<LinearImage, DecodeError> {
        decode_coreimage_linear_with_mode_info(
            path,
            max_edge,
            try_raw_filter,
            RawDecodeMode::Linear,
        )
        .map(|info| info.image)
    }

    /// Decodes a RAW, ProRAW, HEIC, or raster file into scene-referred linear `Rgba16Float`
    /// using Apple's native `CIRAWFilter` / `CoreImage` pipeline with explicit [`RawDecodeMode`],
    /// capturing exact upright pre-downscale native dimensions and downscale status.
    pub(crate) fn decode_coreimage_linear_with_mode_info(
        path: &Path,
        max_edge: Option<u32>,
        try_raw_filter: bool,
        mode: RawDecodeMode,
    ) -> Result<DecodedImageInfo, DecodeError> {
        let abs_path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(path))
                .unwrap_or_else(|_| path.to_path_buf())
        };

        let path_str = abs_path.to_str().ok_or_else(|| DecodeError::Raw {
            path: path.to_path_buf(),
            message: "File path is not valid UTF-8".to_owned(),
        })?;

        autoreleasepool(|_| {
            let ns_path = NSString::from_str(path_str);
            let ns_url = NSURL::fileURLWithPath(&ns_path);

            let (ci_image, used_raw_filter, raw_scaled_native): (
                Retained<CIImage>,
                bool,
                Option<(f64, f64)>,
            ) = if try_raw_filter {
                if let Some(raw_filter) = unsafe { CIRAWFilter::filterWithImageURL(&ns_url) } {
                    let mut scaled_native: Option<(f64, f64)> = None;
                    unsafe {
                        // Preserve highlight headroom and enable Apple highlight recovery when supported
                        // (runtime selector guard required because highlightRecovery APIs are macOS 26+).
                        raw_filter.setExtendedDynamicRangeAmount(1.0);
                        if raw_filter.respondsToSelector(sel!(isHighlightRecoverySupported))
                            && raw_filter.respondsToSelector(sel!(setHighlightRecoveryEnabled:))
                            && raw_filter.isHighlightRecoverySupported()
                        {
                            raw_filter.setHighlightRecoveryEnabled(true);
                        }
                        if mode == RawDecodeMode::Linear {
                            // Disable Apple's baked tone boost, local tone mapping, and contrast so
                            // Darkrune's linear Base Characteristics FilmCurve and 3D profile LUT never
                            // double-apply a tone curve on macOS RAW files.
                            raw_filter.setBoostAmount(0.0);
                            raw_filter.setBoostShadowAmount(0.0);
                            if raw_filter.isLocalToneMapSupported() {
                                raw_filter.setLocalToneMapAmount(0.0);
                            }
                            if raw_filter.isContrastSupported() {
                                raw_filter.setContrastAmount(0.0);
                            }
                        }
                        if let Some(limit) = max_edge {
                            let native = raw_filter.nativeSize();
                            let longest = native.width.max(native.height);
                            if longest > limit as f64 && longest.is_finite() {
                                let factor = (limit as f64 / longest).clamp(0.01, 1.0) as f32;
                                raw_filter.setScaleFactor(factor);
                                if native.width >= 1.0
                                    && native.height >= 1.0
                                    && native.width.is_finite()
                                    && native.height.is_finite()
                                {
                                    scaled_native = Some((native.width, native.height));
                                }
                            }
                        }
                    }
                    let output =
                        unsafe { raw_filter.outputImage() }.ok_or_else(|| DecodeError::Raw {
                            path: path.to_path_buf(),
                            message: "CIRAWFilter produced no outputImage".to_owned(),
                        })?;
                    (output, true, scaled_native)
                } else {
                    let img = load_ciimage_oriented(&ns_url, path)?;
                    (img, false, None)
                }
            } else {
                let img = load_ciimage_oriented(&ns_url, path)?;
                (img, false, None)
            };

            let mut extent = unsafe { ci_image.extent() };
            if !extent.size.width.is_finite()
                || !extent.size.height.is_finite()
                || extent.size.width < 1.0
                || extent.size.height < 1.0
            {
                return Err(DecodeError::EmptyDimensions(0, 0));
            }

            // Capture exact upright pre-downscale native dimensions before any affine scaling.
            // If `CIRAWFilter::setScaleFactor` already downscaled the RAW output, align
            // `nativeSize()` orientation with the oriented `outputImage().extent()`.
            let (native_w_f, native_h_f) = if let Some((nw, nh)) = raw_scaled_native {
                let raw_is_landscape = nw > nh;
                let ext_is_landscape = extent.size.width > extent.size.height;
                if (nw - nh).abs() > 0.5 && raw_is_landscape != ext_is_landscape {
                    (nh, nw)
                } else {
                    (nw, nh)
                }
            } else {
                (extent.size.width, extent.size.height)
            };

            // Apply scale transform when max_edge wasn't already satisfied by CIRAWFilter::scaleFactor.
            let ci_image = if let Some(limit) = max_edge {
                let longest = extent.size.width.max(extent.size.height);
                if longest > (limit as f64 + 0.5) {
                    let scale = (limit as f64 / longest).clamp(0.001, 1.0);
                    let transform = CGAffineTransform {
                        a: scale,
                        b: 0.0,
                        c: 0.0,
                        d: scale,
                        tx: 0.0,
                        ty: 0.0,
                    };
                    let scaled = unsafe { ci_image.imageByApplyingTransform(transform) };
                    extent = unsafe { scaled.extent() };
                    scaled
                } else {
                    ci_image
                }
            } else {
                ci_image
            };

            let width = (extent.size.width.round() as usize).clamp(1, MAX_RENDER_DIM);
            let height = (extent.size.height.round() as usize).clamp(1, MAX_RENDER_DIM);
            let render_bounds = CGRect {
                origin: CGPoint {
                    x: extent.origin.x.floor(),
                    y: extent.origin.y.floor(),
                },
                size: CGSize {
                    width: width as f64,
                    height: height as f64,
                },
            };

            let color_space =
                CGColorSpace::with_name(Some(unsafe { kCGColorSpaceExtendedLinearSRGB }))
                    .ok_or_else(|| DecodeError::Raw {
                        path: path.to_path_buf(),
                        message: "Failed to create kCGColorSpaceExtendedLinearSRGB".to_owned(),
                    })?;

            let pixel_count = width
                .checked_mul(height)
                .ok_or_else(|| DecodeError::InvalidBuffer("Image dimension overflow".to_owned()))?;
            let elem_count = pixel_count.checked_mul(4).ok_or_else(|| {
                DecodeError::InvalidBuffer("Image buffer size overflow".to_owned())
            })?;
            let row_bytes = width
                .checked_mul(8)
                .and_then(|v| isize::try_from(v).ok())
                .ok_or_else(|| DecodeError::InvalidBuffer("Image stride overflow".to_owned()))?;

            // `f16` is IEEE 754 binary16 (2 bytes); 4 channels = 8 bytes/pixel matching `kCIFormatRGBAh`.
            let mut rgba16f = vec![f16::ZERO; elem_count];
            let data_ptr =
                NonNull::new(rgba16f.as_mut_ptr().cast::<c_void>()).ok_or_else(|| {
                    DecodeError::InvalidBuffer("Null destination buffer pointer".to_owned())
                })?;

            let ci_context = shared_ci_context();
            unsafe {
                ci_context.render_toBitmap_rowBytes_bounds_format_colorSpace(
                    &ci_image,
                    data_ptr,
                    row_bytes,
                    render_bounds,
                    kCIFormatRGBAh,
                    Some(&color_space),
                );
            }
            // Drop the CoreImage graph immediately so per-decode intermediates are released.
            // Do NOT call `ci_context.clearCaches()` per decode: `kCIContextCacheIntermediates = false`
            // already prevents intermediate IOSurface hoarding while keeping compiled Metal kernels
            // warm across concurrent decodes; idle reclaim calls `clear_core_image_caches()`.
            drop(ci_image);

            // Sanitize any negative/NaN sensor excursions while preserving >1.0 HDR headroom.
            for px in rgba16f.as_chunks_mut::<4>().0 {
                px[0] = f16::from_f32(sanitize_linear(px[0].to_f32()));
                px[1] = f16::from_f32(sanitize_linear(px[1].to_f32()));
                px[2] = f16::from_f32(sanitize_linear(px[2].to_f32()));
                let a = px[3].to_f32();
                px[3] = f16::from_f32(if a.is_finite() {
                    a.clamp(0.0, 1.0)
                } else {
                    1.0
                });
            }

            let w32 = width as u32;
            let h32 = height as u32;
            let native_width =
                ((native_w_f.round() as usize).clamp(1, MAX_RENDER_DIM) as u32).max(w32);
            let native_height =
                ((native_h_f.round() as usize).clamp(1, MAX_RENDER_DIM) as u32).max(h32);
            let was_downscaled = w32 < native_width || h32 < native_height;
            let histogram_proxy = build_histogram_proxy(&rgba16f, w32, h32);
            let display_name = file_display_name(path);
            let ext = file_ext_upper(path);
            let tier = if used_raw_filter {
                "Apple RAW FP16"
            } else {
                "CoreImage Linear FP16"
            };
            let exif = crate::exif::extract_exif_from_path(path);
            let camera_calibration = if used_raw_filter {
                extract_raw_camera_calibration(path)
            } else {
                None
            };

            Ok(DecodedImageInfo {
                image: LinearImage {
                    width: w32,
                    height: h32,
                    rgba16f,
                    histogram_proxy,
                    display_name,
                    source_path: Some(path.to_path_buf()),
                    format_label: format!("{ext} • {tier}"),
                    exif,
                    camera_calibration,
                },
                native_width,
                native_height,
                was_downscaled,
            })
        })
    }

    fn load_ciimage_oriented(
        ns_url: &NSURL,
        path: &Path,
    ) -> Result<Retained<CIImage>, DecodeError> {
        let yes = NSNumber::new_bool(true);
        let yes_obj: &AnyObject = yes.as_ref();
        let key = unsafe { kCIImageApplyOrientationProperty };
        let options = NSDictionary::from_slices(&[key], &[yes_obj]);
        unsafe { CIImage::imageWithContentsOfURL_options(ns_url, Some(&options)) }.ok_or_else(
            || DecodeError::Raw {
                path: path.to_path_buf(),
                message: "CoreImage could not open image URL".to_owned(),
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_core_image_caches_is_safe_and_idempotent() {
        clear_core_image_caches();
        clear_core_image_caches();
    }

    #[test]
    fn dynamic_image_to_linear_rgba16f_matches_rgba32f_reference_for_all_formats() {
        use image::{DynamicImage, ImageBuffer, Luma, LumaA, Rgb, Rgba};

        let cases: Vec<(&str, DynamicImage)> = vec![
            (
                "rgb8",
                DynamicImage::ImageRgb8(ImageBuffer::from_fn(7, 5, |x, y| {
                    Rgb([(x * 37) as u8, (y * 51) as u8, ((x + y) * 23) as u8])
                })),
            ),
            (
                "rgba8",
                DynamicImage::ImageRgba8(ImageBuffer::from_fn(7, 5, |x, y| {
                    Rgba([
                        (x * 37) as u8,
                        (y * 51) as u8,
                        ((x + y) * 23) as u8,
                        (x * 30 + 15) as u8,
                    ])
                })),
            ),
            (
                "luma8",
                DynamicImage::ImageLuma8(ImageBuffer::from_fn(7, 5, |x, y| {
                    Luma([(x * 29 + y * 17) as u8])
                })),
            ),
            (
                "lumaa8",
                DynamicImage::ImageLumaA8(ImageBuffer::from_fn(7, 5, |x, y| {
                    LumaA([(x * 29 + y * 17) as u8, (y * 60 + 10) as u8])
                })),
            ),
            (
                "rgb16",
                DynamicImage::ImageRgb16(ImageBuffer::from_fn(7, 5, |x, y| {
                    Rgb([
                        (x * 9000) as u16,
                        (y * 13000) as u16,
                        ((x + y) * 5500) as u16,
                    ])
                })),
            ),
            (
                "rgba16",
                DynamicImage::ImageRgba16(ImageBuffer::from_fn(7, 5, |x, y| {
                    Rgba([
                        (x * 9000) as u16,
                        (y * 13000) as u16,
                        ((x + y) * 5500) as u16,
                        (x * 8000 + 4000) as u16,
                    ])
                })),
            ),
            (
                "luma16",
                DynamicImage::ImageLuma16(ImageBuffer::from_fn(7, 5, |x, y| {
                    Luma([(x * 7000 + y * 4000) as u16])
                })),
            ),
            (
                "lumaa16",
                DynamicImage::ImageLumaA16(ImageBuffer::from_fn(7, 5, |x, y| {
                    LumaA([(x * 7000 + y * 4000) as u16, (y * 15000) as u16])
                })),
            ),
            (
                "rgb32f",
                DynamicImage::ImageRgb32F(ImageBuffer::from_fn(7, 5, |x, y| {
                    Rgb([x as f32 * 0.14, y as f32 * 0.22, (x + y) as f32 * 0.08])
                })),
            ),
            (
                "rgba32f",
                DynamicImage::ImageRgba32F(ImageBuffer::from_fn(7, 5, |x, y| {
                    Rgba([
                        x as f32 * 0.14,
                        y as f32 * 0.22,
                        (x + y) as f32 * 0.08,
                        (x as f32 * 0.2 - 0.1),
                    ])
                })),
            ),
        ];

        for (label, dyn_img) in cases {
            let ref_rgba32f = dyn_img.to_rgba32f();
            let expected: Vec<f16> = ref_rgba32f
                .as_raw()
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|src| {
                    [
                        f16::from_f32(srgb_to_linear(src[0])),
                        f16::from_f32(srgb_to_linear(src[1])),
                        f16::from_f32(srgb_to_linear(src[2])),
                        f16::from_f32(src[3].clamp(0.0, 1.0)),
                    ]
                })
                .collect();

            let (w, h, actual) = dynamic_image_to_linear_rgba16f(dyn_img).expect(label);
            assert_eq!((w, h), (7, 5), "{label} dims");
            assert_eq!(actual, expected, "{label} pixel parity vs to_rgba32f()");
        }
    }

    #[test]
    fn apply_orientation_rgb_is_zero_copy_for_normal_and_rotates_non_normal() {
        use rawler::Orientation;

        let pixels = vec![
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 1.0, 0.0],
            [1.0, 0.0, 1.0],
            [0.0, 1.0, 1.0],
        ];
        let orig_ptr = pixels.as_ptr();
        let (w, h, out) = apply_orientation_rgb(3, 2, pixels, Orientation::Normal);
        assert_eq!((w, h), (3, 2));
        assert_eq!(
            out.as_ptr(),
            orig_ptr,
            "Orientation::Normal must return the original Vec without reallocating"
        );

        let (rw, rh, rotated) = apply_orientation_rgb(3, 2, out, Orientation::Rotate90);
        assert_eq!((rw, rh), (2, 3));
        assert_eq!(rotated.len(), 6);
        assert_ne!(rotated[0], [1.0, 0.0, 0.0]);
    }
}
