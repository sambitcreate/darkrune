//! MCP soft-proof arguments for `rune_preview_photo` (`proof`, `gamut_warning`, `ink_limit_pct`)
//! and the `rune_normalize_color` tool. All inputs are untrusted and bounds-checked.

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
}
