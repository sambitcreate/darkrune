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
