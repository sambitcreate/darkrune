//! Look and scaling guarantees of the develop film grain, measured on real exports.

use darkrune_core::{DevelopRecipe, GrainType};
use darkrune_decode::export::render_developed_srgb_f32;
use darkrune_decode::{ExportOptions, LinearImage};
use half::f16;

fn grey(width: u32, height: u32, level: f32) -> LinearImage {
    let px = [
        f16::from_f32(level),
        f16::from_f32(level),
        f16::from_f32(level),
        f16::ONE,
    ];
    LinearImage {
        width,
        height,
        rgba16f: px.repeat((width * height) as usize),
        histogram_proxy: vec![[level; 3]],
        display_name: "grey".to_owned(),
        source_path: None,
        format_label: "TEST".to_owned(),
        exif: None,
        camera_calibration: None,
    }
}

/// Exports a flat grey photo with grain and returns `(green channel minus the grain-free level, width)`.
fn grain_of(
    image: &LinearImage,
    grain_type: GrainType,
    amount: f32,
    size: f32,
    max_edge: Option<u32>,
) -> (Vec<f32>, usize) {
    let options = ExportOptions {
        max_edge,
        ..ExportOptions::default()
    };
    let recipe = DevelopRecipe {
        grain: amount,
        grain_type,
        grain_size: size,
        ..DevelopRecipe::default()
    };
    let (w, _, grainy) = render_developed_srgb_f32(image, &recipe, &options).expect("render");
    let (_, _, clean) =
        render_developed_srgb_f32(image, &DevelopRecipe::default(), &options).expect("render");
    let diff = grainy
        .iter()
        .zip(&clean)
        .map(|(a, b)| a[1] - b[1])
        .collect();
    (diff, w as usize)
}

fn mean(v: &[f32]) -> f32 {
    v.iter().sum::<f32>() / v.len() as f32
}

fn rms(v: &[f32]) -> f32 {
    let m = mean(v);
    (v.iter().map(|x| (x - m).powi(2)).sum::<f32>() / v.len() as f32).sqrt()
}

fn box_downsample(v: &[f32], w: usize, k: usize) -> Vec<f32> {
    let (mw, mh) = (w / k, v.len() / w / k);
    (0..mw * mh)
        .map(|i| {
            let (x, y) = (i % mw * k, i / mw * k);
            (0..k * k)
                .map(|j| v[(y + j / k) * w + x + j % k])
                .sum::<f32>()
                / (k * k) as f32
        })
        .collect()
}

fn autocorrelation(v: &[f32], w: usize, dx: usize, dy: usize) -> f32 {
    let (m, h) = (mean(v), v.len() / w);
    let (mut num, mut count) = (0.0f64, 0.0f64);
    for y in 0..h - dy {
        for x in 0..w - dx {
            num += f64::from((v[y * w + x] - m) * (v[(y + dy) * w + x + dx] - m));
            count += 1.0;
        }
    }
    (num / count) as f32 / rms(v).powi(2)
}

#[test]
fn grain_amount_zero_is_identity() {
    let image = grey(64, 48, 0.18);
    for grain_type in GrainType::ALL {
        let (d, _) = grain_of(&image, grain_type, 0.0, 1.0, None);
        assert!(d.iter().all(|x| *x == 0.0));
    }
}

#[test]
fn web_export_shows_the_grain_of_the_downsampled_full_export() {
    let image = grey(3600, 2400, 0.18);
    for grain_type in GrainType::ALL {
        for size in [0.35, 1.0] {
            let (full, w) = grain_of(&image, grain_type, 0.5, size, None);
            for k in [2usize, 4] {
                let expected = rms(&box_downsample(&full, w, k));
                let (small, _) = grain_of(&image, grain_type, 0.5, size, Some(3600 / k as u32));
                let ratio = rms(&small) / expected;
                assert!(
                    (0.8..1.2).contains(&ratio),
                    "{grain_type:?} size {size}: 1/{k} export has {ratio:.2}x the expected grain"
                );
            }
        }
    }
}

#[test]
fn grain_does_not_depend_on_the_megapixels_of_the_photo() {
    for grain_type in GrainType::ALL {
        let (small, _) = grain_of(&grey(1500, 1000, 0.18), grain_type, 0.5, 0.5, None);
        let (large, w) = grain_of(&grey(4500, 3000, 0.18), grain_type, 0.5, 0.5, None);
        let ratio = rms(&small) / rms(&box_downsample(&large, w, 3));
        assert!(
            (0.85..1.15).contains(&ratio),
            "{grain_type:?}: a small photo shows {ratio:.2}x the grain of a large one"
        );
    }
}

#[test]
fn grain_shows_no_pixel_blocks() {
    // Large grain on a large photo: several pixels per clump.
    let image = grey(4000, 4000, 0.18);
    let options = ExportOptions::default();
    for grain_type in GrainType::ALL {
        let recipe = DevelopRecipe {
            grain: 0.5,
            grain_type,
            grain_size: 1.0,
            geometry: darkrune_core::GeometryParams {
                crop: [0.3, 0.3, 0.4, 0.4],
                ..Default::default()
            },
            ..DevelopRecipe::default()
        };
        let (w, _, px) = render_developed_srgb_f32(&image, &recipe, &options).expect("render");
        let w = w as usize;
        let v: Vec<f32> = px.iter().map(|p| p[1]).collect();
        // Smooth clumps: neighbouring pixels differ little compared with the grain itself.
        let near = 0.5 * (autocorrelation(&v, w, 1, 0) + autocorrelation(&v, w, 0, 1));
        assert!(near > 0.7, "{grain_type:?} is pixel noise: {near:.2}");
        // No lattice in the local contrast, which hashed cells or plain value noise would show.
        let step: Vec<f32> = (0..v.len())
            .map(|i| (v[(i + 1).min(i / w * w + w - 1)] - v[i]).powi(2))
            .collect();
        for lag in 16..60 {
            let a = autocorrelation(&step, w, lag, 0);
            assert!(
                a.abs() < 0.05,
                "{grain_type:?} repeats every {lag}px: {a:.3}"
            );
        }
    }
}

#[test]
fn grain_size_is_monotone() {
    let image = grey(3000, 2000, 0.18);
    for grain_type in GrainType::ALL {
        let mut last = 0.0;
        for i in 0..=5 {
            let size = i as f32 / 5.0;
            let (v, w) = grain_of(&image, grain_type, 0.5, size, None);
            let clump = rms(&box_downsample(&v, w, 6));
            assert!(
                clump > last,
                "{grain_type:?}: size {size} gives finer grain ({clump} after {last})"
            );
            last = clump;
        }
    }
}

#[test]
fn grain_is_strongest_in_the_mid_tones() {
    for grain_type in GrainType::ALL {
        let at = |level| {
            let (v, _) = grain_of(&grey(900, 600, level), grain_type, 0.5, 0.5, None);
            (rms(&v), mean(&v))
        };
        let (mid, _) = at(0.15);
        let (shadow, shift) = at(0.002);
        let (highlight, _) = at(3.0);
        assert!(
            shadow < 0.7 * mid,
            "{grain_type:?} shadows {shadow} vs mid {mid}"
        );
        assert!(
            highlight < 0.5 * mid,
            "{grain_type:?} highlights {highlight} vs mid {mid}"
        );
        assert!(
            shift.abs() < 0.1 * mid,
            "{grain_type:?} lifts black by {shift}"
        );
    }
}
