//! Capture One 16.x-style **Smart Adjustments**: match the perceptual brightness (exposure)
//! and, optionally, the neutral balance (white balance temperature/tint) of a batch of target
//! photos to a chosen **reference** photo.
//!
//! All statistics are measured on the *developed* scene-linear signal
//! ([`CompiledRecipe::evaluate_pixel_scene_linear`]) of a downscaled linear proxy, i.e. the
//! same decoded linear data and the same CPU color science the export path uses, so a matched
//! target renders like the reference in the GUI viewport, `dr export`, and MCP previews.
//!
//! - **Brightness:** trimmed mean (`p15..p85`) of `log2` Rec.709 luminance over a midtone mask
//!   that excludes source-clipped and near-black pixels. A trimmed mean in the log domain is
//!   exactly gain-equivariant, so a pure exposure offset is recovered exactly while specular
//!   highlights and deep shadows cannot skew the estimate.
//! - **Neutral balance:** a grey-world / white-patch hybrid in `log2(R/G)`, `log2(B/G)`
//!   chromaticity space (low-saturation midtones averaged with the brightest unclipped pixels).
//! - **Solver:** a damped fixed-point iteration re-evaluating the full target recipe, so
//!   non-linear stages after exposure/WB (contrast, curves, levels, camera profiles) are honoured.
//!
//! Results are emitted as a sparse [`RecipePatch`] so every surface (GUI, `dr smart`, MCP
//! `darkrune_smart_adjust`) applies them through the normal mutation path.

use serde::{Deserialize, Serialize};

use crate::{
    CompiledRecipe, DevelopRecipe, WbPreset,
    patch::{RecipePatch, ScalarOp},
    registry::find_scalar_param,
};

/// Fewer usable midtone samples than this means the photo is unsuitable for matching.
const MIN_SAMPLES: usize = 32;
/// Lower/upper quantiles of the trimmed log-luminance mean.
const TRIM_LO: f32 = 0.15;
const TRIM_HI: f32 = 0.85;
/// Fixed-point solver iteration cap and convergence tolerance (stops / log2 ratio units).
const MAX_ITERS: usize = 8;
const TOLERANCE: f32 = 0.002;

/// Which properties Smart Adjustments should match to the reference.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SmartAdjustOptions {
    /// Match perceptual brightness via `exposure` (default `true`).
    pub exposure: bool,
    /// Match neutral balance via `temperature` / `tint` (default `false`).
    pub white_balance: bool,
    /// Optional cap on the absolute exposure change in stops (`None` = registry bounds only).
    pub max_exposure_delta: Option<f32>,
}

impl Default for SmartAdjustOptions {
    fn default() -> Self {
        Self {
            exposure: true,
            white_balance: false,
            max_exposure_delta: None,
        }
    }
}

/// Perceptual statistics of a developed photo, used as the Smart Adjustments reference.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SmartReference {
    /// Trimmed-mean `log2` luminance of the developed scene-linear midtones.
    pub log2_luma: f32,
    /// Equivalent mean midtone luminance relative to 18% grey, in stops.
    pub ev_rel_18pct: f32,
    /// Neutral balance `[log2(R/G), log2(B/G)]` (`None` if too few neutral samples).
    pub neutral_balance: Option<[f32; 2]>,
    /// Number of midtone samples contributing to `log2_luma`.
    pub samples: usize,
}

/// Outcome of matching one target photo to a [`SmartReference`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SmartMatch {
    /// Sparse patch to apply onto the target recipe (empty when nothing needs to change).
    pub patch: RecipePatch,
    pub exposure_before: f32,
    pub exposure_after: f32,
    pub temperature_before: f32,
    pub temperature_after: f32,
    pub tint_before: f32,
    pub tint_after: f32,
    /// Remaining brightness mismatch after solving (stops, target − reference).
    pub residual_ev: f32,
    /// Remaining neutral-balance mismatch after solving (`log2` ratio units), if WB was matched.
    pub residual_balance: Option<f32>,
    pub iterations: usize,
    /// `true` when a requested quantity was clamped by registry bounds or `max_exposure_delta`.
    pub clamped: bool,
}

#[inline]
fn luma709(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

fn finite_nonneg(px: &[f32; 3]) -> bool {
    px.iter().all(|v| v.is_finite() && *v >= 0.0)
}

/// Per-channel source clip threshold: values at or above `0.985 × max` of the proxy are
/// treated as clipped sensor/raster data that cannot respond to exposure or WB gains.
fn source_clip_threshold(proxy: &[[f32; 3]]) -> f32 {
    let max = proxy
        .iter()
        .filter(|p| finite_nonneg(p))
        .flat_map(|p| p.iter().copied())
        .fold(0.0_f32, f32::max);
    if max <= 0.0 { f32::MAX } else { max * 0.985 }
}

struct DevelopedSamples {
    rgb: Vec<[f32; 3]>,
}

fn develop_unclipped(proxy: &[[f32; 3]], compiled: &CompiledRecipe) -> DevelopedSamples {
    let clip = source_clip_threshold(proxy);
    let rgb = proxy
        .iter()
        .filter(|p| finite_nonneg(p) && p.iter().all(|&c| c < clip))
        .map(|&p| compiled.evaluate_pixel_scene_linear(p))
        .filter(|o| o.iter().all(|v| v.is_finite()))
        .collect();
    DevelopedSamples { rgb }
}

fn trimmed_log_luma(samples: &DevelopedSamples) -> Option<(f32, usize)> {
    let mut logs: Vec<f32> = samples
        .rgb
        .iter()
        .map(|&o| luma709(o))
        .filter(|&y| y > 1e-4)
        .map(f32::log2)
        .collect();
    if logs.len() < MIN_SAMPLES {
        return None;
    }
    logs.sort_by(f32::total_cmp);
    let n = logs.len();
    let lo = ((n as f32) * TRIM_LO).floor() as usize;
    let hi = (((n as f32) * TRIM_HI).ceil() as usize).clamp(lo + 1, n);
    let slice = &logs[lo..hi];
    let mean = slice.iter().map(|&v| v as f64).sum::<f64>() / slice.len() as f64;
    Some((mean as f32, slice.len()))
}

fn log_chroma(rgb: [f32; 3]) -> Option<[f32; 2]> {
    let g = rgb[1];
    if rgb[0] <= 1e-5 || g <= 1e-5 || rgb[2] <= 1e-5 {
        return None;
    }
    Some([(rgb[0] / g).log2(), (rgb[2] / g).log2()])
}

/// Grey-world / white-patch hybrid neutral estimate in `[log2(R/G), log2(B/G)]`.
fn neutral_balance(samples: &DevelopedSamples) -> Option<[f32; 2]> {
    let mut lumas: Vec<f32> = samples.rgb.iter().map(|&o| luma709(o)).collect();
    if lumas.len() < MIN_SAMPLES {
        return None;
    }
    lumas.sort_by(f32::total_cmp);
    let q = |f: f32| lumas[(((lumas.len() - 1) as f32) * f).round() as usize];
    let (p05, p97, p995) = (q(0.05), q(0.97), q(0.995));

    // Grey-world over low-saturation, mid-luminance pixels (sum RGB → robust to noise).
    let mut gw = [0.0_f64; 3];
    let mut gw_n = 0usize;
    // White-patch over the brightest (but not top-0.5%) pixels.
    let mut wp = [0.0_f64; 3];
    let mut wp_n = 0usize;
    for &o in &samples.rgb {
        let y = luma709(o);
        if y <= p05.max(1e-4) {
            continue;
        }
        let max_c = o[0].max(o[1]).max(o[2]);
        let min_c = o[0].min(o[1]).min(o[2]);
        let sat = if max_c > 1e-6 {
            (max_c - min_c) / max_c
        } else {
            1.0
        };
        if sat <= 0.45 && y < p97 {
            for c in 0..3 {
                gw[c] += o[c] as f64;
            }
            gw_n += 1;
        }
        if y >= p97 && y <= p995 && sat <= 0.6 {
            for c in 0..3 {
                wp[c] += o[c] as f64;
            }
            wp_n += 1;
        }
    }
    let to_rgb = |s: [f64; 3]| [s[0] as f32, s[1] as f32, s[2] as f32];
    let gw_c = (gw_n >= MIN_SAMPLES / 2)
        .then(|| log_chroma(to_rgb(gw)))
        .flatten();
    let wp_c = (wp_n >= 4).then(|| log_chroma(to_rgb(wp))).flatten();
    match (gw_c, wp_c) {
        (Some(a), Some(b)) => Some([0.65 * a[0] + 0.35 * b[0], 0.65 * a[1] + 0.35 * b[1]]),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

/// Measures the perceptual reference statistics of `proxy` developed under `recipe`.
///
/// Returns `None` when the proxy has too few usable (finite, unclipped, non-black) samples.
pub fn smart_reference(proxy: &[[f32; 3]], recipe: &DevelopRecipe) -> Option<SmartReference> {
    let samples = develop_unclipped(proxy, &recipe.compile());
    let (log2_luma, n) = trimmed_log_luma(&samples)?;
    Some(SmartReference {
        log2_luma,
        ev_rel_18pct: log2_luma - 0.18_f32.log2(),
        neutral_balance: neutral_balance(&samples),
        samples: n,
    })
}

fn bounds(id: &str, fallback: (f32, f32)) -> (f32, f32) {
    find_scalar_param(id).map_or(fallback, |s| (s.min, s.max))
}

/// Solves `exposure` (and optionally `temperature`/`tint`) for `target_proxy` under
/// `target_recipe` so that its developed statistics match `reference`.
///
/// Returns `None` if the target proxy has too few usable samples.
pub fn smart_match(
    reference: &SmartReference,
    target_proxy: &[[f32; 3]],
    target_recipe: &DevelopRecipe,
    opts: SmartAdjustOptions,
) -> Option<SmartMatch> {
    let (exp_min, exp_max) = bounds("exposure", (-5.0, 5.0));
    let (t_min, t_max) = bounds("temperature", (-1.0, 1.0));
    let (ti_min, ti_max) = bounds("tint", (-1.0, 1.0));

    let exposure_before = target_recipe.exposure;
    let (mut lo_e, mut hi_e) = (exp_min, exp_max);
    if let Some(cap) = opts
        .max_exposure_delta
        .filter(|c| c.is_finite() && *c >= 0.0)
    {
        lo_e = lo_e.max(exposure_before - cap);
        hi_e = hi_e.min(exposure_before + cap);
    }

    let match_wb = opts.white_balance && reference.neutral_balance.is_some();
    let mut work = target_recipe.clone();
    let mut clamped = false;
    let mut iterations = 0usize;
    let mut residual_ev = 0.0_f32;
    let mut residual_balance = None;

    for iter in 0..MAX_ITERS {
        iterations = iter + 1;
        let samples = develop_unclipped(target_proxy, &work.compile());
        let (cur_luma, _) = trimmed_log_luma(&samples)?;
        residual_ev = cur_luma - reference.log2_luma;
        let mut converged = !opts.exposure || residual_ev.abs() <= TOLERANCE;

        if match_wb {
            let ref_bal = reference.neutral_balance.unwrap_or_default();
            if let Some(cur) = neutral_balance(&samples) {
                let d_rg = ref_bal[0] - cur[0];
                let d_bg = ref_bal[1] - cur[1];
                residual_balance = Some(d_rg.hypot(d_bg));
                if d_rg.abs().max(d_bg.abs()) > TOLERANCE {
                    converged = false;
                    // Inverse of Darkrune's WB gain model (see `pick_white_balance`):
                    //   Δlog2(R/G) = 0.45·Δtemp + 0.57·Δtint
                    //   Δlog2(B/G) = −0.45·Δtemp + 0.57·Δtint
                    let d_temp = (d_rg - d_bg) / 0.90;
                    let d_tint = (d_rg + d_bg) / 1.14;
                    let t = work.temperature + d_temp;
                    let ti = work.tint + d_tint;
                    work.temperature = t.clamp(t_min, t_max);
                    work.tint = ti.clamp(ti_min, ti_max);
                    clamped |= work.temperature != t || work.tint != ti;
                    work.wb_preset = WbPreset::Custom;
                }
            }
        }

        if opts.exposure && residual_ev.abs() > TOLERANCE {
            let e = work.exposure - residual_ev;
            work.exposure = e.clamp(lo_e, hi_e);
            clamped |= work.exposure != e;
        }
        if converged {
            break;
        }
    }

    // Final residual measurement under the solved recipe.
    let samples = develop_unclipped(target_proxy, &work.compile());
    if let Some((cur, _)) = trimmed_log_luma(&samples) {
        residual_ev = cur - reference.log2_luma;
    }
    if match_wb && let (Some(r), Some(c)) = (reference.neutral_balance, neutral_balance(&samples)) {
        residual_balance = Some((r[0] - c[0]).hypot(r[1] - c[1]));
    }

    let round4 = |v: f32| (v * 1e4).round() / 1e4;
    let mut patch = RecipePatch::default();
    if opts.exposure && (work.exposure - exposure_before).abs() > 1e-4 {
        work.exposure = round4(work.exposure).clamp(exp_min, exp_max);
        patch.exposure = Some(ScalarOp::Set(work.exposure));
    } else {
        work.exposure = exposure_before;
    }
    if match_wb
        && ((work.temperature - target_recipe.temperature).abs() > 1e-4
            || (work.tint - target_recipe.tint).abs() > 1e-4)
    {
        work.temperature = round4(work.temperature).clamp(t_min, t_max);
        work.tint = round4(work.tint).clamp(ti_min, ti_max);
        patch.temperature = Some(ScalarOp::Set(work.temperature));
        patch.tint = Some(ScalarOp::Set(work.tint));
        patch.wb_preset = Some(WbPreset::Custom);
    } else {
        work.temperature = target_recipe.temperature;
        work.tint = target_recipe.tint;
    }

    Some(SmartMatch {
        patch,
        exposure_before,
        exposure_after: work.exposure,
        temperature_before: target_recipe.temperature,
        temperature_after: work.temperature,
        tint_before: target_recipe.tint,
        tint_after: work.tint,
        residual_ev,
        residual_balance,
        iterations,
        clamped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic textured scene with varied reflectances and mild colour.
    fn scene(n: usize) -> Vec<[f32; 3]> {
        let mut s = 0x2545_F491_u32;
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            (s as f32) / (u32::MAX as f32)
        };
        (0..n)
            .map(|_| {
                let y = 0.01 + 0.45 * next().powf(1.6);
                let tint = [0.85 + 0.3 * next(), 1.0, 0.85 + 0.3 * next()];
                [y * tint[0], y * tint[1], y * tint[2]]
            })
            .collect()
    }

    fn gain(px: &[[f32; 3]], g: [f32; 3]) -> Vec<[f32; 3]> {
        px.iter()
            .map(|p| [p[0] * g[0], p[1] * g[1], p[2] * g[2]])
            .collect()
    }

    #[test]
    fn recovers_known_exposure_offset() {
        let base = scene(6000);
        let reference = smart_reference(&base, &DevelopRecipe::default()).expect("ref");
        for offset in [-1.7_f32, -0.6, 0.8, 2.1] {
            let g = 2.0_f32.powf(offset);
            let target = gain(&base, [g, g, g]);
            let m = smart_match(
                &reference,
                &target,
                &DevelopRecipe::default(),
                SmartAdjustOptions::default(),
            )
            .expect("match");
            assert!(
                (m.exposure_after + offset).abs() < 0.02,
                "offset {offset}: solved exposure {}",
                m.exposure_after
            );
            assert!(m.residual_ev.abs() < 0.01);
            assert_eq!(m.patch.exposure, Some(ScalarOp::Set(m.exposure_after)));
            assert!(m.patch.temperature.is_none(), "WB untouched without --wb");
        }
    }

    #[test]
    fn matches_reference_with_nonlinear_recipe() {
        let base = scene(6000);
        let ref_recipe = DevelopRecipe {
            exposure: 0.4,
            contrast: 0.3,
            highlights: -0.3,
            ..DevelopRecipe::default()
        };
        let reference = smart_reference(&base, &ref_recipe).expect("ref");
        let target = gain(&base, [0.4, 0.4, 0.4]);
        let mut tgt_recipe = ref_recipe.clone();
        tgt_recipe.exposure = 0.0;
        let m = smart_match(
            &reference,
            &target,
            &tgt_recipe,
            SmartAdjustOptions::default(),
        )
        .expect("match");
        assert!(m.residual_ev.abs() < 0.01, "residual {}", m.residual_ev);
        // log2(1/0.4) ≈ 1.32 EV + the reference's own +0.4 EV.
        assert!((m.exposure_after - (0.4 + (1.0_f32 / 0.4).log2())).abs() < 0.05);
    }

    #[test]
    fn matches_white_balance_cast() {
        let base = scene(6000);
        let reference = smart_reference(&base, &DevelopRecipe::default()).expect("ref");
        let target = gain(&base, [1.18, 1.0, 0.85]);
        let opts = SmartAdjustOptions {
            white_balance: true,
            ..SmartAdjustOptions::default()
        };
        let m = smart_match(&reference, &target, &DevelopRecipe::default(), opts).expect("m");
        assert!(m.residual_balance.expect("wb residual") < 0.02);
        assert!(m.residual_ev.abs() < 0.02);
        assert!(m.temperature_after < -0.1, "warm cast → cooler temperature");
        assert_eq!(m.patch.wb_preset, Some(WbPreset::Custom));
    }

    #[test]
    fn identical_photo_yields_empty_patch() {
        let base = scene(3000);
        let reference = smart_reference(&base, &DevelopRecipe::default()).expect("ref");
        let opts = SmartAdjustOptions {
            white_balance: true,
            ..SmartAdjustOptions::default()
        };
        let m = smart_match(&reference, &base, &DevelopRecipe::default(), opts).expect("m");
        assert_eq!(m.patch, RecipePatch::default());
    }

    #[test]
    fn exposure_cap_and_degenerate_inputs() {
        let base = scene(3000);
        let reference = smart_reference(&base, &DevelopRecipe::default()).expect("ref");
        let target = gain(&base, [0.125, 0.125, 0.125]);
        let opts = SmartAdjustOptions {
            max_exposure_delta: Some(1.0),
            ..SmartAdjustOptions::default()
        };
        let m = smart_match(&reference, &target, &DevelopRecipe::default(), opts).expect("m");
        assert!((m.exposure_after - 1.0).abs() < 1e-4);
        assert!(m.clamped);

        assert!(smart_reference(&[], &DevelopRecipe::default()).is_none());
        let black = vec![[0.0_f32; 3]; 500];
        assert!(smart_reference(&black, &DevelopRecipe::default()).is_none());
        let nan = vec![[f32::NAN; 3]; 500];
        assert!(smart_match(&reference, &nan, &DevelopRecipe::default(), opts).is_none());
    }
}
