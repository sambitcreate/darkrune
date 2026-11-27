//! `rd smart` — Capture One-style Smart Adjustments (match exposure / WB to a reference photo).

use std::path::{Path, PathBuf};

use clap::{Args, Subcommand};
use rayon::prelude::*;
use rune_editor_core::{
    DevelopRecipe, EditActor, PhotoMeta, RecipePatch,
    auto_adjust::{
        AnalysisImage, AutoAdjustOutcome, AutoAdjustSettings, AutoTool, LevelsPickChannel,
        LevelsPickRequest, levels_from_picks, parse_auto_tools, resolve_auto_modes, run_auto_tools,
    },
    recipe_field_diffs,
    smart::{SmartAdjustOptions, SmartReference, smart_match, smart_reference},
    temperature_to_kelvin,
};
use rune_editor_decode::{load_file_proxy, sample_raw_linear_rgb_at_uv};
use serde_json::{Value, json};

use crate::{CliError, RuntimeOpts, emit_ok, exit_code};

/// Runs `rd edit --auto …` modes on `img` (configurable `all` via `--auto-tools` or
/// `settings.json → auto_adjust`) and applies the resulting patch to `recipe`.
pub fn apply_cli_auto(
    recipe: &mut DevelopRecipe,
    modes: &[String],
    auto_tools: &[String],
    img: &rune_editor_decode::LinearImage,
    src_dims: Option<[u32; 2]>,
) -> Result<AutoAdjustOutcome, CliError> {
    let settings = AutoAdjustSettings::load();
    let all_tools = if auto_tools.is_empty() {
        settings.tools.clone()
    } else {
        parse_auto_tools(auto_tools).map_err(CliError::validation)?
    };
    let tools = resolve_auto_modes(modes, &all_tools).map_err(CliError::validation)?;
    let analysis = AnalysisImage {
        width: img.width,
        height: img.height,
        rgba16f: &img.rgba16f,
    };
    let outcome = run_auto_tools(
        &tools,
        &img.histogram_proxy,
        Some(&analysis),
        recipe,
        &settings,
    );
    outcome.patch.apply_to(recipe, src_dims)?;
    if !outcome.applied.is_empty() {
        recipe.preset_name = None;
    }
    Ok(outcome)
}

/// Maximum number of target photos per `rd smart` invocation (bounds memory & runtime).
pub const MAX_SMART_TARGETS: usize = 2000;

#[derive(Args, Debug)]
pub struct SmartArgs {
    /// Reference photo whose developed brightness (and neutral balance with `--wb`) is matched.
    #[arg(long)]
    pub reference: PathBuf,
    /// Target photos or folders to adjust (the reference itself is skipped).
    #[arg(required = true)]
    pub targets: Vec<PathBuf>,
    /// Also match white balance (temperature / tint) to the reference's neutral balance.
    #[arg(long)]
    pub wb: bool,
    /// Do not match exposure (use with `--wb` to match white balance only).
    #[arg(long)]
    pub no_exposure: bool,
    /// Cap on the absolute exposure change per photo in stops.
    #[arg(long)]
    pub max_delta: Option<f32>,
    /// Recurse into subdirectories when folders are passed.
    #[arg(short, long)]
    pub recursive: bool,
    /// Skip optimistic revision checks when saving sidecars.
    #[arg(long)]
    pub force: bool,
    /// Agent name recorded in sidecar history.
    #[arg(long, default_value = "rd-smart")]
    pub agent: String,
}

pub fn cmd_smart(
    args: SmartArgs,
    targets: Vec<PathBuf>,
    opts: &RuntimeOpts,
) -> Result<u8, CliError> {
    if args.no_exposure && !args.wb {
        return Err(CliError::validation(
            "Nothing to match: `--no-exposure` requires `--wb`.",
        ));
    }
    if let Some(cap) = args.max_delta
        && (!cap.is_finite() || !(0.0..=10.0).contains(&cap))
    {
        return Err(CliError::validation(format!(
            "--max-delta must be within 0.0..=10.0 stops (got {cap})"
        )));
    }
    if !args.reference.is_file() {
        return Err(CliError::not_found(format!(
            "Reference photo does not exist: {}",
            args.reference.display()
        )));
    }
    let ref_canon = args.reference.canonicalize().ok();
    let targets: Vec<PathBuf> = targets
        .into_iter()
        .filter(|t| t.canonicalize().ok() != ref_canon)
        .collect();
    if targets.is_empty() {
        return Err(CliError::not_found(
            "No supported target photos (other than the reference) for `rd smart`.",
        ));
    }
    if targets.len() > MAX_SMART_TARGETS {
        return Err(CliError::validation(format!(
            "`rd smart` accepts at most {MAX_SMART_TARGETS} targets (got {})",
            targets.len()
        )));
    }

    let ref_recipe = PhotoMeta::load_sidecar(&args.reference)?
        .unwrap_or_default()
        .recipe;
    let ref_proxy = load_file_proxy(&args.reference, Some(320))?;
    let reference = smart_reference(&ref_proxy.histogram_proxy, &ref_recipe).ok_or_else(|| {
        CliError::validation("Reference photo has too few usable midtone samples to match.")
    })?;
    if args.wb && reference.neutral_balance.is_none() {
        return Err(CliError::validation(
            "Reference photo has no usable neutral samples for `--wb` matching.",
        ));
    }

    let smart_opts = SmartAdjustOptions {
        exposure: !args.no_exposure,
        white_balance: args.wb,
        max_exposure_delta: args.max_delta,
    };

    let results: Vec<Result<Value, (PathBuf, CliError)>> = targets
        .par_iter()
        .map(|t| smart_one(t, &reference, smart_opts, &args, opts).map_err(|e| (t.clone(), e)))
        .collect();

    let mut items = Vec::with_capacity(results.len());
    let mut failed = 0usize;
    for r in results {
        match r {
            Ok(v) => items.push(v),
            Err((path, e)) => {
                failed += 1;
                items.push(json!({ "path": path, "error": e.message }));
            }
        }
    }

    let human = format!(
        "{} {} photo(s) to {} ({failed} failed).",
        if opts.dry_run {
            "[dry-run] Would match"
        } else {
            "Matched"
        },
        items.len() - failed,
        args.reference.display()
    );
    emit_ok(
        opts,
        "smart",
        json!({
            "reference": {
                "path": args.reference,
                "ev_rel_18pct": reference.ev_rel_18pct,
                "neutral_balance": reference.neutral_balance,
                "samples": reference.samples,
            },
            "match": { "exposure": smart_opts.exposure, "white_balance": smart_opts.white_balance },
            "total": items.len(),
            "succeeded": items.len() - failed,
            "failed": failed,
            "items": items,
        }),
        &human,
    );
    Ok(if failed == 0 {
        exit_code::OK
    } else {
        exit_code::PARTIAL_OR_ASSERT
    })
}

fn smart_one(
    path: &Path,
    reference: &SmartReference,
    smart_opts: SmartAdjustOptions,
    args: &SmartArgs,
    opts: &RuntimeOpts,
) -> Result<Value, CliError> {
    let mut meta = PhotoMeta::load_sidecar(path)?.unwrap_or_default();
    let base_revision = meta.revision;
    let before = meta.recipe.clone();
    let proxy = load_file_proxy(path, Some(320))?;
    let m = smart_match(reference, &proxy.histogram_proxy, &meta.recipe, smart_opts)
        .ok_or_else(|| CliError::validation("Too few usable midtone samples to match."))?;

    m.patch
        .apply_to(&mut meta.recipe, Some([proxy.width, proxy.height]))?;
    meta.recipe = meta.recipe.sanitized();
    let diffs = recipe_field_diffs(&before, &meta.recipe);
    if !diffs.is_empty() {
        meta.recipe.preset_name = None;
    }
    if !opts.dry_run && !diffs.is_empty() {
        meta.push_history(
            EditActor::Agent {
                name: args.agent.clone(),
                job_id: None,
            },
            format!("rd smart: matched {}", args.reference.display()),
            diffs.clone(),
            Some(before),
        );
        let expected = if args.force || base_revision == 0 {
            None
        } else {
            Some(base_revision)
        };
        meta.save_sidecar_checked_in_place(path, expected)?;
    }
    Ok(json!({
        "path": path,
        "sidecar": DevelopRecipe::sidecar_path_for(path),
        "revision": meta.revision,
        "exposure": { "before": m.exposure_before, "after": m.exposure_after },
        "temperature": { "before": m.temperature_before, "after": m.temperature_after },
        "tint": { "before": m.tint_before, "after": m.tint_after },
        "wb_kelvin": temperature_to_kelvin(meta.recipe.temperature),
        "residual_ev": m.residual_ev,
        "residual_balance": m.residual_balance,
        "clamped": m.clamped,
        "patch": m.patch,
        "changed": diffs,
    }))
}

/// `rd levels` — Levels Shadow/Highlight eyedroppers, Target Levels, and configurable Auto Levels.
#[derive(Subcommand, Debug)]
pub enum LevelsCmd {
    /// Set Levels black/white points by sampling the photo at normalised `x,y` (0..1, cropped
    /// output coordinates) — the picked tones map to `--target-black` / `--target-white`.
    Pick {
        photo: PathBuf,
        /// Shadow eyedropper position `x,y`.
        #[arg(long)]
        black: Option<String>,
        /// Highlight eyedropper position `x,y`.
        #[arg(long)]
        white: Option<String>,
        /// `master` (RGB input points) or `rgb` (per-channel, neutralises casts).
        #[arg(long, default_value = "master")]
        channel: String,
        /// Target Levels output for the black pick (`0.0..=0.5`).
        #[arg(long, default_value_t = 0.0)]
        target_black: f32,
        /// Target Levels output for the white pick (`0.5..=1.0`).
        #[arg(long, default_value_t = 1.0)]
        target_white: f32,
        /// Skip optimistic revision checks when saving the sidecar.
        #[arg(long)]
        force: bool,
        /// Agent name recorded in sidecar history.
        #[arg(long, default_value = "rd-levels")]
        agent: String,
    },
    /// Auto Levels with a configurable clip threshold (default: `settings.json → auto_adjust`).
    Auto {
        #[arg(required = true)]
        photos: Vec<PathBuf>,
        /// Shadow/highlight clip percentage (`0.0..=5.0`, default from settings, `0.1`).
        #[arg(long)]
        clip_pct: Option<f32>,
        /// Skip optimistic revision checks when saving sidecars.
        #[arg(long)]
        force: bool,
        /// Agent name recorded in sidecar history.
        #[arg(long, default_value = "rd-levels")]
        agent: String,
    },
}

pub(crate) fn parse_xy(raw: &str, flag: &str) -> Result<[f32; 2], CliError> {
    let parts: Vec<&str> = raw.split(',').map(str::trim).collect();
    let parsed: Vec<f32> = parts.iter().filter_map(|p| p.parse::<f32>().ok()).collect();
    match parsed.as_slice() {
        [x, y] if parts.len() == 2 && (0.0..=1.0).contains(x) && (0.0..=1.0).contains(y) => {
            Ok([*x, *y])
        }
        _ => Err(CliError::validation(format!(
            "--{flag} expects normalised `x,y` within 0..=1 (got '{raw}')"
        ))),
    }
}

pub(crate) struct PersistCtx<'a> {
    pub(crate) base_revision: u64,
    pub(crate) force: bool,
    pub(crate) agent: &'a str,
    pub(crate) opts: &'a RuntimeOpts,
}

/// Saves a recipe change with history + optimistic revision check (no-op on dry run / no diff).
pub(crate) fn persist_change(
    path: &Path,
    meta: &mut PhotoMeta,
    before: DevelopRecipe,
    summary: String,
    ctx: &PersistCtx,
) -> Result<Vec<rune_editor_core::FieldDiff>, CliError> {
    meta.recipe = meta.recipe.clone().sanitized();
    let diffs = recipe_field_diffs(&before, &meta.recipe);
    if !diffs.is_empty() {
        meta.recipe.preset_name = None;
    }
    if !ctx.opts.dry_run && !diffs.is_empty() {
        meta.push_history(
            EditActor::Agent {
                name: ctx.agent.to_owned(),
                job_id: None,
            },
            summary,
            diffs.clone(),
            Some(before),
        );
        let expected = (!ctx.force && ctx.base_revision != 0).then_some(ctx.base_revision);
        meta.save_sidecar_checked_in_place(path, expected)?;
    }
    Ok(diffs)
}

pub fn cmd_levels(cmd: LevelsCmd, opts: &RuntimeOpts) -> Result<u8, CliError> {
    match cmd {
        LevelsCmd::Pick {
            photo,
            black,
            white,
            channel,
            target_black,
            target_white,
            force,
            agent,
        } => {
            if !photo.is_file() {
                return Err(CliError::not_found(format!(
                    "Photo does not exist: {}",
                    photo.display()
                )));
            }
            let channel = LevelsPickChannel::from_slug(&channel).ok_or_else(|| {
                CliError::validation(format!("Unknown --channel '{channel}'. Valid: master, rgb"))
            })?;
            let black_xy = black.as_deref().map(|b| parse_xy(b, "black")).transpose()?;
            let white_xy = white.as_deref().map(|w| parse_xy(w, "white")).transpose()?;
            let mut meta = PhotoMeta::load_sidecar(&photo)?.unwrap_or_default();
            let ctx = PersistCtx {
                base_revision: meta.revision,
                force,
                agent: &agent,
                opts,
            };
            let before = meta.recipe.clone();
            let img = load_file_proxy(&photo, Some(1024))?;
            let sample = |[x, y]: [f32; 2]| sample_raw_linear_rgb_at_uv(&img, x, y, &before);
            let req = LevelsPickRequest {
                black: black_xy.map(sample),
                white: white_xy.map(sample),
                channel,
                target_black,
                target_white,
            };
            let lp = levels_from_picks(&before, &req).map_err(CliError::validation)?;
            RecipePatch {
                levels: Some(lp),
                ..RecipePatch::default()
            }
            .apply_to(&mut meta.recipe, Some([img.width, img.height]))?;
            let diffs =
                persist_change(&photo, &mut meta, before, "rd levels pick".to_owned(), &ctx)?;
            emit_ok(
                opts,
                "levels.pick",
                json!({
                    "path": photo,
                    "revision": meta.revision,
                    "levels": meta.recipe.levels,
                    "changed": diffs,
                }),
                &format!(
                    "Levels picked on {} ({} field(s))",
                    photo.display(),
                    diffs.len()
                ),
            );
            Ok(exit_code::OK)
        }
        LevelsCmd::Auto {
            photos,
            clip_pct,
            force,
            agent,
        } => {
            let mut settings = AutoAdjustSettings::load();
            if let Some(pct) = clip_pct {
                if !pct.is_finite() || !(0.0..=5.0).contains(&pct) {
                    return Err(CliError::validation(format!(
                        "--clip-pct must be within 0.0..=5.0 (got {pct})"
                    )));
                }
                settings.levels_clip_bps = (pct * 100.0).round() as u16;
            }
            let mut items = Vec::with_capacity(photos.len());
            for photo in &photos {
                if !photo.is_file() {
                    return Err(CliError::not_found(format!(
                        "Photo does not exist: {}",
                        photo.display()
                    )));
                }
                let mut meta = PhotoMeta::load_sidecar(photo)?.unwrap_or_default();
                let ctx = PersistCtx {
                    base_revision: meta.revision,
                    force,
                    agent: &agent,
                    opts,
                };
                let before = meta.recipe.clone();
                let img = load_file_proxy(photo, Some(320))?;
                let out = run_auto_tools(
                    &[AutoTool::Levels],
                    &img.histogram_proxy,
                    None,
                    &before,
                    &settings,
                );
                out.patch.apply_to(&mut meta.recipe, None)?;
                let summary = format!(
                    "rd levels auto ({:.2}% clip)",
                    f32::from(settings.levels_clip_bps) / 100.0
                );
                let diffs = persist_change(photo, &mut meta, before, summary, &ctx)?;
                items.push(json!({
                    "path": photo,
                    "revision": meta.revision,
                    "levels": meta.recipe.levels,
                    "changed": diffs,
                }));
            }
            emit_ok(
                opts,
                "levels.auto",
                json!({
                    "clip_pct": f32::from(settings.levels_clip_bps) / 100.0,
                    "items": items,
                }),
                &format!("Auto Levels on {} photo(s)", photos.len()),
            );
            Ok(exit_code::OK)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BackendMode, ResolvedFormat};
    use rune_editor_decode::{ExportFormat, ExportOptions, export_image_with_options};

    fn write_png(path: &Path, exposure: f32) {
        let img = rune_editor_decode::generate_demo_hdr_scene(192, 128);
        let recipe = DevelopRecipe {
            exposure,
            ..DevelopRecipe::default()
        };
        export_image_with_options(
            &img,
            &recipe,
            path,
            &ExportOptions {
                format: ExportFormat::Png8,
                max_edge: None,
                respect_crop: false,
                output_sharpen: 0.0,
                ..ExportOptions::default()
            },
        )
        .expect("write png");
    }

    fn opts(dry_run: bool) -> RuntimeOpts {
        RuntimeOpts {
            format: ResolvedFormat::Json,
            dry_run,
            quiet: true,
            verbose: false,
            backend: BackendMode::Cpu,
        }
    }

    fn args(reference: PathBuf, targets: Vec<PathBuf>, wb: bool) -> SmartArgs {
        SmartArgs {
            reference,
            targets,
            wb,
            no_exposure: false,
            max_delta: None,
            recursive: false,
            force: false,
            agent: "test".to_owned(),
        }
    }

    #[test]
    fn rd_smart_matches_darker_target_and_respects_dry_run() {
        let dir = std::env::temp_dir().join(format!("rune_cli_smart_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let reference = dir.join("ref.png");
        let dark = dir.join("dark.png");
        write_png(&reference, 0.0);
        write_png(&dark, -1.5);

        // Dry run: no sidecar written.
        let a = args(reference.clone(), vec![dark.clone()], false);
        let t = a.targets.clone();
        assert_eq!(
            cmd_smart(a, t, &opts(true)).expect("dry run"),
            exit_code::OK
        );
        assert!(PhotoMeta::load_sidecar(&dark).expect("load").is_none());

        // Real run: reference skipped from targets, dark photo brightened.
        let a = args(
            reference.clone(),
            vec![dark.clone(), reference.clone()],
            true,
        );
        let t = a.targets.clone();
        assert_eq!(cmd_smart(a, t, &opts(false)).expect("smart"), exit_code::OK);
        assert!(PhotoMeta::load_sidecar(&reference).expect("load").is_none());
        let meta = PhotoMeta::load_sidecar(&dark)
            .expect("load")
            .expect("sidecar");
        assert!(
            meta.recipe.exposure > 0.5,
            "exposure {}",
            meta.recipe.exposure
        );
        assert!(meta.recipe.preset_name.is_none());
        assert_eq!(meta.history.len(), 1);

        // Re-measuring the matched target lands on the reference brightness.
        let ref_img = load_file_proxy(&reference, Some(320)).expect("ref");
        let r = smart_reference(&ref_img.histogram_proxy, &DevelopRecipe::default()).expect("r");
        let dark_img = load_file_proxy(&dark, Some(320)).expect("dark");
        let d = smart_reference(&dark_img.histogram_proxy, &meta.recipe).expect("d");
        assert!((r.log2_luma - d.log2_luma).abs() < 0.02);

        // Validation: nothing to match.
        let mut bad = args(reference.clone(), vec![dark.clone()], false);
        bad.no_exposure = true;
        let t = bad.targets.clone();
        assert!(cmd_smart(bad, t, &opts(true)).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod auto_tests {
    use super::*;
    use half::f16;
    use rune_editor_decode::{ExportFormat, ExportOptions, LinearImage, export_image_with_options};

    /// Writes a PNG of a building-like line grid rotated counter-clockwise by `deg`.
    fn write_rotated_grid(path: &Path, w: u32, h: u32, deg: f32) {
        let (s, c) = deg.to_radians().sin_cos();
        let mut px = vec![f16::from_f32(0.0); (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                // Inverse-rotate the pixel into the unrotated grid frame (pixel units).
                let (dx, dy) = (
                    x as f32 + 0.5 - w as f32 / 2.0,
                    y as f32 + 0.5 - h as f32 / 2.0,
                );
                let (gx, gy) = (dx * c - dy * s, dx * s + dy * c);
                let on = |v: f32| ((v / 40.0).rem_euclid(1.0) * 40.0 - 20.0).abs() > 18.5;
                let inside = gx.abs() < w as f32 * 0.42 && gy.abs() < h as f32 * 0.42;
                let v = if inside && (on(gx) || on(gy)) {
                    0.7
                } else {
                    0.06
                };
                let i = ((y * w + x) * 4) as usize;
                for k in 0..3 {
                    px[i + k] = f16::from_f32(v);
                }
                px[i + 3] = f16::from_f32(1.0);
            }
        }
        let img = LinearImage {
            width: w,
            height: h,
            rgba16f: px,
            histogram_proxy: Vec::new(),
            display_name: "grid".to_owned(),
            source_path: None,
            format_label: "test".to_owned(),
            exif: None,
            camera_calibration: None,
        };
        let opts = ExportOptions {
            format: ExportFormat::Png8,
            max_edge: None,
            respect_crop: false,
            output_sharpen: 0.0,
            ..ExportOptions::default()
        };
        export_image_with_options(&img, &DevelopRecipe::default(), path, &opts).expect("png");
    }

    #[test]
    fn rd_edit_auto_rotate_straightens_tilted_photo() {
        let dir = std::env::temp_dir().join(format!("rune_cli_auto_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let photo = dir.join("tilted.png");
        write_rotated_grid(&photo, 480, 320, 4.0);
        let img = load_file_proxy(&photo, Some(320)).expect("proxy");
        let mut recipe = DevelopRecipe::default();
        let out = apply_cli_auto(
            &mut recipe,
            &["rotate".to_owned()],
            &[],
            &img,
            Some([480, 320]),
        )
        .expect("auto rotate");
        assert_eq!(out.applied.len(), 1, "{out:?}");
        assert!(
            (recipe.geometry.straighten_deg - 4.0).abs() < 0.4,
            "straighten {}",
            recipe.geometry.straighten_deg
        );

        // `--auto all --auto-tools wb,levels` runs only the configured tools.
        let mut r2 = DevelopRecipe::default();
        let out = apply_cli_auto(
            &mut r2,
            &["all".to_owned()],
            &["wb".to_owned(), "levels".to_owned()],
            &img,
            None,
        )
        .expect("auto all");
        assert_eq!(out.applied.len(), 2);
        assert_eq!(r2.geometry.straighten_deg, 0.0);
        assert_eq!(r2.exposure, 0.0);

        // `--auto dehaze` writes the dark-channel estimate into `dehaze`.
        let mut r3 = DevelopRecipe::default();
        let out =
            apply_cli_auto(&mut r3, &["haze".to_owned()], &[], &img, None).expect("auto dehaze");
        let est = out.dehaze.expect("dehaze estimate");
        assert_eq!(out.applied, vec![AutoTool::Dehaze]);
        assert!((r3.dehaze - est.dehaze).abs() < 1e-6);
        // `--auto ca` either aligns fringes or reports why it was skipped (grey grid: no CA).
        let mut r4 = DevelopRecipe::default();
        let out = apply_cli_auto(&mut r4, &["ca".to_owned()], &[], &img, None).expect("auto ca");
        match out.ca {
            Some(est) => {
                assert!((r4.lens.chromatic_aberration - est.chromatic_aberration).abs() < 1e-6);
                assert!(est.chromatic_aberration.abs() < 0.1, "{est:?}");
            }
            None => assert_eq!(out.skipped[0].0, AutoTool::Ca),
        }

        let err = apply_cli_auto(&mut r2, &["bogus".to_owned()], &[], &img, None);
        assert!(err.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rd_levels_pick_and_auto_write_levels() {
        let dir = std::env::temp_dir().join(format!("rune_cli_levels_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let photo = dir.join("grid.png");
        // Unrotated grid: a bright vertical line runs through x = 0.5; corners are background.
        write_rotated_grid(&photo, 480, 320, 0.0);
        let opts = RuntimeOpts {
            format: crate::ResolvedFormat::Json,
            dry_run: false,
            quiet: true,
            verbose: false,
            backend: crate::BackendMode::Cpu,
        };
        let pick = |black: Option<&str>, white: Option<&str>, channel: &str| LevelsCmd::Pick {
            photo: photo.clone(),
            black: black.map(str::to_owned),
            white: white.map(str::to_owned),
            channel: channel.to_owned(),
            target_black: 0.0,
            target_white: 0.95,
            force: false,
            agent: "test".to_owned(),
        };
        assert_eq!(
            cmd_levels(pick(Some("0.03,0.03"), Some("0.5,0.3"), "master"), &opts).expect("pick"),
            exit_code::OK
        );
        let meta = PhotoMeta::load_sidecar(&photo)
            .expect("load")
            .expect("sidecar");
        let lv = meta.recipe.levels;
        assert!(
            lv.in_black > 0.05 && lv.in_black < 0.5,
            "in_black {}",
            lv.in_black
        );
        assert!(lv.in_white > lv.in_black + 0.2, "in_white {}", lv.in_white);
        assert!((lv.out_white - 0.95).abs() < 1e-4);
        assert_eq!(meta.history.len(), 1);

        assert!(cmd_levels(pick(Some("1.5,0.2"), None, "master"), &opts).is_err());
        assert!(cmd_levels(pick(Some("0.1,0.1"), None, "bogus"), &opts).is_err());
        assert!(cmd_levels(pick(None, None, "master"), &opts).is_err());

        let auto = LevelsCmd::Auto {
            photos: vec![photo.clone()],
            clip_pct: Some(0.5),
            force: false,
            agent: "test".to_owned(),
        };
        assert_eq!(cmd_levels(auto, &opts).expect("auto"), exit_code::OK);
        let meta = PhotoMeta::load_sidecar(&photo)
            .expect("load")
            .expect("sidecar");
        assert_eq!(meta.history.len(), 2);
        let bad = LevelsCmd::Auto {
            photos: vec![photo.clone()],
            clip_pct: Some(9.0),
            force: false,
            agent: "test".to_owned(),
        };
        assert!(cmd_levels(bad, &opts).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
