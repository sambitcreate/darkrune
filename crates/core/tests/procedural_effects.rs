//! Look and scaling guarantees of the procedural creative effects: the same picture at every
//! output size, no visible lattice, no cut-off features, and sliders that act monotonically.

use darkrune_core::creative::{
    BorderStyle, CreativeLayer, CreativeLayerKind, HalftonePattern, LightLeakStyle,
};
use darkrune_core::textures::TextureBank;
use darkrune_core::{
    BorderSample, eval_procedural_border, eval_procedural_dust_scratches, eval_procedural_grain,
    eval_procedural_halftone, eval_procedural_light_leak, evaluate_creative_stack_cpu,
};

fn field(n: u32, f: impl Fn([f32; 2]) -> f32) -> Vec<f32> {
    (0..n * n)
        .map(|i| {
            f([
                ((i % n) as f32 + 0.5) / n as f32,
                ((i / n) as f32 + 0.5) / n as f32,
            ])
        })
        .collect()
}

/// `n × n` pixels from the top-left corner of a frame whose short edge is `short` pixels.
fn crop(n: u32, short: u32, f: impl Fn([f32; 2]) -> f32) -> Vec<f32> {
    let k = n as f32 / short as f32;
    field(n, |[u, v]| f([u * k, v * k]))
}

fn mean(v: &[f32]) -> f32 {
    (v.iter().map(|x| f64::from(*x)).sum::<f64>() / v.len() as f64) as f32
}

fn rms(v: &[f32]) -> f32 {
    let m = f64::from(mean(v));
    (v.iter().map(|x| (f64::from(*x) - m).powi(2)).sum::<f64>() / v.len() as f64).sqrt() as f32
}

fn box_downsample(v: &[f32], n: usize, k: usize) -> Vec<f32> {
    let m = n / k;
    (0..m * m)
        .map(|i| {
            let (x, y) = (i % m * k, i / m * k);
            (0..k * k)
                .map(|j| v[(y + j / k) * n + x + j % k])
                .sum::<f32>()
                / (k * k) as f32
        })
        .collect()
}

/// Normalised autocorrelation at lag `(dx, dy)`.
fn autocorrelation(v: &[f32], n: usize, dx: usize, dy: usize) -> f32 {
    let m = f64::from(mean(v));
    let (mut num, mut count) = (0.0, 0.0);
    for y in 0..n - dy {
        for x in 0..n - dx {
            let a = f64::from(v[y * n + x]) - m;
            num += a * (f64::from(v[(y + dy) * n + x + dx]) - m);
            count += 1.0;
        }
    }
    (num / count / f64::from(rms(v)).powi(2)) as f32
}

fn grain(short: u32, uv: [f32; 2], size: f32, chroma: f32) -> [f32; 3] {
    eval_procedural_grain(uv, short, short, size, 0.5, chroma, 77)
}

#[test]
fn analog_grain_strength_is_the_same_at_every_resolution() {
    for size in [0.0, 0.5, 1.0] {
        for (chroma, ch) in [(0.0, 0), (1.0, 2)] {
            let full = crop(1200, 4800, |uv| grain(4800, uv, size, chroma)[ch]);
            for k in [2, 4, 8] {
                let expected = rms(&box_downsample(&full, 1200, k));
                let short = 4800 / k as u32;
                let small = field(480, |uv| {
                    let s = 480.0 / short as f32;
                    grain(short, [uv[0] * s, uv[1] * s], size, chroma)[ch]
                });
                let ratio = rms(&small) / expected;
                assert!(
                    (0.85..1.15).contains(&ratio),
                    "size {size} chroma {chroma}: 1/{k} render has {ratio:.2}x the grain of the downsampled full render"
                );
            }
        }
    }
}

#[test]
fn analog_grain_shows_no_lattice() {
    // About nine pixels per coarse cell.
    let n = 700usize;
    let v = crop(n as u32, 4000, |uv| grain(4000, uv, 0.5, 0.0)[0]);
    let m = mean(&v);
    let energy: Vec<f32> = v.iter().map(|x| (x - m).powi(2)).collect();
    for lag in 24..90 {
        for (dx, dy) in [(lag, 0), (0, lag), (lag, lag)] {
            let a = autocorrelation(&energy, n, dx, dy);
            assert!(
                a.abs() < 0.035,
                "contrast repeats at lag ({dx}, {dy}): {a:.3}"
            );
        }
    }
    // The same clump length along the axes and the diagonals.
    let axis = 0.5 * (autocorrelation(&v, n, 5, 0) + autocorrelation(&v, n, 0, 5));
    let r = 5.0 / std::f32::consts::SQRT_2;
    let (lo, hi) = (r.floor() as usize, r.ceil() as usize);
    let t = r - r.floor();
    let diagonal = autocorrelation(&v, n, lo, lo) * (1.0 - t) + autocorrelation(&v, n, hi, hi) * t;
    assert!(
        (axis - diagonal).abs() < 0.05,
        "clumps are not round: axis {axis:.3} vs diagonal {diagonal:.3}"
    );
}

#[test]
fn analog_grain_size_is_monotone() {
    let mut last = 0.0;
    for i in 0..=10 {
        let size = i as f32 / 10.0;
        let v = crop(500, 4000, |uv| grain(4000, uv, size, 0.0)[0]);
        let clump = autocorrelation(&v, 500, 3, 0) + autocorrelation(&v, 500, 0, 3);
        assert!(clump > last, "size {size} is not larger: {clump} vs {last}");
        last = clump;
    }
}

const PATTERNS: [HalftonePattern; 3] = HalftonePattern::ALL;

#[test]
fn halftone_leaves_no_residue_in_black_or_white() {
    for pattern in PATTERNS {
        for contrast in [0.0, 0.5, 1.0] {
            for dot_gain in [-0.5, 0.0, 0.5] {
                for frequency in [30.0, 120.0, 400.0] {
                    for luma in [0.0, 1.0] {
                        for v in field(150, |uv| {
                            eval_procedural_halftone(
                                uv, 900, 900, pattern, frequency, 45.0, contrast, dot_gain, luma,
                            )
                        }) {
                            assert!(
                                (v - luma).abs() < 1e-3,
                                "{pattern:?} contrast {contrast} gain {dot_gain} f {frequency}: {v} at luma {luma}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn halftone_coverage_tracks_tone_at_every_resolution() {
    for pattern in PATTERNS {
        for contrast in [0.0, 0.5, 1.0] {
            for short in [500, 1000, 4000] {
                let mut last: Option<Vec<f32>> = None;
                for i in 0..=20 {
                    let luma = i as f32 / 20.0;
                    let v = crop(200, short, |uv| {
                        eval_procedural_halftone(
                            uv, short, short, pattern, 120.0, 30.0, contrast, 0.0, luma,
                        )
                    });
                    let paper = mean(&v);
                    assert!(
                        (paper - luma).abs() < 0.1,
                        "{pattern:?} contrast {contrast} at {short}px: luma {luma} prints {paper:.3}"
                    );
                    if let Some(prev) = &last {
                        assert!(
                            v.iter().zip(prev).all(|(a, b)| *a >= b - 1e-4),
                            "{pattern:?}: ink grows when luma rises to {luma}"
                        );
                    }
                    last = Some(v);
                }
            }
        }
    }
}

#[test]
fn halftone_is_antialiased() {
    for pattern in PATTERNS {
        for luma in [0.15, 0.5, 0.85] {
            // Eight pixels per cell, as in a web export.
            let at = |uv, short| {
                eval_procedural_halftone(uv, short, short, pattern, 125.0, 20.0, 1.0, 0.0, luma)
            };
            let small = crop(150, 1000, |uv| at(uv, 1000));
            let fine = crop(1200, 8000, |uv| at(uv, 8000));
            let truth = box_downsample(&fine, 1200, 8);
            let err = rms(&small
                .iter()
                .zip(&truth)
                .map(|(a, b)| a - b)
                .collect::<Vec<_>>());
            assert!(
                err < 0.08,
                "{pattern:?} luma {luma}: error {err:.3} vs supersampled"
            );
        }
        // A screen finer than the pixels becomes the tone it stands for instead of moire.
        let v = field(200, |uv| {
            eval_procedural_halftone(uv, 500, 500, pattern, 300.0, 20.0, 1.0, 0.0, 0.4)
        });
        assert!(rms(&v) < 0.02, "{pattern:?}: moire {:.3}", rms(&v));
        assert!((mean(&v) - 0.4).abs() < 0.03);
    }
}

fn dust(short: u32, uv: [f32; 2], density: [f32; 3], size: f32) -> f32 {
    let [d, h, s] = density;
    eval_procedural_dust_scratches(uv, short, short, d, h, s, size, 4242)
}

const DUST: [f32; 3] = [1.0, 0.0, 0.0];
const HAIR: [f32; 3] = [0.0, 1.0, 0.0];
const SCRATCH: [f32; 3] = [0.0, 0.0, 1.0];

#[test]
fn dust_hairs_and_scratches_are_not_cut_at_cell_borders() {
    for (name, density) in [("dust", DUST), ("hair", HAIR), ("scratch", SCRATCH)] {
        for size in [0.5, 1.0, 2.0] {
            for grid in [6u32, 8, 24, 48] {
                for line in 1..grid {
                    let edge = line as f32 / grid as f32;
                    for i in 0..3000 {
                        let t = (i as f32 + 0.5) / 3000.0;
                        for uvs in [
                            [[edge - 4e-6, t], [edge + 4e-6, t]],
                            [[t, edge - 4e-6], [t, edge + 4e-6]],
                        ] {
                            let [a, b] = uvs.map(|uv| dust(4000, uv, density, size));
                            assert!(
                                (a - b).abs() < 0.06,
                                "{name} size {size} is cut at {uvs:?}: {a} vs {b}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn dust_size_is_monotone_and_density_is_sensible() {
    for (name, density) in [("dust", DUST), ("hair", HAIR), ("scratch", SCRATCH)] {
        let mut last = 0.0;
        for i in 0..=10 {
            let size = 0.1 + 1.9 * i as f32 / 10.0;
            let covered = mean(&field(1600, |uv| dust(1600, uv, density, size)));
            assert!(
                covered > last,
                "{name}: size {size} covers {covered} after {last}"
            );
            assert!(covered < 0.05, "{name}: size {size} covers {covered}");
            last = covered;
        }
    }
}

#[test]
fn dust_covers_the_same_area_at_every_resolution() {
    for (name, density) in [("dust", DUST), ("hair", HAIR), ("scratch", SCRATCH)] {
        let full = mean(&field(3000, |uv| dust(3000, uv, density, 0.5)));
        for short in [300, 700, 1500] {
            let small = mean(&field(short, |uv| dust(short, uv, density, 0.5)));
            assert!(
                (small / full - 1.0).abs() < 0.2,
                "{name} at {short}px covers {:.2}x the full-size area",
                small / full
            );
        }
    }
}

fn border(uv: [f32; 2], w: u32, h: u32, style: BorderStyle, width: f32) -> BorderSample {
    eval_procedural_border(uv, w, h, style, width, 0.0, 0.0, 0.0, 0.0, 5)
}

#[test]
fn border_edge_is_sharp_and_width_is_monotone() {
    for style in BorderStyle::ALL {
        // The edge takes about one pixel at every output size.
        for w in [600u32, 1500, 6000] {
            let h = w * 2 / 3;
            let soft = (0..w / 2)
                .map(|x| border([(x as f32 + 0.5) / w as f32, 0.5], w, h, style, 0.05).coverage)
                .filter(|c| *c > 0.01 && *c < 0.99)
                .count();
            assert!(soft <= 3, "{style:?} edge is {soft}px wide at {w}px");
        }
        let mut last = 0.0;
        for i in 1..=20 {
            let covered = mean(&field(300, |uv| {
                border(uv, 900, 600, style, 0.0125 * i as f32).coverage
            }));
            assert!(covered > last, "{style:?} does not widen: {covered}");
            last = covered;
        }
    }
}

#[test]
fn film_rebate_perforations_are_whole_and_symmetric() {
    for (w, h) in [(1500u32, 1000u32), (1000, 1500), (1600, 900)] {
        let at = |x: u32, y: u32| {
            let uv = [(x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32];
            border(uv, w, h, BorderStyle::FilmRebate, 0.06)
        };
        let mut open = 0.0;
        for y in 0..h {
            for x in 0..w {
                let s = at(x, y);
                assert!((s.hole - at(w - 1 - x, y).hole).abs() < 0.02);
                assert!((s.hole - at(x, h - 1 - y).hole).abs() < 0.02);
                open += s.hole;
                if x == 0 || y == 0 || s.coverage < 1.0 {
                    assert_eq!(s.hole, 0.0, "perforation is cut at ({x}, {y})");
                }
            }
        }
        assert!(open > 0.01 * (w * h) as f32);
    }
}

#[test]
fn light_leaks_keep_their_angle_and_width_on_every_aspect_ratio() {
    // A 45 degree streak through the centre is symmetric about that diagonal, in pixels.
    let leak = |x: f32, y: f32, w: u32, h: u32, spread| {
        eval_procedural_light_leak(
            [x / w as f32, y / h as f32],
            w,
            h,
            LightLeakStyle::BurnStrip,
            [0.5, 0.5],
            45.0,
            spread,
            [1.0; 3],
            [1.0; 3],
            3,
        )[0]
    };
    let (w, h) = (1600u32, 900u32);
    let (cx, cy) = (800.0, 450.0);
    for d in [50.0, 100.0, 150.0] {
        let along = leak(cx + d, cy + d, w, h, 0.4);
        let across = leak(cx + d, cy - d, w, h, 0.4);
        assert!(along > across + 0.05, "{along} vs {across} at {d}");
        // On the streak only the uneven density changes it.
        assert!((along - 0.75).abs() < 0.3);
    }
    let mut last = 0.0;
    for i in 1..=15 {
        let lit = mean(&field(200, |[u, v]| {
            leak(u * 1600.0, v * 900.0, w, h, 0.1 * i as f32)
        }));
        assert!(lit > last, "spread {i} does not widen the leak");
        last = lit;
    }
}

#[test]
fn light_leak_gradients_are_dithered() {
    let layer = CreativeLayer::new(
        "leak",
        "Leak",
        CreativeLayerKind::LightLeak {
            style: LightLeakStyle::CornerGlow,
            amount: 0.1,
            position: [0.0, 0.0],
            angle_deg: 0.0,
            spread: 1.0,
            color_a: [1.0, 0.5, 0.2],
            color_b: [1.0, 0.5, 0.2],
        },
    );
    let (w, h) = (600u32, 400u32);
    let mut black = vec![[0.0f32; 3]; (w * h) as usize];
    let bank = TextureBank::new();
    let out = evaluate_creative_stack_cpu(&mut black, w, h, &[layer], 1, &bank, None, |c| c);
    // Without dithering an 8-bit row is a handful of flat bands.
    let row: Vec<u8> = out[(200 * w) as usize..(201 * w) as usize]
        .iter()
        .map(|p| (p[0] * 255.0).round() as u8)
        .collect();
    let steps = row.windows(2).filter(|p| p[0] != p[1]).count();
    assert!(steps > 100, "only {steps} level changes: visible bands");
}
