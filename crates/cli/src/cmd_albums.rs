//! `rd facets` (faceted counts) and `rd album` (persisted Smart Albums).

use std::path::{Path, PathBuf};

use clap::{Args, Subcommand};
use rune_editor_core::albums::{
    MatchMode, SessionSettings, SmartAlbum, album_rule_schema_json, compute_facets,
    parse_rule_expr, session_file_path,
};
use rune_editor_decode::facets::{album_members, photo_facts_many};
use serde_json::json;

use crate::commands::expand_input_paths;
use crate::{CliError, RuntimeOpts, emit_ok, exit_code};

#[derive(Args, Debug)]
pub struct FacetsArgs {
    /// Session folder to scan.
    pub dir: PathBuf,
    #[arg(short, long)]
    pub recursive: bool,
    /// Restrict counts to members of this Smart Album.
    #[arg(long)]
    pub album: Option<String>,
}

#[derive(Subcommand, Debug)]
pub enum AlbumCmd {
    /// List Smart Albums saved in `<dir>/.rune-session.json` with member counts.
    List {
        dir: PathBuf,
        #[arg(short, long)]
        recursive: bool,
    },
    /// Print the photos matching a Smart Album.
    Show {
        dir: PathBuf,
        #[arg(long)]
        name: String,
        #[arg(short, long)]
        recursive: bool,
    },
    /// Create or replace a Smart Album (`--rule min_rating=3 --rule keyword=Places|Paris`).
    Save {
        dir: PathBuf,
        #[arg(long)]
        name: String,
        /// Rule expressions: min_rating=, rating=, flag=, color_tag=, keyword=, camera=, lens=,
        /// iso>=, iso<=, date=, orientation=, text=.
        #[arg(long = "rule")]
        rules: Vec<String>,
        /// Match ANY rule instead of ALL rules.
        #[arg(long)]
        any: bool,
    },
    /// Delete a Smart Album.
    Delete {
        dir: PathBuf,
        #[arg(long)]
        name: String,
    },
    /// Print rule syntax and limits.
    Schema,
}

fn ensure_dir(dir: &Path) -> Result<(), CliError> {
    if !dir.is_dir() {
        return Err(CliError::not_found(format!(
            "Session folder not found: {}",
            dir.display()
        )));
    }
    Ok(())
}

fn scan(dir: &Path, recursive: bool) -> Result<Vec<PathBuf>, CliError> {
    expand_input_paths(&[dir.to_path_buf()], recursive, &[])
}

fn find_album(dir: &Path, name: &str) -> Result<SmartAlbum, CliError> {
    SessionSettings::load(dir)?
        .find(name)
        .cloned()
        .ok_or_else(|| CliError::not_found(format!("No Smart Album named '{name}'")))
}

pub fn cmd_facets(args: FacetsArgs, opts: &RuntimeOpts) -> Result<u8, CliError> {
    ensure_dir(&args.dir)?;
    let mut facts = photo_facts_many(&scan(&args.dir, args.recursive)?);
    if let Some(name) = &args.album {
        let album = find_album(&args.dir, name)?;
        facts.retain(|f| album.matches(f));
    }
    let facets = compute_facets(&facts);
    let mut human = format!("{} photo(s)\n", facets.total);
    for (label, map) in [
        ("Camera", &facets.camera),
        ("Lens", &facets.lens),
        ("ISO", &facets.iso),
        ("Month", &facets.date),
        ("Orientation", &facets.orientation),
        ("Rating", &facets.rating),
        ("Flag", &facets.flag),
        ("Color Tag", &facets.color_tag),
        ("Keyword", &facets.keyword),
    ] {
        let line = map
            .iter()
            .map(|(k, c)| format!("{k} ({c})"))
            .collect::<Vec<_>>()
            .join(", ");
        human.push_str(&format!("{label:<12} {line}\n"));
    }
    emit_ok(
        opts,
        "facets",
        serde_json::to_value(&facets).unwrap_or_default(),
        human.trim_end(),
    );
    Ok(exit_code::OK)
}

pub fn cmd_album(sub: AlbumCmd, opts: &RuntimeOpts) -> Result<u8, CliError> {
    match sub {
        AlbumCmd::Schema => {
            emit_ok(opts, "album.schema", album_rule_schema_json(), "");
            Ok(exit_code::OK)
        }
        AlbumCmd::List { dir, recursive } => {
            ensure_dir(&dir)?;
            let settings = SessionSettings::load(&dir)?;
            let facts = if settings.smart_albums.is_empty() {
                Vec::new()
            } else {
                photo_facts_many(&scan(&dir, recursive)?)
            };
            let items: Vec<_> = settings
                .smart_albums
                .iter()
                .map(|a| {
                    json!({
                        "name": a.name,
                        "match_mode": a.match_mode,
                        "rules": a.rules,
                        "count": facts.iter().filter(|f| a.matches(f)).count(),
                    })
                })
                .collect();
            let human = items
                .iter()
                .map(|i| format!("{} ({})", i["name"].as_str().unwrap_or(""), i["count"]))
                .collect::<Vec<_>>()
                .join("\n");
            emit_ok(
                opts,
                "album.list",
                json!({ "session_file": session_file_path(&dir), "albums": items }),
                &human,
            );
            Ok(exit_code::OK)
        }
        AlbumCmd::Show {
            dir,
            name,
            recursive,
        } => {
            ensure_dir(&dir)?;
            let album = find_album(&dir, &name)?;
            let members = album_members(&album, &photo_facts_many(&scan(&dir, recursive)?));
            let human = members
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join("\n");
            emit_ok(
                opts,
                "album.show",
                json!({ "album": album, "count": members.len(), "paths": members }),
                &human,
            );
            Ok(exit_code::OK)
        }
        AlbumCmd::Save {
            dir,
            name,
            rules,
            any,
        } => {
            ensure_dir(&dir)?;
            let rules = rules
                .iter()
                .map(|r| parse_rule_expr(r))
                .collect::<Result<Vec<_>, _>>()?;
            let album = SmartAlbum {
                name,
                match_mode: if any { MatchMode::Any } else { MatchMode::All },
                rules,
            }
            .validated()?;
            let mut settings = SessionSettings::load(&dir)?;
            settings.upsert(&album)?;
            if !opts.dry_run {
                settings.save(&dir)?;
            }
            emit_ok(
                opts,
                "album.save",
                json!({ "album": album, "session_file": session_file_path(&dir) }),
                &format!("Saved Smart Album '{}'.", album.name),
            );
            Ok(exit_code::OK)
        }
        AlbumCmd::Delete { dir, name } => {
            ensure_dir(&dir)?;
            let mut settings = SessionSettings::load(&dir)?;
            if !settings.remove(&name) {
                return Err(CliError::not_found(format!(
                    "No Smart Album named '{name}'"
                )));
            }
            if !opts.dry_run {
                settings.save(&dir)?;
            }
            emit_ok(
                opts,
                "album.delete",
                json!({ "deleted": name }),
                &format!("Deleted Smart Album '{name}'."),
            );
            Ok(exit_code::OK)
        }
    }
}
