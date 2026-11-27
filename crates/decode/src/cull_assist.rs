//! Decode glue for AI-assisted culling & Auto Dust Removal, shared by the GUI, `rd`, and MCP:
//! fixed-size previews → [`rune_editor_core::cull_score`] scores (+ Apple Vision faces) and
//! linear luminance planes → [`rune_editor_core::dust`] spot detection.

use std::path::{Path, PathBuf};

use rayon::prelude::*;
use rune_editor_core::cull_score::{CullScore, SCORE_EDGE, score_preview};
use rune_editor_core::dust::{DUST_EDGE, DustOptions, DustSpot, detect_dust};
use rune_editor_core::linear_to_srgb;
use serde::Serialize;

use crate::raw::fit_dimensions;
use crate::{LinearImage, load_file_proxy};

/// Hard cap on photos scored per CLI/MCP call (untrusted-input bound).
pub const MAX_SCORE_PHOTOS: usize = 2000;

/// Area-averaged downscale of `image` to `max_edge`, returning linear RGB.
pub fn downscale_linear_rgb(image: &LinearImage, max_edge: u32) -> (Vec<[f32; 3]>, usize, usize) {
    if !image.has_valid_buffer() {
        return (Vec::new(), 0, 0);
    }
    let (dw, dh) = fit_dimensions(image.width, image.height, max_edge.max(1));
    let (sw, sh) = (image.width as usize, image.height as usize);
    let (dw, dh) = (dw.max(1) as usize, dh.max(1) as usize);
    let mut out = Vec::with_capacity(dw * dh);
    for dy in 0..dh {
        let y0 = dy * sh / dh;
        let y1 = ((dy + 1) * sh / dh).max(y0 + 1).min(sh);
        for dx in 0..dw {
            let x0 = dx * sw / dw;
            let x1 = ((dx + 1) * sw / dw).max(x0 + 1).min(sw);
            let mut acc = [0.0f32; 3];
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = (y * sw + x) * 4;
                    for (c, a) in acc.iter_mut().enumerate() {
                        let v = image.rgba16f[i + c].to_f32();
                        *a += if v.is_finite() { v.max(0.0) } else { 0.0 };
                    }
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as f32;
            out.push([acc[0] / n, acc[1] / n, acc[2] / n]);
        }
    }
    (out, dw, dh)
}

/// Scores an already-decoded image (preview at [`SCORE_EDGE`], faces via Apple Vision).
pub fn score_image(image: &LinearImage) -> Option<CullScore> {
    let (lin, w, h) = downscale_linear_rgb(image, SCORE_EDGE);
    if w == 0 {
        return None;
    }
    let srgb: Vec<[f32; 3]> = lin
        .iter()
        .map(|p| {
            [
                linear_to_srgb(p[0].min(1.0)),
                linear_to_srgb(p[1].min(1.0)),
                linear_to_srgb(p[2].min(1.0)),
            ]
        })
        .collect();
    let (status, faces) = crate::vision_faces::detect_faces(image);
    score_preview(&srgb, w, h, faces, status)
}

/// Score (or failure) for one photo on disk.
#[derive(Clone, Debug, Serialize)]
pub struct PhotoScore {
    pub path: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score: Option<CullScore>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Decodes a 1024 px proxy of `path` and scores it.
pub fn score_photo(path: &Path) -> PhotoScore {
    let res = load_file_proxy(path, Some(1024))
        .map_err(|e| format!("Decode failed: {e}"))
        .and_then(|img| score_image(&img).ok_or_else(|| "Image too small to score".to_owned()));
    match res {
        Ok(s) => PhotoScore {
            path: path.to_path_buf(),
            score: Some(s),
            error: None,
        },
        Err(e) => PhotoScore {
            path: path.to_path_buf(),
            score: None,
            error: Some(e),
        },
    }
}

/// Scores `paths` in parallel (order preserved).
pub fn score_photos(paths: &[PathBuf]) -> Vec<PhotoScore> {
    paths.par_iter().map(|p| score_photo(p)).collect()
}

/// Linear luminance plane of `image` at [`DUST_EDGE`] for dust detection.
pub fn dust_luma(image: &LinearImage) -> (Vec<f32>, usize, usize) {
    let (lin, w, h) = downscale_linear_rgb(image, DUST_EDGE);
    let l = lin
        .iter()
        .map(|p| 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2])
        .collect();
    (l, w, h)
}

/// Detects sensor dust on an already-decoded (undeveloped, source-orientation) image.
pub fn detect_dust_in_image(image: &LinearImage, opts: DustOptions) -> Vec<DustSpot> {
    let (l, w, h) = dust_luma(image);
    detect_dust(&l, w, h, opts)
}

/// Decodes `path` at [`DUST_EDGE`] and detects dust spots.
pub fn detect_dust_in_photo(path: &Path, opts: DustOptions) -> Result<Vec<DustSpot>, String> {
    let img = load_file_proxy(path, Some(DUST_EDGE)).map_err(|e| format!("Decode failed: {e}"))?;
    Ok(detect_dust_in_image(&img, opts))
}

#[cfg(test)]
mod tests {
    use super::*;
    use half::f16;

    fn gray_image(w: u32, h: u32, f: impl Fn(u32, u32) -> f32) -> LinearImage {
        let mut px = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let v = f16::from_f32(f(x, y));
                px.extend_from_slice(&[v, v, v, f16::ONE]);
            }
        }
        LinearImage {
            width: w,
            height: h,
            rgba16f: px,
            histogram_proxy: Vec::new(),
            display_name: "synthetic".to_owned(),
            source_path: None,
            format_label: "test".to_owned(),
            exif: None,
            camera_calibration: None,
        }
    }

    #[test]
    fn downscale_preserves_mean_and_aspect() {
        let img = gray_image(400, 200, |x, _| if x < 200 { 0.2 } else { 0.6 });
        let (rgb, w, h) = downscale_linear_rgb(&img, 100);
        assert_eq!((w, h), (100, 50));
        let mean: f32 = rgb.iter().map(|p| p[0]).sum::<f32>() / rgb.len() as f32;
        assert!((mean - 0.4).abs() < 1e-3);
    }

    #[test]
    fn dust_detection_on_decoded_image_maps_uv() {
        let (cx, cy, r) = (300.0f32, 120.0f32, 6.0f32);
        let img = gray_image(800, 400, |x, y| {
            let base = 0.3 + 0.2 * x as f32 / 800.0;
            let d2 = (x as f32 - cx).powi(2) + (y as f32 - cy).powi(2);
            base * (1.0 - 0.07 * (-d2 / (2.0 * (r * 0.6).powi(2))).exp())
        });
        let spots = detect_dust_in_image(&img, DustOptions::default());
        assert_eq!(spots.len(), 1, "{spots:#?}");
        assert!((spots[0].center[0] - cx / 800.0).abs() < 0.01);
        assert!((spots[0].center[1] - cy / 400.0).abs() < 0.02);
        let flat = gray_image(64, 48, |_, _| 0.4);
        assert!(score_image(&flat).is_some_and(|s| s.sharpness < 5.0));
    }
}
