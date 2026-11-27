//! GPU ↔ CPU parity for the viewer soft-proof stage (`apply_soft_proof` in `develop.wgsl` vs
//! `rune_editor_core::soft_proof::apply_soft_proof`).

use crate::tests::{block_on_simple, render_offscreen_rgba32f};
use crate::*;
use rune_editor_core::DevelopRecipe;
use rune_editor_core::soft_proof::{
    ProofProfile, SoftProofSettings, apply_soft_proof, decode_srgb_exact, encode_srgb_exact,
};

/// 40x40 hue sweep (x) × value ramp (y) with a neutral band so every proof branch is exercised:
/// in-gamut neutrals, saturated primaries (CMYK gamut loss) and dark saturated colours (ink limit).
fn proof_test_image() -> LinearImage {
    let mut rgba = Vec::with_capacity(40 * 40 * 4);
    for y in 0..40u32 {
        for x in 0..40u32 {
            let v = 0.02 + 0.9 * (y as f32 / 39.0);
            let rgb = if (18..22).contains(&x) {
                [v * 0.5; 3]
            } else {
                let h = x as f32 / 40.0 * 6.0;
                let f = h - h.floor();
                let (r, g, b) = match h as u32 {
                    0 => (1.0, f, 0.0),
                    1 => (1.0 - f, 1.0, 0.0),
                    2 => (0.0, 1.0, f),
                    3 => (0.0, 1.0 - f, 1.0),
                    4 => (f, 0.0, 1.0),
                    _ => (1.0, 0.0, 1.0 - f),
                };
                [r * v + 0.01, g * v + 0.01, b * v + 0.01]
            };
            for c in [rgb[0], rgb[1], rgb[2], 1.0] {
                rgba.push(half::f16::from_f32(c));
            }
        }
    }
    LinearImage {
        width: 40,
        height: 40,
        rgba16f: rgba,
        histogram_proxy: vec![[0.2, 0.2, 0.2]],
        display_name: "soft_proof_parity".to_owned(),
        source_path: None,
        format_label: "TEST".to_owned(),
        exif: None,
        camera_calibration: None,
    }
}

#[test]
fn soft_proof_gpu_matches_cpu_reference() {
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
    let img = proof_test_image();
    gpu.ensure_image_uploaded(&device, &queue, 91, &img);
    let recipe = DevelopRecipe {
        saturation: 0.35,
        ..DevelopRecipe::default()
    };
    let (cw, ch, cpu_srgb) = rune_editor_decode::export::render_developed_srgb_f32(
        &img,
        &recipe,
        &rune_editor_decode::ExportOptions::default(),
    )
    .expect("cpu render");
    assert_eq!((cw, ch), (40, 40));

    let mut report = Vec::new();
    for profile in ProofProfile::ALL {
        for gamut_warning in [false, true] {
            let settings = SoftProofSettings {
                profile,
                gamut_warning,
                ink_limit_pct: 240.0,
            };
            let cam = ViewportCamera {
                soft_proof: settings,
                ..ViewportCamera::default()
            };
            let gpu_px = render_offscreen_rgba32f(&device, &queue, &mut gpu, &cam, &recipe, 96, 96);
            let mut max_diff = 0.0_f32;
            let mut worst = String::new();
            let mut flag_mismatch = 0usize;
            let mut flagged = 0usize;
            let mut total = 0usize;
            for y in 2..38u32 {
                for x in 2..38u32 {
                    let gp = gpu_px[((28 + y) * 96 + (28 + x)) as usize];
                    let cp = cpu_srgb[(y * cw + x) as usize];
                    let (cpu_lin, oog) = apply_soft_proof(cp.map(decode_srgb_exact), &settings);
                    total += 1;
                    flagged += usize::from(oog);
                    let mut px_diff = 0.0_f32;
                    for c in 0..3 {
                        let d = (encode_srgb_exact(gp[c]) - encode_srgb_exact(cpu_lin[c])).abs();
                        px_diff = px_diff.max(d);
                    }
                    // A pixel sitting exactly on the warning threshold may flip on f32 rounding;
                    // count those separately (the overlay is binary by design).
                    if gamut_warning && px_diff > 0.1 {
                        flag_mismatch += 1;
                        continue;
                    }
                    if px_diff > max_diff {
                        max_diff = px_diff;
                        worst = format!("({x},{y}) gpu={gp:?} cpu={cpu_lin:?}");
                    }
                }
            }
            report.push(format!(
                "{}{}: {max_diff:.2e} (flagged {flagged}/{total}, flips {flag_mismatch})",
                profile.slug(),
                if gamut_warning { "+warn" } else { "" }
            ));
            assert!(
                max_diff < 2e-3,
                "soft proof parity drift {profile:?} warn={gamut_warning}: {max_diff} at {worst}"
            );
            assert!(
                flag_mismatch * 200 <= total,
                "too many gamut-warning flips {profile:?}: {flag_mismatch}/{total}"
            );
            if profile == ProofProfile::Cmyk {
                assert!(flagged > 0, "CMYK proof must flag saturated sweep pixels");
                assert!(flagged < total, "CMYK proof must keep neutrals in gamut");
            }
        }
    }
    eprintln!("soft-proof parity: {}", report.join(", "));
}
