//! MCP soft-proof arguments for `rune_preview_photo` (`proof`, `gamut_warning`, `ink_limit_pct`)
//! and the `rune_edit_photo` `normalize` argument (Capture One Normalize). All inputs are untrusted and bounds-checked.

use rune_editor_core::soft_proof::{INK_LIMIT_RANGE_PCT, ProofProfile, SoftProofSettings};
use rune_editor_decode::LinearImage;
use rune_editor_decode::soft_proof_export::{ProofRenderStats, proofed_preview_jpeg_vec};
use serde_json::{Value, json};

use crate::protocol::tool_err;

fn invalid(msg: impl Into<String>) -> Value {
    tool_err("VALIDATION_ERROR", msg, None)
}

/// Parses `proof` (`"srgb" | "display-p3" | "adobe-rgb" | "cmyk" | "off"`), `gamut_warning`
/// (bool, default `false`) and `ink_limit_pct` (`150..=400`, default `240`). Returns `None` when
/// no proof is requested (or `proof: "off"`).
pub(crate) fn parse_proof_args(args: &Value) -> Result<Option<SoftProofSettings>, Value> {
    let Some(raw) = args.get("proof") else {
        if args.get("gamut_warning").is_some() || args.get("ink_limit_pct").is_some() {
            return Err(invalid(
                "`gamut_warning` / `ink_limit_pct` require `proof` (srgb, display-p3, adobe-rgb, cmyk).",
            ));
        }
        return Ok(None);
    };
    let slug = raw
        .as_str()
        .ok_or_else(|| invalid("`proof` must be a string"))?;
    if slug.len() > 32 {
        return Err(invalid("`proof` is too long"));
    }
    let profile = ProofProfile::from_slug(slug).ok_or_else(|| {
        invalid(format!(
            "Unknown proof profile '{slug}'. Valid: off, srgb, display-p3, adobe-rgb, cmyk"
        ))
    })?;
    let gamut_warning = match args.get("gamut_warning") {
        None => false,
        Some(v) => v
            .as_bool()
            .ok_or_else(|| invalid("`gamut_warning` must be a boolean"))?,
    };
    let ink_limit_pct = match args.get("ink_limit_pct") {
        None => rune_editor_core::soft_proof::DEFAULT_INK_LIMIT_PCT,
        Some(v) => {
            let n = v
                .as_f64()
                .filter(|n| n.is_finite())
                .ok_or_else(|| invalid("`ink_limit_pct` must be a number"))?
                as f32;
            if !(INK_LIMIT_RANGE_PCT.0..=INK_LIMIT_RANGE_PCT.1).contains(&n) {
                return Err(invalid(format!(
                    "`ink_limit_pct` must be within {}..={}",
                    INK_LIMIT_RANGE_PCT.0, INK_LIMIT_RANGE_PCT.1
                )));
            }
            n
        }
    };
    if profile == ProofProfile::Off {
        return Ok(None);
    }
    Ok(Some(SoftProofSettings {
        profile,
        gamut_warning,
        ink_limit_pct,
    }))
}

/// Renders the proofed inline JPEG through the shared CPU export path.
pub(crate) fn render_proofed_jpeg(
    img: &LinearImage,
    recipe: &rune_editor_core::DevelopRecipe,
    max_edge: u32,
    quality: u8,
    proof: &SoftProofSettings,
) -> Result<(Vec<u8>, ProofRenderStats), Value> {
    proofed_preview_jpeg_vec(img, recipe, max_edge, quality, proof)
        .map_err(|e| tool_err("RENDER_FAILED", e.to_string(), None))
}

/// Structured `proof` block for the tool result.
pub(crate) fn proof_json(proof: &SoftProofSettings, stats: &ProofRenderStats) -> Value {
    json!({
        "profile": proof.profile.slug(),
        "gamut_warning": proof.gamut_warning,
        "ink_limit_pct": proof.ink_limit_pct,
        "out_of_gamut_pct": (stats.out_of_gamut_pct * 100.0).round() / 100.0,
        "viewer_only": true,
    })
}

/// Appends the soft-proof properties to the `rune_preview_photo` input schema.
pub(crate) fn with_proof_properties(mut schema: Value) -> Value {
    if let Some(props) = schema.get_mut("properties").and_then(Value::as_object_mut) {
        for (k, v) in proof_schema_properties() {
            props.insert(k.to_owned(), v);
        }
    }
    schema
}

fn proof_schema_properties() -> [(&'static str, Value); 3] {
    [
        (
            "proof",
            json!({
                "type": "string",
                "enum": ["off", "srgb", "display-p3", "adobe-rgb", "cmyk"],
                "description": "Soft proof (viewer-only simulation, never changes the recipe/exports): renders the preview as it would look in the given output space. `cmyk` is a naive full-GCR print simulation with ink limit, paper white and impure inks."
            }),
        ),
        (
            "gamut_warning",
            json!({ "type": "boolean", "default": false, "description": "With `proof`: paints pixels outside the proof gamut magenta and reports `proof.out_of_gamut_pct`." }),
        ),
        (
            "ink_limit_pct",
            json!({ "type": "number", "minimum": 150, "maximum": 400, "default": 240, "description": "CMYK total ink (area coverage) limit in percent for `proof: \"cmyk\"`." }),
        ),
    ]
}

/// JSON schema for the `rune_edit_photo` `normalize` argument.
pub(crate) fn normalize_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["at"],
        "description": "Capture One Normalize: neutralise the colour at normalised cropped-output `at: [x, y]` (or match it to `target: [r, g, b]` display sRGB 0..1 / 0..255) by solving WB temperature/tint through the real develop pipeline.",
        "properties": {
            "at": { "type": "array", "items": { "type": "number", "minimum": 0.0, "maximum": 1.0 }, "minItems": 2, "maxItems": 2 },
            "target": { "type": "array", "items": { "type": "number", "minimum": 0.0, "maximum": 255.0 }, "minItems": 3, "maxItems": 3 },
            "radius": { "type": "integer", "minimum": 0, "maximum": 8, "default": 2, "description": "Eyedropper patch radius in source pixels." }
        }
    })
}

/// Applies `rune_edit_photo` `normalize` (`{at: [x, y], target?: [r, g, b], radius?: 0..=8}`).
pub(crate) fn apply_mcp_normalize(
    args: &Value,
    img: &LinearImage,
    recipe: &mut rune_editor_core::DevelopRecipe,
) -> Result<(), Value> {
    use rune_editor_core::normalize::{normalize_target_rgb, normalize_white_balance};
    let Some(n) = args.get("normalize") else {
        return Ok(());
    };
    let err = |m: &str| invalid(format!("`normalize`: {m}"));
    let obj = n.as_object().ok_or_else(|| err("must be an object"))?;
    if let Some(k) = obj
        .keys()
        .find(|k| !["at", "target", "radius"].contains(&k.as_str()))
    {
        return Err(err(&format!("unknown field `{k}`")));
    }
    let nums = |v: &Value, len: usize| -> Option<Vec<f32>> {
        let a = v.as_array()?;
        if a.len() != len {
            return None;
        }
        a.iter()
            .map(|x| x.as_f64().map(|f| f as f32).filter(|f| f.is_finite()))
            .collect()
    };
    let at = obj
        .get("at")
        .and_then(|v| nums(v, 2))
        .filter(|a| a.iter().all(|c| (0.0..=1.0).contains(c)))
        .ok_or_else(|| err("`at` must be [x, y] within 0..=1"))?;
    let target = match obj.get("target") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let t = nums(v, 3).ok_or_else(|| err("`target` must be [r, g, b]"))?;
            Some(normalize_target_rgb([t[0], t[1], t[2]]).map_err(|e| err(&e))?)
        }
    };
    let radius = match obj.get("radius") {
        None | Some(Value::Null) => 2,
        Some(v) => {
            v.as_i64()
                .filter(|r| (0..=8).contains(r))
                .ok_or_else(|| err("`radius` must be an integer within 0..=8"))? as i32
        }
    };
    let raw =
        rune_editor_decode::color_pick::sample_raw_patch_at_uv(img, at[0], at[1], recipe, radius)
            .ok_or_else(|| err("no image data at `at`"))?;
    let result = normalize_white_balance(raw, recipe, target)
        .ok_or_else(|| err("the sampled colour is too dark (or invalid) to normalise"))?;
    result
        .patch
        .apply_to(recipe, None)
        .map_err(|e| err(&e.to_string()))?;
    if result.patch != rune_editor_core::RecipePatch::default() {
        recipe.preset_name = None;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_bounds_proof_arguments() {
        assert_eq!(parse_proof_args(&json!({})).unwrap(), None);
        assert_eq!(parse_proof_args(&json!({"proof": "off"})).unwrap(), None);
        let p = parse_proof_args(
            &json!({"proof": "cmyk", "gamut_warning": true, "ink_limit_pct": 300}),
        )
        .unwrap()
        .unwrap();
        assert_eq!(p.profile, ProofProfile::Cmyk);
        assert!(p.gamut_warning);
        assert_eq!(p.ink_limit_pct, 300.0);
        for bad in [
            json!({"proof": "lab"}),
            json!({"proof": 3}),
            json!({"proof": "cmyk", "ink_limit_pct": 9000}),
            json!({"proof": "cmyk", "ink_limit_pct": "x"}),
            json!({"proof": "cmyk", "gamut_warning": "yes"}),
            json!({"gamut_warning": true}),
            json!({"proof": "x".repeat(64)}),
        ] {
            assert!(parse_proof_args(&bad).is_err(), "{bad}");
        }
    }

    fn cast_image() -> LinearImage {
        let mut rgba = Vec::new();
        for _ in 0..(16 * 16) {
            for v in [0.21_f32, 0.18, 0.15, 1.0] {
                rgba.push(half::f16::from_f32(v));
            }
        }
        LinearImage {
            width: 16,
            height: 16,
            rgba16f: rgba,
            histogram_proxy: vec![[0.18; 3]],
            display_name: "cast".to_owned(),
            source_path: None,
            format_label: "TEST".to_owned(),
            exif: None,
            camera_calibration: None,
        }
    }

    #[test]
    fn normalize_argument_neutralises_and_validates() {
        let img = cast_image();
        let mut recipe = rune_editor_core::DevelopRecipe::default();
        apply_mcp_normalize(&json!({"normalize": {"at": [0.5, 0.5]}}), &img, &mut recipe).unwrap();
        assert!(
            recipe.temperature < -0.05,
            "warm cast cools: {}",
            recipe.temperature
        );
        let dev = rune_editor_core::normalize::develop_display_linear([0.21, 0.18, 0.15], &recipe);
        assert!((dev[0] - dev[2]).abs() < 0.01, "{dev:?}");
        for bad in [
            json!({"normalize": {"at": [2.0, 0.5]}}),
            json!({"normalize": {"at": [0.5]}}),
            json!({"normalize": {"at": [0.5, 0.5], "target": [0, 0, 0]}}),
            json!({"normalize": {"at": [0.5, 0.5], "radius": 99}}),
            json!({"normalize": {"at": [0.5, 0.5], "bogus": 1}}),
            json!({"normalize": "x"}),
        ] {
            let mut r = rune_editor_core::DevelopRecipe::default();
            assert!(apply_mcp_normalize(&bad, &img, &mut r).is_err(), "{bad}");
        }
    }
}
