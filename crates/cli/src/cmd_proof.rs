//! `rd preview --proof …` — soft-proofed previews (Capture One View → Proof Profile parity) and
//! `rd normalize` (Capture One Normalize tool).

use std::path::{Path, PathBuf};

use clap::Args;
use rune_editor_core::PhotoMeta;
use rune_editor_core::normalize::{normalize_white_balance, parse_target_rgb};
use rune_editor_decode::color_pick::sample_raw_patch_at_uv;
use rune_editor_decode::load_file_proxy;

use rune_editor_core::DevelopRecipe;
use rune_editor_core::soft_proof::{INK_LIMIT_RANGE_PCT, ProofProfile, SoftProofSettings};
use rune_editor_decode::ExportOptions;
use rune_editor_decode::LinearImage;
use rune_editor_decode::soft_proof_export::{ProofRenderStats, export_proofed_preview};
use serde_json::{Value, json};

use crate::cmd_smart::{PersistCtx, parse_xy, persist_change};
use crate::{CliError, RuntimeOpts, emit_ok, exit_code};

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

/// `rd normalize` — Capture One Normalize: neutralise (or match to `--target`) the colour at
/// `--at x,y` by solving White Balance temperature/tint through the real CPU pipeline.
#[derive(Args, Debug)]
pub struct NormalizeArgs {
    /// Photo whose sidecar recipe is updated.
    pub photo: PathBuf,
    /// Source colour position `x,y` (normalised 0..1, cropped output coordinates).
    #[arg(long)]
    pub at: String,
    /// Optional target colour `r,g,b` (display sRGB, `0..1` or `0..255`); default neutral grey.
    #[arg(long)]
    pub target: Option<String>,
    /// Eyedropper patch radius in source pixels (`0..=8`, default `2` → 5×5 average).
    #[arg(long, default_value_t = 2)]
    pub radius: i32,
    /// Skip optimistic revision checks when saving the sidecar.
    #[arg(long)]
    pub force: bool,
    /// Agent name recorded in sidecar history.
    #[arg(long, default_value = "rd-normalize")]
    pub agent: String,
}

pub fn cmd_normalize(args: NormalizeArgs, opts: &RuntimeOpts) -> Result<u8, CliError> {
    if !args.photo.is_file() {
        return Err(CliError::not_found(format!(
            "Photo does not exist: {}",
            args.photo.display()
        )));
    }
    let [x, y] = parse_xy(&args.at, "at")?;
    let target = args
        .target
        .as_deref()
        .map(parse_target_rgb)
        .transpose()
        .map_err(CliError::validation)?;
    if !(0..=8).contains(&args.radius) {
        return Err(CliError::validation("--radius must be within 0..=8"));
    }
    let mut meta = PhotoMeta::load_sidecar(&args.photo)?.unwrap_or_default();
    let ctx = PersistCtx {
        base_revision: meta.revision,
        force: args.force,
        agent: &args.agent,
        opts,
    };
    let before = meta.recipe.clone();
    let img = load_file_proxy(&args.photo, Some(1024))?;
    let raw = sample_raw_patch_at_uv(&img, x, y, &before, args.radius)
        .ok_or_else(|| CliError::validation(format!("No image data at --at {x},{y}")))?;
    let result = normalize_white_balance(raw, &before, target).ok_or_else(|| {
        CliError::validation("The sampled colour is too dark (or invalid) to normalise")
    })?;
    result
        .patch
        .apply_to(&mut meta.recipe, Some([img.width, img.height]))?;
    let diffs = persist_change(
        &args.photo,
        &mut meta,
        before,
        "rd normalize".to_owned(),
        &ctx,
    )?;
    emit_ok(
        opts,
        "normalize",
        json!({
            "path": args.photo,
            "at": [x, y],
            "revision": meta.revision,
            "normalize": result,
            "changed": diffs,
        }),
        &format!(
            "Normalized {} at {x:.3},{y:.3}: temperature {:+.3} → {:+.3}, tint {:+.3} → {:+.3} (residual {:.4}{})",
            args.photo.display(),
            result.temperature_before,
            result.temperature_after,
            result.tint_before,
            result.tint_after,
            result.residual,
            if result.clamped {
                ", clamped at WB bounds"
            } else {
                ""
            }
        ),
    );
    Ok(exit_code::OK)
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

    fn opts() -> RuntimeOpts {
        RuntimeOpts {
            format: crate::ResolvedFormat::Json,
            dry_run: false,
            quiet: true,
            verbose: false,
            backend: crate::BackendMode::Cpu,
        }
    }

    #[test]
    fn normalize_command_neutralises_a_warm_cast_and_persists() {
        let dir = std::env::temp_dir().join(format!("rune_cli_normalize_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let photo = dir.join("cast.png");
        // Flat warm-cast grey card (encoded sRGB ≈ 0.50/0.46/0.42).
        image::RgbImage::from_pixel(64, 48, image::Rgb([128, 117, 107]))
            .save(&photo)
            .unwrap();
        let args = |at: &str, target: Option<&str>| NormalizeArgs {
            photo: photo.clone(),
            at: at.to_owned(),
            target: target.map(str::to_owned),
            radius: 2,
            force: false,
            agent: "test".to_owned(),
        };
        assert!(cmd_normalize(args("1.5,0.5", None), &opts()).is_err());
        assert!(cmd_normalize(args("0.5,0.5", Some("0,0,0")), &opts()).is_err());
        assert_eq!(
            cmd_normalize(args("0.5,0.5", None), &opts()).unwrap(),
            exit_code::OK
        );
        let meta = PhotoMeta::load_sidecar(&photo).unwrap().unwrap();
        assert!(
            meta.recipe.temperature < -0.05,
            "{}",
            meta.recipe.temperature
        );
        assert_eq!(meta.recipe.wb_preset, rune_editor_core::WbPreset::Custom);
        assert!(meta.history.len() == 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
