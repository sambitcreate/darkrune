//! `rd session template save|list|delete|show` and `rd session init <dir> --template NAME`
//! (Capture One Session Templates).

use std::path::{Path, PathBuf};

use clap::Subcommand;
use rune_editor_core::session_template::{
    SessionTemplate, SessionTemplateDefaults, create_session_from_template_at,
    delete_session_template_in_dir, list_session_templates_in_dir, load_session_template_in_dir,
    save_session_template_in_dir, save_template_from_session, session_template_schema_json,
};
use serde_json::{Value, json};

use crate::{CliError, RuntimeOpts, emit_ok, exit_code};

#[derive(Subcommand, Debug)]
pub enum SessionTemplateCmd {
    /// Save the structure/settings of an existing session folder as a named template.
    Save {
        /// Existing session root folder to capture.
        dir: PathBuf,
        /// Template name (letters, digits, spaces, `-`, `_`).
        #[arg(long)]
        name: String,
        /// Default User Style / preset to auto-apply on import & hot-folder ingest.
        #[arg(long)]
        style: Option<String>,
        /// Default export recipe name.
        #[arg(long)]
        export_recipe: Option<String>,
        /// Default output naming template (e.g. `{name}_{counter:4}`).
        #[arg(long)]
        naming: Option<String>,
        /// Default IPTC creator stamped on import (only when empty).
        #[arg(long)]
        creator: Option<String>,
        /// Default IPTC copyright stamped on import (only when empty).
        #[arg(long)]
        copyright: Option<String>,
        /// Extra subfolder to add (repeatable, single path component, max 16 total).
        #[arg(long = "extra-folder")]
        extra_folders: Vec<String>,
        /// Replace an existing template with the same name.
        #[arg(long)]
        overwrite: bool,
    },
    /// List the built-in `Default` template and all saved templates.
    List,
    /// Print a template's full JSON definition.
    Show { name: String },
    /// Delete a saved template (the built-in `Default` cannot be deleted).
    Delete { name: String },
    /// Print the template JSON schema.
    Schema,
}

/// Dispatches `rd session template …` against `templates_dir`.
pub fn cmd_session_template(
    sub: SessionTemplateCmd,
    templates_dir: &Path,
    opts: &RuntimeOpts,
) -> Result<u8, CliError> {
    match sub {
        SessionTemplateCmd::Schema => {
            emit_ok(
                opts,
                "session.template.schema",
                session_template_schema_json(),
                "",
            );
        }
        SessionTemplateCmd::List => {
            let list = list_session_templates_in_dir(templates_dir)?;
            let items: Vec<Value> = list.iter().map(SessionTemplate::summary_json).collect();
            let human = list
                .iter()
                .map(|t| {
                    format!(
                        "{}{}  [{} + {} extra folder(s), {} album(s)]",
                        t.name,
                        if t.is_builtin() { " (built-in)" } else { "" },
                        t.folders.capture,
                        t.extra_folders.len(),
                        t.smart_albums.len()
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            emit_ok(
                opts,
                "session.template.list",
                json!({ "templates": items, "dir": templates_dir }),
                &human,
            );
        }
        SessionTemplateCmd::Show { name } => {
            let t = load_session_template_in_dir(templates_dir, &name)?;
            let data = serde_json::to_value(&t).unwrap_or_default();
            let human = serde_json::to_string_pretty(&t).unwrap_or_default();
            emit_ok(opts, "session.template.show", data, &human);
        }
        SessionTemplateCmd::Delete { name } => {
            if opts.dry_run {
                emit_ok(
                    opts,
                    "session.template.delete",
                    json!({ "name": name, "deleted": false, "dry_run": true }),
                    &format!("[dry-run] Would delete session template '{name}'"),
                );
                return Ok(exit_code::OK);
            }
            if !delete_session_template_in_dir(templates_dir, &name)? {
                return Err(CliError::not_found(format!(
                    "No session template named '{name}'"
                )));
            }
            emit_ok(
                opts,
                "session.template.delete",
                json!({ "name": name, "deleted": true }),
                &format!("Deleted session template '{name}'"),
            );
        }
        SessionTemplateCmd::Save {
            dir,
            name,
            style,
            export_recipe,
            naming,
            creator,
            copyright,
            extra_folders,
            overwrite,
        } => {
            let mut t = save_template_from_session(&dir, &name)?;
            if style.is_some() {
                t.default_style = style;
            }
            if export_recipe.is_some() {
                t.default_export_recipe = export_recipe;
            }
            if naming.is_some() {
                t.naming_template = naming;
            }
            if let Some(c) = creator {
                t.default_iptc.creator = c;
            }
            if let Some(c) = copyright {
                t.default_iptc.copyright = c;
            }
            for e in extra_folders {
                if !t.extra_folders.iter().any(|x| x.eq_ignore_ascii_case(&e)) {
                    t.extra_folders.push(e);
                }
            }
            let t = t.validated()?;
            let path = if opts.dry_run {
                None
            } else {
                Some(save_session_template_in_dir(templates_dir, &t, overwrite)?)
            };
            let mut data = t.summary_json();
            data["path"] = json!(path);
            data["dry_run"] = json!(opts.dry_run);
            let human = format!(
                "{} session template '{}' ({} extra folder(s), {} Smart Album(s))",
                if opts.dry_run {
                    "[dry-run] Would save"
                } else {
                    "Saved"
                },
                t.name,
                t.extra_folders.len(),
                t.smart_albums.len()
            );
            emit_ok(opts, "session.template.save", data, &human);
        }
    }
    Ok(exit_code::OK)
}

/// `rd session init <dir> --template NAME`.
pub fn cmd_session_init_with_template(
    dir: &Path,
    template: &str,
    templates_dir: &Path,
    opts: &RuntimeOpts,
) -> Result<u8, CliError> {
    let t = load_session_template_in_dir(templates_dir, template)?;
    let rep = create_session_from_template_at(dir, &t, opts.dry_run)?;
    let data = serde_json::to_value(&rep).unwrap_or_default();
    let human = format!(
        "{} session at {} from template '{}'\n  Capture: {}\n  Selects: {}\n  Output:  {}\n  Trash:   {}{}\n  Smart Albums seeded: {}",
        if opts.dry_run {
            "[dry-run] Would initialize"
        } else {
            "Initialized"
        },
        rep.root.display(),
        rep.template,
        rep.capture.display(),
        rep.selects.display(),
        rep.output.display(),
        rep.trash.display(),
        rep.extra_folders
            .iter()
            .map(|p| format!("\n  Extra:   {}", p.display()))
            .collect::<String>(),
        rep.smart_albums_seeded,
    );
    emit_ok(opts, "session.init", data, &human);
    Ok(exit_code::OK)
}

/// Default User Style recorded by the session template for a hot folder (`dir` or its parent).
pub fn template_default_style_for(dir: &Path) -> Option<String> {
    SessionTemplateDefaults::find_for(dir).and_then(|d| d.default_style)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ResolvedFormat;

    fn opts(dry_run: bool) -> RuntimeOpts {
        RuntimeOpts {
            format: ResolvedFormat::Json,
            dry_run,
            quiet: true,
            verbose: false,
            backend: crate::BackendMode::Cpu,
        }
    }

    fn tmp(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let p =
            std::env::temp_dir().join(format!("rd_cli_tpl_{tag}_{}_{nanos}", std::process::id()));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn cli_session_template_save_list_show_init_delete() {
        let base = tmp("e2e");
        let tdir = base.join("templates");
        let src = base.join("src_session");
        let o = opts(false);
        // Build a source session with an extra folder and a Smart Album.
        cmd_session_init_with_template(&src, "Default", &tdir, &o).unwrap();
        std::fs::create_dir(src.join("Retouch")).unwrap();
        let mut settings = rune_editor_core::albums::SessionSettings::default();
        settings
            .upsert(&rune_editor_core::albums::SmartAlbum {
                name: "Picks".into(),
                match_mode: rune_editor_core::albums::MatchMode::All,
                rules: vec![rune_editor_core::albums::AlbumRule::Flag(
                    rune_editor_core::CullFlag::Pick,
                )],
            })
            .unwrap();
        settings.save(&src).unwrap();

        let save = |overwrite| SessionTemplateCmd::Save {
            dir: src.clone(),
            name: "Studio".into(),
            style: Some("warm-film".into()),
            export_recipe: Some("Web".into()),
            naming: None,
            creator: Some("Jane".into()),
            copyright: Some("© Jane".into()),
            extra_folders: vec!["Proofs".into()],
            overwrite,
        };
        // Dry run writes nothing.
        cmd_session_template(save(false), &tdir, &opts(true)).unwrap();
        assert!(!tdir.join("studio.json").exists());
        cmd_session_template(save(false), &tdir, &o).unwrap();
        assert!(tdir.join("studio.json").is_file());
        assert!(
            cmd_session_template(save(false), &tdir, &o).is_err(),
            "no-clobber default"
        );
        cmd_session_template(save(true), &tdir, &o).unwrap();
        cmd_session_template(SessionTemplateCmd::List, &tdir, &o).unwrap();
        cmd_session_template(
            SessionTemplateCmd::Show {
                name: "studio".into(),
            },
            &tdir,
            &o,
        )
        .unwrap();

        let dst = base.join("new_session");
        cmd_session_init_with_template(&dst, "Studio", &tdir, &o).unwrap();
        for d in ["Capture", "Selects", "Output", "Trash", "Retouch", "Proofs"] {
            assert!(dst.join(d).is_dir(), "{d}");
        }
        let seeded = rune_editor_core::albums::SessionSettings::load(&dst).unwrap();
        assert_eq!(seeded.smart_albums.len(), 1);
        assert_eq!(
            template_default_style_for(&dst.join("Capture")).as_deref(),
            Some("warm-film")
        );

        // Unsafe names / unknown templates are rejected.
        assert!(cmd_session_init_with_template(&dst, "../evil", &tdir, &o).is_err());
        assert!(cmd_session_init_with_template(&base.join("x"), "Nope", &tdir, &o).is_err());
        assert!(
            cmd_session_init_with_template(Path::new("/tmp/../escape"), "Default", &tdir, &o)
                .is_err()
        );
        assert!(
            cmd_session_template(
                SessionTemplateCmd::Delete {
                    name: "Default".into()
                },
                &tdir,
                &o
            )
            .is_err()
        );
        cmd_session_template(
            SessionTemplateCmd::Delete {
                name: "Studio".into(),
            },
            &tdir,
            &o,
        )
        .unwrap();
        assert!(!tdir.join("studio.json").exists());
        let _ = std::fs::remove_dir_all(&base);
    }
}
