//! `rd` AI-assisted culling & Auto Dust Removal (2026-11 parity wave 2):
//! `rd cull --score [--sort sharpness] [--auto-reject-below T [--apply]]`,
//! `rd heal auto-dust <photo>`, and `rd heal copy-dust --from <photo> <targets…>`.

use std::path::{Path, PathBuf};

use clap::Args;
use rune_editor_core::cull_score::{CullScore, DEFAULT_REJECT_THRESHOLD, validate_threshold};
use rune_editor_core::dust::{
    DEFAULT_SENSITIVITY, DustOptions, dust_stamps, merge_dust_into_heal_spots,
};
use rune_editor_core::{CullFlag, EditActor, MAX_HEAL_SPOTS, PhotoMeta, recipe_field_diffs};
use rune_editor_decode::cull_assist::{MAX_SCORE_PHOTOS, detect_dust_in_photo, score_photos};
use serde_json::{Value, json};

use crate::{CliError, CullArgs, RuntimeOpts, emit_ok, exit_code};

/// `rd cull --score` flags (flattened into `CullArgs`).
#[derive(Args, Debug, Default, Clone)]
pub struct CullScoreArgs {
    /// AI Assisted Review (read-only unless `--apply`): per-photo sharpness, subject (face)
    /// sharpness, motion-blur hint, clipping, and closed-eyes detection as JSON.
    #[arg(long, conflicts_with_all = ["rate", "pick", "reject", "unflag", "color_tag", "group_similar"])]
    pub score: bool,
    /// Sort order of the report: `sharpness` (sharpest first) or `input` (default).
    #[arg(long, requires = "score", default_value = "input")]
    pub sort: String,
    /// Mark photos whose (subject) sharpness is below this 0–100 score as reject candidates.
    #[arg(long, requires = "score", num_args = 0..=1, default_missing_value = "25")]
    pub auto_reject_below: Option<f32>,
    /// Also treat closed-eyes frames as reject candidates.
    #[arg(long, requires = "auto_reject_below")]
    pub reject_eyes_closed: bool,
    /// Actually write Reject flags for candidates (default is a dry run).
    #[arg(long, requires = "auto_reject_below")]
    pub apply: bool,
}

/// `rd heal auto-dust` arguments.
#[derive(Args, Debug, Clone)]
pub struct AutoDustArgs {
    pub photo: PathBuf,
    /// Detection sensitivity `0..=1` (higher finds fainter spots).
    #[arg(long, default_value_t = DEFAULT_SENSITIVITY)]
    pub sensitivity: f32,
    /// Maximum spots (`1..=16`; also capped by free heal-stamp slots).
    #[arg(long, default_value_t = MAX_HEAL_SPOTS)]
    pub max_spots: usize,
}

/// `rd heal copy-dust` arguments.
#[derive(Args, Debug, Clone)]
pub struct CopyDustArgs {
    /// Photo whose `dust-*` heal stamps are copied.
    #[arg(long)]
    pub from: PathBuf,
    /// Target photos (sensor dust sits at the same position in every frame).
    #[arg(required = true)]
    pub targets: Vec<PathBuf>,
}

fn score_json(path: &Path, s: &CullScore) -> Value {
    json!({
        "path": path,
        "sharpness": s.sharpness,
        "effective_sharpness": s.effective_sharpness(),
        "badges": s.badges(),
        "score": s,
    })
}

/// `rd cull <paths…> --score`.
pub fn cmd_cull_score(
    args: &CullArgs,
    opts: &RuntimeOpts,
    expand: impl Fn(&[PathBuf]) -> Result<Vec<PathBuf>, CliError>,
) -> Result<u8, CliError> {
    use std::io::BufRead;
    let a = &args.assist;
    let sort_sharp = match a.sort.trim().to_ascii_lowercase().as_str() {
        "sharpness" | "sharp" | "focus" => true,
        "input" | "none" | "" => false,
        other => {
            return Err(CliError::validation(format!(
                "Unknown --sort '{other}'. Valid: sharpness, input"
            )));
        }
    };
    let threshold = a
        .auto_reject_below
        .map(validate_threshold)
        .transpose()
        .map_err(CliError::validation)?;
    let mut inputs = args.paths.clone();
    if args.from_stdin {
        for line in std::io::stdin().lock().lines() {
            let line = line.map_err(|e| CliError::io(e.to_string()))?;
            let t = line.trim();
            if !t.is_empty() {
                inputs.push(PathBuf::from(t));
            }
        }
    }
    let files = expand(&inputs)?;
    if files.is_empty() {
        return Err(CliError::not_found(
            "No photo targets supplied to `rd cull --score`.",
        ));
    }
    if files.len() > MAX_SCORE_PHOTOS {
        return Err(CliError::validation(format!(
            "`rd cull --score` handles at most {MAX_SCORE_PHOTOS} photos per call (got {})",
            files.len()
        )));
    }
    let scores = score_photos(&files);
    let mut order: Vec<usize> = (0..scores.len()).collect();
    if sort_sharp {
        let refs: Vec<Option<&CullScore>> = scores.iter().map(|s| s.score.as_ref()).collect();
        order = rune_editor_core::cull_score::sort_by_sharpness(&refs);
    }

    let write = a.apply && !opts.dry_run;
    let mut items = Vec::with_capacity(scores.len());
    let mut candidates = Vec::new();
    let mut rejected = 0usize;
    let mut failed = 0usize;
    for &i in &order {
        let ps = &scores[i];
        let Some(s) = &ps.score else {
            failed += 1;
            items.push(json!({ "path": ps.path, "error": ps.error }));
            continue;
        };
        let mut item = score_json(&ps.path, s);
        if let Some(t) = threshold
            && s.should_reject(t, a.reject_eyes_closed)
        {
            item["reject_candidate"] = json!(true);
            candidates.push(ps.path.clone());
            if write {
                let mut meta = PhotoMeta::load_sidecar(&ps.path)?.unwrap_or_default();
                if meta.flag != CullFlag::Reject {
                    meta.flag = CullFlag::Reject;
                    meta.save_sidecar_in_place(&ps.path)?;
                    rejected += 1;
                }
                item["flag"] = json!(CullFlag::Reject);
            }
        }
        items.push(item);
    }

    let mut human = vec![format!(
        "AI review of {} photo(s){}:",
        files.len(),
        if sort_sharp { " (sharpest first)" } else { "" }
    )];
    for it in &items {
        let path = it["path"].as_str().unwrap_or("?");
        if let Some(err) = it.get("error").and_then(Value::as_str) {
            human.push(format!("  {path}: error: {err}"));
            continue;
        }
        let badges: Vec<&str> = it["badges"]
            .as_array()
            .map(|b| b.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        human.push(format!(
            "  {:5.1}  {path}{}{}",
            it["effective_sharpness"].as_f64().unwrap_or(0.0),
            if badges.is_empty() {
                String::new()
            } else {
                format!("  [{}]", badges.join(", "))
            },
            if it.get("reject_candidate").is_some() {
                "  ← reject"
            } else {
                ""
            }
        ));
    }
    if let Some(t) = threshold {
        human.push(if write {
            format!(
                "Flagged {rejected} photo(s) as Reject (sharpness < {t}; {} candidate(s)).",
                candidates.len()
            )
        } else {
            format!(
                "[dry-run] {} reject candidate(s) below sharpness {t}; pass --apply to flag them.",
                candidates.len()
            )
        });
    }
    emit_ok(
        opts,
        "cull.score",
        json!({
            "count": items.len(),
            "failed": failed,
            "sort": if sort_sharp { "sharpness" } else { "input" },
            "face_detector_available": rune_editor_decode::vision_faces::is_available(),
            "auto_reject": threshold.map(|t| json!({
                "threshold": t,
                "include_eyes_closed": a.reject_eyes_closed,
                "applied": write,
                "candidates": candidates,
                "rejected": rejected,
            })),
            "default_reject_threshold": DEFAULT_REJECT_THRESHOLD,
            "items": items,
        }),
        &human.join("\n"),
    );
    Ok(exit_code::OK)
}

fn save_heal_change(
    photo: &Path,
    meta: &mut PhotoMeta,
    before: rune_editor_core::DevelopRecipe,
    summary: String,
    opts: &RuntimeOpts,
) -> Result<Value, CliError> {
    meta.recipe = std::mem::take(&mut meta.recipe).sanitized();
    let diffs = recipe_field_diffs(&before, &meta.recipe);
    if !diffs.is_empty() {
        meta.recipe.preset_name = None;
    }
    if !opts.dry_run && !diffs.is_empty() {
        meta.push_history(
            EditActor::Agent {
                name: "heal".to_owned(),
                job_id: None,
            },
            summary,
            diffs.clone(),
            Some(before),
        );
        meta.save_sidecar_in_place(photo)?;
    }
    Ok(json!(diffs))
}

/// `rd heal auto-dust <photo>`.
pub fn cmd_auto_dust(args: AutoDustArgs, opts: &RuntimeOpts) -> Result<u8, CliError> {
    if !args.photo.exists() {
        return Err(CliError::not_found(format!(
            "Photo does not exist: {}",
            args.photo.display()
        )));
    }
    if !args.sensitivity.is_finite() || !(0.0..=1.0).contains(&args.sensitivity) {
        return Err(CliError::validation(format!(
            "--sensitivity must be within 0.0..=1.0 (got {})",
            args.sensitivity
        )));
    }
    if !(1..=MAX_HEAL_SPOTS).contains(&args.max_spots) {
        return Err(CliError::validation(format!(
            "--max-spots must be within 1..={MAX_HEAL_SPOTS} (got {})",
            args.max_spots
        )));
    }
    let dust = detect_dust_in_photo(
        &args.photo,
        DustOptions {
            sensitivity: args.sensitivity,
            max_spots: args.max_spots,
        },
    )
    .map_err(CliError::io)?;
    let mut meta = PhotoMeta::load_sidecar(&args.photo)?.unwrap_or_default();
    let before = meta.recipe.clone();
    let stamps: Vec<_> = dust
        .iter()
        .enumerate()
        .map(|(i, d)| d.to_heal_spot(i + 1))
        .collect();
    let (merged, added) = merge_dust_into_heal_spots(&meta.recipe.heal_spots, &stamps);
    meta.recipe.heal_spots = merged;
    let changed = save_heal_change(
        &args.photo,
        &mut meta,
        before,
        format!("rd heal auto-dust ({added} spots)"),
        opts,
    )?;
    let human = format!(
        "{} {added} dust spot(s) on {} (detected {}, sensitivity {:.2}).",
        if opts.dry_run {
            "[dry-run] Would heal"
        } else {
            "Healed"
        },
        args.photo.display(),
        dust.len(),
        args.sensitivity
    );
    emit_ok(
        opts,
        "heal.auto_dust",
        json!({
            "path": args.photo,
            "sensitivity": args.sensitivity,
            "detected": dust,
            "added": added,
            "heal_spot_count": meta.recipe.heal_spots.len(),
            "heal_spots": meta.recipe.heal_spots,
            "changed": changed,
        }),
        &human,
    );
    Ok(exit_code::OK)
}

fn same_path(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

/// `rd heal copy-dust --from <photo> <targets…>`.
pub fn cmd_copy_dust(args: CopyDustArgs, opts: &RuntimeOpts) -> Result<u8, CliError> {
    if !args.from.exists() {
        return Err(CliError::not_found(format!(
            "Source photo does not exist: {}",
            args.from.display()
        )));
    }
    let src = PhotoMeta::load_sidecar(&args.from)?.unwrap_or_default();
    let stamps = dust_stamps(&src.recipe.heal_spots);
    if stamps.is_empty() {
        return Err(CliError::validation(format!(
            "{} has no `dust-*` heal stamps; run `rd heal auto-dust` on it first.",
            args.from.display()
        )));
    }
    // Bounded batch (CLI allows far more than MCP's 64, but never unbounded).
    const MAX_COPY_DUST_TARGETS: usize = 10_000;
    if args.targets.len() > MAX_COPY_DUST_TARGETS {
        return Err(CliError::validation(format!(
            "Too many copy-dust targets ({} > {MAX_COPY_DUST_TARGETS}); split the batch.",
            args.targets.len()
        )));
    }
    let mut items = Vec::new();
    for t in &args.targets {
        if !t.exists() {
            items.push(json!({ "path": t, "error": "INPUT_NOT_FOUND" }));
            continue;
        }
        if same_path(t, &args.from) {
            items.push(json!({ "path": t, "skipped": "source" }));
            continue;
        }
        // A corrupt target sidecar is reported per item and skipped (like MCP), instead of
        // aborting the batch half-way.
        let mut meta = match PhotoMeta::load_sidecar(t) {
            Ok(m) => m.unwrap_or_default(),
            Err(e) => {
                items.push(
                    json!({ "path": t, "error": "SIDECAR_INVALID", "message": e.to_string() }),
                );
                continue;
            }
        };
        let before = meta.recipe.clone();
        let (merged, added) = merge_dust_into_heal_spots(&meta.recipe.heal_spots, &stamps);
        meta.recipe.heal_spots = merged;
        let changed = save_heal_change(
            t,
            &mut meta,
            before,
            format!(
                "rd heal copy-dust from {} ({added} spots)",
                args.from.display()
            ),
            opts,
        )?;
        items.push(json!({ "path": t, "added": added, "heal_spot_count": meta.recipe.heal_spots.len(), "changed": changed }));
    }
    let ok = items.iter().filter(|i| i.get("added").is_some()).count();
    let human = format!(
        "{} {} dust stamp(s) from {} to {ok}/{} photo(s).",
        if opts.dry_run {
            "[dry-run] Would copy"
        } else {
            "Copied"
        },
        stamps.len(),
        args.from.display(),
        args.targets.len()
    );
    emit_ok(
        opts,
        "heal.copy_dust",
        json!({ "from": args.from, "stamps": stamps, "items": items }),
        &human,
    );
    Ok(exit_code::OK)
}
