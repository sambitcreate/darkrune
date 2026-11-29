//! GPU ↔ CPU parity for the 2026-11 Develop Tools wave (NR Details / Single Pixel, Moiré,
//! Sharpness Falloff, Diffraction, Hide Distorted Areas, Keystone Skew, Crop Outside Image).
//!
//! Reuses the crate-private offscreen render helpers from `crate::tests`.

use crate::tests::{block_on_simple, render_offscreen_rgba32f};
use crate::*;
use rune_editor_core::DevelopRecipe;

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
    let instance = wgpu::Instance::default();
    let Ok(adapter) = block_on_simple(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: None,
        force_fallback_adapter: false,
        ..Default::default()
    })) else {
        return;
    };
    let Ok((device, queue)) =
        block_on_simple(adapter.request_device(&wgpu::DeviceDescriptor::default()))
    else {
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

    let instance = wgpu::Instance::default();
    let Ok(adapter) = block_on_simple(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: None,
        force_fallback_adapter: false,
        ..Default::default()
    })) else {
        return;
    };
    let Ok((device, queue)) =
        block_on_simple(adapter.request_device(&wgpu::DeviceDescriptor::default()))
    else {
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

    let instance = wgpu::Instance::default();
    let Ok(adapter) = block_on_simple(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: None,
        force_fallback_adapter: false,
        ..Default::default()
    })) else {
        return;
    };
    let Ok((device, queue)) =
        block_on_simple(adapter.request_device(&wgpu::DeviceDescriptor::default()))
    else {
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
