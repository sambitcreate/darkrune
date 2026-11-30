//! GPU ↔ CPU parity for the 2026-11 Develop Tools wave (NR Details / Single Pixel, Moiré,
//! Sharpness Falloff, Diffraction, Hide Distorted Areas, Keystone Skew, Crop Outside Image).
//!
//! Reuses the crate-private offscreen render helpers from `crate::tests`.

use crate::tests::{block_on_simple, render_offscreen_rgba32f};
use crate::*;
use rune_editor_core::DevelopRecipe;

/// Acquires a headless wgpu device for GPU/CPU parity tests.
/// Fails loudly if no GPU adapter/device is available unless `RUNE_ALLOW_NO_GPU=1` is explicitly set.
fn require_gpu_device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let allow_no_gpu = std::env::var("RUNE_ALLOW_NO_GPU")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let instance = wgpu::Instance::default();
    let adapter = match block_on_simple(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: None,
        force_fallback_adapter: false,
        ..Default::default()
    })) {
        Ok(a) => a,
        Err(err) if allow_no_gpu => {
            eprintln!("RUNE_ALLOW_NO_GPU=1: skipping GPU parity test ({err})");
            return None;
        }
        Err(err) => panic!(
            "GPU adapter unavailable for parity test ({err}); set RUNE_ALLOW_NO_GPU=1 to skip explicitly"
        ),
    };
    match block_on_simple(adapter.request_device(&wgpu::DeviceDescriptor::default())) {
        Ok(dq) => Some(dq),
        Err(err) if allow_no_gpu => {
            eprintln!("RUNE_ALLOW_NO_GPU=1: skipping GPU parity test ({err})");
            None
        }
        Err(err) => panic!(
            "GPU device creation failed for parity test ({err}); set RUNE_ALLOW_NO_GPU=1 to skip explicitly"
        ),
    }
}

/// Renders `recipe` on the GPU (1:1 40x40 interior of a 96x96 target) and on the CPU export path,
/// returning the max sRGB abs difference over the 36x36 interior.
fn max_spatial_parity_diff(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    gpu: &mut DevelopGpuResources,
    img: &LinearImage,
    recipe: &DevelopRecipe,
) -> (f32, String) {
    let cam = ViewportCamera::default();
    let gpu_px = render_offscreen_rgba32f(device, queue, gpu, &cam, recipe, 96, 96);
    let (cw, ch, cpu_srgb) = rune_editor_decode::export::render_developed_srgb_f32(
        img,
        recipe,
        &rune_editor_decode::ExportOptions::default(),
    )
    .expect("render cpu parity");
    assert_eq!((cw, ch), (40, 40));
    let mut max_diff = 0.0_f32;
    let mut worst = String::new();
    for y in 2..38u32 {
        for x in 2..38u32 {
            let gp = gpu_px[((28 + y) * 96 + (28 + x)) as usize];
            let cp = cpu_srgb[(y * cw + x) as usize];
            for c in 0..3 {
                let g = rune_editor_core::linear_to_srgb(gp[c]);
                let d = (g - cp[c]).abs();
                if d > max_diff {
                    max_diff = d;
                    worst = format!("({x},{y}) ch={c} gpu={g} cpu={}", cp[c]);
                }
            }
        }
    }
    (max_diff, worst)
}

/// 40x40 textured scene with seeded hot/dead impulse pixels and a fine chroma checker band
/// (moiré-like false colour) so every new Step 0 stage has signal to act on.
fn develop_tools_test_image() -> LinearImage {
    develop_tools_image(true)
}

/// `impulses = false` yields the smooth textured scene used for warped-geometry parity, where
/// seeded 2.5-intensity impulses would only measure GPU bilinear filter-weight quantisation.
fn develop_tools_image(impulses: bool) -> LinearImage {
    let mut rgba = Vec::with_capacity(40 * 40 * 4);
    for y in 0..40u32 {
        for x in 0..40u32 {
            let base = if x < 20 { 0.14 } else { 0.34 };
            let wave = ((x as f32 * 0.9).sin() * 0.04) + ((y as f32 * 1.1).cos() * 0.03);
            let mut r = (base + wave + 0.02).max(0.01);
            let mut g = (base + wave * 0.6).max(0.01);
            let mut b = (base - wave * 0.5 + 0.04).max(0.01);
            if impulses && (3..12).contains(&y) && (22..38).contains(&x) {
                // Constant 2:1 R:G scene on a brightness ramp, red clipped at sensor white 1.0.
                g = 0.30 + 0.025 * (x - 22) as f32;
                r = (2.0 * g).min(1.0);
                b = 0.5 * g;
            }
            if impulses && (24..34).contains(&y) {
                // Luma-neutral magenta/green alternating chroma checker (colour aliasing).
                let s = if (x + y) % 2 == 0 { 1.0 } else { -1.0 };
                r += 0.05 * s;
                g -= 0.03 * s;
                b += 0.05 * s;
            }
            if !impulses {
                // smooth scene: no checker / impulse seeding
            } else if (x * 7 + y * 13) % 53 == 0 {
                r = 2.5;
                g = 2.2;
                b = 2.4;
            } else if (x * 11 + y * 5) % 61 == 0 {
                r = 0.0;
                g = 0.0;
                b = 0.0;
            }
            for v in [r, g, b, 1.0] {
                rgba.push(half::f16::from_f32(v));
            }
        }
    }
    LinearImage {
        width: 40,
        height: 40,
        rgba16f: rgba,
        histogram_proxy: vec![[0.2, 0.2, 0.2]],
        display_name: "develop_tools_parity".to_owned(),
        source_path: None,
        format_label: "TEST".to_owned(),
        exif: None,
        camera_calibration: None,
    }
}

fn develop_tools_cases() -> Vec<(&'static str, DevelopRecipe)> {
    vec![
        (
            "nr_details",
            DevelopRecipe {
                noise_reduction: 0.55,
                nr_details: 0.70,
                ..DevelopRecipe::default()
            },
        ),
        (
            "nr_single_pixel",
            DevelopRecipe {
                nr_single_pixel: 0.60,
                ..DevelopRecipe::default()
            },
        ),
        (
            "moire_fine",
            DevelopRecipe {
                moire_amount: 0.80,
                moire_pattern: 0.0,
                ..DevelopRecipe::default()
            },
        ),
        (
            "moire_coarse",
            DevelopRecipe {
                moire_amount: 1.0,
                moire_pattern: 0.85,
                noise_reduction: 0.2,
                ..DevelopRecipe::default()
            },
        ),
        (
            "lens_sharpness_falloff",
            DevelopRecipe {
                lens: rune_editor_core::LensParams {
                    sharpness_falloff: 0.9,
                    ..rune_editor_core::LensParams::default()
                },
                ..DevelopRecipe::default()
            },
        ),
        (
            "lens_diffraction",
            DevelopRecipe {
                lens: rune_editor_core::LensParams {
                    diffraction: 0.8,
                    ..rune_editor_core::LensParams::default()
                },
                ..DevelopRecipe::default()
            },
        ),
        (
            "lens_hide_distorted",
            DevelopRecipe {
                lens: rune_editor_core::LensParams {
                    distortion: 0.8,
                    hide_distorted: true,
                    ..rune_editor_core::LensParams::default()
                },
                ..DevelopRecipe::default()
            },
        ),
        (
            "keystone_skew",
            DevelopRecipe {
                geometry: rune_editor_core::GeometryParams {
                    keystone_skew: 0.6,
                    keystone_vertical: 0.2,
                    keystone_amount: 0.8,
                    ..rune_editor_core::GeometryParams::default()
                },
                ..DevelopRecipe::default()
            },
        ),
        (
            "highlight_recovery",
            DevelopRecipe {
                highlight_recovery: 1.0,
                ..DevelopRecipe::default()
            },
        ),
        (
            "nr_full_stack",
            DevelopRecipe {
                noise_reduction: 0.40,
                nr_color: 0.50,
                nr_details: 0.35,
                nr_single_pixel: 0.90,
                sharpen: 0.4,
                ..DevelopRecipe::default()
            },
        ),
    ]
}

#[test]
fn gpu_cpu_parity_develop_tools_wave() {
    let Some((device, queue)) = require_gpu_device() else {
        return;
    };
    let mut gpu = DevelopGpuResources::new(&device);
    let img = develop_tools_test_image();
    let smooth = develop_tools_image(false);

    let mut report = Vec::new();
    for (label, recipe) in develop_tools_cases() {
        // Warped-geometry cases run on the smooth scene (see `develop_tools_image`).
        let geometry_case =
            !recipe.geometry.is_keystone_identity() || recipe.lens.distortion != 0.0;
        let (scene, id) = if geometry_case {
            (&smooth, 78)
        } else {
            (&img, 77)
        };
        gpu.ensure_image_uploaded(&device, &queue, id, scene);
        let (max_diff, worst) = max_spatial_parity_diff(&device, &queue, &mut gpu, scene, &recipe);
        report.push(format!("{label}: {max_diff:.2e}"));
        assert!(
            max_diff < 2e-3,
            "GPU vs CPU parity drift for '{label}': max={max_diff} at {worst}"
        );
    }
    eprintln!("develop-tools parity: {}", report.join(", "));
}

#[test]
fn cpu_single_pixel_removes_seeded_hot_pixel() {
    let img = develop_tools_test_image();
    let opts = rune_editor_decode::ExportOptions::default();
    let base = rune_editor_decode::export::render_developed_srgb_f32(
        &img,
        &DevelopRecipe::default(),
        &opts,
    )
    .expect("base render");
    let fixed = rune_editor_decode::export::render_developed_srgb_f32(
        &img,
        &DevelopRecipe {
            nr_single_pixel: 0.5,
            ..DevelopRecipe::default()
        },
        &opts,
    )
    .expect("single pixel render");
    // (10, 15) is seeded as a hot pixel in `develop_tools_test_image`.
    let idx = (15 * 40 + 10) as usize;
    assert!(
        base.2[idx][0] > 0.9,
        "seeded hot pixel expected: {:?}",
        base.2[idx]
    );
    assert!(
        fixed.2[idx][0] < 0.75,
        "hot pixel should be replaced by its neighbourhood median: {:?}",
        fixed.2[idx]
    );
    // An ordinary textured pixel is untouched.
    let calm = (5 * 40 + 5) as usize;
    for c in 0..3 {
        assert!((base.2[calm][c] - fixed.2[calm][c]).abs() < 1e-6);
    }
}

#[test]
fn cpu_moire_suppresses_chroma_checker_and_keeps_luma() {
    let img = develop_tools_test_image();
    let opts = rune_editor_decode::ExportOptions::default();
    let render = |recipe: &DevelopRecipe| {
        rune_editor_decode::export::render_developed_srgb_f32(&img, recipe, &opts)
            .expect("render")
            .2
    };
    let base = render(&DevelopRecipe::default());
    let fixed = render(&DevelopRecipe {
        moire_amount: 1.0,
        moire_pattern: 0.0,
        ..DevelopRecipe::default()
    });
    // Mean horizontal alternation of (R - G) chroma inside the seeded checker band.
    let alternation = |px: &[[f32; 3]]| {
        let mut acc = 0.0f32;
        let mut n = 0.0f32;
        for y in 26..32usize {
            for x in 4..16usize {
                let a = px[y * 40 + x];
                let b = px[y * 40 + x + 1];
                acc += ((a[0] - a[1]) - (b[0] - b[1])).abs();
                n += 1.0;
            }
        }
        acc / n
    };
    let (alt_base, alt_fixed) = (alternation(&base), alternation(&fixed));
    assert!(
        alt_fixed < alt_base * 0.6,
        "moiré should suppress chroma aliasing: {alt_base} -> {alt_fixed}"
    );
    let luma = |p: [f32; 3]| 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
    let idx = 28 * 40 + 8;
    assert!((luma(base[idx]) - luma(fixed[idx])).abs() < 0.02);
}

#[test]
fn cpu_hide_distorted_areas_fills_empty_corners() {
    let img = develop_tools_image(false);
    let opts = rune_editor_decode::ExportOptions::default();
    // Non-square frame: a square's corner radius already fits the pincushion `s_fit`.
    let mut wide = img.clone();
    wide.width = 40;
    wide.height = 20;
    wide.rgba16f.truncate(40 * 20 * 4);
    let render_wide = |hide: bool| {
        let recipe = DevelopRecipe {
            lens: rune_editor_core::LensParams {
                distortion: 0.9,
                hide_distorted: hide,
                ..rune_editor_core::LensParams::default()
            },
            ..DevelopRecipe::default()
        };
        rune_editor_decode::export::render_developed_srgb_f32(&wide, &recipe, &opts)
            .expect("render")
            .2
    };
    let shown = render_wide(false);
    let hidden = render_wide(true);
    let corner = 0usize;
    assert!(
        shown[corner].iter().all(|&c| c < 1e-3),
        "pincushion correction should leave an empty corner without Hide Distorted Areas: {:?}",
        shown[corner]
    );
    assert!(
        hidden[corner].iter().all(|&c| c > 0.05),
        "Hide Distorted Areas must fill the corner with image content: {:?}",
        hidden[corner]
    );
}

#[test]
fn cpu_lens_sharpening_is_radial_and_diffraction_global() {
    let img = develop_tools_image(false);
    let opts = rune_editor_decode::ExportOptions::default();
    let render = |lens: rune_editor_core::LensParams| {
        let recipe = DevelopRecipe {
            lens,
            ..DevelopRecipe::default()
        };
        rune_editor_decode::export::render_developed_srgb_f32(&img, &recipe, &opts)
            .expect("render")
            .2
    };
    let base = render(rune_editor_core::LensParams::default());
    let falloff = render(rune_editor_core::LensParams {
        sharpness_falloff: 1.0,
        ..rune_editor_core::LensParams::default()
    });
    let diffraction = render(rune_editor_core::LensParams {
        diffraction: 1.0,
        ..rune_editor_core::LensParams::default()
    });
    let region_delta = |a: &[[f32; 3]], b: &[[f32; 3]], x0: usize, y0: usize| {
        let mut d = 0.0f32;
        for y in y0..y0 + 4 {
            for x in x0..x0 + 4 {
                for c in 0..3 {
                    d = d.max((a[y * 40 + x][c] - b[y * 40 + x][c]).abs());
                }
            }
        }
        d
    };
    let centre_falloff = region_delta(&base, &falloff, 22, 18);
    let corner_falloff = region_delta(&base, &falloff, 2, 2);
    assert!(
        centre_falloff < 1e-4,
        "falloff must not touch the centre: {centre_falloff}"
    );
    assert!(
        corner_falloff > 2e-3,
        "falloff should sharpen corners: {corner_falloff}"
    );
    assert!(
        region_delta(&base, &diffraction, 22, 18) > 2e-3,
        "diffraction acts globally"
    );
}

#[test]
fn cpu_highlight_recovery_rebuilds_clipped_red_ramp() {
    let img = develop_tools_test_image();
    let opts = rune_editor_decode::ExportOptions::default();
    let render = |amount: f32| {
        let recipe = DevelopRecipe {
            highlight_recovery: amount,
            ..DevelopRecipe::default()
        };
        rune_editor_decode::export::render_developed_srgb_f32(&img, &recipe, &opts)
            .expect("render")
            .2
    };
    let base = render(0.0);
    let fixed = render(1.0);
    // (31, 7): red clipped at 1.0 (true 1.05); its left 3px neighbour (R 0.9) is unclipped.
    let idx = 7 * 40 + 31;
    assert!(
        fixed[idx][0] > base[idx][0] + 2e-3,
        "clipped red should be reconstructed upward: {:?} -> {:?}",
        base[idx],
        fixed[idx]
    );
    assert!(
        (fixed[idx][1] - base[idx][1]).abs() < 1e-6,
        "unclipped green untouched"
    );
    // Far from any clipping: exact bypass.
    let calm = 20 * 40 + 5;
    assert_eq!(base[calm], fixed[calm]);
}

/// 40x40 HDR test scene containing smooth tonal ramps, rich color gradients, deep shadows,
/// and bright >1.0 specular highlights so Halation, Bloom, Blend-If, and all 14 BlendModes
/// are strongly exercised across the entire 0..40 frame.
fn creative_hdr_test_image() -> LinearImage {
    let mut rgba = Vec::with_capacity(40 * 40 * 4);
    for y in 0..40u32 {
        let fy = (y as f32 + 0.5) / 40.0;
        for x in 0..40u32 {
            let fx = (x as f32 + 0.5) / 40.0;
            // Smooth tonal gradient from deep shadow (0.015) to bright midtone (0.55)
            let base = 0.015 + fx * 0.45 + fy * 0.12;
            let mut r = (base * (1.15 - 0.3 * fy)).max(0.005);
            let mut g = (base * (0.92 + 0.25 * (fx * std::f32::consts::PI).sin())).max(0.005);
            let mut b = (base * (0.78 + 0.45 * fy)).max(0.005);
            // Bright HDR specular hotspot near (24, 16) for Halation & Bloom
            let dx = fx - 0.60;
            let dy = fy - 0.40;
            let d2 = dx * dx + dy * dy;
            if d2 < 0.025 {
                let peak = (1.0 - d2 / 0.025).powi(2) * 3.2;
                r += peak * 1.1;
                g += peak * 0.95;
                b += peak * 0.80;
            }
            for v in [r, g, b, 1.0] {
                rgba.push(half::f16::from_f32(v));
            }
        }
    }
    LinearImage {
        width: 40,
        height: 40,
        rgba16f: rgba,
        histogram_proxy: vec![[0.2, 0.2, 0.2]],
        display_name: "creative_hdr_parity".to_owned(),
        source_path: None,
        format_label: "TEST".to_owned(),
        exif: None,
        camera_calibration: None,
    }
}

/// Renders `recipe` on GPU (1:1 40x40 frame inside 96x96 target, pad = 28px) and CPU export,
/// returning `(max_srgb_diff, worst_pixel_report)` across the entire 40x40 frame.
fn max_creative_parity_diff_full(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    gpu: &mut DevelopGpuResources,
    img: &LinearImage,
    recipe: &DevelopRecipe,
) -> (f32, String) {
    let cam = ViewportCamera::default();
    let gpu_px = render_offscreen_rgba32f(device, queue, gpu, &cam, recipe, 96, 96);
    let (cw, ch, cpu_srgb) = rune_editor_decode::export::render_developed_srgb_f32(
        img,
        recipe,
        &rune_editor_decode::ExportOptions::default(),
    )
    .expect("render cpu creative parity");
    assert_eq!((cw, ch), (40, 40));

    let mut max_diff = 0.0_f32;
    let mut worst = String::new();
    for y in 0..40u32 {
        for x in 0..40u32 {
            let gp = gpu_px[((28 + y) * 96 + (28 + x)) as usize];
            let cp = cpu_srgb[(y * cw + x) as usize];
            for c in 0..3 {
                let g = rune_editor_core::linear_to_srgb(gp[c]);
                let d = (g - cp[c]).abs();
                if d > max_diff {
                    max_diff = d;
                    worst = format!("({x},{y}) ch={c} gpu={g:.6} cpu={:.6}", cp[c]);
                }
            }
        }
    }
    (max_diff, worst)
}

#[test]
fn gpu_cpu_parity_creative_all_14_blend_modes_special8_and_blend_if() {
    use rune_editor_core::creative::{
        BlendIfRange, BlendMode, CreativeLayer, CreativeLayerKind, LightLeakStyle,
    };

    let Some((device, queue)) = require_gpu_device() else {
        return;
    };
    let mut gpu = DevelopGpuResources::new(&device);
    let img = creative_hdr_test_image();
    gpu.ensure_image_uploaded(&device, &queue, 101, &img);

    let mut worst_overall = 0.0_f32;
    for mode in BlendMode::ALL {
        let mut layer = CreativeLayer::new(
            format!("blend_{}", mode.cli_slug()),
            mode.label(),
            CreativeLayerKind::LightLeak {
                style: LightLeakStyle::CornerGlow,
                amount: 0.95,
                position: [0.35, 0.45],
                angle_deg: 24.0,
                spread: 0.75,
                color_a: [0.92, 0.34, 0.14],
                color_b: [0.18, 0.62, 0.94],
            },
        );
        layer.blend_mode = mode;
        layer.opacity = 0.82;
        layer.fill_opacity = 0.48; // Exercises Adobe Special-8 fill_opacity distinctly from opacity!
        layer.blend_if_underlying = Some(BlendIfRange::new(0.08, 0.28, 0.72, 0.94));
        layer.seed = 77;

        let recipe = DevelopRecipe {
            look_seed: 2026,
            creative_layers: vec![layer],
            ..DevelopRecipe::default()
        };
        let (max_diff, worst) =
            max_creative_parity_diff_full(&device, &queue, &mut gpu, &img, &recipe);
        worst_overall = worst_overall.max(max_diff);
        assert!(
            max_diff < 2e-3,
            "Creative BlendMode::{mode:?} GPU/CPU parity drift: max={max_diff:.6} at {worst}"
        );
    }
    eprintln!("creative 14 blend modes + Special-8 + Blend-If max diff: {worst_overall:.2e}");
}

#[test]
fn gpu_cpu_parity_creative_all_layer_kinds_masks_and_seeds() {
    use rune_editor_core::creative::{
        BlendIfRange, BlendMode, BorderStyle, CreativeLayer, CreativeLayerKind, GradientStop,
        HalftonePattern, LightLeakStyle, TexturePassSpec, TextureStackMode,
    };
    use rune_editor_core::{LayerMaskItem, MaskCombineOp, MaskShape};

    let Some((device, queue)) = require_gpu_device() else {
        return;
    };
    let mut gpu = DevelopGpuResources::new(&device);
    let img = creative_hdr_test_image();
    gpu.ensure_image_uploaded(&device, &queue, 102, &img);

    let mut cases: Vec<(&str, DevelopRecipe)> = Vec::with_capacity(32);

    // 1. Pre-Tonemap Linear Optics (individual + multi-layer stacked ping-pong)
    cases.push((
        "halation",
        DevelopRecipe {
            creative_layers: vec![CreativeLayer::new(
                "hal",
                "Halation",
                CreativeLayerKind::Halation {
                    amount: 0.9,
                    threshold: 0.8,
                    radius: 0.75,
                    scatter: 0.65,
                    red_shift: 0.7,
                    tint: [1.0, 0.28, 0.10],
                },
            )],
            ..DevelopRecipe::default()
        },
    ));
    cases.push((
        "bloom",
        DevelopRecipe {
            creative_layers: vec![CreativeLayer::new(
                "bloom",
                "Bloom",
                CreativeLayerKind::Bloom {
                    amount: 0.8,
                    threshold: 0.7,
                    radius: 0.65,
                    warmth: 0.35,
                    contrast_preserve: 0.55,
                },
            )],
            ..DevelopRecipe::default()
        },
    ));
    cases.push((
        "lens_blur_radial",
        DevelopRecipe {
            creative_layers: vec![CreativeLayer::new(
                "blur_rad",
                "Lens Blur Radial",
                CreativeLayerKind::LensBlur {
                    amount: 0.75,
                    focus_center: [0.55, 0.45],
                    focus_radius: 0.22,
                    feather: 0.35,
                    tilt_deg: 0.0,
                    linear_band: false,
                },
            )],
            ..DevelopRecipe::default()
        },
    ));
    cases.push((
        "lens_blur_tilt_shift",
        DevelopRecipe {
            creative_layers: vec![CreativeLayer::new(
                "blur_ts",
                "Tilt Shift",
                CreativeLayerKind::LensBlur {
                    amount: 0.7,
                    focus_center: [0.5, 0.5],
                    focus_radius: 0.15,
                    feather: 0.28,
                    tilt_deg: 25.0,
                    linear_band: true,
                },
            )],
            ..DevelopRecipe::default()
        },
    ));
    cases.push((
        "chromatic_dispersion_radial",
        DevelopRecipe {
            creative_layers: vec![CreativeLayer::new(
                "disp_rad",
                "Dispersion Radial",
                CreativeLayerKind::ChromaticDispersion {
                    amount: 0.85,
                    radial_falloff: 0.6,
                    angle_deg: 0.0,
                    cyan_red_balance: 0.25,
                },
            )],
            ..DevelopRecipe::default()
        },
    ));
    cases.push((
        "chromatic_dispersion_directional",
        DevelopRecipe {
            creative_layers: vec![CreativeLayer::new(
                "disp_dir",
                "Dispersion Dir",
                CreativeLayerKind::ChromaticDispersion {
                    amount: 0.75,
                    radial_falloff: 0.2,
                    angle_deg: 37.0,
                    cyan_red_balance: -0.35,
                },
            )],
            ..DevelopRecipe::default()
        },
    ));
    cases.push((
        "stacked_pre_optics_pingpong",
        DevelopRecipe {
            creative_layers: vec![
                CreativeLayer::new(
                    "hal_s",
                    "Halation",
                    CreativeLayerKind::Halation {
                        amount: 0.7,
                        threshold: 0.85,
                        radius: 0.6,
                        scatter: 0.5,
                        red_shift: 0.6,
                        tint: [1.0, 0.30, 0.12],
                    },
                ),
                CreativeLayer::new(
                    "bloom_s",
                    "Bloom",
                    CreativeLayerKind::Bloom {
                        amount: 0.5,
                        threshold: 0.75,
                        radius: 0.55,
                        warmth: -0.25,
                        contrast_preserve: 0.4,
                    },
                ),
                CreativeLayer::new(
                    "disp_s",
                    "Dispersion",
                    CreativeLayerKind::ChromaticDispersion {
                        amount: 0.45,
                        radial_falloff: 0.5,
                        angle_deg: 0.0,
                        cyan_red_balance: 0.1,
                    },
                ),
            ],
            ..DevelopRecipe::default()
        },
    ));

    // 2. Post-Tonemap Display Layers (every kind & mode)
    cases.push((
        "tonal_headroom",
        DevelopRecipe {
            creative_layers: vec![CreativeLayer::new(
                "headroom",
                "Tonal Headroom",
                CreativeLayerKind::TonalHeadroom {
                    shadow_lift: 0.42,
                    shadow_range_lo: 0.0,
                    shadow_range_hi: 0.32,
                    highlight_pull: 0.38,
                    highlight_range_lo: 0.28,
                    highlight_range_hi: 1.0,
                },
            )],
            ..DevelopRecipe::default()
        },
    ));
    cases.push((
        "base_substrate",
        DevelopRecipe {
            look_seed: 1337,
            creative_layers: vec![CreativeLayer::new(
                "sub",
                "Base Substrate",
                CreativeLayerKind::BaseSubstrate {
                    grain_texture_id: "base_organic_grain".to_owned(),
                    grain_opacity: 0.45,
                    halftone_texture_id: "base_halftone_screen".to_owned(),
                    halftone_opacity: 0.22,
                    paper_texture_id: "paper_cotton_rag".to_owned(),
                    paper_opacity: 0.35,
                    scale: 1.15,
                    orthogonal_weave: true,
                },
            )],
            ..DevelopRecipe::default()
        },
    ));
    let mut screen_diff_layer = CreativeLayer::new(
        "tex_sd",
        "ScreenDiff",
        CreativeLayerKind::TextureStack {
            texture_id: "paper_cotton_rag".to_owned(),
            secondary_texture_id: Some("fiber_brushed_horizontal".to_owned()),
            mode: TextureStackMode::ScreenDiff,
            pass_count: 4,
            scale: 1.1,
            contrast: 0.2,
            randomize_passes: true,
            tint: [0.98, 0.92, 0.84],
            tint_strength: 0.35,
        },
    );
    screen_diff_layer.fill_opacity = 0.62;
    cases.push((
        "texture_stack_screen_diff",
        DevelopRecipe {
            look_seed: 9001,
            creative_layers: vec![screen_diff_layer],
            ..DevelopRecipe::default()
        },
    ));
    let mut paper_burn_layer = CreativeLayer::new(
        "tex_pb",
        "PaperBurn",
        CreativeLayerKind::TextureStack {
            texture_id: "paper_baryta_tooth".to_owned(),
            secondary_texture_id: Some("paper_mottled_pulp".to_owned()),
            mode: TextureStackMode::PaperBurn,
            pass_count: 3,
            scale: 0.9,
            contrast: 0.15,
            randomize_passes: true,
            tint: [1.0, 0.96, 0.90],
            tint_strength: 0.25,
        },
    );
    paper_burn_layer.fill_opacity = 0.7;
    cases.push((
        "texture_stack_paper_burn",
        DevelopRecipe {
            look_seed: 4242,
            creative_layers: vec![paper_burn_layer],
            ..DevelopRecipe::default()
        },
    ));
    cases.push((
        "texture_stack_custom_proc",
        DevelopRecipe {
            look_seed: 777,
            creative_layers: vec![CreativeLayer::new(
                "tex_custom",
                "Custom Stack",
                CreativeLayerKind::TextureStack {
                    texture_id: "proc:cotton_rag".to_owned(),
                    secondary_texture_id: None,
                    mode: TextureStackMode::Custom {
                        passes: vec![
                            TexturePassSpec {
                                texture_id: "proc:brushed_fiber".to_owned(),
                                blend_mode: BlendMode::ColorDodge,
                                opacity: 0.65,
                                fill_opacity: 0.35,
                                scale: 1.3,
                                rotation_deg: 18.0,
                                flip_x: true,
                                flip_y: false,
                                invert: false,
                                contrast: 0.25,
                                exposure_bias: -0.04,
                            },
                            TexturePassSpec {
                                texture_id: "grit_xerox_reticulation".to_owned(),
                                blend_mode: BlendMode::Exclusion,
                                opacity: 0.45,
                                fill_opacity: 1.0,
                                scale: 0.85,
                                rotation_deg: -33.0,
                                flip_x: false,
                                flip_y: true,
                                invert: true,
                                contrast: -0.2,
                                exposure_bias: 0.05,
                            },
                        ],
                    },
                    pass_count: 2,
                    scale: 1.0,
                    contrast: 0.0,
                    randomize_passes: true,
                    tint: [1.0, 1.0, 1.0],
                    tint_strength: 0.0,
                },
            )],
            ..DevelopRecipe::default()
        },
    ));
    cases.push((
        "analog_grain_color",
        DevelopRecipe {
            look_seed: 31415,
            creative_layers: vec![CreativeLayer::new(
                "grain_c",
                "Analog Grain",
                CreativeLayerKind::AnalogGrain {
                    amount: 0.55,
                    size: 0.45,
                    roughness: 0.65,
                    color_chroma: 0.45,
                    shadow_weight: 0.7,
                    highlight_rolloff: 0.6,
                },
            )],
            ..DevelopRecipe::default()
        },
    ));
    cases.push((
        "dust_and_scratches",
        DevelopRecipe {
            look_seed: 271828,
            creative_layers: vec![CreativeLayer::new(
                "dust",
                "Dust & Scratches",
                CreativeLayerKind::DustAndScratches {
                    dust_density: 0.85,
                    hair_density: 0.75,
                    scratch_density: 0.80,
                    brightness: 0.92,
                    size: 1.1,
                    contrast: 0.6,
                },
            )],
            ..DevelopRecipe::default()
        },
    ));
    for style in LightLeakStyle::ALL {
        let name: &'static str = match style {
            LightLeakStyle::CornerGlow => "light_leak_corner",
            LightLeakStyle::EdgeStreak => "light_leak_edge_streak",
            LightLeakStyle::DualEdge => "light_leak_dual_edge",
            LightLeakStyle::BurnStrip => "light_leak_burn_strip",
        };
        cases.push((
            name,
            DevelopRecipe {
                look_seed: 5150,
                creative_layers: vec![CreativeLayer::new(
                    name,
                    name,
                    CreativeLayerKind::LightLeak {
                        style,
                        amount: 0.75,
                        position: [0.18, 0.22],
                        angle_deg: 22.0,
                        spread: 0.55,
                        color_a: [1.0, 0.36, 0.08],
                        color_b: [1.0, 0.78, 0.24],
                    },
                )],
                ..DevelopRecipe::default()
            },
        ));
    }
    cases.push((
        "film_lut_post_with_dither",
        DevelopRecipe {
            look_seed: 8080,
            creative_layers: vec![CreativeLayer::new(
                "flut",
                "Film LUT",
                CreativeLayerKind::FilmLut {
                    profile_id: "warm_portra".to_owned(),
                    strength: 0.90,
                    shadow_toe_crush: 0.08,
                    matte_white_cap: 0.94,
                    dither: 0.008,
                },
            )],
            ..DevelopRecipe::default()
        },
    ));
    cases.push((
        "gradient_map_preserve_luma",
        DevelopRecipe {
            creative_layers: vec![CreativeLayer::new(
                "gmap",
                "Gradient Map",
                CreativeLayerKind::GradientMap {
                    stops: vec![
                        GradientStop::new(0.0, [0.05, 0.10, 0.22]),
                        GradientStop::new(0.35, [0.22, 0.42, 0.55]),
                        GradientStop::new(0.70, [0.85, 0.62, 0.38]),
                        GradientStop::new(1.0, [0.98, 0.95, 0.88]),
                    ],
                    preserve_luma: 0.45,
                },
            )],
            ..DevelopRecipe::default()
        },
    ));
    for pat in HalftonePattern::ALL {
        let name: &'static str = match pat {
            HalftonePattern::Dot => "halftone_dot",
            HalftonePattern::Line => "halftone_line",
            HalftonePattern::Crosshatch => "halftone_crosshatch",
        };
        cases.push((
            name,
            DevelopRecipe {
                creative_layers: vec![CreativeLayer::new(
                    name,
                    name,
                    CreativeLayerKind::Halftone {
                        pattern: pat,
                        frequency: 48.0,
                        angle_deg: 33.0,
                        contrast: 0.55,
                        dot_gain: 0.08,
                        ink_color: [0.08, 0.07, 0.12],
                        paper_color: [0.96, 0.94, 0.88],
                        color_mix: 0.4,
                    },
                )],
                ..DevelopRecipe::default()
            },
        ));
    }
    for bstyle in BorderStyle::ALL {
        let name: &'static str = match bstyle {
            BorderStyle::CleanFrame => "border_clean",
            BorderStyle::FilmRebate => "border_film_rebate",
            BorderStyle::Polaroid => "border_polaroid",
            BorderStyle::DeckledPaper => "border_deckled",
        };
        cases.push((
            name,
            DevelopRecipe {
                look_seed: 6060,
                creative_layers: vec![CreativeLayer::new(
                    name,
                    name,
                    CreativeLayerKind::BorderFrame {
                        style: bstyle,
                        width: 0.08,
                        aspect_inner: if bstyle == BorderStyle::CleanFrame {
                            1.25
                        } else {
                            0.0
                        },
                        roughness: 0.35,
                        corner_radius: if bstyle == BorderStyle::CleanFrame {
                            0.03
                        } else {
                            0.0
                        },
                        color: [0.95, 0.93, 0.89],
                        inner_shadow: 0.45,
                    },
                )],
                ..DevelopRecipe::default()
            },
        ));
    }

    // 3. Masked creative layers (spatial Radial + LumaRange + inverted, both Pre & Post)
    let mut masked_hal = CreativeLayer::new(
        "masked_hal",
        "Masked Halation",
        CreativeLayerKind::Halation {
            amount: 0.9,
            threshold: 0.75,
            radius: 0.6,
            scatter: 0.5,
            red_shift: 0.65,
            tint: [1.0, 0.25, 0.08],
        },
    );
    masked_hal.masks = vec![
        LayerMaskItem::new(MaskShape::RadialGradient {
            center: [0.6, 0.4],
            radius: [0.35, 0.35],
            angle_deg: 0.0,
            feather: 0.5,
        }),
        LayerMaskItem {
            enabled: true,
            op: MaskCombineOp::Intersect,
            inverted: false,
            shape: MaskShape::LumaRange {
                low: 0.25,
                high: 1.0,
                low_falloff: 0.15,
                high_falloff: 0.0,
            },
            feather: 0.0,
            source: None,
        },
    ];
    let mut masked_gmap = CreativeLayer::new(
        "masked_gmap",
        "Masked Gradient Map",
        CreativeLayerKind::GradientMap {
            stops: vec![
                GradientStop::new(0.0, [0.10, 0.05, 0.18]),
                GradientStop::new(1.0, [0.96, 0.82, 0.56]),
            ],
            preserve_luma: 0.2,
        },
    );
    masked_gmap.mask_inverted = true;
    masked_gmap.masks = vec![LayerMaskItem::new(MaskShape::LinearGradient {
        start: [0.0, 0.0],
        end: [1.0, 1.0],
        feather: 0.6,
    })];
    masked_gmap.blend_if_underlying = Some(BlendIfRange::new(0.05, 0.25, 0.75, 0.95));
    cases.push((
        "masked_pre_and_post_layers",
        DevelopRecipe {
            look_seed: 1234,
            creative_layers: vec![masked_hal, masked_gmap],
            ..DevelopRecipe::default()
        },
    ));

    // 4. Full coupled analog stack (Pre + Post combined!)
    let mut full_tex = CreativeLayer::new(
        "full_tex",
        "Cotton ScreenDiff",
        CreativeLayerKind::TextureStack {
            texture_id: "paper_cotton_rag".to_owned(),
            secondary_texture_id: Some("fiber_brushed_horizontal".to_owned()),
            mode: TextureStackMode::ScreenDiff,
            pass_count: 3,
            scale: 1.0,
            contrast: 0.12,
            randomize_passes: true,
            tint: [1.0, 0.97, 0.92],
            tint_strength: 0.2,
        },
    );
    full_tex.opacity = 0.75;
    full_tex.fill_opacity = 0.55;
    cases.push((
        "full_coupled_analog_stack",
        DevelopRecipe {
            exposure: 0.15,
            contrast: 0.10,
            look_seed: 20261129,
            creative_layers: vec![
                CreativeLayer::new(
                    "f_hal",
                    "Halation",
                    CreativeLayerKind::Halation {
                        amount: 0.65,
                        threshold: 0.9,
                        radius: 0.6,
                        scatter: 0.5,
                        red_shift: 0.65,
                        tint: [1.0, 0.28, 0.10],
                    },
                ),
                CreativeLayer::new(
                    "f_hr",
                    "Headroom",
                    CreativeLayerKind::TonalHeadroom {
                        shadow_lift: 0.22,
                        shadow_range_lo: 0.0,
                        shadow_range_hi: 71.0 / 255.0,
                        highlight_pull: 0.18,
                        highlight_range_lo: 61.0 / 255.0,
                        highlight_range_hi: 1.0,
                    },
                ),
                CreativeLayer::new(
                    "f_sub",
                    "Substrate",
                    CreativeLayerKind::BaseSubstrate {
                        grain_texture_id: "base_organic_grain".to_owned(),
                        grain_opacity: 0.35,
                        halftone_texture_id: "base_halftone_screen".to_owned(),
                        halftone_opacity: 0.12,
                        paper_texture_id: "paper_baryta_tooth".to_owned(),
                        paper_opacity: 0.25,
                        scale: 1.0,
                        orthogonal_weave: true,
                    },
                ),
                full_tex,
                CreativeLayer::new(
                    "f_grain",
                    "Grain",
                    CreativeLayerKind::AnalogGrain {
                        amount: 0.28,
                        size: 0.4,
                        roughness: 0.5,
                        color_chroma: 0.2,
                        shadow_weight: 0.6,
                        highlight_rolloff: 0.5,
                    },
                ),
                CreativeLayer::new(
                    "f_lut",
                    "Post Film LUT",
                    CreativeLayerKind::FilmLut {
                        profile_id: "classic_chrome".to_owned(),
                        strength: 0.8,
                        shadow_toe_crush: 0.05,
                        matte_white_cap: 0.95,
                        dither: 0.004,
                    },
                ),
                CreativeLayer::new(
                    "f_brd",
                    "Polaroid",
                    CreativeLayerKind::BorderFrame {
                        style: BorderStyle::Polaroid,
                        width: 0.06,
                        aspect_inner: 0.0,
                        roughness: 0.2,
                        corner_radius: 0.0,
                        color: [0.96, 0.95, 0.91],
                        inner_shadow: 0.25,
                    },
                ),
            ],
            ..DevelopRecipe::default()
        },
    ));

    let mut report = Vec::new();
    for (label, recipe) in &cases {
        let (max_diff, worst) =
            max_creative_parity_diff_full(&device, &queue, &mut gpu, &img, recipe);
        report.push(format!("{label}: {max_diff:.2e}"));
        assert!(
            max_diff < 2e-3,
            "Creative GPU/CPU parity drift for '{label}': max={max_diff:.6} at {worst}"
        );
    }

    // 5. Verify seeded randomization changes pixels deterministically AND keeps GPU==CPU parity
    let mut seed_a = cases[cases.len() - 1].1.clone();
    seed_a.look_seed = 11111;
    let mut seed_b = seed_a.clone();
    seed_b.look_seed = 99999;
    let (diff_a, worst_a) = max_creative_parity_diff_full(&device, &queue, &mut gpu, &img, &seed_a);
    let (diff_b, worst_b) = max_creative_parity_diff_full(&device, &queue, &mut gpu, &img, &seed_b);
    assert!(
        diff_a < 2e-3 && diff_b < 2e-3,
        "Seeded parity failed: a={diff_a:.6} ({worst_a}), b={diff_b:.6} ({worst_b})"
    );
    let (_, _, cpu_a) = rune_editor_decode::export::render_developed_srgb_f32(
        &img,
        &seed_a,
        &rune_editor_decode::ExportOptions::default(),
    )
    .unwrap();
    let (_, _, cpu_b) = rune_editor_decode::export::render_developed_srgb_f32(
        &img,
        &seed_b,
        &rune_editor_decode::ExportOptions::default(),
    )
    .unwrap();
    let seed_delta = cpu_a
        .iter()
        .zip(cpu_b.iter())
        .map(|(a, b)| {
            (a[0] - b[0])
                .abs()
                .max((a[1] - b[1]).abs())
                .max((a[2] - b[2]).abs())
        })
        .fold(0.0_f32, f32::max);
    assert!(
        seed_delta > 0.01,
        "Different look_seed should visibly change randomized creative output (delta={seed_delta})"
    );

    // 6. Verify zero-cost bypass when all creative layers are disabled
    let mut disabled = seed_a.clone();
    for l in &mut disabled.creative_layers {
        l.enabled = false;
    }
    assert!(!has_active_creative_layers(&disabled));
    let (diff_bypass, worst_bypass) =
        max_creative_parity_diff_full(&device, &queue, &mut gpu, &img, &disabled);
    assert!(
        diff_bypass < 2e-3,
        "Disabled creative bypass parity failed: {diff_bypass:.6} ({worst_bypass})"
    );

    eprintln!(
        "creative parity ({} cases): {}",
        report.len(),
        report.join(", ")
    );
}

/// Builds a deterministic non-square (`w × h`) HDR test scene with a bright specular sun disc
/// at normalized `(0.35, 0.45)`, smooth color gradients, and deep shadows so spatial optics
/// footprints, borders, Blend-If, and masks can be compared across resolutions.
fn creative_rect_hdr_image(w: u32, h: u32) -> LinearImage {
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let v = (y as f32 + 0.5) / h as f32;
        for x in 0..w {
            let u = (x as f32 + 0.5) / w as f32;
            let mut r = 0.04 + 0.48 * u * u;
            let mut g = 0.05 + 0.42 * v;
            let mut b = 0.07 + 0.35 * (1.0 - u) * (0.4 + 0.6 * v);
            let dx = (u - 0.35) * (w as f32 / h as f32);
            let dy = v - 0.45;
            let d2 = dx * dx + dy * dy;
            let rad2 = 0.08 * 0.08;
            if d2 < rad2 {
                let peak = (1.0 - d2 / rad2).powi(2) * 3.2;
                r += peak * 1.1;
                g += peak * 0.92;
                b += peak * 0.72;
            }
            rgba.push(half::f16::from_f32(r));
            rgba.push(half::f16::from_f32(g));
            rgba.push(half::f16::from_f32(b));
            rgba.push(half::f16::ONE);
        }
    }
    LinearImage {
        width: w,
        height: h,
        rgba16f: rgba,
        histogram_proxy: vec![[0.2, 0.2, 0.2]],
        display_name: format!("creative_rect_{w}x{h}"),
        source_path: None,
        format_label: "TEST".to_owned(),
        exif: None,
        camera_calibration: None,
    }
}

/// Renders an arbitrary `(w × h)` image 1:1 on GPU (inside `(w + 56) × (h + 56)` with `pad = 28`)
/// and CPU export, returning `(max_srgb_diff, worst_pixel_report, gpu_srgb_frame)`.
fn render_rect_creative_parity(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    gpu: &mut DevelopGpuResources,
    img: &LinearImage,
    recipe: &DevelopRecipe,
) -> (f32, String, Vec<[f32; 3]>) {
    let pad = 28u32;
    let tw = img.width + pad * 2;
    let th = img.height + pad * 2;
    let cam = ViewportCamera::default();
    let gpu_px = render_offscreen_rgba32f(device, queue, gpu, &cam, recipe, tw, th);
    let (cw, ch, cpu_srgb) = rune_editor_decode::export::render_developed_srgb_f32(
        img,
        recipe,
        &rune_editor_decode::ExportOptions::default(),
    )
    .expect("render cpu rect parity");
    assert_eq!((cw, ch), (img.width, img.height));

    let mut gpu_srgb = Vec::with_capacity((cw * ch) as usize);
    let mut max_diff = 0.0_f32;
    let mut worst = String::new();
    for y in 0..ch {
        for x in 0..cw {
            let gp = gpu_px[((pad + y) * tw + (pad + x)) as usize];
            let gs = [
                rune_editor_core::linear_to_srgb(gp[0]),
                rune_editor_core::linear_to_srgb(gp[1]),
                rune_editor_core::linear_to_srgb(gp[2]),
            ];
            gpu_srgb.push(gs);
            let cp = cpu_srgb[(y * cw + x) as usize];
            for c in 0..3 {
                let d = (gs[c] - cp[c]).abs();
                if d > max_diff {
                    max_diff = d;
                    worst = format!("({x},{y}) ch={c} gpu={:.6} cpu={:.6}", gs[c], cp[c]);
                }
            }
        }
    }
    (max_diff, worst, gpu_srgb)
}

#[test]
fn gpu_cpu_parity_two_resolution_spatial_optics() {
    use rune_editor_core::creative::{CreativeLayer, CreativeLayerKind};

    let Some((device, queue)) = require_gpu_device() else {
        return;
    };
    let mut gpu = DevelopGpuResources::new(&device);
    let small = creative_rect_hdr_image(120, 80);
    let large = creative_rect_hdr_image(360, 240);
    let ref_over = creative_rect_hdr_image(1200, 800);

    let optics_cases: [(&str, CreativeLayer); 3] = [
        (
            "halation",
            CreativeLayer::new(
                "hal_2res",
                "Halation",
                CreativeLayerKind::Halation {
                    amount: 0.9,
                    threshold: 0.8,
                    radius: 1.1,
                    scatter: 0.65,
                    red_shift: 0.7,
                    tint: [1.0, 0.28, 0.10],
                },
            ),
        ),
        (
            "bloom",
            CreativeLayer::new(
                "bloom_2res",
                "Bloom",
                CreativeLayerKind::Bloom {
                    amount: 0.85,
                    threshold: 0.7,
                    radius: 1.0,
                    warmth: 0.3,
                    contrast_preserve: 0.45,
                },
            ),
        ),
        (
            "lens_blur",
            CreativeLayer::new(
                "blur_2res",
                "Lens Blur",
                CreativeLayerKind::LensBlur {
                    amount: 0.8,
                    focus_center: [0.5, 0.5],
                    focus_radius: 0.18,
                    feather: 0.3,
                    tilt_deg: 0.0,
                    linear_band: false,
                },
            ),
        ),
    ];

    let mut report = Vec::new();
    for (label, layer) in optics_cases {
        let recipe = DevelopRecipe {
            creative_layers: vec![layer],
            ..DevelopRecipe::default()
        };

        gpu.ensure_image_uploaded(&device, &queue, 201, &small);
        let (diff_s, worst_s, gpu_small) =
            render_rect_creative_parity(&device, &queue, &mut gpu, &small, &recipe);
        assert!(
            diff_s < 2e-3,
            "120x80 {label} GPU/CPU parity drift: max={diff_s:.6} at {worst_s}"
        );

        gpu.ensure_image_uploaded(&device, &queue, 202, &large);
        let (diff_l, worst_l, gpu_large) =
            render_rect_creative_parity(&device, &queue, &mut gpu, &large, &recipe);
        assert!(
            diff_l < 2e-3,
            "360x240 {label} GPU/CPU parity drift: max={diff_l:.6} at {worst_l}"
        );

        // Box-downsample 360x240 GPU output 3x3 -> 120x80 and confirm the physical angular glow/blur
        // footprint matches across a 3x resolution change!
        let mut sum_abs = 0.0_f64;
        let mut count = 0usize;
        for y in 4..76u32 {
            for x in 4..116u32 {
                let mut avg = [0.0_f32; 3];
                for oy in 0..3u32 {
                    for ox in 0..3u32 {
                        let p = gpu_large[((y * 3 + oy) * 360 + (x * 3 + ox)) as usize];
                        avg[0] += p[0];
                        avg[1] += p[1];
                        avg[2] += p[2];
                    }
                }
                let s = gpu_small[(y * 120 + x) as usize];
                for c in 0..3 {
                    sum_abs += f64::from(((avg[c] / 9.0) - s[c]).abs());
                    count += 1;
                }
            }
        }
        let mean_res_diff = (sum_abs / count as f64) as f32;
        assert!(
            mean_res_diff < 0.025,
            "{label} 120x80 vs 360x240 angular footprint diverged: mean_diff={mean_res_diff:.4}"
        );
        report.push(format!(
            "{label}(120:{diff_s:.2e}, 360:{diff_l:.2e}, 2res_mean:{mean_res_diff:.4})"
        ));
    }

    // Also exercise the >1024px box-downsample into reference pyr0 (`1200x800 -> 1024x683`) on GPU+CPU!
    let hal_over = DevelopRecipe {
        creative_layers: vec![CreativeLayer::new(
            "hal_over",
            "Halation >1024",
            CreativeLayerKind::Halation {
                amount: 0.85,
                threshold: 0.8,
                radius: 0.9,
                scatter: 0.6,
                red_shift: 0.65,
                tint: [1.0, 0.28, 0.10],
            },
        )],
        ..DevelopRecipe::default()
    };
    gpu.ensure_image_uploaded(&device, &queue, 203, &ref_over);
    let (diff_over, worst_over, _) =
        render_rect_creative_parity(&device, &queue, &mut gpu, &ref_over, &hal_over);
    assert!(
        diff_over < 2e-3,
        "1200x800 (>1024 ref pyr0) Halation GPU/CPU parity drift: max={diff_over:.6} at {worst_over}"
    );
    eprintln!(
        "two-resolution spatial optics parity: {}, >1024_hal:{diff_over:.2e}",
        report.join(", ")
    );
}

#[test]
fn gpu_cpu_parity_nonsquare_border_special8_and_pre_blend_if() {
    use rune_editor_core::creative::{
        BlendIfRange, BlendMode, BorderStyle, CreativeLayer, CreativeLayerKind, LightLeakStyle,
    };

    let Some((device, queue)) = require_gpu_device() else {
        return;
    };
    let mut gpu = DevelopGpuResources::new(&device);
    let img = creative_rect_hdr_image(90, 60); // 3:2 non-square
    gpu.ensure_image_uploaded(&device, &queue, 210, &img);

    // 1. Aspect-correct 3:2 BorderFrame across all 4 styles
    for style in BorderStyle::ALL {
        let recipe = DevelopRecipe {
            look_seed: 4242,
            creative_layers: vec![CreativeLayer::new(
                "brd_3x2",
                "Border",
                CreativeLayerKind::BorderFrame {
                    style,
                    width: 0.10,
                    aspect_inner: 0.0,
                    roughness: 0.35,
                    corner_radius: if style == BorderStyle::CleanFrame {
                        0.06
                    } else {
                        0.0
                    },
                    color: [0.96, 0.94, 0.90],
                    inner_shadow: 0.4,
                },
            )],
            ..DevelopRecipe::default()
        };
        let (diff, worst, gpu_frame) =
            render_rect_creative_parity(&device, &queue, &mut gpu, &img, &recipe);
        assert!(
            diff < 2e-3,
            "3:2 BorderFrame::{style:?} GPU/CPU parity drift: max={diff:.6} at {worst}"
        );
        if style == BorderStyle::CleanFrame {
            // 10% of short edge (60px) = 6px on ALL 4 sides (not 9px on left/right!)
            let is_border = |x: u32, y: u32| {
                let p = gpu_frame[(y * 90 + x) as usize];
                (p[0] - 0.96).abs() < 0.05 && (p[1] - 0.94).abs() < 0.05
            };
            let left_px = (0..30).take_while(|&x| is_border(x, 30)).count();
            let top_px = (0..30).take_while(|&y| is_border(45, y)).count();
            assert_eq!(
                left_px, top_px,
                "3:2 CleanFrame left ({left_px}px) and top ({top_px}px) border widths must match"
            );
            assert!(
                (5..=7).contains(&left_px),
                "expected ~6px border on 90x60 frame, got {left_px}px"
            );
        }
    }

    // 2. New Special-8 blend modes (VividLight, LinearLight, HardMix) with distinct fill vs opacity
    for mode in [
        BlendMode::VividLight,
        BlendMode::LinearLight,
        BlendMode::HardMix,
    ] {
        let mut l_fill = CreativeLayer::new(
            "sp8",
            mode.label(),
            CreativeLayerKind::LightLeak {
                style: LightLeakStyle::CornerGlow,
                amount: 0.95,
                position: [0.4, 0.5],
                angle_deg: 18.0,
                spread: 0.8,
                color_a: [0.94, 0.36, 0.12],
                color_b: [0.16, 0.58, 0.92],
            },
        );
        l_fill.blend_mode = mode;
        l_fill.opacity = 1.0;
        l_fill.fill_opacity = 0.38;
        let recipe_fill = DevelopRecipe {
            look_seed: 99,
            creative_layers: vec![l_fill.clone()],
            ..DevelopRecipe::default()
        };
        let (diff, worst, px_fill) =
            render_rect_creative_parity(&device, &queue, &mut gpu, &img, &recipe_fill);
        assert!(
            diff < 2e-3,
            "Special-8 {mode:?} GPU/CPU parity drift: max={diff:.6} at {worst}"
        );

        let mut l_op = l_fill;
        l_op.opacity = 0.38;
        l_op.fill_opacity = 1.0;
        let recipe_op = DevelopRecipe {
            look_seed: 99,
            creative_layers: vec![l_op],
            ..DevelopRecipe::default()
        };
        let (_, _, px_op) =
            render_rect_creative_parity(&device, &queue, &mut gpu, &img, &recipe_op);
        let sp8_delta = px_fill
            .iter()
            .zip(px_op.iter())
            .map(|(a, b)| {
                (a[0] - b[0])
                    .abs()
                    .max((a[1] - b[1]).abs())
                    .max((a[2] - b[2]).abs())
            })
            .fold(0.0_f32, f32::max);
        assert!(
            sp8_delta > 0.02,
            "Special-8 {mode:?} fill_opacity must differ from linear opacity (delta={sp8_delta:.4})"
        );
    }

    // 3. Pre-tonemap Blend-If on all 4 pre-tonemap layer kinds (protect deep shadows where glow/blur lands)
    let bif = Some(BlendIfRange::new(0.18, 0.32, 0.85, 0.98));
    let pre_kinds: [(&str, CreativeLayerKind); 4] = [
        (
            "halation_bif",
            CreativeLayerKind::Halation {
                amount: 0.9,
                threshold: 0.75,
                radius: 0.7,
                scatter: 0.6,
                red_shift: 0.7,
                tint: [1.0, 0.25, 0.08],
            },
        ),
        (
            "bloom_bif",
            CreativeLayerKind::Bloom {
                amount: 0.85,
                threshold: 0.7,
                radius: 0.65,
                warmth: 0.25,
                contrast_preserve: 0.4,
            },
        ),
        (
            "lens_blur_bif",
            CreativeLayerKind::LensBlur {
                amount: 0.8,
                focus_center: [0.2, 0.2],
                focus_radius: 0.1,
                feather: 0.2,
                tilt_deg: 0.0,
                linear_band: false,
            },
        ),
        (
            "dispersion_bif",
            CreativeLayerKind::ChromaticDispersion {
                amount: 0.85,
                radial_falloff: 0.4,
                angle_deg: 25.0,
                cyan_red_balance: 0.2,
            },
        ),
    ];
    for (label, kind) in pre_kinds {
        let mut with_bif = CreativeLayer::new(label, label, kind.clone());
        with_bif.blend_if_underlying = bif;
        let recipe_bif = DevelopRecipe {
            creative_layers: vec![with_bif],
            ..DevelopRecipe::default()
        };
        let (diff, worst, px_bif) =
            render_rect_creative_parity(&device, &queue, &mut gpu, &img, &recipe_bif);
        assert!(
            diff < 2e-3,
            "Pre-tonemap Blend-If '{label}' GPU/CPU parity drift: max={diff:.6} at {worst}"
        );

        let without_bif = DevelopRecipe {
            creative_layers: vec![CreativeLayer::new("no_bif", "no_bif", kind)],
            ..DevelopRecipe::default()
        };
        let (_, _, px_no_bif) =
            render_rect_creative_parity(&device, &queue, &mut gpu, &img, &without_bif);
        let bif_delta = px_bif
            .iter()
            .zip(px_no_bif.iter())
            .map(|(a, b)| {
                (a[0] - b[0])
                    .abs()
                    .max((a[1] - b[1]).abs())
                    .max((a[2] - b[2]).abs())
            })
            .fold(0.0_f32, f32::max);
        assert!(
            bif_delta > 0.01,
            "Pre-tonemap Blend-If '{label}' had no visible effect (delta={bif_delta:.4})"
        );
    }
}

#[test]
fn gpu_cpu_parity_layer_reorder_mask_cache_3item_masks_and_vram_hygiene() {
    use rune_editor_core::creative::{CreativeLayer, CreativeLayerKind, GradientStop};
    use rune_editor_core::{LayerMaskItem, MaskCombineOp, MaskShape};

    let Some((device, queue)) = require_gpu_device() else {
        return;
    };
    let mut gpu = DevelopGpuResources::new(&device);
    let img = creative_rect_hdr_image(60, 40);
    gpu.ensure_image_uploaded(&device, &queue, 220, &img);

    // Build a small 16x16 raster mask (left half bright, right half dark)
    let mut raster_raw = vec![0u8; 16 * 16];
    for y in 0..16 {
        for x in 0..16 {
            raster_raw[y * 16 + x] = if x < 10 { 220 } else { 30 };
        }
    }
    let raster_shape = MaskShape::from_raster_u8(16, 16, &raster_raw);

    // 3-item mixed-op mask: [Radial(Add), LumaRange(Intersect), Linear(Add)] -> (R ∩ L) ∪ Lin
    // (Old GPU code evaluated (R ∪ Lin) ∩ L and diverged from CPU!)
    let mixed_3_masks = vec![
        LayerMaskItem::new(MaskShape::RadialGradient {
            center: [0.35, 0.45],
            radius: [0.30, 0.30],
            angle_deg: 0.0,
            feather: 0.45,
        }),
        LayerMaskItem {
            enabled: true,
            op: MaskCombineOp::Intersect,
            inverted: false,
            shape: MaskShape::LumaRange {
                low: 0.30,
                high: 0.90,
                low_falloff: 0.15,
                high_falloff: 0.10,
            },
            feather: 0.0,
            source: None,
        },
        LayerMaskItem {
            enabled: true,
            op: MaskCombineOp::Add,
            inverted: false,
            shape: MaskShape::LinearGradient {
                start: [0.55, 0.0],
                end: [0.95, 1.0],
                feather: 0.5,
            },
            feather: 0.0,
            source: None,
        },
    ];

    // 4-item mask with TWO LumaRanges + Subtract spatial + Intersect RasterMask
    let mixed_4_masks = vec![
        LayerMaskItem {
            enabled: true,
            op: MaskCombineOp::Add,
            inverted: false,
            shape: MaskShape::LumaRange {
                low: 0.05,
                high: 0.50,
                low_falloff: 0.05,
                high_falloff: 0.12,
            },
            feather: 0.0,
            source: None,
        },
        LayerMaskItem {
            enabled: true,
            op: MaskCombineOp::Subtract,
            inverted: false,
            shape: MaskShape::RadialGradient {
                center: [0.3, 0.5],
                radius: [0.22, 0.25],
                angle_deg: 0.0,
                feather: 0.35,
            },
            feather: 0.0,
            source: None,
        },
        LayerMaskItem {
            enabled: true,
            op: MaskCombineOp::Add,
            inverted: false,
            shape: MaskShape::LumaRange {
                low: 0.65,
                high: 1.0,
                low_falloff: 0.10,
                high_falloff: 0.0,
            },
            feather: 0.0,
            source: None,
        },
        LayerMaskItem {
            enabled: true,
            op: MaskCombineOp::Intersect,
            inverted: false,
            shape: raster_shape,
            feather: 0.0,
            source: None,
        },
    ];

    let mut pre_layer = CreativeLayer::new(
        "pre_hal",
        "Masked Halation",
        CreativeLayerKind::Halation {
            amount: 0.9,
            threshold: 0.75,
            radius: 0.65,
            scatter: 0.55,
            red_shift: 0.7,
            tint: [1.0, 0.25, 0.08],
        },
    );
    pre_layer.masks = mixed_3_masks;

    let mut post_layer = CreativeLayer::new(
        "post_gmap",
        "Masked Gradient Map",
        CreativeLayerKind::GradientMap {
            stops: vec![
                GradientStop::new(0.0, [0.08, 0.04, 0.22]),
                GradientStop::new(1.0, [0.98, 0.80, 0.42]),
            ],
            preserve_luma: 0.15,
        },
    );
    post_layer.masks = mixed_4_masks;

    // Order A: [Pre (tile 0), Post (tile 1)]
    let order_a = DevelopRecipe {
        creative_layers: vec![pre_layer.clone(), post_layer.clone()],
        ..DevelopRecipe::default()
    };
    let (diff_a, worst_a, _) =
        render_rect_creative_parity(&device, &queue, &mut gpu, &img, &order_a);
    assert!(
        diff_a < 2e-3,
        "Order A (3+4 mixed-op masks) GPU/CPU parity drift: max={diff_a:.6} at {worst_a}"
    );
    assert!(
        gpu.has_creative_offscreen_vram(),
        "expected creative offscreen VRAM allocated while layers are active"
    );

    // Order B: [Post (tile 0), Pre (tile 1)] on the SAME DevelopGpuResources (exercises Pass-2 & Pass-3 reorder cache keys!)
    let order_b = DevelopRecipe {
        creative_layers: vec![post_layer, pre_layer],
        ..DevelopRecipe::default()
    };
    let (diff_b, worst_b, _) =
        render_rect_creative_parity(&device, &queue, &mut gpu, &img, &order_b);
    assert!(
        diff_b < 2e-3,
        "Order B (after layer reorder across stages) GPU/CPU parity drift: max={diff_b:.6} at {worst_b}"
    );

    // Idle VRAM hygiene: disabling/clearing creative layers must free offscreen HDR, pyramid & mask atlas!
    let empty_recipe = DevelopRecipe::default();
    let _ = render_offscreen_rgba32f(
        &device,
        &queue,
        &mut gpu,
        &ViewportCamera::default(),
        &empty_recipe,
        img.width + 56,
        img.height + 56,
    );
    assert!(
        !gpu.has_creative_offscreen_vram(),
        "expected offscreen creative VRAM to be freed when creative stack is empty"
    );
    eprintln!(
        "reorder + 3/4-item mixed-op masks + VRAM hygiene parity: order_a={diff_a:.2e}, order_b={diff_b:.2e}"
    );
}

#[test]
fn viewport_adaptive_hdr_sizing_and_zoom_shrink() {
    let recipe = DevelopRecipe::default();
    let img_40mp = [7728, 5152];

    // Fit view inside 1920x1080 window (photo slot ~1280x820): ceil(1230 * 1.25) -> 1538 -> 1664x1109
    let cam_fit = ViewportCamera::default();
    let u_1080 = DevelopUniforms::build(
        [100.0, 60.0, 1280.0, 820.0],
        [1920, 1080],
        img_40mp,
        &cam_fit,
        &recipe,
        false,
    );
    let (w1, h1) = crate::creative_gpu::compute_hdr_size(img_40mp, &u_1080, 16384);
    assert!(
        w1 <= 2560 && h1 <= 2560 && w1 >= 1536,
        "1080p fit HDR should be viewport-adaptive <= 2560px, got {w1}x{h1}"
    );

    // Fit view on 5K / 16" MBP display: capped strictly at 2560px long edge
    let u_5k = DevelopUniforms::build(
        [0.0, 0.0, 3800.0, 2400.0],
        [5120, 2880],
        img_40mp,
        &cam_fit,
        &recipe,
        false,
    );
    let (w_fit, h_fit) = crate::creative_gpu::compute_hdr_size(img_40mp, &u_5k, 16384);
    assert_eq!(
        (w_fit, h_fit),
        (2560, 1707),
        "5K fit HDR must cap at 2560px long edge"
    );

    // Moderate zoom (effective_pixel_scale < 0.95): capped at 6144px
    let cam_mid_zoom = ViewportCamera {
        zoom: 1.5,
        ..ViewportCamera::default()
    };
    let u_mid_zoom = DevelopUniforms::build(
        [0.0, 0.0, 3800.0, 2400.0],
        [5120, 2880],
        img_40mp,
        &cam_mid_zoom,
        &recipe,
        false,
    );
    let (w_mid, h_mid) = crate::creative_gpu::compute_hdr_size(img_40mp, &u_mid_zoom, 16384);
    assert_eq!(
        (w_mid, h_mid),
        (6144, 4096),
        "moderate zoomed HDR must cap at 6144px"
    );

    // Crisp 1:1 / 200% zoom (effective_pixel_scale >= 0.95): full native photo dims within max_dim
    let cam_zoom = ViewportCamera {
        zoom: 3.0,
        ..ViewportCamera::default()
    };
    let u_zoom = DevelopUniforms::build(
        [0.0, 0.0, 3800.0, 2400.0],
        [5120, 2880],
        img_40mp,
        &cam_zoom,
        &recipe,
        false,
    );
    let (w_zoom, h_zoom) = crate::creative_gpu::compute_hdr_size(img_40mp, &u_zoom, 16384);
    assert_eq!(
        (w_zoom, h_zoom),
        (7728, 5152),
        "1:1/200% zoomed HDR must stay crisp at native photo dims within device max_dim"
    );
    // Respects device max_dim when smaller than photo_long
    let (w_capped, h_capped) = crate::creative_gpu::compute_hdr_size(img_40mp, &u_zoom, 4096);
    assert_eq!((w_capped, h_capped), (4096, 2731));

    let cam_loupe = ViewportCamera {
        loupe_enabled: true,
        loupe_zoom: 4.0,
        ..ViewportCamera::default()
    };
    let u_loupe = DevelopUniforms::build(
        [0.0, 0.0, 2400.0, 1600.0],
        [3456, 2234],
        img_40mp,
        &cam_loupe,
        &recipe,
        false,
    );
    let (w_loupe, h_loupe) = crate::creative_gpu::compute_hdr_size(img_40mp, &u_loupe, 16384);
    assert_eq!(
        (w_loupe, h_loupe),
        (7728, 5152),
        "4x loupe (effective_pixel_scale >= 0.95) must resolve crisp 1:1 HDR"
    );

    // Pinch-zoom hysteresis: growing allocates with 25% headroom so small pinch steps reuse
    // without reallocating, minor pinch-out within 25% reuses, and returning to fit shrinks immediately!
    let mut cur = Some(crate::creative_gpu::resolve_hdr_size_with_hysteresis(
        img_40mp, &u_1080, 16384, None,
    ));
    let mut reallocs = 0usize;
    for step in 0..8 {
        let z = 1.2 + step as f32 * 0.12;
        let cam_z = ViewportCamera {
            zoom: z,
            ..ViewportCamera::default()
        };
        let u_z = DevelopUniforms::build(
            [100.0, 60.0, 1280.0, 820.0],
            [1920, 1080],
            img_40mp,
            &cam_z,
            &recipe,
            false,
        );
        let next =
            crate::creative_gpu::resolve_hdr_size_with_hysteresis(img_40mp, &u_z, 16384, cur);
        if Some(next) != cur {
            reallocs += 1;
            cur = Some(next);
        }
    }
    assert!(
        reallocs <= 4,
        "expected pinch-zoom hysteresis to amortize 8 zoom steps into <= 4 reallocations, got {reallocs}"
    );
    // Minor zoom-out (~10% smaller) must reuse existing target (zero reallocation).
    let prev = cur.unwrap();
    let cam_back = ViewportCamera {
        zoom: 1.9,
        ..ViewportCamera::default()
    };
    let u_back = DevelopUniforms::build(
        [100.0, 60.0, 1280.0, 820.0],
        [1920, 1080],
        img_40mp,
        &cam_back,
        &recipe,
        false,
    );
    let after_wobble =
        crate::creative_gpu::resolve_hdr_size_with_hysteresis(img_40mp, &u_back, 16384, cur);
    assert_eq!(
        after_wobble, prev,
        "minor pinch-out within 25% slack must reuse existing target without reallocating"
    );
    // Returning to fit view (zoom <= 1.05 && !loupe_enabled) must shrink immediately from 7728px -> 2560px!
    let shrunk = crate::creative_gpu::resolve_hdr_size_with_hysteresis(
        img_40mp,
        &u_5k,
        16384,
        Some((7728, 5152)),
    );
    assert_eq!(
        shrunk,
        (2560, 1707),
        "returning to fit must immediately shrink oversized zoom HDR target back to <= 2560px"
    );

    // Small / parity test image stays exact 1:1
    let small = [1200, 800];
    let u_small = DevelopUniforms::build(
        [0.0, 0.0, 1256.0, 856.0],
        [1256, 856],
        small,
        &cam_fit,
        &recipe,
        false,
    );
    assert_eq!(
        crate::creative_gpu::compute_hdr_size(small, &u_small, 16384),
        (1200, 800)
    );
}

#[test]
fn proxy_with_native_dims_matches_fullres_detail_and_grain() {
    use crate::tests::render_offscreen_rgba32f_with_native_dims;
    use rune_editor_core::{GrainType, LensParams};

    // Unit-check uniform packing & defensive guards first.
    let base_u = DevelopUniforms::build(
        [0.0, 0.0, 1280.0, 800.0],
        [1280, 800],
        [3840, 2560],
        &ViewportCamera::default(),
        &DevelopRecipe::default(),
        false,
    );
    assert_eq!(base_u.recon_ext[1..4], [3840.0, 2560.0, 1.0]);
    let scaled_u = base_u.with_native_dims([6000, 4000]);
    assert_eq!(scaled_u.recon_ext[1], 6000.0);
    assert_eq!(scaled_u.recon_ext[2], 4000.0);
    assert!((scaled_u.recon_ext[3] - 0.64).abs() < 1e-5);
    assert_eq!(base_u.with_native_dims([0, 0]).recon_ext, base_u.recon_ext);

    let Some((device, queue)) = require_gpu_device() else {
        return;
    };

    // Smooth analytical scene sampled at native 128x128 and 2x working proxy 64x64.
    let make_smooth = |w: u32, h: u32| -> LinearImage {
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            let v = (y as f32 + 0.5) / h as f32;
            for x in 0..w {
                let u = (x as f32 + 0.5) / w as f32;
                let wave = (u * std::f32::consts::TAU * 2.0).sin() * 0.08
                    + (v * std::f32::consts::TAU * 1.5).cos() * 0.06;
                let ridge = (-((u - 0.52).powi(2) * 35.0)).exp() * 0.14;
                let r = (0.22 + wave + ridge).max(0.02);
                let g = (0.19 + wave * 0.7 + ridge * 0.85).max(0.02);
                let b = (0.16 - wave * 0.5 + ridge * 0.65).max(0.02);
                rgba.push(half::f16::from_f32(r));
                rgba.push(half::f16::from_f32(g));
                rgba.push(half::f16::from_f32(b));
                rgba.push(half::f16::ONE);
            }
        }
        LinearImage {
            width: w,
            height: h,
            rgba16f: rgba,
            histogram_proxy: vec![[0.2, 0.2, 0.2]],
            display_name: format!("smooth_{w}x{h}"),
            source_path: None,
            format_label: "TEST".to_owned(),
            exif: None,
            camera_calibration: None,
        }
    };

    let native = make_smooth(128, 128);
    let proxy = make_smooth(64, 64);
    let mut gpu_native = DevelopGpuResources::new(&device);
    let mut gpu_proxy = DevelopGpuResources::new(&device);
    gpu_native.ensure_image_uploaded(&device, &queue, 501, &native);
    gpu_proxy.ensure_image_uploaded(&device, &queue, 502, &proxy);

    let cam = ViewportCamera::default();
    let tw = 128 + 56;
    let th = 128 + 56;

    let max_interior_srgb_diff = |a: &[[f32; 4]], b: &[[f32; 4]]| -> f32 {
        let mut max_d = 0.0_f32;
        for y in 12..116u32 {
            for x in 12..116u32 {
                let idx = ((28 + y) * tw + (28 + x)) as usize;
                for c in 0..3 {
                    let ga = rune_editor_core::linear_to_srgb(a[idx][c]);
                    let gb = rune_editor_core::linear_to_srgb(b[idx][c]);
                    max_d = max_d.max((ga - gb).abs());
                }
            }
        }
        max_d
    };

    // 1. Spatial detail parity: Clarity + Structure + Sharpen + NR + Moire + Diffraction.
    let detail_recipe = DevelopRecipe {
        clarity: 0.70,
        structure: 0.50,
        sharpen: 0.65,
        sharpen_radius: 2.0,
        noise_reduction: 0.30,
        moire_amount: 0.40,
        lens: LensParams {
            diffraction: 0.45,
            ..LensParams::default()
        },
        ..DevelopRecipe::default()
    };
    let native_detail = render_offscreen_rgba32f(
        &device,
        &queue,
        &mut gpu_native,
        &cam,
        &detail_recipe,
        tw,
        th,
    );
    let proxy_scaled_detail = render_offscreen_rgba32f_with_native_dims(
        &device,
        &queue,
        &mut gpu_proxy,
        &cam,
        &detail_recipe,
        tw,
        th,
        [128, 128],
    );
    let proxy_unscaled_detail = render_offscreen_rgba32f(
        &device,
        &queue,
        &mut gpu_proxy,
        &cam,
        &detail_recipe,
        tw,
        th,
    );

    let diff_scaled_detail = max_interior_srgb_diff(&native_detail, &proxy_scaled_detail);
    let diff_unscaled_detail = max_interior_srgb_diff(&native_detail, &proxy_unscaled_detail);
    assert!(
        diff_scaled_detail < 2e-3,
        "proxy + with_native_dims spatial detail must match full-res native within 2e-3, got {diff_scaled_detail:.6} (unscaled={diff_unscaled_detail:.6})"
    );
    assert!(
        diff_unscaled_detail > diff_scaled_detail * 4.0,
        "expected unscaled proxy detail to drift noticeably vs scaled proxy: scaled={diff_scaled_detail:.6}, unscaled={diff_unscaled_detail:.6}"
    );

    // 2. Photographic Film Grain parity: identical grain cells on proxy and native full-res!
    for grain_type in [
        GrainType::Fine,
        GrainType::SilverRich,
        GrainType::Soft,
        GrainType::Cubic,
    ] {
        let grain_recipe = DevelopRecipe {
            grain: 0.75,
            grain_type,
            grain_size: 0.55,
            ..DevelopRecipe::default()
        };
        let native_grain = render_offscreen_rgba32f(
            &device,
            &queue,
            &mut gpu_native,
            &cam,
            &grain_recipe,
            tw,
            th,
        );
        let proxy_scaled_grain = render_offscreen_rgba32f_with_native_dims(
            &device,
            &queue,
            &mut gpu_proxy,
            &cam,
            &grain_recipe,
            tw,
            th,
            [128, 128],
        );
        let proxy_unscaled_grain =
            render_offscreen_rgba32f(&device, &queue, &mut gpu_proxy, &cam, &grain_recipe, tw, th);

        let diff_scaled_grain = max_interior_srgb_diff(&native_grain, &proxy_scaled_grain);
        let diff_unscaled_grain = max_interior_srgb_diff(&native_grain, &proxy_unscaled_grain);
        assert!(
            diff_scaled_grain < 2e-3,
            "proxy + with_native_dims grain ({grain_type:?}) must match full-res within 2e-3, got {diff_scaled_grain:.6} (unscaled={diff_unscaled_grain:.6})"
        );
        assert!(
            diff_unscaled_grain > 0.02,
            "expected unscaled proxy grain ({grain_type:?}) to mismatch native cells: got {diff_unscaled_grain:.6}"
        );
    }
    eprintln!(
        "proxy vs native parity: detail_scaled={diff_scaled_detail:.2e} vs detail_unscaled={diff_unscaled_detail:.2e}"
    );
}

#[test]
fn lazy_layer_mask_atlas_and_two_target_pingpong_parity() {
    use rune_editor_core::creative::{CreativeLayer, CreativeLayerKind};
    use rune_editor_core::{AdjustmentLayer, MaskShape};

    let Some((device, queue)) = require_gpu_device() else {
        return;
    };
    let mut gpu = DevelopGpuResources::new(&device);
    let img = creative_rect_hdr_image(60, 40);
    gpu.ensure_image_uploaded(&device, &queue, 221, &img);

    // 1. Lazy layer_mask_atlas: 0 B idle when no spatial adjustment masks exist
    assert!(!gpu.has_layer_mask_atlas_allocated());
    let luma_only_recipe = DevelopRecipe {
        layers: vec![AdjustmentLayer::new_with_mask(
            "luma_only",
            "Luma Only",
            MaskShape::LumaRange {
                low: 0.2,
                high: 0.8,
                low_falloff: 0.1,
                high_falloff: 0.1,
            },
        )],
        ..DevelopRecipe::default()
    };
    gpu.ensure_layer_masks_uploaded(&queue, &luma_only_recipe);
    assert!(
        !gpu.has_layer_mask_atlas_allocated(),
        "LumaRange-only layer should not allocate 4 MiB spatial mask atlas"
    );

    // Adding a spatial mask lazily allocates it; removing drops it cleanly
    let spatial_adj_recipe = DevelopRecipe {
        layers: vec![AdjustmentLayer::new_with_mask(
            "spatial_radial",
            "Radial",
            MaskShape::RadialGradient {
                center: [0.5, 0.5],
                radius: [0.3, 0.3],
                angle_deg: 0.0,
                feather: 0.4,
            },
        )],
        ..DevelopRecipe::default()
    };
    gpu.ensure_layer_masks_uploaded(&queue, &spatial_adj_recipe);
    assert!(gpu.has_layer_mask_atlas_allocated());
    gpu.ensure_layer_masks_uploaded(&queue, &DevelopRecipe::default());
    assert!(
        !gpu.has_layer_mask_atlas_allocated(),
        "clearing spatial adjustment masks should drop the 4 MiB atlas"
    );

    // 2. Two ChromaticDispersion layers (no pyramid!) exercise DevelopedHdr <-> OpticsA ping-pong
    //    without read/write texture hazards, followed by post-only tweak and pre-disable restore!
    let disp_a = CreativeLayer::new(
        "disp_a",
        "Disp A",
        CreativeLayerKind::ChromaticDispersion {
            amount: 0.45,
            radial_falloff: 0.5,
            angle_deg: 0.0,
            cyan_red_balance: 0.1,
        },
    );
    let disp_b = CreativeLayer::new(
        "disp_b",
        "Disp B",
        CreativeLayerKind::ChromaticDispersion {
            amount: 0.35,
            radial_falloff: 0.3,
            angle_deg: 35.0,
            cyan_red_balance: -0.2,
        },
    );
    let post_layer = CreativeLayer::new(
        "headroom",
        "Headroom",
        CreativeLayerKind::TonalHeadroom {
            shadow_lift: 0.25,
            shadow_range_lo: 0.0,
            shadow_range_hi: 0.35,
            highlight_pull: 0.2,
            highlight_range_lo: 0.65,
            highlight_range_hi: 1.0,
        },
    );
    let two_disp = DevelopRecipe {
        creative_layers: vec![disp_a, disp_b, post_layer.clone()],
        ..DevelopRecipe::default()
    };
    let (diff_two, worst_two, _) =
        render_rect_creative_parity(&device, &queue, &mut gpu, &img, &two_disp);
    assert!(
        diff_two < 2e-3,
        "2x ChromaticDispersion ping-pong parity drift: max={diff_two:.6} at {worst_two}"
    );

    // Disabling both pre-tonemap layers must re-run Pass 1 to restore clobbered developed_hdr!
    let post_only = DevelopRecipe {
        creative_layers: vec![post_layer],
        ..DevelopRecipe::default()
    };
    let (diff_restore, worst_restore, _) =
        render_rect_creative_parity(&device, &queue, &mut gpu, &img, &post_only);
    assert!(
        diff_restore < 2e-3,
        "post-only after clobbered developed_hdr parity drift: max={diff_restore:.6} at {worst_restore}"
    );

    assert!(gpu.release_idle_vram());
    assert!(!gpu.has_creative_offscreen_vram());
}
