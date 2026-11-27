//! MCP `rune_edit_photo` picker arguments (2026-11 parity wave 3): `curve_pick`
//! (Capture One "Pick Curve Point"). All inputs are untrusted and strictly bounds-checked.

use rune_editor_core::DevelopRecipe;
use rune_editor_core::curve_pick::{CurvePickChannel, pick_curve_point_for_recipe};
use rune_editor_decode::{LinearImage, sample_raw_linear_rgb_at_uv};
use serde_json::{Map, Value, json};

use crate::protocol::tool_err;

fn invalid(arg: &str, msg: &str) -> Value {
    tool_err("VALIDATION_ERROR", format!("`{arg}`: {msg}"), None)
}

/// Parses a strict `[x, y]` within `0..=1` (finite numbers only).
pub(crate) fn parse_unit_xy(v: Option<&Value>, arg: &str) -> Result<[f32; 2], Value> {
    let bad = || invalid(arg, "`at` must be [x, y] within 0..=1");
    let Some(Value::Array(a)) = v else {
        return Err(bad());
    };
    if a.len() != 2 {
        return Err(bad());
    }
    let x = a[0]
        .as_f64()
        .filter(|f| f.is_finite() && (0.0..=1.0).contains(f));
    let y = a[1]
        .as_f64()
        .filter(|f| f.is_finite() && (0.0..=1.0).contains(f));
    match (x, y) {
        (Some(x), Some(y)) => Ok([x as f32, y as f32]),
        _ => Err(bad()),
    }
}

fn object<'a>(v: &'a Value, arg: &str, allowed: &[&str]) -> Result<&'a Map<String, Value>, Value> {
    let obj = v
        .as_object()
        .ok_or_else(|| invalid(arg, "must be an object"))?;
    if let Some(k) = obj.keys().find(|k| !allowed.contains(&k.as_str())) {
        return Err(invalid(arg, &format!("unknown field `{k}`")));
    }
    Ok(obj)
}

pub(crate) fn curve_pick_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["at"],
        "description": "Tone Curve eyedropper (Capture One Pick Curve Point): adds (or selects, within 0.025) a point on `channel` at the curve-stage input of the pixel at normalised cropped-output `at`, mapped to `output` (default: on the current curve = identity when flat). Max 12 points per channel.",
        "properties": {
            "at": { "type": "array", "items": { "type": "number", "minimum": 0.0, "maximum": 1.0 }, "minItems": 2, "maxItems": 2 },
            "channel": { "type": "string", "enum": ["rgb", "luma", "r", "g", "b"], "default": "luma" },
            "output": { "type": "number", "minimum": 0.0, "maximum": 1.0 }
        }
    })
}

/// Applies MCP `curve_pick` to `recipe`.
pub(crate) fn apply_mcp_curve_pick(
    args: &Value,
    img: &LinearImage,
    recipe: &mut DevelopRecipe,
) -> Result<(), Value> {
    const ARG: &str = "curve_pick";
    let Some(v) = args.get(ARG) else {
        return Ok(());
    };
    let obj = object(v, ARG, &["at", "channel", "output"])?;
    let [x, y] = parse_unit_xy(obj.get("at"), ARG)?;
    let channel = match obj.get("channel") {
        None | Some(Value::Null) => CurvePickChannel::Luma,
        Some(Value::String(s)) if s.len() <= 8 => CurvePickChannel::from_slug(s)
            .ok_or_else(|| invalid(ARG, "`channel` must be rgb, luma, r, g or b"))?,
        Some(_) => return Err(invalid(ARG, "`channel` must be rgb, luma, r, g or b")),
    };
    let output = match obj.get("output") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_f64()
                .filter(|f| f.is_finite() && (0.0..=1.0).contains(f))
                .ok_or_else(|| invalid(ARG, "`output` must be a number within 0..=1"))?
                as f32,
        ),
    };
    let raw = sample_raw_linear_rgb_at_uv(img, x, y, recipe);
    let outcome =
        pick_curve_point_for_recipe(recipe, raw, channel, output).map_err(|e| invalid(ARG, &e))?;
    outcome
        .patch()
        .apply_to(recipe, None)
        .map_err(|e| invalid(ARG, &e.to_string()))?;
    recipe.preset_name = None;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use half::f16;

    fn gray_image(v: f32) -> LinearImage {
        let (w, h) = (8u32, 8u32);
        let mut px = vec![f16::from_f32(v); (w * h * 4) as usize];
        for a in px.iter_mut().skip(3).step_by(4) {
            *a = f16::from_f32(1.0);
        }
        LinearImage {
            width: w,
            height: h,
            rgba16f: px,
            histogram_proxy: Vec::new(),
            display_name: "gray".to_owned(),
            source_path: None,
            format_label: "test".to_owned(),
            exif: None,
            camera_calibration: None,
        }
    }

    #[test]
    fn curve_pick_arg_adds_point_and_rejects_bad_input() {
        let img = gray_image(0.18);
        let mut r = DevelopRecipe::default();
        let args = json!({ "curve_pick": { "at": [0.5, 0.5], "channel": "rgb", "output": 0.55 } });
        apply_mcp_curve_pick(&args, &img, &mut r).expect("ok");
        assert_eq!(r.curves.rgb.len(), 3);
        assert!((r.curves.rgb[1][1] - 0.55).abs() < 1e-5);
        assert!(apply_mcp_curve_pick(&json!({}), &img, &mut r).is_ok());
        for bad in [
            json!({ "curve_pick": { "at": [1.5, 0.5] } }),
            json!({ "curve_pick": { "at": [0.5] } }),
            json!({ "curve_pick": { "at": "0.5,0.5" } }),
            json!({ "curve_pick": { "at": [0.5, 0.5], "channel": "cmyk" } }),
            json!({ "curve_pick": { "at": [0.5, 0.5], "output": 1.2 } }),
            json!({ "curve_pick": { "at": [0.5, 0.5], "extra": 1 } }),
            json!({ "curve_pick": [0.5, 0.5] }),
        ] {
            let before = r.clone();
            assert!(apply_mcp_curve_pick(&bad, &img, &mut r).is_err(), "{bad}");
            assert_eq!(r, before, "rejected input must not mutate");
        }
    }
}
