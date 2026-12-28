//! Viewer-to-export contract of optics and spatial detail: GPU and CPU agree on hard-edged
//! scenes at awkward sizes, crops and rotations, and a zoomed-out viewer shows the same picture
//! as a downscaled export.

use crate::parity_ext_tests::require_gpu_device;
use crate::tests::{render_offscreen_rgba32f, render_offscreen_rgba32f_with_native_dims};
use crate::{DevelopGpuResources, ViewportCamera};
use darkrune_core::creative::{CreativeLayer, CreativeLayerKind};
use darkrune_core::{DevelopRecipe, linear_to_srgb};
use darkrune_decode::export::render_developed_srgb_f32;
use darkrune_decode::{ExportOptions, LinearImage};

const PAD: u32 = 28;

fn image(w: u32, h: u32, f: impl Fn(u32, u32) -> [f32; 3]) -> LinearImage {
    let mut rgba16f = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let c = f(x, y);
            rgba16f.extend([c[0], c[1], c[2], 1.0].map(half::f16::from_f32));
        }
    }
    LinearImage {
        width: w,
        height: h,
        rgba16f,
        histogram_proxy: vec![[0.2; 3]],
        display_name: "optics".to_owned(),
        source_path: None,
        format_label: "TEST".to_owned(),
        exif: None,
        camera_calibration: None,
    }
}

/// Night scene with hard-edged lights: the worst case for blur filters.
fn night(w: u32, h: u32) -> LinearImage {
    image(w, h, |x, y| {
        let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
        let window = (u * 9.0).fract() < 0.35 && (v * 7.0).fract() < 0.3;
        let lamp = (u - 0.7).hypot((v - 0.3) * h as f32 / w as f32) < 0.05;
        if lamp {
            [3.0, 2.8, 2.4]
        } else if window {
            [1.0, 0.85, 0.55]
        } else {
            [0.02 + 0.05 * u, 0.025, 0.04 + 0.03 * v]
        }
    })
}

fn with_layer(kind: CreativeLayerKind) -> DevelopRecipe {
    DevelopRecipe {
        creative_layers: vec![CreativeLayer::new("optic", "Optic", kind)],
        ..DevelopRecipe::default()
    }
}

fn halation(radius: f32) -> CreativeLayerKind {
    CreativeLayerKind::Halation {
        amount: 1.0,
        threshold: 0.8,
        radius,
        scatter: 0.5,
        red_shift: 0.5,
        tint: [1.0, 0.28, 0.10],
    }
}

fn optics() -> Vec<(&'static str, DevelopRecipe)> {
    let blur = |amount, linear_band| CreativeLayerKind::LensBlur {
        amount,
        focus_center: [0.3, 0.4],
        focus_radius: 0.05,
        feather: 0.5,
        tilt_deg: 20.0,
        linear_band,
    };
    let bloom = CreativeLayerKind::Bloom {
        amount: 2.0,
        threshold: 0.4,
        radius: 1.0,
        warmth: 0.4,
        contrast_preserve: 0.3,
    };
    let ca = |angle_deg| CreativeLayerKind::ChromaticDispersion {
        amount: 1.0,
        radial_falloff: 0.5,
        angle_deg,
        cyan_red_balance: 0.3,
    };
    vec![
        ("halation small", with_layer(halation(0.05))),
        ("halation wide", with_layer(halation(2.0))),
        ("bloom", with_layer(bloom)),
        ("lens blur", with_layer(blur(1.0, false))),
        ("lens blur weak band", with_layer(blur(0.15, true))),
        ("dispersion", with_layer(ca(0.0))),
        ("dispersion angle", with_layer(ca(35.0))),
    ]
}

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    res: DevelopGpuResources,
    generation: u64,
}

impl Gpu {
    fn new() -> Option<Self> {
        let (device, queue) = require_gpu_device()?;
        let res = DevelopGpuResources::new(&device);
        Some(Self {
            device,
            queue,
            res,
            generation: 9000,
        })
    }

    fn load(&mut self, img: &LinearImage) {
        self.generation += 1;
        self.res
            .ensure_image_uploaded(&self.device, &self.queue, self.generation, img);
    }

    /// Viewer frame fitted to exactly `w × h` device pixels, as sRGB.
    fn view(&mut self, recipe: &DevelopRecipe, w: u32, h: u32, native: [u32; 2]) -> Vec<[f32; 3]> {
        let (tw, th) = (w + PAD * 2, h + PAD * 2);
        let cam = ViewportCamera::default();
        let px = if native == [0, 0] {
            render_offscreen_rgba32f(
                &self.device,
                &self.queue,
                &mut self.res,
                &cam,
                recipe,
                tw,
                th,
            )
        } else {
            render_offscreen_rgba32f_with_native_dims(
                &self.device,
                &self.queue,
                &mut self.res,
                &cam,
                recipe,
                tw,
                th,
                native,
            )
        };
        (0..h)
            .flat_map(|y| (0..w).map(move |x| ((PAD + y) * tw + PAD + x) as usize))
            .map(|i| [px[i][0], px[i][1], px[i][2]].map(linear_to_srgb))
            .collect()
    }
}

fn export(
    img: &LinearImage,
    recipe: &DevelopRecipe,
    max_edge: Option<u32>,
) -> (u32, u32, Vec<[f32; 3]>) {
    let opts = ExportOptions {
        max_edge,
        output_sharpen: 0.0,
        ..ExportOptions::default()
    };
    render_developed_srgb_f32(img, recipe, &opts).expect("cpu render")
}

/// `(max, mean)` absolute channel difference.
fn diff(a: &[[f32; 3]], b: &[[f32; 3]]) -> (f32, f32) {
    assert_eq!(a.len(), b.len());
    let (mut max, mut sum) = (0.0_f32, 0.0_f64);
    for (p, q) in a.iter().zip(b) {
        for c in 0..3 {
            let d = (p[c] - q[c]).abs();
            max = max.max(d);
            sum += f64::from(d);
        }
    }
    (max, (sum / (a.len() * 3) as f64) as f32)
}

#[test]
fn optics_parity_on_hard_edges_at_awkward_sizes() {
    let Some(mut gpu) = Gpu::new() else { return };
    let mut failures = Vec::new();
    for (w, h) in [(17, 9), (301, 211), (777, 511), (1501, 1001), (230, 2300)] {
        let img = night(w, h);
        gpu.load(&img);
        for (name, recipe) in optics() {
            let g = gpu.view(&recipe, w, h, [0, 0]);
            let (_, _, c) = export(&img, &recipe, None);
            let (max, mean) = diff(&g, &c);
            eprintln!("{w}x{h} {name}: max {max:.5} mean {mean:.6}");
            if max >= 2e-3 {
                failures.push(format!("{w}x{h} {name}: {max:.5}"));
            }
        }
    }
    assert!(failures.is_empty(), "GPU/CPU drift: {failures:#?}");
}

#[test]
fn optics_parity_with_crop_and_rotation() {
    let Some(mut gpu) = Gpu::new() else { return };
    let img = night(1200, 800);
    gpu.load(&img);
    for (name, mut recipe) in optics() {
        for quarter_turns in [0_i8, 1] {
            recipe.geometry.rotate_90 = quarter_turns;
            recipe.geometry.crop = [0.25, 0.125, 0.5, 0.5];
            let (w, h, c) = export(&img, &recipe, None);
            let g = gpu.view(&recipe, w, h, [0, 0]);
            let (max, _) = diff(&g, &c);
            assert!(
                max < 2e-3,
                "{name} rot {quarter_turns}: {w}x{h} drift {max:.5}"
            );
        }
    }
}

/// Photo-like scene: texture at several scales, soft shading and hard-edged lights.
fn textured(w: u32, h: u32) -> LinearImage {
    let hash = |x: u32, y: u32| {
        let mut v = x.wrapping_mul(0x9E37_79B9) ^ y.wrapping_mul(0x85EB_CA6B);
        v = (v ^ (v >> 15)).wrapping_mul(0x2C1B_3C6D);
        ((v ^ (v >> 13)) >> 8) as f32 / 16_777_216.0
    };
    let long = w.max(h) as f32;
    image(w, h, |x, y| {
        let mut v = 0.0;
        for (period, amp) in [(1, 0.10), (3, 0.14), (8, 0.18), (22, 0.25), (64, 0.33)] {
            v += amp * hash(x / period + 7, y / period + 3);
        }
        let (u, t) = (x as f32 / long, y as f32 / long);
        if (u - 0.7).hypot(t - 0.2) < 0.04 {
            return [2.5, 2.4, 2.0];
        }
        let shade = if (u * 9.0).sin() + (t * 7.0).cos() > 0.4 {
            0.9
        } else {
            0.25
        };
        [v * shade * 1.05, v * shade, v * shade * 0.9]
    })
}

fn details() -> Vec<(&'static str, DevelopRecipe)> {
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
            "structure",
            DevelopRecipe {
                structure: 1.0,
                ..d()
            },
        ),
        (
            "sharpen",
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
    ]
}

fn rms(a: &[[f32; 3]], b: &[[f32; 3]]) -> f32 {
    let sum: f64 = (a.iter().flatten().zip(b.iter().flatten()))
        .map(|(p, q)| f64::from(p - q).powi(2))
        .sum();
    (sum / (a.len() * 3) as f64).sqrt() as f32
}

#[test]
fn fitted_view_matches_a_downscaled_export() {
    let Some(mut gpu) = Gpu::new() else { return };
    let img = textured(1800, 1200);
    gpu.load(&img);
    let mut failures = Vec::new();
    for edge in [1200_u32, 720, 480] {
        let plain = DevelopRecipe::default();
        let (w, h, cpu_plain) = export(&img, &plain, Some(edge));
        let gpu_plain = gpu.view(&plain, w, h, [0, 0]);
        let base = rms(&gpu_plain, &cpu_plain);
        eprintln!("{edge} plain: rms {base:.4}");
        if base > 0.010 {
            failures.push(format!("{edge} plain: rms {base:.4}"));
        }
        for (name, recipe) in details() {
            let (_, _, c) = export(&img, &recipe, Some(edge));
            let g = gpu.view(&recipe, w, h, [0, 0]);
            let (seen, exported) = (rms(&g, &gpu_plain), rms(&c, &cpu_plain));
            eprintln!("{edge} {name}: change seen {seen:.4} exported {exported:.4}");
            if (seen - exported).abs() > exported * 0.25 + 0.002 {
                failures.push(format!(
                    "{edge} {name}: seen {seen:.4} exported {exported:.4}"
                ));
            }
        }
        for (name, recipe) in optics() {
            let (_, _, c) = export(&img, &recipe, Some(edge));
            let err = rms(&gpu.view(&recipe, w, h, [0, 0]), &c);
            eprintln!("{edge} {name}: rms {err:.4}");
            if err > 0.012 {
                failures.push(format!("{edge} {name}: rms {err:.4}"));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// Cropping must not change how large a glow or blur is relative to the subject.
#[test]
fn a_crop_shows_the_same_effect_as_the_whole_photo() {
    let img = night(1200, 800);
    let crop = [0.5_f32, 0.0, 0.5, 0.5];
    for (name, mut recipe) in optics() {
        if name.starts_with("dispersion") || name.starts_with("lens blur") {
            // Centred on the frame by design, like the vignette.
            continue;
        }
        let (w, _, full) = export(&img, &recipe, None);
        recipe.geometry.crop = crop;
        let (cw, ch, cropped) = export(&img, &recipe, None);
        let (mut a, mut b) = (Vec::new(), Vec::new());
        // Skip the border: the crop cannot see lights outside it.
        for y in 0..ch - 80 {
            for x in 80..cw {
                a.push(full[(y * w + x + 600) as usize]);
                b.push(cropped[(y * cw + x) as usize]);
            }
        }
        let err = rms(&a, &b);
        eprintln!("{name}: crop differs by rms {err:.4}");
        assert!(err < 0.006, "{name}: crop changed the effect, rms {err:.4}");
    }
}

#[test]
fn panning_and_repainting_reuse_the_rendered_optics() {
    let Some(mut gpu) = Gpu::new() else { return };
    gpu.load(&night(900, 600));
    let mut recipe = with_layer(halation(1.0));
    let mut runs = |recipe: &DevelopRecipe, cam: &ViewportCamera| {
        render_offscreen_rgba32f(&gpu.device, &gpu.queue, &mut gpu.res, cam, recipe, 640, 480);
        gpu.res.creative_pass_runs()
    };
    let mut cam = ViewportCamera {
        zoom: 2.0,
        ..ViewportCamera::default()
    };
    assert_eq!(runs(&recipe, &cam), [1, 1]);
    for step in 0..5 {
        cam.pan[0] = 0.05 * step as f32;
        assert_eq!(runs(&recipe, &cam), [1, 1], "pan step {step}");
    }
    recipe.creative_layers[0].opacity = 0.5;
    assert_eq!(
        runs(&recipe, &cam),
        [1, 2],
        "optics edit keeps the develop pass"
    );
    recipe.exposure = 0.3;
    assert_eq!(runs(&recipe, &cam), [2, 3]);
}

#[test]
fn extreme_sliders_and_poisoned_photos_stay_finite() {
    let Some(mut gpu) = Gpu::new() else { return };
    let mut recipe = DevelopRecipe {
        clarity: 1.0,
        structure: 1.0,
        sharpen: 1.0,
        sharpen_radius: 4.0,
        noise_reduction: 1.0,
        nr_color: 1.0,
        nr_single_pixel: 1.0,
        moire_amount: 1.0,
        highlight_recovery: 1.0,
        ..DevelopRecipe::default()
    };
    for (_, r) in optics() {
        recipe.creative_layers.extend(r.creative_layers);
    }
    let poison = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -5.0, 60000.0];
    for (w, h) in [(1, 1), (2, 1), (17, 9), (640, 400), (900, 7)] {
        let mut img = image(w, h, |x, y| {
            let bad = poison[(x as usize / 31 + y as usize) % poison.len()];
            if (x * 7 + y * 13) % 97 == 3 {
                [bad, 0.4, 0.4]
            } else {
                [0.4; 3]
            }
        });
        // As every decoder entry point does.
        img.clear_non_finite();
        gpu.load(&img);
        for creative in [true, false] {
            let mut r = recipe.clone();
            if !creative {
                r.creative_layers.clear();
            }
            let (_, _, c) = export(&img, &r, None);
            for (side, px) in [("gpu", gpu.view(&r, w, h, [0, 0])), ("cpu", c)] {
                let bad = px.iter().flatten().filter(|v| !v.is_finite()).count();
                // Poison may darken its own pixel and direct neighbours, never regions.
                let black = px.iter().filter(|p| p.iter().all(|v| *v <= 0.0)).count();
                eprintln!("{w}x{h} creative={creative} {side}: {bad} non-finite, {black} black");
                assert_eq!(bad, 0, "{w}x{h} {side}");
                assert!(
                    black * 10 <= px.len() || px.len() < 4,
                    "{w}x{h} {side}: {black} black"
                );
            }
        }
    }
}

/// Zooming to 100% and 200% shows the pixels of the full-size export.
#[test]
fn zoomed_view_matches_the_native_export() {
    let Some(mut gpu) = Gpu::new() else { return };
    let (w, h) = (1200_u32, 800_u32);
    let img = night(w, h);
    gpu.load(&img);
    let (tw, th) = (656_u32, 456_u32); // fits the photo at exactly 50%
    for (name, recipe) in optics().into_iter().chain(details()) {
        let (_, _, native) = export(&img, &recipe, None);
        for n in [1_u32, 2] {
            let cam = ViewportCamera {
                zoom: 2.0 * n as f32,
                ..ViewportCamera::default()
            };
            let px = render_offscreen_rgba32f(
                &gpu.device,
                &gpu.queue,
                &mut gpu.res,
                &cam,
                &recipe,
                tw,
                th,
            );
            // Average the n x n screen pixels of each photo pixel in the visible centre.
            let (ox, oy) = ((w * n - tw) / 2, (h * n - th) / 2);
            let (mut seen, mut want) = (Vec::new(), Vec::new());
            for y in oy.div_ceil(n)..(oy + th) / n {
                for x in ox.div_ceil(n)..(ox + tw) / n {
                    let mut sum = [0.0_f32; 3];
                    for j in 0..n {
                        for i in 0..n {
                            let p = px[((y * n + j - oy) * tw + x * n + i - ox) as usize];
                            (0..3).for_each(|c| sum[c] += p[c] / (n * n) as f32);
                        }
                    }
                    seen.push(sum.map(linear_to_srgb));
                    want.push(native[(y * w + x) as usize]);
                }
            }
            let (max, err) = (diff(&seen, &want).0, rms(&seen, &want));
            eprintln!("{name} {}%: max {max:.4} rms {err:.4}", n * 100);
            if n == 1 {
                assert!(max < 2e-3, "{name} at 100%: {max:.4}");
            } else {
                assert!(err < 0.025, "{name} at 200%: rms {err:.4}");
            }
        }
    }
}

/// Turning an effect on must not change the Before picture it is compared with.
#[test]
fn before_picture_is_the_same_with_and_without_an_effect() {
    let Some(mut gpu) = Gpu::new() else { return };
    // Fine detail that lines up with no reduction: any change in how it is sampled shows up.
    let img = image(1800, 1200, |x, y| {
        [if (x * 7 + y * 5) % 11 < 5 { 0.8 } else { 0.02 }; 3]
    });
    gpu.load(&img);
    let mut worst = Vec::new();
    for loupe_enabled in [false, true] {
        let cam = ViewportCamera {
            show_original: true,
            loupe_enabled,
            ..ViewportCamera::default()
        };
        let mut before = |recipe: &DevelopRecipe| -> Vec<[f32; 3]> {
            render_offscreen_rgba32f(
                &gpu.device,
                &gpu.queue,
                &mut gpu.res,
                &cam,
                recipe,
                300 + PAD * 2,
                200 + PAD * 2,
            )
            .iter()
            .map(|p| [p[0], p[1], p[2]])
            .collect()
        };
        let plain = before(&DevelopRecipe::default());
        let with_effect = before(&with_layer(halation(1.0)));
        worst.push(diff(&plain, &with_effect).0);
    }
    assert!(
        worst.iter().all(|d| *d < 1e-4),
        "without and with loupe: {worst:?}"
    );
}
