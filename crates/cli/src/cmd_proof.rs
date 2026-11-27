//! `rd preview --proof …` — soft-proofed previews (Capture One View → Proof Profile parity) and
//! `rd normalize` (Capture One Normalize tool).

use std::path::Path;

use rune_editor_core::DevelopRecipe;
use rune_editor_core::soft_proof::{INK_LIMIT_RANGE_PCT, ProofProfile, SoftProofSettings};
use rune_editor_decode::ExportOptions;
use rune_editor_decode::LinearImage;
use rune_editor_decode::soft_proof_export::{ProofRenderStats, export_proofed_preview};
use serde_json::{Value, json};

use crate::CliError;

/// Resolves `--proof <slug> [--gamut-warning] [--ink-limit <pct>]` into settings (`None` when
/// no proof / `off` was requested).
pub fn parse_proof_flags(
    proof: Option<&str>,
    gamut_warning: bool,
    ink_limit: Option<f32>,
) -> Result<Option<SoftProofSettings>, CliError> {
    let Some(slug) = proof else {
        if gamut_warning || ink_limit.is_some() {
            return Err(CliError::validation(
                "`--gamut-warning` / `--ink-limit` require `--proof <srgb|display-p3|adobe-rgb|cmyk>`",
            ));
        }
        return Ok(None);
    };
    let profile = ProofProfile::from_slug(slug).ok_or_else(|| {
        CliError::validation(format!(
            "Unknown --proof '{slug}'. Valid: off, srgb, display-p3, adobe-rgb, cmyk"
        ))
    })?;
    let ink_limit_pct = ink_limit.unwrap_or(rune_editor_core::soft_proof::DEFAULT_INK_LIMIT_PCT);
    if !ink_limit_pct.is_finite()
        || !(INK_LIMIT_RANGE_PCT.0..=INK_LIMIT_RANGE_PCT.1).contains(&ink_limit_pct)
    {
        return Err(CliError::validation(format!(
            "--ink-limit must be within {}..={}",
            INK_LIMIT_RANGE_PCT.0, INK_LIMIT_RANGE_PCT.1
        )));
    }
    if profile == ProofProfile::Off {
        return Ok(None);
    }
    Ok(Some(SoftProofSettings {
        profile,
        gamut_warning,
        ink_limit_pct,
    }))
}

/// Writes the proofed preview through the shared CPU export path (atomic, guard_not_source).
pub fn write_proofed_preview(
    img: &LinearImage,
    recipe: &DevelopRecipe,
    out: &Path,
    options: &ExportOptions,
    proof: &SoftProofSettings,
) -> Result<ProofRenderStats, CliError> {
    Ok(export_proofed_preview(img, recipe, out, options, proof)?)
}

/// JSON block reported by `rd preview --proof`.
pub fn proof_json(proof: &SoftProofSettings, stats: &ProofRenderStats) -> Value {
    json!({
        "profile": proof.profile.slug(),
        "gamut_warning": proof.gamut_warning,
        "ink_limit_pct": proof.ink_limit_pct,
        "out_of_gamut_pct": (stats.out_of_gamut_pct * 100.0).round() / 100.0,
        "viewer_only": true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proof_flags_validate() {
        assert!(parse_proof_flags(None, false, None).unwrap().is_none());
        assert!(
            parse_proof_flags(Some("off"), false, None)
                .unwrap()
                .is_none()
        );
        assert!(parse_proof_flags(None, true, None).is_err());
        assert!(parse_proof_flags(Some("lab"), false, None).is_err());
        assert!(parse_proof_flags(Some("cmyk"), false, Some(10.0)).is_err());
        let p = parse_proof_flags(Some("adobe-rgb"), true, None)
            .unwrap()
            .unwrap();
        assert_eq!(p.profile, ProofProfile::AdobeRgb);
        assert!(p.gamut_warning);
    }
}
