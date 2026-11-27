//! Capture One "Pick Curve Point" (Direct Curve Point eyedropper).
//!
//! A click on the photo samples the pixel *as seen at the tone-curve stage* (Stage 6 of the
//! CPU pipeline in [`crate::CompiledRecipe::evaluate_pre_advanced_color_linear`], identical to
//! `shaders/develop.wgsl` and `crates/decode/src/export.rs`) and adds — or selects, when one
//! already sits within [`CURVE_PICK_SELECT_RADIUS`] — a control point on the chosen curve tab.
//!
//! Curve inputs live in perceptual gamma-2.2 space, matching `apply_tone_curves_lut`:
//! the Luma curve sees `p = linear^(1/2.2)` per channel, R/G/B see `luma(p)`, and RGB sees
//! `channel(luma(p))`. RGB/Luma picks collapse the three channel inputs with Rec.709 weights.

use serde::{Deserialize, Serialize};

use crate::curves::ToneCurves;
use crate::patch::{CurveChannelPatch, RecipePatch, ToneCurvesPatch};
use crate::{CompiledRecipe, DevelopRecipe};

/// Maximum control points per curve channel (matches the GUI curve editor).
pub const CURVE_PICK_MAX_POINTS: usize = 12;
/// A pick within this input (`x`) distance of an existing point selects it instead of adding.
pub const CURVE_PICK_SELECT_RADIUS: f32 = 0.025;

const INV_GAMMA: f32 = 1.0 / 2.2;
const LUMA_W: [f32; 3] = [0.2126, 0.7152, 0.0722];

/// Curve tab targeted by the eyedropper.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CurvePickChannel {
    Rgb,
    #[default]
    Luma,
    Red,
    Green,
    Blue,
}

impl CurvePickChannel {
    pub const SLUGS: &'static str = "rgb, luma, r, g, b";

    pub fn from_slug(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "rgb" => Some(Self::Rgb),
            "luma" => Some(Self::Luma),
            "r" | "red" => Some(Self::Red),
            "g" | "green" => Some(Self::Green),
            "b" | "blue" => Some(Self::Blue),
            _ => None,
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::Rgb => "rgb",
            Self::Luma => "luma",
            Self::Red => "red",
            Self::Green => "green",
            Self::Blue => "blue",
        }
    }

    pub fn points(self, c: &ToneCurves) -> &[[f32; 2]] {
        match self {
            Self::Rgb => &c.rgb,
            Self::Luma => &c.luma,
            Self::Red => &c.red,
            Self::Green => &c.green,
            Self::Blue => &c.blue,
        }
    }

    /// Sparse patch replacing only this channel's points.
    pub fn patch(self, points: Vec<[f32; 2]>) -> RecipePatch {
        let set = Some(CurveChannelPatch::Set(points));
        let mut cp = ToneCurvesPatch::default();
        match self {
            Self::Rgb => cp.rgb = set,
            Self::Luma => cp.luma = set,
            Self::Red => cp.red = set,
            Self::Green => cp.green = set,
            Self::Blue => cp.blue = set,
        }
        RecipePatch {
            curves: Some(cp),
            ..RecipePatch::default()
        }
    }
}

/// Result of a curve eyedropper pick.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CurvePickOutcome {
    pub channel: CurvePickChannel,
    /// Sampled curve-stage input (`0..=1`, perceptual).
    pub input: f32,
    /// Output value of the added / selected point.
    pub output: f32,
    /// Index of the added / selected point inside the channel's points.
    pub index: usize,
    /// `true` when a new point was inserted, `false` when an existing one was selected.
    pub added: bool,
    /// The channel's full point list after the pick.
    pub points: Vec<[f32; 2]>,
}

impl CurvePickOutcome {
    pub fn patch(&self) -> RecipePatch {
        self.channel.patch(self.points.clone())
    }
}

/// Scene-linear RGB right before Stage 6 (tone curves) for a raw pre-grade linear sample.
pub fn pre_curve_linear(compiled: &CompiledRecipe, raw: [f32; 3]) -> [f32; 3] {
    let mut c = compiled.clone();
    c.curves_active = false;
    c.wheels_active = false;
    c.hsl_active = false;
    c.evaluate_pre_advanced_color_linear(raw)
}

/// Perceptual input value the `channel` curve sees for a pre-curve linear pixel.
pub fn curve_stage_input(
    curves: &ToneCurves,
    pre_curve: [f32; 3],
    channel: CurvePickChannel,
) -> f32 {
    let p = pre_curve.map(|v| v.max(0.0).powf(INV_GAMMA).min(1.0));
    let weighted = |v: [f32; 3]| v[0] * LUMA_W[0] + v[1] * LUMA_W[1] + v[2] * LUMA_W[2];
    if channel == CurvePickChannel::Luma {
        return weighted(p).clamp(0.0, 1.0);
    }
    let l = p.map(|v| ToneCurves::evaluate_channel(&curves.luma, v).clamp(0.0, 1.0));
    let x = match channel {
        CurvePickChannel::Red => l[0],
        CurvePickChannel::Green => l[1],
        CurvePickChannel::Blue => l[2],
        _ => weighted([
            ToneCurves::evaluate_channel(&curves.red, l[0]).clamp(0.0, 1.0),
            ToneCurves::evaluate_channel(&curves.green, l[1]).clamp(0.0, 1.0),
            ToneCurves::evaluate_channel(&curves.blue, l[2]).clamp(0.0, 1.0),
        ]),
    };
    x.clamp(0.0, 1.0)
}

/// Adds (or selects) a control point at the curve-stage input of `raw` on `channel`.
///
/// `output` (`0..=1`) sets the point's output; `None` keeps the current curve shape (the point
/// lands on the curve, i.e. identity on a flat curve) and a nearby point is only selected.
pub fn pick_curve_point(
    recipe: &DevelopRecipe,
    compiled: &CompiledRecipe,
    raw: [f32; 3],
    channel: CurvePickChannel,
    output: Option<f32>,
) -> Result<CurvePickOutcome, String> {
    if raw.iter().any(|v| !v.is_finite()) {
        return Err("Picked sample must be finite".to_owned());
    }
    if let Some(o) = output
        && (!o.is_finite() || !(0.0..=1.0).contains(&o))
    {
        return Err(format!("output must be within 0..=1 (got {o})"));
    }
    let pre = pre_curve_linear(compiled, raw);
    let input = curve_stage_input(&recipe.curves, pre, channel);
    let mut points = channel.points(&recipe.curves).to_vec();
    if points.len() < 2 {
        points = crate::default_curve_points();
    }
    points.sort_by(|a, b| a[0].total_cmp(&b[0]));

    let nearest = points
        .iter()
        .enumerate()
        .map(|(i, p)| (i, (p[0] - input).abs()))
        .filter(|&(_, d)| d <= CURVE_PICK_SELECT_RADIUS)
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((index, _)) = nearest {
        if let Some(o) = output {
            points[index][1] = o;
        }
        return Ok(CurvePickOutcome {
            channel,
            input,
            output: points[index][1],
            index,
            added: false,
            points,
        });
    }
    if points.len() >= CURVE_PICK_MAX_POINTS {
        return Err(format!(
            "{} curve already has {CURVE_PICK_MAX_POINTS} points; remove one first",
            channel.slug()
        ));
    }
    let x = input.clamp(CURVE_PICK_SELECT_RADIUS, 1.0 - CURVE_PICK_SELECT_RADIUS);
    let y = output
        .unwrap_or_else(|| ToneCurves::evaluate_channel(&points, x))
        .clamp(0.0, 1.0);
    let index = points
        .partition_point(|p| p[0] < x)
        .clamp(1, points.len() - 1);
    points.insert(index, [x, y]);
    Ok(CurvePickOutcome {
        channel,
        input,
        output: y,
        index,
        added: true,
        points,
    })
}

/// Convenience wrapper compiling `recipe` first (CLI / MCP).
pub fn pick_curve_point_for_recipe(
    recipe: &DevelopRecipe,
    raw: [f32; 3],
    channel: CurvePickChannel,
    output: Option<f32>,
) -> Result<CurvePickOutcome, String> {
    pick_curve_point(
        recipe,
        &CompiledRecipe::from_recipe(recipe),
        raw,
        channel,
        output,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graded() -> DevelopRecipe {
        let mut r = DevelopRecipe {
            exposure: 0.6,
            contrast: 0.2,
            ..DevelopRecipe::default()
        };
        r.levels.in_black = 0.02;
        r
    }

    #[test]
    fn pre_curve_sample_matches_pipeline_stage_and_lands_on_output() {
        let raw = [0.11, 0.09, 0.07];
        let mut recipe = graded();
        // Non-curve downstream stages must not leak into the pick.
        recipe.saturation = 0.4;
        let compiled = CompiledRecipe::from_recipe(&recipe);
        let pre = pre_curve_linear(&compiled, raw);
        // Independent reference: identity curves → Stage 6 output == its input.
        let mut flat = recipe.clone();
        flat.curves = ToneCurves::default();
        flat.hsl = DevelopRecipe::default().hsl;
        let reference = CompiledRecipe::from_recipe(&flat).evaluate_pre_advanced_color_linear(raw);
        for c in 0..3 {
            assert!(
                (pre[c] - reference[c]).abs() < 2e-3,
                "{pre:?} vs {reference:?}"
            );
        }

        let out = pick_curve_point(&recipe, &compiled, raw, CurvePickChannel::Red, Some(0.7))
            .expect("pick");
        assert!(out.added);
        assert_eq!(out.points.len(), 3);
        // After the pick the picked red value maps to 0.7 at the curve stage.
        let mut next = recipe.clone();
        out.patch().apply_to(&mut next, None).expect("patch");
        let mut probe = CompiledRecipe::from_recipe(&next);
        probe.wheels_active = false;
        probe.hsl_active = false;
        let after = probe.evaluate_pre_advanced_color_linear(raw);
        let red_out = after[0].powf(INV_GAMMA);
        assert!((red_out - 0.7).abs() < 2e-3, "red_out={red_out}");
    }

    #[test]
    fn default_output_is_identity_and_nearby_pick_selects() {
        let recipe = graded();
        let raw = [0.18, 0.18, 0.18];
        let a = pick_curve_point_for_recipe(&recipe, raw, CurvePickChannel::Luma, None).unwrap();
        assert!(a.added);
        assert!((a.output - a.input).abs() < 1e-4, "identity default");
        let mut next = recipe.clone();
        a.patch().apply_to(&mut next, None).unwrap();
        // Same pixel again → selects the existing point (no new point, no change).
        let b = pick_curve_point_for_recipe(&next, raw, CurvePickChannel::Luma, None).unwrap();
        assert!(!b.added);
        assert_eq!(b.index, a.index);
        assert_eq!(b.points, a.points);
        // With an explicit output the selected point moves vertically.
        let c = pick_curve_point_for_recipe(&next, raw, CurvePickChannel::Luma, Some(0.3)).unwrap();
        assert!(!c.added);
        assert!((c.points[c.index][1] - 0.3).abs() < 1e-6);
        assert!((c.points[c.index][0] - a.points[a.index][0]).abs() < 1e-6);
    }

    #[test]
    fn validation_and_point_limit() {
        let r = DevelopRecipe::default();
        let ch = CurvePickChannel::Rgb;
        assert!(pick_curve_point_for_recipe(&r, [f32::NAN, 0.1, 0.1], ch, None).is_err());
        assert!(pick_curve_point_for_recipe(&r, [0.1; 3], ch, Some(1.5)).is_err());
        assert!(pick_curve_point_for_recipe(&r, [0.1; 3], ch, Some(f32::INFINITY)).is_err());
        let mut full = r.clone();
        full.curves.rgb = (0..CURVE_PICK_MAX_POINTS)
            .map(|i| {
                let x = i as f32 / (CURVE_PICK_MAX_POINTS - 1) as f32;
                [x, x]
            })
            .collect();
        // A pick between points of a full curve is refused.
        let err = pick_curve_point_for_recipe(&full, [0.02, 0.02, 0.02], ch, None);
        assert!(err.is_err() || !err.unwrap().added);
        assert_eq!(
            CurvePickChannel::from_slug("G"),
            Some(CurvePickChannel::Green)
        );
        assert_eq!(CurvePickChannel::from_slug("x"), None);
    }
}
