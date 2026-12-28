//! Behavioural contract of the pre-tonemap optics (halation, bloom, lens blur, dispersion):
//! same look at every resolution and crop, monotone radius, smooth and centred glow, no lift of
//! large bright surfaces, and no NaN / black output on degenerate input.

use darkrune_core::creative::{CreativeLayer, CreativeLayerKind};
use std::f32::consts::FRAC_1_SQRT_2;

use darkrune_core::{evaluate_creative_pre_tonemap_cpu, linear_to_srgb};

type Buf = Vec<[f32; 3]>;

fn halation(threshold: f32, radius: f32) -> CreativeLayer {
    CreativeLayer::new(
        "hal",
        "Halation",
        CreativeLayerKind::Halation {
            amount: 1.0,
            threshold,
            radius,
            scatter: 0.5,
            red_shift: 0.5,
            tint: [1.0, 0.28, 0.10],
        },
    )
}

fn bloom(threshold: f32, radius: f32) -> CreativeLayer {
    CreativeLayer::new(
        "bloom",
        "Bloom",
        CreativeLayerKind::Bloom {
            amount: 1.0,
            threshold,
            radius,
            warmth: 0.0,
            contrast_preserve: 0.0,
        },
    )
}

fn lens_blur(amount: f32, focus_radius: f32, feather: f32) -> CreativeLayer {
    CreativeLayer::new(
        "blur",
        "Lens Blur",
        CreativeLayerKind::LensBlur {
            amount,
            focus_center: [0.5, 0.5],
            focus_radius,
            feather,
            tilt_deg: 0.0,
            linear_band: false,
        },
    )
}

fn dispersion(amount: f32, angle_deg: f32) -> CreativeLayer {
    CreativeLayer::new(
        "ca",
        "Dispersion",
        CreativeLayerKind::ChromaticDispersion {
            amount,
            radial_falloff: 0.5,
            angle_deg,
            cyan_red_balance: 0.0,
        },
    )
}

/// Samples an analytic scene `f(x, y)` (short-edge units, centred) with 3x3 supersampling.
fn scene(w: u32, h: u32, f: impl Fn(f32, f32) -> [f32; 3]) -> Buf {
    let s = w.min(h) as f32;
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0.0_f32; 3];
            for sy in 0..3 {
                for sx in 0..3 {
                    let px = x as f32 + (sx as f32 + 0.5) / 3.0 - w as f32 * 0.5;
                    let py = y as f32 + (sy as f32 + 0.5) / 3.0 - h as f32 * 0.5;
                    let c = f(px / s, py / s);
                    for ch in 0..3 {
                        acc[ch] += c[ch] / 9.0;
                    }
                }
            }
            out.push(acc);
        }
    }
    out
}

fn disc(r: f32, peak: f32) -> impl Fn(f32, f32) -> [f32; 3] {
    move |x, y| {
        if x.hypot(y) < r { [peak; 3] } else { [0.02; 3] }
    }
}

fn run(mut buf: Buf, w: u32, h: u32, layer: &CreativeLayer) -> Buf {
    evaluate_creative_pre_tonemap_cpu(&mut buf, w, h, std::slice::from_ref(layer), 1);
    buf
}

/// Red added by `layer` over the source.
fn added(w: u32, h: u32, src: &Buf, layer: &CreativeLayer) -> Vec<f32> {
    let _ = h;
    run(src.clone(), w, h, layer)
        .iter()
        .zip(src)
        .map(|(a, b)| a[0] - b[0])
        .collect()
}

fn rms_radius(add: &[f32], w: u32, h: u32) -> f32 {
    let (mut m, mut e) = (0.0_f64, 0.0_f64);
    for y in 0..h {
        for x in 0..w {
            let v = f64::from(add[(y * w + x) as usize].max(0.0));
            let dx = f64::from(x) + 0.5 - f64::from(w) * 0.5;
            let dy = f64::from(y) + 0.5 - f64::from(h) * 0.5;
            m += v * (dx * dx + dy * dy);
            e += v;
        }
    }
    (m / e.max(1e-12)).sqrt() as f32 / w.max(h) as f32
}

#[test]
fn glow_is_centred_on_its_source() {
    // An off-centre glow (a red shadow to one side) is the most visible pyramid defect.
    for (w, h) in [(1024_u32, 768_u32), (1500, 1000), (777, 511)] {
        let src = scene(w, h, disc(0.03, 4.0));
        for layer in [halation(1.0, 2.0), bloom(1.0, 2.0)] {
            let add = added(w, h, &src, &layer);
            let (mut sx, mut sy, mut e) = (0.0_f64, 0.0_f64, 0.0_f64);
            for y in 0..h {
                for x in 0..w {
                    let v = f64::from(add[(y * w + x) as usize].max(0.0));
                    sx += v * (f64::from(x) + 0.5 - f64::from(w) * 0.5);
                    sy += v * (f64::from(y) + 0.5 - f64::from(h) * 0.5);
                    e += v;
                }
            }
            let off = (sx / e).hypot(sy / e) / f64::from(w.max(h));
            assert!(
                off < 5e-4,
                "{w}x{h} {}: glow centroid off by {off:.5} of the long edge",
                layer.id
            );
        }
    }
}

#[test]
fn radius_slider_is_monotone_over_its_full_range() {
    let (w, h) = (1024_u32, 768_u32);
    let src = scene(w, h, disc(0.008, 6.0));
    let light = 0.008 * h as f32 / w as f32;
    for make in [halation as fn(f32, f32) -> CreativeLayer, bloom] {
        // Reach beyond the edge of the light itself.
        let radii: Vec<f32> = [0.05, 0.1, 0.25, 0.5, 1.0, 1.5, 2.0]
            .iter()
            .map(|&r| rms_radius(&added(w, h, &src, &make(1.0, r)), w, h) - light)
            .collect();
        eprintln!("glow reach (fraction of long edge): {radii:.4?}");
        for p in radii.windows(2) {
            assert!(
                p[1] > p[0] * 1.15,
                "radius must grow visibly at every step: {radii:.4?}"
            );
        }
        assert!(
            radii[6] / radii[0] > 10.0,
            "slider range too narrow: {radii:.4?}"
        );
    }
}

#[test]
fn glow_is_round_and_falls_off_smoothly() {
    let (w, h) = (2400_u32, 2400_u32);
    let src = scene(w, h, disc(0.02, 5.0));
    for radius in [0.5_f32, 1.0, 2.0] {
        let add = added(w, h, &src, &halation(1.0, radius));
        let at = |dx: f32, dy: f32| {
            let x = (w as f32 * 0.5 + dx) as usize;
            let y = (h as f32 * 0.5 + dy) as usize;
            add[y * w as usize + x]
        };
        // Same distance, axis vs diagonal.
        let peak = at(52.0, 0.0);
        for d in [70.0_f32, 100.0, 150.0, 220.0] {
            let (a, b) = (at(d, 0.0), at(d * FRAC_1_SQRT_2, d * FRAC_1_SQRT_2));
            assert!(
                (a - b).abs() < peak * 0.02 + a.max(b) * 0.04,
                "r={radius} d={d}: axis {a:.4} diagonal {b:.4}"
            );
        }
        // Falls monotonically, and its slope never jumps (a jump is a visible box edge).
        let prof: Vec<f32> = (54..500).map(|d| at(d as f32, 0.0)).collect();
        let slope: Vec<f32> = prof.windows(2).map(|p| p[1] - p[0]).collect();
        let max_slope = slope.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
        assert!(
            slope.iter().all(|&s| s <= peak * 1e-4),
            "r={radius}: glow must fall off monotonically"
        );
        let kink = slope
            .windows(2)
            .map(|s| (s[1] - s[0]).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            kink < max_slope * 0.2,
            "r={radius}: slope jumps {kink:.6} of max slope {max_slope:.6}"
        );
    }
}

#[test]
fn large_bright_surfaces_and_dark_scenes_are_not_lifted() {
    let (w, h) = (900_u32, 600_u32);
    for level in [0.02_f32, 0.18, 0.7, 1.0, 3.0] {
        let src = vec![[level; 3]; (w * h) as usize];
        for layer in [
            halation(1.0, 1.0),
            bloom(1.0, 1.0),
            halation(0.1, 2.0),
            bloom(0.05, 2.0),
        ] {
            let out = run(src.clone(), w, h, &layer);
            let worst = out
                .iter()
                .flatten()
                .fold(0.0_f32, |m, v| m.max((v - level).abs()));
            assert!(
                worst < level * 0.01,
                "{} lifts a uniform {level} surface by {worst}",
                layer.id
            );
        }
    }
}

#[test]
fn default_threshold_glows_on_clipped_jpeg_white_but_not_on_midtones() {
    // JPEG / HEIC highlights end at 1.0 linear: the default threshold must still see them.
    let (w, h) = (1200_u32, 800_u32);
    let white = scene(w, h, disc(0.08, 1.0));
    let grey = scene(w, h, disc(0.08, 0.35));
    let probe = (400 * w + 600 + 72) as usize; // just outside the disc
    for layer in [halation(1.0, 0.5), bloom(1.0, 0.5)] {
        let lift = |src: &Buf| {
            let out = run(src.clone(), w, h, &layer);
            linear_to_srgb(out[probe][0].min(1.0)) - linear_to_srgb(src[probe][0])
        };
        assert!(
            lift(&white) > 0.12,
            "{}: invisible on white ({:.4})",
            layer.id,
            lift(&white)
        );
        assert!(
            lift(&grey) < 0.004,
            "{}: midtones must not glow ({:.4})",
            layer.id,
            lift(&grey)
        );
    }
    let out = run(white.clone(), w, h, &halation(1.0, 0.5));
    let d: Vec<f32> = (0..3).map(|c| out[probe][c] - white[probe][c]).collect();
    assert!(
        d[0] > d[1] * 3.0 && d[1] > d[2],
        "halation must be red-orange, got {d:?}"
    );
}

#[test]
fn optics_match_across_resolutions() {
    let lights = |x: f32, y: f32| -> [f32; 3] {
        let d = |cx: f32, cy: f32| (x - cx).hypot(y - cy);
        if d(-0.2, -0.1) < 0.05 || d(0.15, 0.22) < 0.012 || d(0.3, -0.3) < 0.004 {
            [1.0, 0.95, 0.85]
        } else if y > 0.35 {
            [0.6, 0.5, 0.4]
        } else {
            [0.03, 0.035, 0.05]
        }
    };
    let blocks = |buf: &Buf, w: u32, h: u32| -> Vec<f32> {
        // 60x48 grid of block means in display space.
        let mut out = Vec::new();
        for by in 0..48 {
            for bx in 0..60 {
                let (x0, x1) = (bx * w / 60, (bx + 1) * w / 60);
                let (y0, y1) = (by * h / 48, (by + 1) * h / 48);
                let mut s = 0.0_f64;
                for y in y0..y1 {
                    for x in x0..x1 {
                        s += f64::from(linear_to_srgb(buf[(y * w + x) as usize][0].min(1.0)));
                    }
                }
                out.push((s / f64::from((x1 - x0) * (y1 - y0))) as f32);
            }
        }
        out
    };
    let layers = [
        halation(0.8, 0.3),
        halation(0.8, 2.0),
        bloom(0.8, 0.5),
        lens_blur(1.0, 0.1, 0.3),
        dispersion(1.0, 0.0),
    ];
    let sizes = [(720_u32, 576_u32), (1280, 1024), (2560, 2048), (3600, 2880)];
    for layer in &layers {
        // Effect = output - input, so scene sampling differences cancel out.
        let eff: Vec<Vec<f32>> = sizes
            .iter()
            .map(|&(w, h)| {
                let src = scene(w, h, lights);
                let base = blocks(&src, w, h);
                let out = blocks(&run(src, w, h, layer), w, h);
                out.iter().zip(&base).map(|(a, b)| a - b).collect()
            })
            .collect();
        let peak = eff[3].iter().fold(0.0_f32, |m, v| m.max(v.abs()));
        for (e, (w, _)) in eff.iter().zip(sizes) {
            let worst = e
                .iter()
                .zip(&eff[3])
                .map(|(a, b)| (a - b).abs())
                .fold(0.0_f32, f32::max);
            eprintln!(
                "{} {w}px: worst block diff {worst:.4} (effect peak {peak:.3})",
                layer.id
            );
            // Pixels straddling a hard light edge mix light and dark before the glow is judged,
            // which a 720 px render cannot undo: allow a little over one 8-bit-visible step.
            assert!(
                worst < 0.014 + peak * 0.05,
                "{} at {w}px differs from native by {worst:.4}",
                layer.id
            );
        }
    }
}

#[test]
fn lens_blur_is_progressive_and_never_overshoots() {
    let (w, h) = (1500_u32, 1000_u32);
    // Vertical bars: contrast must fall monotonically away from the focus centre.
    let src = scene(w, h, |x, _| {
        if (x * 40.0).rem_euclid(1.0) < 0.5 {
            [0.9; 3]
        } else {
            [0.1; 3]
        }
    });
    let out = run(src, w, h, &lens_blur(1.0, 0.1, 1.0));
    let contrast: Vec<f32> = (0..14)
        .map(|i| {
            let x0 = 750 + i * 50;
            let row = &out[(500 * w + x0) as usize..(500 * w + x0 + 50) as usize];
            let hi = row.iter().fold(0.0_f32, |m, p| m.max(p[0]));
            let lo = row.iter().fold(9.0_f32, |m, p| m.min(p[0]));
            hi - lo
        })
        .collect();
    assert!(
        contrast[0] > 0.79,
        "focus centre must stay sharp: {contrast:.3?}"
    );
    assert!(
        contrast.windows(2).all(|c| c[1] <= c[0] + 0.01),
        "contrast must fall smoothly: {contrast:.3?}"
    );
    assert!(
        contrast[13] < 0.12,
        "far field must be fully blurred: {contrast:.3?}"
    );
    assert!(
        out.iter().all(|p| (0.0999..=0.9001).contains(&p[0])),
        "blur overshoots"
    );

    // A sharp edge must not keep a crisp ghost inside the blurred zone.
    let edge = scene(w, h, |x, _| if x > 0.5 { [1.0; 3] } else { [0.0; 3] });
    let out = run(edge, w, h, &lens_blur(0.6, 0.02, 0.1));
    let row = &out[(500 * w) as usize..(501 * w) as usize];
    let jump = row
        .windows(2)
        .map(|p| (p[1][0] - p[0][0]).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        jump < 0.12,
        "a sharp ghost edge of {jump:.3} survives inside the blur"
    );
}

#[test]
fn dispersion_grows_to_the_corners_and_is_symmetric() {
    let (w, h) = (1200_u32, 800_u32);
    // Horizontal ramp: the red shift in pixels is (r_out - r_in) / slope.
    let src: Buf = (0..w * h).map(|i| [(i % w) as f32 / w as f32; 3]).collect();
    let out = run(src.clone(), w, h, &dispersion(1.0, 0.0));
    let shift = |x: u32, y: u32, c: usize| {
        let i = (y * w + x) as usize;
        (out[i][c] - src[i][c]) * w as f32
    };
    let right: Vec<f32> = [650, 800, 950, 1100]
        .iter()
        .map(|&x| shift(x, 400, 0))
        .collect();
    assert!(
        right.windows(2).all(|s| s[1] > s[0]),
        "red shift must grow outwards: {right:.2?}"
    );
    for x in [650_u32, 800, 950, 1100] {
        for y in [100_u32, 400] {
            let mirrored = (shift(x, y, 0) + shift(w - 1 - x, h - 1 - y, 0)).abs();
            let opposed = (shift(x, y, 0) + shift(x, y, 2)).abs();
            assert!(
                mirrored < 0.02 && opposed < 0.02,
                "asymmetric at {x},{y}: {mirrored} {opposed}"
            );
        }
    }
    // Fixed-angle mode: 90 degrees shifts as many pixels vertically as 0+ does horizontally.
    let vertical: Buf = (0..w * h).map(|i| [(i / w) as f32 / h as f32; 3]).collect();
    let hor = run(src.clone(), w, h, &dispersion(1.0, 0.001));
    let ver = run(vertical.clone(), w, h, &dispersion(1.0, 90.0));
    let i = (400 * w + 600) as usize;
    let (dx, dy) = (
        (hor[i][0] - src[i][0]) * w as f32,
        (ver[i][0] - vertical[i][0]) * h as f32,
    );
    assert!(
        (dx - dy).abs() < 0.03 && dx > 0.5,
        "angle mode anisotropic: {dx:.2}px vs {dy:.2}px"
    );
}

#[test]
fn degenerate_sizes_and_poisoned_input_stay_finite() {
    let layers = [
        halation(0.1, 2.0),
        halation(4.0, 0.05),
        bloom(0.05, 2.0),
        lens_blur(1.0, 0.02, 0.02),
        dispersion(1.0, 45.0),
    ];
    for (w, h) in [
        (1_u32, 1_u32),
        (2, 1),
        (1, 7),
        (17, 9),
        (300, 3000),
        (5000, 3),
        (1025, 2),
    ] {
        let mut src: Buf = (0..w * h)
            .map(|i| [(i % 7) as f32 * 0.3, 0.4, 0.2])
            .collect();
        let n = src.len();
        src[n / 2] = [f32::NAN, f32::INFINITY, -4.0];
        src[n / 3][1] = f32::NEG_INFINITY;
        for layer in &layers {
            let out = run(src.clone(), w, h, layer);
            assert!(
                out.iter().flatten().all(|v| v.is_finite() && *v >= 0.0),
                "{w}x{h} {}: non-finite or negative output",
                layer.id
            );
        }
    }
}

#[test]
fn a_single_hot_pixel_does_not_flood_the_frame() {
    let (w, h) = (640_u32, 480_u32);
    let mut src = vec![[0.05_f32; 3]; (w * h) as usize];
    src[(240 * w + 320) as usize] = [65504.0; 3];
    for layer in [halation(1.0, 1.0), bloom(1.0, 1.0)] {
        let out = run(src.clone(), w, h, &layer);
        let far = out[(240 * w + 420) as usize][0];
        assert!(
            far < 0.06,
            "{}: hot pixel lifts the frame to {far}",
            layer.id
        );
    }
}

/// Folds and grain in a near-white fabric must not turn into coloured contours or speckle.
#[test]
fn near_white_texture_keeps_its_tonal_order() {
    let (w, h) = (640_u32, 400_u32);
    let src = scene(w, h, |u, v| {
        let grain = ((u * 9173.0 + v * 5471.0).sin() * 437.0).fract() * 0.03;
        let fold = (-((u - 0.5) / 0.06).powi(2)).exp();
        [0.92 - 0.40 * fold + grain; 3]
    });
    for layer in [halation(0.6, 2.0), bloom(0.6, 2.0)] {
        let mut out = src.clone();
        evaluate_creative_pre_tonemap_cpu(&mut out, w, h, std::slice::from_ref(&layer), 1);
        let row = |buf: &[[f32; 3]], x: usize| {
            let n = h as usize;
            (0..n).map(|y| buf[y * w as usize + x][0]).sum::<f32>() / n as f32
        };
        // From the bottom of the fold outwards the red channel must keep rising.
        for x in (320..430).step_by(10) {
            let (a, b) = (row(&out, x), row(&out, x + 10));
            assert!(b > a - 0.01, "tonal order broken at {x}: {a:.3} -> {b:.3}");
        }
        let roughness = |buf: &[[f32; 3]]| {
            let i = |y: usize| y * w as usize + 370;
            (0..h as usize - 1)
                .map(|y| (buf[i(y)][0] - buf[i(y + 1)][0]).abs())
                .sum::<f32>()
        };
        let gain = roughness(&out) / roughness(&src);
        assert!(gain < 1.5, "grain amplified {gain:.2}x");
    }
}
