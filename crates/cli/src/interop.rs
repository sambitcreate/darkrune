//! `rd` subcommands for the Styles-interop / Viewer / Culling parity wave:
//! Capture One `.costyle` / `.costylepack` import.

use std::path::{Path, PathBuf};

use rune_editor_core::costyle::import_style_file_into_dir;
use rune_editor_core::default_styles_dir;
use serde_json::json;

use crate::{CliError, RuntimeOpts, emit_ok, exit_code};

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
}
