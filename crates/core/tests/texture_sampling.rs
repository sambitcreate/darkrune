//! Black-box contract for texture pattern size, minification, tiling and tone neutrality.

use darkrune_core::creative::{CreativeLayer, CreativeLayerKind, TextureStackMode};
use darkrune_core::{
    BUILTIN_TEXTURE_SPECS, BlendMode, PROCEDURAL_TEXTURE_SPECS, PreparedPostCreativeStack,
    TextureBank, TextureTiling, evaluate_creative_post_tonemap_cpu,
};

fn stack_layer(texture: &str, mode: TextureStackMode, scale: f32) -> CreativeLayer {
    CreativeLayer::new(
        "tex",
        "Texture",
        CreativeLayerKind::TextureStack {
            texture_id: texture.to_owned(),
            secondary_texture_id: None,
            mode,
            pass_count: 3,
            scale,
            contrast: 0.0,
            randomize_passes: false,
            tint: [1.0; 3],
            tint_strength: 0.0,
        },
    )
}

/// Luma of one texture pass over flat mid-gray.
fn flat(texture: &str, scale: f32, w: u32, h: u32) -> Vec<f32> {
    let mut buf = vec![[0.5f32; 3]; (w * h) as usize];
    let layer = stack_layer(texture, TextureStackMode::Single, scale);
    evaluate_creative_post_tonemap_cpu(&mut buf, w, h, &[layer], 7, TextureBank::global(), None);
    buf.iter().map(|p| p[1]).collect()
}

fn mean_std(v: &[f32]) -> (f64, f64) {
    let n = v.len() as f64;
    let m = v.iter().map(|&x| f64::from(x)).sum::<f64>() / n;
    let s = v.iter().map(|&x| (f64::from(x) - m).powi(2)).sum::<f64>() / n;
    (m, s.sqrt())
}

fn correlation(a: &[f32], b: &[f32]) -> f64 {
    let ((ma, sa), (mb, sb)) = (mean_std(a), mean_std(b));
    let c = a
        .iter()
        .zip(b)
        .map(|(&x, &y)| (f64::from(x) - ma) * (f64::from(y) - mb))
        .sum::<f64>()
        / a.len() as f64;
    c / (sa * sb).max(1e-12)
}

/// Correlation of an image with itself shifted by `(dx, dy)` pixels.
fn self_correlation(v: &[f32], w: usize, h: usize, dx: usize, dy: usize) -> f64 {
    let (mut a, mut b) = (Vec::new(), Vec::new());
    for y in 0..h - dy {
        for x in 0..w - dx {
            a.push(v[y * w + x]);
            b.push(v[(y + dy) * w + x + dx]);
        }
    }
    correlation(&a, &b)
}

fn box_down(v: &[f32], w: usize, h: usize, f: usize) -> Vec<f32> {
    let (dw, dh) = (w / f, h / f);
    let mut out = vec![0.0; dw * dh];
    for y in 0..dh * f {
        for x in 0..dw * f {
            out[(y / f) * dw + x / f] += v[y * w + x] / (f * f) as f32;
        }
    }
    out
}

fn all_ids() -> impl Iterator<Item = &'static str> {
    BUILTIN_TEXTURE_SPECS
        .iter()
        .chain(PROCEDURAL_TEXTURE_SPECS)
        .map(|s| s.id)
}

#[test]
fn larger_scale_makes_a_larger_pattern() {
    for id in [
        "paper_cotton_rag",
        "paper_mottled_pulp",
        "grit_scratched_print",
    ] {
        // Neighbouring pixels differ less as the pattern grows.
        let step = |scale: f32| {
            let v = flat(id, scale, 768, 768);
            1.0 - self_correlation(&v, 768, 768, 1, 1)
        };
        let steps = [1.0, 2.0, 4.0, 8.0].map(step);
        assert!(
            steps.windows(2).all(|w| w[1] < w[0]) && steps[3] < steps[0] * 0.6,
            "{id}: scale must enlarge the pattern: {steps:.3?}"
        );
    }
}

#[test]
fn pattern_is_the_same_at_every_export_size() {
    for id in all_ids() {
        let big = flat(id, 2.0, 1536, 1536);
        let reference = box_down(&big, 1536, 1536, 4);
        let small = flat(id, 2.0, 384, 384);
        let c = correlation(&reference, &small);
        let (_, sr) = mean_std(&reference);
        let (_, ss) = mean_std(&small);
        assert!(
            c > 0.9,
            "{id}: small export shows a different pattern, r={c:.3}"
        );
        // Without mips a minified tile keeps its full pixel variance and shimmers.
        assert!(
            ss < sr * 1.2 && ss > sr * 0.8,
            "{id}: minified contrast {ss:.4} vs downsampled reference {sr:.4}"
        );
    }
}

#[test]
fn tile_texels_stay_near_native_size_on_a_24mp_export() {
    let (w, h) = (4000u32, 6000u32);
    let layer = stack_layer("grain_fine_35mm", TextureStackMode::Single, 1.0);
    let stack = PreparedPostCreativeStack::prepare(&[layer], 7, TextureBank::global(), None);
    let mut rows = vec![[0.5f32; 3]; w as usize * 48];
    stack.evaluate_rows(&mut rows, w, h, 1000);
    let v: Vec<f32> = rows.iter().map(|p| p[1]).collect();
    // The grain clump is about 2 texels wide, so an 8x blow-up still correlates 6 px away.
    let c = self_correlation(&v, w as usize, 48, 6, 0);
    assert!(c < 0.3, "grain is magnified into blur: r(6px)={c:.3}");
}

#[test]
fn one_tile_repeat_is_not_visible() {
    for id in all_ids() {
        // Even tiles, screens and ribs show no landmarks to repeat.
        let sampling = darkrune_core::texture_sampling(id);
        if sampling.tiling == TextureTiling::Regular {
            continue;
        }
        let span = sampling.tile_span;
        let (w, h) = (900usize, 900usize);
        let v = flat(id, 1.0, w as u32, h as u32);
        let lag = (span * w as f32).round() as usize;
        for (dx, dy) in [(lag, 0), (0, lag)] {
            let c = self_correlation(&v, w, h, dx, dy);
            assert!(
                c < 0.35,
                "{id}: repeats after one tile ({dx},{dy}) r={c:.3}"
            );
        }
    }
}

#[test]
fn default_texture_layers_are_tone_neutral_and_keep_the_photo_readable() {
    let (w, h) = (1024u32, 1200u32);
    let strip = 160;
    // Photo-like ramp with moderate colour.
    let photo: Vec<[f32; 3]> = (0..w * strip)
        .map(|i| {
            let t = 0.04 + 0.9 * (i % w) as f32 / w as f32;
            [t, t * 0.9, t * 0.78]
        })
        .collect();
    let luma = |p: &[f32; 3]| 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
    let base: Vec<f32> = photo.iter().map(luma).collect();
    let modes = [
        TextureStackMode::ScreenDiff,
        TextureStackMode::PaperBurn,
        TextureStackMode::SoftWeave,
        TextureStackMode::Single,
    ];
    let mut failures = Vec::new();
    for id in all_ids() {
        for mode in &modes {
            let mut buf = photo.clone();
            PreparedPostCreativeStack::prepare(
                &[stack_layer(id, mode.clone(), 1.0)],
                7,
                TextureBank::global(),
                None,
            )
            .evaluate_rows(&mut buf, w, h, 400);
            let out: Vec<f32> = buf.iter().map(luma).collect();
            let shift = mean_std(&out).0 - mean_std(&base).0;
            let r = correlation(&base, &out);
            let sat = |v: &[[f32; 3]]| {
                v.iter().map(|p| f64::from(p[0] - p[2])).sum::<f64>() / v.len() as f64
            };
            let sat_ratio = sat(&buf) / sat(&photo);
            let (_, texture) = mean_std(
                &out.iter()
                    .zip(&base)
                    .map(|(a, b)| a - b)
                    .collect::<Vec<_>>(),
            );
            if shift.abs() > 0.03
                || r < 0.93
                || !(0.85..1.15).contains(&sat_ratio)
                || texture < 0.004
            {
                failures.push(format!(
                    "{id}/{mode:?}: shift={shift:+.3} r={r:.3} sat={sat_ratio:.2} texture={texture:.4}"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn chosen_blend_mode_changes_the_texture_response() {
    let (w, h) = (256u32, 256u32);
    let render = |mode: BlendMode, level: f32| {
        let mut buf = vec![[level; 3]; (w * h) as usize];
        let mut layer = stack_layer("paper_cotton_rag", TextureStackMode::Single, 1.0);
        layer.blend_mode = mode;
        evaluate_creative_post_tonemap_cpu(
            &mut buf,
            w,
            h,
            &[layer],
            7,
            TextureBank::global(),
            None,
        );
        mean_std(&buf.iter().map(|p| p[1]).collect::<Vec<_>>()).1
    };
    // Screen bites in shadows, Multiply in highlights.
    assert!(render(BlendMode::Screen, 0.15) > 2.0 * render(BlendMode::Screen, 0.85));
    assert!(render(BlendMode::Multiply, 0.85) > 2.0 * render(BlendMode::Multiply, 0.15));
}
