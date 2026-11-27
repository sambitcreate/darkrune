//! `rd` subcommands for the Styles-interop / Viewer / Culling parity wave:
//! Capture One `.costyle` / `.costylepack` import and per-tool (Curve / Levels) presets.

use std::path::{Path, PathBuf};

use clap::{Args, Subcommand};
use rune_editor_core::costyle::import_style_file_into_dir;
use rune_editor_core::tool_presets::{
    default_curve_presets_dir, merge_tool_preset_patches, save_user_curve_preset_in_dir,
    tool_presets_json,
};
use rune_editor_core::{PhotoMeta, RecipePatch, default_styles_dir};
use serde_json::json;

use crate::{CliError, CullArgs, RuntimeOpts, emit_ok, exit_code};

/// `rd cull --group-similar` flags (flattened into `CullArgs`).
#[derive(Args, Debug, Default, Clone)]
pub struct GroupSimilarArgs {
    /// Report near-duplicate stacks (perceptual dHash + capture-time proximity) instead of culling.
    #[arg(long, conflicts_with_all = ["rate", "pick", "reject", "unflag", "color_tag"])]
    pub group_similar: bool,
    /// Max dHash Hamming distance in bits (`0..=64`, default 10). Lower = stricter.
    #[arg(long, requires = "group_similar")]
    pub threshold: Option<u32>,
    /// Max capture-time gap in seconds between linked frames (default 30).
    #[arg(long, requires = "group_similar", conflicts_with = "ignore_time")]
    pub max_gap: Option<f64>,
    /// Ignore capture time entirely (hash only).
    #[arg(long, requires = "group_similar")]
    pub ignore_time: bool,
}

/// `rd open --slideshow [--interval SECS]` flags (flattened into `Command::Open`).
#[derive(Args, Debug, Default, Clone)]
pub struct SlideshowArgs {
    /// Start a full-screen slideshow (Space pause, ←/→ step, Esc exit).
    #[arg(long)]
    pub slideshow: bool,
    /// Seconds per slide (`1..=60`, default 4).
    #[arg(long, requires = "slideshow")]
    pub interval: Option<f32>,
}

/// GUI launch arguments for `rd open --slideshow`.
pub fn slideshow_gui_args(args: &SlideshowArgs) -> Result<Vec<String>, CliError> {
    if !args.slideshow {
        return Ok(Vec::new());
    }
    let mut out = vec!["--slideshow".to_owned()];
    if let Some(iv) = args.interval {
        if !iv.is_finite() || !(1.0..=60.0).contains(&iv) {
            return Err(CliError::validation(format!(
                "--interval must be within 1..=60 seconds (got {iv})"
            )));
        }
        out.push(format!("--slideshow-interval={iv}"));
    }
    Ok(out)
}

/// Resolves and validates Group Similar options.
pub fn similarity_options(
    threshold: Option<u32>,
    max_gap: Option<f64>,
    ignore_time: bool,
) -> Result<rune_editor_core::similarity::SimilarityOptions, CliError> {
    use rune_editor_core::similarity::{DEFAULT_HASH_THRESHOLD, DEFAULT_MAX_TIME_GAP_SECS};
    let threshold = threshold.unwrap_or(DEFAULT_HASH_THRESHOLD);
    if threshold > 64 {
        return Err(CliError::validation(format!(
            "--threshold must be within 0..=64 (got {threshold})"
        )));
    }
    let gap = max_gap.unwrap_or(DEFAULT_MAX_TIME_GAP_SECS);
    if !gap.is_finite() || gap < 0.0 {
        return Err(CliError::validation(format!(
            "--max-gap must be a non-negative number of seconds (got {gap})"
        )));
    }
    Ok(rune_editor_core::similarity::SimilarityOptions {
        threshold,
        max_time_gap_secs: (!ignore_time).then_some(gap),
    })
}

/// `rd cull <paths…> --group-similar`: read-only near-duplicate stack report.
pub fn cmd_group_similar(
    args: &CullArgs,
    opts: &RuntimeOpts,
    expand: impl Fn(&[PathBuf]) -> Result<Vec<PathBuf>, CliError>,
) -> Result<u8, CliError> {
    use rune_editor_decode::similarity_scan::{fingerprint_photos, group_fingerprints};
    use std::io::BufRead;

    let sim = similarity_options(
        args.similar.threshold,
        args.similar.max_gap,
        args.similar.ignore_time,
    )?;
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
            "No photo targets supplied to `rd cull --group-similar`.",
        ));
    }
    let fps = fingerprint_photos(&files);
    let stacks = group_fingerprints(&fps, &sim);
    let unreadable: Vec<&PathBuf> = fps
        .iter()
        .filter(|f| f.hash.is_none())
        .map(|f| &f.path)
        .collect();
    let grouped: usize = stacks.iter().map(|s| s.members.len()).sum();
    let mut human = vec![format!(
        "{} similar stack(s) covering {grouped}/{} photo(s) (threshold {} bits, {})",
        stacks.len(),
        files.len(),
        sim.threshold,
        sim.max_time_gap_secs
            .map(|g| format!("max gap {g}s"))
            .unwrap_or_else(|| "capture time ignored".to_owned())
    )];
    for (i, st) in stacks.iter().enumerate() {
        human.push(format!("  Stack {} ({} frames):", i + 1, st.members.len()));
        for m in &st.members {
            human.push(format!("    {}", m.display()));
        }
    }
    if !unreadable.is_empty() {
        human.push(format!(
            "  {} photo(s) could not be hashed",
            unreadable.len()
        ));
    }
    emit_ok(
        opts,
        "cull.group_similar",
        json!({
            "threshold": sim.threshold,
            "max_time_gap_secs": sim.max_time_gap_secs,
            "photo_count": files.len(),
            "grouped_count": grouped,
            "groups": stacks.iter().map(|s| json!({ "count": s.members.len(), "representative": s.members[0], "members": s.members })).collect::<Vec<_>>(),
            "unhashed": unreadable,
        }),
        &human.join("\n"),
    );
    Ok(exit_code::OK)
}

/// `rd tool-preset …` — Capture One-style per-tool presets (Tone Curve & Levels).
#[derive(Subcommand, Debug)]
pub enum ToolPresetCmd {
    /// List built-in Curve & Levels presets plus saved user curve presets.
    List {
        /// Custom user curve preset directory (default `~/.config/rune-darkroom/curve_presets`).
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Save a photo's current Tone Curve (all 5 channels) as a user curve preset (`user:<slug>`).
    SaveCurve {
        photo: PathBuf,
        #[arg(long)]
        name: String,
        /// Replace an existing preset with the same slug.
        #[arg(long)]
        overwrite: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

/// Merges `rd edit --curve-preset / --levels-preset` into the optional JSON `--patch`.
pub fn merge_edit_tool_presets(
    patch: Option<RecipePatch>,
    curve_preset: Option<&str>,
    levels_preset: Option<&str>,
) -> Result<Option<RecipePatch>, CliError> {
    if curve_preset.is_none() && levels_preset.is_none() {
        return Ok(patch);
    }
    let mut p = patch.unwrap_or_default();
    merge_tool_preset_patches(
        &mut p,
        curve_preset,
        levels_preset,
        &default_curve_presets_dir(),
    )?;
    Ok(Some(p))
}

/// `rd shortcuts` flags.
#[derive(Args, Debug, Clone, Default)]
pub struct ShortcutsArgs {
    /// Write a self-contained HTML cheat sheet here (`.html` / `.htm`).
    #[arg(long, value_name = "OUT")]
    pub html: Option<PathBuf>,
    /// Replace an existing `--html` file.
    #[arg(long, requires = "html")]
    pub overwrite: bool,
    /// Settings file with user overrides (default `~/.config/rune-darkroom/settings.json`).
    #[arg(long, value_name = "FILE")]
    pub settings: Option<PathBuf>,
}

pub fn cmd_shortcuts(args: ShortcutsArgs, opts: &RuntimeOpts) -> Result<u8, CliError> {
    use rune_editor_core::shortcut_sheet::{
        default_settings_path, load_shortcut_overrides, shortcut_rows, write_shortcuts_html,
    };
    let overrides = args
        .settings
        .clone()
        .or_else(default_settings_path)
        .map(|p| load_shortcut_overrides(&p))
        .unwrap_or_default();
    let rows = shortcut_rows(&overrides);
    let customized = rows.iter().filter(|r| r.customized).count();
    if let Some(out) = &args.html
        && !args.overwrite
        && std::fs::symlink_metadata(out).is_ok()
    {
        return Err(CliError {
            code: "OUTPUT_EXISTS",
            exit: exit_code::IO_OR_CONFLICT,
            message: format!("{} already exists", out.display()),
            hint: Some("Re-run with `--overwrite` to replace it.".to_owned()),
        });
    }
    let written = match &args.html {
        // Global `--dry-run`: validate (existence check above) but never touch the disk.
        Some(_) if opts.dry_run => None,
        Some(out) => Some(write_shortcuts_html(out, &rows, args.overwrite)?),
        None => None,
    };
    let mut human = String::new();
    let mut section = "";
    for r in &rows {
        if r.section != section {
            section = &r.section;
            human.push_str(&format!("\n{section}\n"));
        }
        human.push_str(&format!(
            "  {:<24} {}{}\n",
            r.keys,
            r.action,
            if r.customized { "  (custom)" } else { "" }
        ));
    }
    if let Some(p) = &written {
        human.push_str(&format!("\nWrote {}", p.display()));
    } else if let (Some(p), true) = (&args.html, opts.dry_run) {
        human.push_str(&format!("\nWould write {} (dry run)", p.display()));
    }
    emit_ok(
        opts,
        "shortcuts",
        json!({
            "rows": rows,
            "customized": customized,
            "html": written.map(|p| p.display().to_string()),
            "dry_run": opts.dry_run,
        }),
        human.trim_start(),
    );
    Ok(exit_code::OK)
}

pub fn cmd_tool_preset(sub: ToolPresetCmd, opts: &RuntimeOpts) -> Result<u8, CliError> {
    match sub {
        ToolPresetCmd::List { dir } => {
            let dir = dir.unwrap_or_else(default_curve_presets_dir);
            let catalog = tool_presets_json(&dir);
            let ids = |key: &str| -> String {
                catalog[key]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|p| p["id"].as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .unwrap_or_default()
            };
            let human = format!(
                "Curve presets:  {}\nLevels presets: {}\nUser curves:    {}",
                ids("curve"),
                ids("levels"),
                ids("user_curve")
            );
            emit_ok(opts, "tool_preset.list", catalog, &human);
            Ok(exit_code::OK)
        }
        ToolPresetCmd::SaveCurve {
            photo,
            name,
            overwrite,
            dir,
        } => {
            if !photo.exists() {
                return Err(CliError::not_found(format!(
                    "Path does not exist: {}",
                    photo.display()
                )));
            }
            let dir = dir.unwrap_or_else(default_curve_presets_dir);
            let curves = PhotoMeta::load_sidecar(&photo)?
                .unwrap_or_default()
                .recipe
                .curves;
            let slug = rune_editor_core::sanitize_style_slug(&name)?;
            let path = if opts.dry_run {
                dir.join(format!("{slug}.json"))
            } else {
                save_user_curve_preset_in_dir(&dir, &name, &curves, overwrite)?
            };
            emit_ok(
                opts,
                "tool_preset.save_curve",
                json!({ "id": format!("user:{slug}"), "name": name, "path": path }),
                &format!("Saved curve preset user:{slug} -> {}", path.display()),
            );
            Ok(exit_code::OK)
        }
    }
}

/// `rd style import <file> [--overwrite] [--styles-dir]`.
pub fn cmd_style_import(
    file: &Path,
    overwrite: bool,
    styles_dir: Option<PathBuf>,
    opts: &RuntimeOpts,
) -> Result<u8, CliError> {
    if !file.is_file() {
        return Err(CliError::not_found(format!(
            "Style file does not exist: {}",
            file.display()
        )));
    }
    let dir = styles_dir.unwrap_or_else(default_styles_dir);
    let (outcomes, warnings) = import_style_file_into_dir(file, &dir, overwrite, opts.dry_run)?;
    let saved = outcomes.iter().filter(|o| o.skipped.is_none()).count();
    let mut human = Vec::with_capacity(outcomes.len() + 2);
    for o in &outcomes {
        let r = &o.report;
        let status = match (&o.skipped, opts.dry_run) {
            (Some(reason), _) => format!("skipped: {reason}"),
            (None, true) => "would import".to_owned(),
            (None, false) => "imported".to_owned(),
        };
        human.push(format!(
            "  {:28} {status} — {} mapped, {} ignored, {} unsupported, {} unknown",
            o.name,
            r.mapped.len(),
            r.ignored.len(),
            r.unsupported.len(),
            r.unknown.len()
        ));
        for n in r.unknown.iter().chain(r.unsupported.iter()) {
            human.push(format!("      · {} = '{}' ({})", n.key, n.value, n.reason));
        }
    }
    for w in &warnings {
        human.push(format!("  warning: {w}"));
    }
    human.insert(
        0,
        format!(
            "{} {saved}/{} Capture One style(s) from {} -> {}",
            if opts.dry_run {
                "[dry-run] Would import"
            } else {
                "Imported"
            },
            outcomes.len(),
            file.display(),
            dir.display()
        ),
    );
    emit_ok(
        opts,
        "style.import",
        json!({
            "source": file,
            "styles_dir": dir,
            "imported": saved,
            "count": outcomes.len(),
            "styles": outcomes,
            "warnings": warnings,
        }),
        &human.join("\n"),
    );
    Ok(if saved == outcomes.len() {
        exit_code::OK
    } else {
        exit_code::PARTIAL_OR_ASSERT
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BackendMode, ResolvedFormat};

    fn opts(dry_run: bool) -> RuntimeOpts {
        RuntimeOpts {
            format: ResolvedFormat::Json,
            dry_run,
            quiet: true,
            verbose: false,
            backend: BackendMode::Cpu,
        }
    }

    #[test]
    fn rd_style_import_saves_and_reports_partial_on_rerun() {
        let root = std::env::temp_dir().join(format!("rd-costyle-cli-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("Cli Look.costyle");
        std::fs::write(
            &file,
            r#"<SL Engine="1300"><E K="Contrast" V="20"/><E K="Unknown1" V="x"/></SL>"#,
        )
        .unwrap();
        let dir = root.join("styles");
        assert_eq!(
            cmd_style_import(&file, false, Some(dir.clone()), &opts(true)).unwrap(),
            exit_code::OK
        );
        assert!(!dir.exists(), "dry-run writes nothing");
        assert_eq!(
            cmd_style_import(&file, false, Some(dir.clone()), &opts(false)).unwrap(),
            exit_code::OK
        );
        let style = rune_editor_core::load_user_style_in_dir(&dir, "cli_look").unwrap();
        assert!(style.patch.contrast.is_some());
        // Re-import without --overwrite skips -> partial exit code.
        assert_eq!(
            cmd_style_import(&file, false, Some(dir.clone()), &opts(false)).unwrap(),
            exit_code::PARTIAL_OR_ASSERT
        );
        assert!(
            cmd_style_import(
                &root.join("missing.costyle"),
                false,
                Some(dir),
                &opts(false)
            )
            .is_err()
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn tool_preset_list_save_curve_and_edit_merge() {
        let root = std::env::temp_dir().join(format!("rd-tool-presets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let photo = root.join("p.jpg");
        std::fs::write(&photo, b"not decoded here").unwrap();
        let mut meta = PhotoMeta::default();
        meta.recipe.curves.rgb = vec![[0.0, 0.1], [1.0, 0.9]];
        meta.save_sidecar_in_place(&photo).unwrap();
        let dir = root.join("curves");
        let save = |overwrite| {
            cmd_tool_preset(
                ToolPresetCmd::SaveCurve {
                    photo: photo.clone(),
                    name: "Soft Fade".to_owned(),
                    overwrite,
                    dir: Some(dir.clone()),
                },
                &opts(false),
            )
        };
        assert_eq!(save(false).unwrap(), exit_code::OK);
        assert!(save(false).is_err(), "no silent overwrite");
        assert_eq!(save(true).unwrap(), exit_code::OK);
        assert!(dir.join("soft_fade.json").exists());
        assert_eq!(
            cmd_tool_preset(ToolPresetCmd::List { dir: Some(dir) }, &opts(false)).unwrap(),
            exit_code::OK
        );

        let merged = merge_edit_tool_presets(None, Some("matte"), Some("expand_range"))
            .unwrap()
            .unwrap();
        let mut r = rune_editor_core::DevelopRecipe::default();
        merged.apply_to(&mut r, None).unwrap();
        assert_eq!(r.curves.rgb[0], [0.0, 0.14]);
        assert!((r.levels.in_black - 0.04).abs() < 1e-6);
        assert!(merge_edit_tool_presets(None, None, None).unwrap().is_none());
        assert!(merge_edit_tool_presets(None, Some("bogus"), None).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn group_similar_options_validate() {
        assert!(similarity_options(Some(65), None, false).is_err());
        assert!(similarity_options(None, Some(-1.0), false).is_err());
        assert!(similarity_options(None, Some(f64::NAN), false).is_err());
        let o = similarity_options(Some(4), Some(5.0), false).unwrap();
        assert_eq!((o.threshold, o.max_time_gap_secs), (4, Some(5.0)));
        assert_eq!(
            similarity_options(None, None, true)
                .unwrap()
                .max_time_gap_secs,
            None
        );
    }

    #[test]
    fn rd_cull_group_similar_reports_stacks() {
        use clap::Parser;
        let root = std::env::temp_dir().join(format!("rd-group-similar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        for (name, bright) in [("a.png", 0u8), ("b.png", 8)] {
            image::RgbImage::from_fn(64, 48, |x, _| {
                let v = ((x * 4) as u8).saturating_add(bright);
                image::Rgb([v, v, v])
            })
            .save(root.join(name))
            .unwrap();
        }
        let cli = crate::Cli::try_parse_from([
            "rd",
            "cull",
            root.to_str().unwrap(),
            "--group-similar",
            "--threshold",
            "8",
        ])
        .unwrap();
        let crate::Command::Cull(args) = cli.command else {
            panic!("expected cull");
        };
        let code = cmd_group_similar(&args, &opts(false), |inputs| {
            Ok(inputs
                .iter()
                .flat_map(|d| std::fs::read_dir(d).unwrap().flatten().map(|e| e.path()))
                .collect())
        })
        .unwrap();
        assert_eq!(code, exit_code::OK);
        // --group-similar conflicts with mutating cull flags.
        assert!(
            crate::Cli::try_parse_from(["rd", "cull", "x.jpg", "--group-similar", "--pick"])
                .is_err()
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn slideshow_gui_args_validate() {
        assert!(
            slideshow_gui_args(&SlideshowArgs::default())
                .unwrap()
                .is_empty()
        );
        let a = SlideshowArgs {
            slideshow: true,
            interval: Some(2.5),
        };
        assert_eq!(
            slideshow_gui_args(&a).unwrap(),
            vec![
                "--slideshow".to_owned(),
                "--slideshow-interval=2.5".to_owned()
            ]
        );
        let bad = SlideshowArgs {
            slideshow: true,
            interval: Some(0.0),
        };
        assert!(slideshow_gui_args(&bad).is_err());
        use clap::Parser;
        assert!(crate::Cli::try_parse_from(["rd", "open", "--interval", "3"]).is_err());
    }

    #[test]
    fn whole_cli_definition_has_no_clap_conflicts() {
        // Flags flattened in by independent feature waves (`--group-similar`, `--slideshow`,
        // export `OutputArgs`, `--auto-tools`, …) must not collide or reference unknown ids.
        use clap::CommandFactory;
        crate::Cli::command().debug_assert();
    }

    #[test]
    fn shortcuts_html_respects_overwrite_and_settings_overrides() {
        let dir = std::env::temp_dir().join(format!("rune-cli-shortcuts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let settings = dir.join("settings.json");
        std::fs::write(&settings, r#"{"shortcuts":{"crop":"k"}}"#).unwrap();
        let out = dir.join("keys.html");
        let args = ShortcutsArgs {
            html: Some(out.clone()),
            overwrite: false,
            settings: Some(settings),
        };
        // Global `--dry-run` never writes the cheat sheet.
        assert_eq!(
            cmd_shortcuts(args.clone(), &opts(true)).unwrap(),
            exit_code::OK
        );
        assert!(!out.exists(), "--dry-run must not write {}", out.display());
        assert_eq!(
            cmd_shortcuts(args.clone(), &opts(false)).unwrap(),
            exit_code::OK
        );
        let html = std::fs::read_to_string(&out).unwrap();
        assert!(html.contains("<kbd>K</kbd>") && html.contains("Crop &amp; Geometry"));
        let err = cmd_shortcuts(args.clone(), &opts(false)).unwrap_err();
        assert_eq!(err.code, "OUTPUT_EXISTS");
        let again = ShortcutsArgs {
            overwrite: true,
            ..args
        };
        assert_eq!(cmd_shortcuts(again, &opts(false)).unwrap(), exit_code::OK);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
