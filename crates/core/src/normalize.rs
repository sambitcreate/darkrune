//! Capture One **Normalize** tool: pick a source colour and neutralise it (or match it to a
//! picked / saved target colour) by solving for White Balance `temperature` / `tint`.
//!
//! The solver evaluates the **real CPU develop pipeline** on the picked raw sample
//! ([`CompiledRecipe::evaluate_pixel_scene_linear`] followed by the recipe's film-curve tone
//! map — the same math as exports and the GPU viewer), measures the chromaticity
//! `log2(R/G)`, `log2(B/G)` of the developed display-linear colour and runs a damped fixed-point
//! iteration with the inverse of Darkrune's WB gain model (see [`crate::pick_white_balance`]), so
//! non-linear stages after WB (contrast, curves, levels, colour balance, camera profiles) are
//! honoured. Only the colour is normalised — luminance is left to exposure tools.
//!
//! Results are a sparse [`RecipePatch`] (`temperature`, `tint`, `wb_preset: Custom`) so the GUI
//! eyedropper, `dr normalize` and MCP `darkrune_normalize_color` share one mutation path.

use serde::{Deserialize, Serialize};

use crate::{
    DevelopRecipe, WbPreset, filmic_tonemap_with_curve,
    patch::{RecipePatch, ScalarOp},
    registry::find_scalar_param,
};

/// Fixed-point iteration cap and convergence tolerance (log2 chromaticity units).
const MAX_ITERS: usize = 16;
const TOLERANCE: f32 = 1e-3;
/// Samples darker than this (developed display-linear luma) carry no reliable colour.
const MIN_LUMA: f32 = 1e-4;

/// Result of a Normalize solve.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NormalizeResult {
    /// Sparse patch to apply (empty when the source already matches). Not serialised: the
    /// resulting values are reported via `temperature_after` / `tint_after`.
    #[serde(skip)]
    pub patch: RecipePatch,
    pub temperature_before: f32,
    pub temperature_after: f32,
    pub tint_before: f32,
    pub tint_after: f32,
    /// Developed display colour (encoded sRGB `0..=1`) of the source before / after.
    pub source_before_srgb: [f32; 3],
    pub source_after_srgb: [f32; 3],
    /// Target display colour (encoded sRGB); neutral grey when no target was given.
    pub target_srgb: Option<[f32; 3]>,
    /// Remaining chromaticity error (`hypot` of `log2` ratio differences).
    pub residual: f32,
    pub iterations: usize,
    /// `true` when temperature/tint hit their registry bounds before converging.
    pub clamped: bool,
}

fn bounds(id: &str) -> (f32, f32) {
    find_scalar_param(id)
        .map(|p| (p.min, p.max))
        .unwrap_or((-1.0, 1.0))
}

/// Developed display-linear colour (post film curve) of a raw pre-grade sample.
pub fn develop_display_linear(raw: [f32; 3], recipe: &DevelopRecipe) -> [f32; 3] {
    let compiled = recipe.compile();
    filmic_tonemap_with_curve(
        compiled.evaluate_pixel_scene_linear(raw),
        compiled.film_curve,
    )
}

fn chroma(rgb: [f32; 3]) -> Option<[f32; 2]> {
    let luma = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
    if !rgb.iter().all(|v| v.is_finite()) || luma < MIN_LUMA {
        return None;
    }
    let [r, g, b] = rgb.map(|v| v.max(1e-6));
    Some([(r / g).log2(), (b / g).log2()])
}

fn newton_step(
    raw: [f32; 3],
    work: &DevelopRecipe,
    cur: [f32; 2],
    err: [f32; 2],
) -> Option<(f32, f32)> {
    const H: f32 = 0.02;
    let mut probe = work.clone();
    probe.temperature += if work.temperature > 0.9 { -H } else { H };
    let dt_sign = probe.temperature - work.temperature;
    let ct = chroma(develop_display_linear(raw, &probe))?;
    let mut probe = work.clone();
    probe.tint += if work.tint > 0.9 { -H } else { H };
    let dti_sign = probe.tint - work.tint;
    let cti = chroma(develop_display_linear(raw, &probe))?;
    let j = [
        [(ct[0] - cur[0]) / dt_sign, (cti[0] - cur[0]) / dti_sign],
        [(ct[1] - cur[1]) / dt_sign, (cti[1] - cur[1]) / dti_sign],
    ];
    let det = j[0][0] * j[1][1] - j[0][1] * j[1][0];
    if !det.is_finite() || det.abs() < 1e-6 {
        return None;
    }
    let d_t = (err[0] * j[1][1] - j[0][1] * err[1]) / det;
    let d_ti = (j[0][0] * err[1] - j[1][0] * err[0]) / det;
    (d_t.is_finite() && d_ti.is_finite()).then_some((d_t, d_ti))
}

/// Parses a target colour given as `r,g,b` in `0..=1` (any component `> 1` ⇒ `0..=255`).
pub fn parse_target_rgb(raw: &str) -> Result<[f32; 3], String> {
    let parts: Vec<f32> = raw
        .split(',')
        .map(|p| p.trim().parse::<f32>())
        .collect::<Result<_, _>>()
        .map_err(|_| format!("Invalid target colour '{raw}' (expected r,g,b)"))?;
    let [r, g, b]: [f32; 3] = parts
        .try_into()
        .map_err(|_| format!("Invalid target colour '{raw}' (expected 3 components)"))?;
    normalize_target_rgb([r, g, b])
}

/// Validates a target colour (`0..=1`, or `0..=255` when any component exceeds `1`).
pub fn normalize_target_rgb(c: [f32; 3]) -> Result<[f32; 3], String> {
    if !c.iter().all(|v| v.is_finite() && *v >= 0.0) {
        return Err("Target colour components must be finite and >= 0".to_owned());
    }
    let scale = if c.iter().any(|v| *v > 1.0) {
        255.0
    } else {
        1.0
    };
    if c.iter().any(|v| *v > 255.0) {
        return Err("Target colour components must be <= 255".to_owned());
    }
    let t = c.map(|v| v / scale);
    if t.iter().all(|v| *v < 1e-3) {
        return Err("Target colour must not be black".to_owned());
    }
    Ok(t)
}

/// Solves WB `temperature` / `tint` so the developed `source_raw` sample matches `target_srgb`'s
/// chromaticity (neutral grey when `None`). Returns `None` when the sample is too dark or
/// non-finite to carry colour.
pub fn normalize_white_balance(
    source_raw: [f32; 3],
    recipe: &DevelopRecipe,
    target_srgb: Option<[f32; 3]>,
) -> Option<NormalizeResult> {
    if !source_raw.iter().all(|v| v.is_finite() && *v >= 0.0) {
        return None;
    }
    let target_chroma = match target_srgb {
        Some(t) => chroma(t.map(crate::srgb_to_linear))?,
        None => [0.0, 0.0],
    };
    let (t_min, t_max) = bounds("temperature");
    let (ti_min, ti_max) = bounds("tint");
    let before = develop_display_linear(source_raw, recipe);
    chroma(before)?;

    let mut work = recipe.clone();
    let mut clamped = false;
    let mut iterations = 0usize;
    let mut residual = f32::MAX;
    for iter in 0..MAX_ITERS {
        iterations = iter + 1;
        let cur = chroma(develop_display_linear(source_raw, &work))?;
        let d_rg = target_chroma[0] - cur[0];
        let d_bg = target_chroma[1] - cur[1];
        residual = d_rg.hypot(d_bg);
        if d_rg.abs().max(d_bg.abs()) <= TOLERANCE {
            break;
        }
        // Newton step with a finite-difference Jacobian measured through the real pipeline
        // (falls back to the inverse WB gain model when the Jacobian is degenerate).
        let (d_t, d_ti) = newton_step(source_raw, &work, cur, [d_rg, d_bg])
            .unwrap_or(((d_rg - d_bg) / 0.90, (d_rg + d_bg) / 1.14));
        let t = work.temperature + d_t.clamp(-0.5, 0.5);
        let ti = work.tint + d_ti.clamp(-0.5, 0.5);
        work.temperature = t.clamp(t_min, t_max);
        work.tint = ti.clamp(ti_min, ti_max);
        work.wb_preset = WbPreset::Custom;
        let hit = work.temperature != t || work.tint != ti;
        clamped |= hit;
        if hit && iter > 2 {
            // Bound reached: further iterations cannot reduce the error along that axis.
            let cur = chroma(develop_display_linear(source_raw, &work))?;
            residual = (target_chroma[0] - cur[0]).hypot(target_chroma[1] - cur[1]);
            break;
        }
    }

    let round4 = |v: f32| (v * 1e4).round() / 1e4;
    work.temperature = round4(work.temperature).clamp(t_min, t_max);
    work.tint = round4(work.tint).clamp(ti_min, ti_max);
    let changed = (work.temperature - recipe.temperature).abs() > 1e-4
        || (work.tint - recipe.tint).abs() > 1e-4;
    let mut patch = RecipePatch::default();
    if changed {
        patch.temperature = Some(ScalarOp::Set(work.temperature));
        patch.tint = Some(ScalarOp::Set(work.tint));
        patch.wb_preset = Some(WbPreset::Custom);
    } else {
        work.temperature = recipe.temperature;
        work.tint = recipe.tint;
    }
    let after = develop_display_linear(source_raw, &work);
    if let Some(c) = chroma(after) {
        residual = (target_chroma[0] - c[0]).hypot(target_chroma[1] - c[1]);
    }
    Some(NormalizeResult {
        patch,
        temperature_before: recipe.temperature,
        temperature_after: work.temperature,
        tint_before: recipe.tint,
        tint_after: work.tint,
        source_before_srgb: before.map(crate::linear_to_srgb),
        source_after_srgb: after.map(crate::linear_to_srgb),
        target_srgb,
        residual,
        iterations,
        clamped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ToneCurves;

    fn apply(recipe: &DevelopRecipe, r: &NormalizeResult) -> DevelopRecipe {
        let mut next = recipe.clone();
        r.patch.apply_to(&mut next, None).expect("patch applies");
        next
    }

    fn chroma_err(raw: [f32; 3], recipe: &DevelopRecipe, target: [f32; 2]) -> f32 {
        let c = chroma(develop_display_linear(raw, recipe)).unwrap();
        (c[0] - target[0]).hypot(c[1] - target[1])
    }

    #[test]
    fn neutralises_synthetic_colour_casts() {
        // Grey card under warm / cool / green / magenta casts.
        for raw in [
            [0.21, 0.18, 0.15],
            [0.15, 0.18, 0.22],
            [0.16, 0.20, 0.16],
            [0.20, 0.17, 0.20],
        ] {
            let recipe = DevelopRecipe::default();
            let r = normalize_white_balance(raw, &recipe, None).expect("solve");
            assert!(!r.clamped, "{raw:?}: {r:?}");
            let fixed = apply(&recipe, &r);
            assert!(chroma_err(raw, &fixed, [0.0, 0.0]) < 0.01, "{raw:?}: {r:?}");
            let s = r.source_after_srgb;
            assert!(
                (s[0] - s[1]).abs() < 0.01 && (s[2] - s[1]).abs() < 0.01,
                "{s:?}"
            );
            assert_eq!(fixed.wb_preset, WbPreset::Custom);
        }
    }

    #[test]
    fn honours_nonlinear_downstream_stages() {
        // Curves + contrast + colour balance after WB: solver iterates through the real pipeline.
        let mut recipe = DevelopRecipe {
            contrast: 0.4,
            saturation: 0.3,
            midtones_wheel: crate::ColorWheel::new(0.12, -0.05, 0.0),
            ..DevelopRecipe::default()
        };
        recipe.curves = ToneCurves::default();
        let raw = [0.22, 0.18, 0.15];
        let r = normalize_white_balance(raw, &recipe, None).expect("solve");
        let fixed = apply(&recipe, &r);
        assert!(chroma_err(raw, &fixed, [0.0, 0.0]) < 0.01, "{r:?}");
        assert!(r.residual < 0.01);
    }

    #[test]
    fn matches_a_picked_target_colour() {
        let target = [0.62, 0.55, 0.50]; // warm display colour
        let raw = [0.18, 0.18, 0.20];
        let recipe = DevelopRecipe::default();
        let r = normalize_white_balance(raw, &recipe, Some(target)).expect("solve");
        let fixed = apply(&recipe, &r);
        let want = chroma(target.map(crate::srgb_to_linear)).unwrap();
        assert!(chroma_err(raw, &fixed, want) < 0.01, "{r:?}");
        assert_eq!(r.target_srgb, Some(target));
    }

    #[test]
    fn already_neutral_is_a_no_op_and_degenerate_inputs_fail() {
        let recipe = DevelopRecipe::default();
        let r = normalize_white_balance([0.18; 3], &recipe, None).unwrap();
        assert_eq!(r.patch, RecipePatch::default(), "{r:?}");
        assert!(normalize_white_balance([0.0; 3], &recipe, None).is_none());
        assert!(normalize_white_balance([f32::NAN, 0.1, 0.1], &recipe, None).is_none());
        // Impossible cast clamps to the WB bounds and reports it.
        let r = normalize_white_balance([0.4, 0.01, 0.001], &recipe, None).unwrap();
        assert!(r.clamped);
    }

    #[test]
    fn target_parsing() {
        assert_eq!(parse_target_rgb("0.5,0.5,0.5").unwrap(), [0.5; 3]);
        assert_eq!(parse_target_rgb("255, 128, 0").unwrap()[0], 1.0);
        for bad in ["1,2", "a,b,c", "-1,0,0", "0,0,0", "300,0,0"] {
            assert!(parse_target_rgb(bad).is_err(), "{bad}");
        }
    }
}
