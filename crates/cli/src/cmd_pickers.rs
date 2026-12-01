//! `dr curve pick` — Capture One "Pick Curve Point" eyedropper (2026-11 parity wave 3).

use std::path::PathBuf;

use clap::Subcommand;
use darkrune_core::{
    PhotoMeta,
    curve_pick::{CurvePickChannel, pick_curve_point_for_recipe},
};
use darkrune_decode::{load_file_proxy, sample_raw_linear_rgb_at_uv};
use serde_json::json;

use crate::cmd_smart::{PersistCtx, parse_xy, persist_change};
use crate::{CliError, RuntimeOpts, emit_ok, exit_code};

#[derive(Debug, Subcommand)]
pub enum CurveCmd {
    /// Add (or select, when one is within 0.025) a curve point at the curve-stage input of the
    /// pixel at normalised `--at x,y` (cropped output coordinates), mapping it to `--output`.
    Pick {
        photo: PathBuf,
        /// Eyedropper position `x,y` within 0..=1.
        #[arg(long)]
        at: String,
        /// Curve tab: `rgb`, `luma`, `r`, `g`, `b`.
        #[arg(long, default_value = "luma")]
        channel: String,
        /// Output value (`0..=1`) for the picked input; default keeps the curve (identity).
        #[arg(long)]
        output: Option<f32>,
        /// Skip optimistic revision checks when saving the sidecar.
        #[arg(long)]
        force: bool,
        /// Agent name recorded in sidecar history.
        #[arg(long, default_value = "dr-curve")]
        agent: String,
    },
}

pub fn cmd_curve(cmd: CurveCmd, opts: &RuntimeOpts) -> Result<u8, CliError> {
    let CurveCmd::Pick {
        photo,
        at,
        channel,
        output,
        force,
        agent,
    } = cmd;
    if !photo.is_file() {
        return Err(CliError::not_found(format!(
            "Photo does not exist: {}",
            photo.display()
        )));
    }
    let channel = CurvePickChannel::from_slug(&channel).ok_or_else(|| {
        CliError::validation(format!(
            "Unknown --channel '{channel}'. Valid: {}",
            CurvePickChannel::SLUGS
        ))
    })?;
    let [x, y] = parse_xy(&at, "at")?;
    let mut meta = PhotoMeta::load_sidecar(&photo)?.unwrap_or_default();
    let ctx = PersistCtx {
        base_revision: meta.revision,
        force,
        agent: &agent,
        opts,
    };
    let before = meta.recipe.clone();
    let img = load_file_proxy(&photo, Some(1024))?;
    let raw = sample_raw_linear_rgb_at_uv(&img, x, y, &before);
    let outcome =
        pick_curve_point_for_recipe(&before, raw, channel, output).map_err(CliError::validation)?;
    outcome
        .patch()
        .apply_to(&mut meta.recipe, Some([img.width, img.height]))?;
    let diffs = persist_change(
        &photo,
        &mut meta,
        before,
        format!("dr curve pick ({})", channel.slug()),
        &ctx,
    )?;
    emit_ok(
        opts,
        "curve.pick",
        json!({
            "path": photo,
            "revision": meta.revision,
            "pick": outcome,
            "changed": diffs,
        }),
        &format!(
            "{} curve point {} at input {:.3} → {:.3} on {}",
            channel.slug(),
            if outcome.added { "added" } else { "selected" },
            outcome.input,
            outcome.output,
            photo.display()
        ),
    );
    Ok(exit_code::OK)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts() -> RuntimeOpts {
        RuntimeOpts {
            format: crate::ResolvedFormat::Json,
            dry_run: false,
            quiet: true,
            verbose: false,
            backend: crate::BackendMode::Cpu,
        }
    }

    fn write_gradient(path: &std::path::Path) {
        let img = image::RgbImage::from_fn(64, 32, |x, _| {
            let v = (x * 4).min(255) as u8;
            image::Rgb([v, v, v])
        });
        img.save(path).expect("png");
    }

    #[test]
    fn dr_curve_pick_adds_then_selects() {
        let dir =
            std::env::temp_dir().join(format!("darkrune_cli_curve_pick_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let photo = dir.join("grad.png");
        write_gradient(&photo);
        let pick = |at: &str, channel: &str, output: Option<f32>| CurveCmd::Pick {
            photo: photo.clone(),
            at: at.to_owned(),
            channel: channel.to_owned(),
            output,
            force: false,
            agent: "test".to_owned(),
        };
        assert_eq!(
            cmd_curve(pick("0.5,0.5", "luma", Some(0.6)), &opts()).expect("pick"),
            exit_code::OK
        );
        let meta = PhotoMeta::load_sidecar(&photo).unwrap().unwrap();
        assert_eq!(meta.recipe.curves.luma.len(), 3);
        assert!((meta.recipe.curves.luma[1][1] - 0.6).abs() < 1e-5);
        // Same spot → selects (no new point); default output keeps the point.
        cmd_curve(pick("0.5,0.5", "luma", None), &opts()).expect("select");
        let meta = PhotoMeta::load_sidecar(&photo).unwrap().unwrap();
        assert_eq!(meta.recipe.curves.luma.len(), 3);
        // Validation: bad coords / channel / output.
        assert!(cmd_curve(pick("1.5,0.5", "luma", None), &opts()).is_err());
        assert!(cmd_curve(pick("NaN,0.5", "luma", None), &opts()).is_err());
        assert!(cmd_curve(pick("0.5,0.5", "cmyk", None), &opts()).is_err());
        assert!(cmd_curve(pick("0.2,0.5", "r", Some(2.0)), &opts()).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
