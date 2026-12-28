//! Spatial detail must look the same in a downscaled export or preview as in the full-size
//! export viewed at that size: broad effects survive, sub-pixel ones fade out.

use darkrune_core::DevelopRecipe;
use darkrune_decode::export::render_developed_srgb_f32;
use darkrune_decode::{ExportOptions, LinearImage};

fn hash(x: i32, y: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B9) ^ (y as u32).wrapping_mul(0x85EB_CA6B);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    ((h ^ (h >> 15)) >> 8) as f32 / 16_777_216.0
}

fn value_noise(x: f32, y: f32) -> f32 {
    let (xi, yi) = (x.floor(), y.floor());
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let (tx, ty) = (s(x - xi), s(y - yi));
    let (i, j) = (xi as i32, yi as i32);
    let a = hash(i, j) + (hash(i + 1, j) - hash(i, j)) * tx;
    let b = hash(i, j + 1) + (hash(i + 1, j + 1) - hash(i, j + 1)) * tx;
    a + (b - a) * ty
}

/// Photo-like texture: detail at every octave from 1 to 64 px plus hard-edged shapes.
fn textured(w: u32, h: u32) -> LinearImage {
    let mut rgba16f = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x as f32, y as f32);
            let mut v = 0.0;
            for (period, amp) in [
                (1.3, 0.10),
                (3.0, 0.14),
                (8.0, 0.18),
                (22.0, 0.25),
                (64.0, 0.33),
            ] {
                v += amp * value_noise(fx / period + 17.0, fy / period + 5.0);
            }
            let shape = ((fx * 0.011).sin() + (fy * 0.013).cos()) > 0.4;
            let base = (v * if shape { 1.0 } else { 0.35 }).max(0.004);
            rgba16f.extend([base * 1.05, base, base * 0.9, 1.0].map(half::f16::from_f32));
        }
    }
    LinearImage {
        width: w,
        height: h,
        rgba16f,
        histogram_proxy: vec![[0.2; 3]],
        display_name: "textured".to_owned(),
        source_path: None,
        format_label: "TEST".to_owned(),
        exif: None,
        camera_calibration: None,
    }
}

fn render(img: &LinearImage, recipe: &DevelopRecipe, max_edge: Option<u32>) -> (u32, Vec<f32>) {
    let opts = ExportOptions {
        max_edge,
        output_sharpen: 0.0,
        ..ExportOptions::default()
    };
    let (w, _, px) = render_developed_srgb_f32(img, recipe, &opts).expect("render");
    (w, px.iter().map(|p| p[1]).collect())
}

fn box_down(src: &[f32], w: u32, n: u32) -> Vec<f32> {
    let h = src.len() as u32 / w;
    let mut out = Vec::new();
    for y in 0..h / n {
        for x in 0..w / n {
            let mut s = 0.0;
            for j in 0..n {
                for i in 0..n {
                    s += src[((y * n + j) * w + x * n + i) as usize];
                }
            }
            out.push(s / (n * n) as f32);
        }
    }
    out
}

fn rms(v: impl Iterator<Item = f32>) -> f32 {
    let (s, n) = v.fold((0.0_f64, 0_u32), |(s, n), x| (s + f64::from(x * x), n + 1));
    (s / f64::from(n.max(1))).sqrt() as f32
}

fn recipes() -> Vec<(&'static str, DevelopRecipe)> {
    let d = DevelopRecipe::default;
    vec![
        (
            "clarity",
            DevelopRecipe {
                clarity: 1.0,
                ..d()
            },
        ),
        (
            "clarity -1",
            DevelopRecipe {
                clarity: -1.0,
                ..d()
            },
        ),
        (
            "structure",
            DevelopRecipe {
                structure: 1.0,
                ..d()
            },
        ),
        (
            "sharpen r1",
            DevelopRecipe {
                sharpen: 1.0,
                ..d()
            },
        ),
        (
            "sharpen r3",
            DevelopRecipe {
                sharpen: 1.0,
                sharpen_radius: 3.0,
                ..d()
            },
        ),
        (
            "noise reduction",
            DevelopRecipe {
                noise_reduction: 1.0,
                ..d()
            },
        ),
        (
            "single pixel",
            DevelopRecipe {
                nr_single_pixel: 1.0,
                ..d()
            },
        ),
    ]
}

#[test]
fn downscaled_exports_show_the_same_detail_strength_as_native() {
    let (w, h) = (1536_u32, 1024_u32);
    let img = textured(w, h);
    let (_, plain) = render(&img, &DevelopRecipe::default(), None);
    let mut failures = Vec::new();
    for (name, recipe) in recipes() {
        let (_, full) = render(&img, &recipe, None);
        for n in [2_u32, 4] {
            let edge = Some(w / n);
            let truth: Vec<f32> = box_down(&full, w, n)
                .iter()
                .zip(box_down(&plain, w, n))
                .map(|(a, b)| a - b)
                .collect();
            let (_, small_plain) = render(&img, &DevelopRecipe::default(), edge);
            let (_, small) = render(&img, &recipe, edge);
            let shown: Vec<f32> = small.iter().zip(&small_plain).map(|(a, b)| a - b).collect();
            let (t, s) = (rms(truth.iter().copied()), rms(shown.iter().copied()));
            let err = rms(truth.iter().zip(&shown).map(|(a, b)| a - b));
            eprintln!("{name:16} 1/{n}: native {t:.4} shown {s:.4} error {err:.4}");
            // Never stronger than the real thing (halos), and close to it pixel by pixel.
            if s > t * 1.35 + 0.0015 || err > t * 0.75 + 0.0015 {
                failures.push(format!(
                    "{name} at 1/{n}: native {t:.4} shown {s:.4} error {err:.4}"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// `dr preview` and MCP previews develop a photo that was already decoded at reduced size.
#[test]
fn previews_from_a_reduced_decode_do_not_exaggerate_detail() {
    let path = std::env::temp_dir().join(format!("dr_detail_{}.png", std::process::id()));
    image::GrayImage::new(1536, 1024)
        .save(&path)
        .expect("write header photo");
    let mut proxy = textured(384, 256);
    let recipe = DevelopRecipe {
        sharpen: 1.0,
        ..DevelopRecipe::default()
    };
    let change = |img: &LinearImage| {
        let (_, plain) = render(img, &DevelopRecipe::default(), None);
        let (_, sharp) = render(img, &recipe, None);
        rms(sharp.iter().zip(&plain).map(|(a, b)| a - b))
    };
    let as_native = change(&proxy);
    proxy.source_path = Some(path.clone());
    let as_proxy = change(&proxy);
    std::fs::remove_file(&path).ok();
    eprintln!("sharpening: native {as_native:.4}, quarter-size proxy {as_proxy:.4}");
    assert!(
        as_native > 0.01,
        "scene must respond to sharpening: {as_native:.4}"
    );
    assert!(
        as_proxy < as_native * 0.3,
        "{as_proxy:.4} vs {as_native:.4}"
    );
}
