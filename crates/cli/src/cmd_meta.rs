//! `rd meta` — IPTC / descriptive metadata, hierarchical keywords, Copy Metadata, and XMP sync.

use std::collections::BTreeMap;
use std::io::{self, BufRead};
use std::path::PathBuf;

use clap::{Args, Subcommand};
use rune_editor_core::xmp::{load_xmp_sidecar, write_xmp_sidecar, xmp_sidecar_path_for};
use rune_editor_core::{
    EditActor, IPTC_FIELDS, MetaCopyOptions, MetaPatch, MetaWriteOptions, PhotoMeta,
    apply_meta_patch_to_file, copy_patch_from, find_iptc_field, iptc_schema_json,
};
use serde_json::{Value, json};

use crate::commands::expand_input_paths;
use crate::{CliError, RuntimeOpts, emit_ok, exit_code};

/// Shared photo-target arguments for every `rd meta` subcommand.
#[derive(Args, Debug, Clone)]
pub struct MetaTargets {
    /// Photo paths or folders (optional when `--from-stdin` is set).
    pub paths: Vec<PathBuf>,
    /// Read additional photo paths one per line from stdin.
    #[arg(long)]
    pub from_stdin: bool,
    /// Recurse into sub-folders.
    #[arg(short, long)]
    pub recursive: bool,
}

/// XMP sidecar sync flags shared by mutating subcommands.
#[derive(Args, Debug, Clone, Copy, Default)]
pub struct XmpFlags {
    /// Also write a standards-compliant `<stem>.xmp` sidecar next to each photo.
    #[arg(long)]
    pub xmp: bool,
    /// Allow replacing an existing `.xmp` sidecar written by another application.
    #[arg(long)]
    pub xmp_overwrite: bool,
}

#[derive(Subcommand, Debug)]
pub enum MetaCmd {
    /// Print IPTC fields and keywords (`--field` to read a single field).
    Get {
        #[command(flatten)]
        targets: MetaTargets,
        /// Return only this field id (e.g. `title`, `creator`, `keywords`).
        #[arg(long)]
        field: Option<String>,
    },
    /// Set IPTC fields (`--set title="Sunset"`, repeatable; empty value clears) or apply a JSON `--patch`.
    Set {
        #[command(flatten)]
        targets: MetaTargets,
        /// `field=value` assignments (fields: `rd meta fields`).
        #[arg(long = "set", value_name = "FIELD=VALUE")]
        sets: Vec<String>,
        /// JSON `MetaPatch` (`{"set":{…},"add_keywords":[…],"remove_keywords":[…],"keywords":[…],"clear_keywords":bool}`) or `@file.json`.
        #[arg(long)]
        patch: Option<String>,
        #[command(flatten)]
        xmp: XmpFlags,
        /// Agent name recorded in provenance history.
        #[arg(long, default_value = "rd")]
        agent: String,
    },
    /// Manage hierarchical keywords (`Places|Europe|Paris`).
    Keyword {
        #[command(subcommand)]
        sub: KeywordCmd,
    },
    /// Copy metadata from one photo onto many (Capture One "Copy metadata to selection").
    Copy {
        /// Source photo whose metadata is copied.
        source: PathBuf,
        #[command(flatten)]
        targets: MetaTargets,
        /// Restrict to these comma-separated field ids (default: all text fields).
        #[arg(long, value_delimiter = ',')]
        fields: Vec<String>,
        /// Do not copy keywords.
        #[arg(long)]
        no_keywords: bool,
        /// Merge keywords into the destination instead of replacing them.
        #[arg(long)]
        merge_keywords: bool,
        /// Do not clear destination fields when the source field is empty.
        #[arg(long)]
        skip_empty: bool,
        #[command(flatten)]
        xmp: XmpFlags,
    },
    /// Write or import `<stem>.xmp` sidecars.
    Xmp {
        #[command(subcommand)]
        sub: XmpCmd,
    },
    /// List registered metadata fields, XMP mappings, and rename tokens.
    Fields,
}

#[derive(Subcommand, Debug)]
pub enum KeywordCmd {
    /// Add keywords (repeat `-k`).
    Add {
        #[command(flatten)]
        targets: MetaTargets,
        #[arg(short = 'k', long = "keyword", required = true)]
        keywords: Vec<String>,
        #[command(flatten)]
        xmp: XmpFlags,
    },
    /// Remove keywords: exact path, hierarchy prefix (removes descendants), or bare leaf name.
    Remove {
        #[command(flatten)]
        targets: MetaTargets,
        #[arg(short = 'k', long = "keyword", required = true)]
        keywords: Vec<String>,
        #[command(flatten)]
        xmp: XmpFlags,
    },
    /// List keywords across targets with per-keyword photo counts.
    List {
        #[command(flatten)]
        targets: MetaTargets,
        /// Report flattened (ancestor-expanded) keywords instead of hierarchy paths.
        #[arg(long)]
        flat: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum XmpCmd {
    /// Write `<stem>.xmp` sidecars from the current `.rune-edit.json` metadata.
    Write {
        #[command(flatten)]
        targets: MetaTargets,
        /// Allow replacing an `.xmp` written by another application.
        #[arg(long)]
        overwrite: bool,
    },
    /// Import rating / label / keywords / IPTC from existing `.xmp` sidecars into `.rune-edit.json`.
    Import {
        #[command(flatten)]
        targets: MetaTargets,
        /// Overwrite existing non-empty Rune metadata (default only fills empty fields).
        #[arg(long)]
        force: bool,
    },
}

fn collect(targets: &MetaTargets) -> Result<Vec<PathBuf>, CliError> {
    let mut inputs = targets.paths.clone();
    if targets.from_stdin {
        for line in io::stdin().lock().lines() {
            let line = line.map_err(|e| CliError::io(e.to_string()))?;
            let t = line.trim();
            if !t.is_empty() {
                inputs.push(PathBuf::from(t));
            }
        }
    }
    let files = expand_input_paths(&inputs, targets.recursive, &[])?;
    if files.is_empty() {
        return Err(CliError::not_found(
            "No photo targets supplied to `rd meta`.",
        ));
    }
    Ok(files)
}

fn actor(name: &str) -> EditActor {
    EditActor::Agent {
        name: name.to_owned(),
        job_id: None,
    }
}

fn parse_patch(raw: &str) -> Result<MetaPatch, CliError> {
    let text = if let Some(file) = raw.strip_prefix('@') {
        let md =
            std::fs::metadata(file).map_err(|e| CliError::not_found(format!("{file}: {e}")))?;
        if md.len() > 4 * 1024 * 1024 {
            return Err(CliError::validation("--patch file exceeds 4 MiB"));
        }
        std::fs::read_to_string(file).map_err(|e| CliError::io(e.to_string()))?
    } else {
        raw.to_owned()
    };
    let patch: MetaPatch = serde_json::from_str(&text)
        .map_err(|e| CliError::validation(format!("Invalid metadata --patch JSON: {e}")))?;
    patch.validate()?;
    Ok(patch)
}

fn run_patch(
    command: &str,
    files: &[PathBuf],
    patch: &MetaPatch,
    xmp: XmpFlags,
    agent: &str,
    opts: &RuntimeOpts,
) -> Result<u8, CliError> {
    patch.validate()?;
    let mut items = Vec::with_capacity(files.len());
    let mut changed = 0usize;
    for path in files {
        let res = apply_meta_patch_to_file(
            path,
            patch,
            actor(agent),
            MetaWriteOptions {
                dry_run: opts.dry_run,
                write_xmp: xmp.xmp,
                xmp_overwrite_foreign: xmp.xmp_overwrite,
            },
        )?;
        if !res.diffs.is_empty() {
            changed += 1;
        }
        items.push(json!({
            "path": path,
            "changed": !res.diffs.is_empty(),
            "diffs": res.diffs,
            "revision": res.meta.revision,
            "xmp": res.xmp,
            "metadata": res.meta.iptc.to_json(),
        }));
    }
    let human = format!(
        "{} metadata on {changed}/{} photo(s).",
        if opts.dry_run {
            "[dry-run] Would update"
        } else {
            "Updated"
        },
        files.len()
    );
    emit_ok(
        opts,
        command,
        json!({ "count": files.len(), "changed": changed, "items": items }),
        &human,
    );
    Ok(exit_code::OK)
}

fn load_meta_lenient(path: &std::path::Path) -> Result<PhotoMeta, CliError> {
    Ok(match PhotoMeta::load_sidecar(path)? {
        Some(m) => m,
        None => load_xmp_sidecar(path)
            .ok()
            .flatten()
            .map(rune_editor_core::xmp::photo_meta_from_xmp)
            .unwrap_or_default(),
    })
}

pub fn cmd_meta(sub: MetaCmd, opts: &RuntimeOpts) -> Result<u8, CliError> {
    match sub {
        MetaCmd::Fields => {
            let schema = iptc_schema_json();
            let human = IPTC_FIELDS
                .iter()
                .map(|f| format!("{:<18} {:<26} {}:{}", f.id, f.label, f.xmp_ns, f.xmp_name))
                .collect::<Vec<_>>()
                .join("\n");
            emit_ok(opts, "meta.fields", schema, &human);
            Ok(exit_code::OK)
        }
        MetaCmd::Get { targets, field } => {
            let files = collect(&targets)?;
            if let Some(f) = &field
                && f != "keywords"
                && find_iptc_field(f).is_none()
            {
                return Err(CliError::validation(format!(
                    "Unknown metadata field '{f}'"
                )));
            }
            let mut items = Vec::new();
            let mut human = String::new();
            for path in &files {
                let meta = load_meta_lenient(path)?;
                let data = match &field {
                    Some(f) if f == "keywords" => json!(meta.iptc.keywords),
                    Some(f) => json!(meta.iptc.get_field(f)?),
                    None => meta.iptc.to_json(),
                };
                human.push_str(&format!("{}\n", path.display()));
                match &field {
                    Some(_) => human.push_str(&format!("  {data}\n")),
                    None => {
                        for f in IPTC_FIELDS {
                            let v = f.get(&meta.iptc);
                            if !v.is_empty() {
                                human.push_str(&format!("  {:<18} {v}\n", f.label));
                            }
                        }
                        if !meta.iptc.keywords.is_empty() {
                            human.push_str(&format!(
                                "  {:<18} {}\n",
                                "Keywords",
                                meta.iptc.keywords.join(", ")
                            ));
                        }
                    }
                }
                items.push(json!({
                    "path": path,
                    "rating": meta.rating,
                    "flag": meta.flag,
                    "color_tag": meta.color_tag,
                    "has_xmp": xmp_sidecar_path_for(path).is_file(),
                    "metadata": data,
                }));
            }
            emit_ok(
                opts,
                "meta.get",
                json!({ "count": items.len(), "items": items }),
                human.trim_end(),
            );
            Ok(exit_code::OK)
        }
        MetaCmd::Set {
            targets,
            sets,
            patch,
            xmp,
            agent,
        } => {
            let mut p = match &patch {
                Some(raw) => parse_patch(raw)?,
                None => MetaPatch::default(),
            };
            for expr in &sets {
                let (k, v) = expr.split_once('=').ok_or_else(|| {
                    CliError::validation(format!("Invalid --set '{expr}' (expected `field=value`)"))
                })?;
                let f = find_iptc_field(k).ok_or_else(|| {
                    CliError::validation(format!(
                        "Unknown metadata field '{k}' (run `rd meta fields`)"
                    ))
                })?;
                p.set.insert(f.id.to_owned(), v.to_owned());
            }
            if p.is_empty() && !xmp.xmp {
                return Err(CliError::validation(
                    "Specify at least one --set field=value, --patch, or --xmp.",
                ));
            }
            let files = collect(&targets)?;
            run_patch("meta.set", &files, &p, xmp, &agent, opts)
        }
        MetaCmd::Keyword { sub } => match sub {
            KeywordCmd::Add {
                targets,
                keywords,
                xmp,
            } => {
                let files = collect(&targets)?;
                let p = MetaPatch {
                    add_keywords: keywords,
                    ..MetaPatch::default()
                };
                run_patch("meta.keyword.add", &files, &p, xmp, "rd", opts)
            }
            KeywordCmd::Remove {
                targets,
                keywords,
                xmp,
            } => {
                let files = collect(&targets)?;
                let p = MetaPatch {
                    remove_keywords: keywords,
                    ..MetaPatch::default()
                };
                run_patch("meta.keyword.remove", &files, &p, xmp, "rd", opts)
            }
            KeywordCmd::List { targets, flat } => {
                let files = collect(&targets)?;
                let mut counts: BTreeMap<String, usize> = BTreeMap::new();
                for path in &files {
                    let meta = load_meta_lenient(path)?;
                    let list = if flat {
                        meta.iptc.flat_keywords()
                    } else {
                        meta.iptc.hierarchical_keywords_expanded()
                    };
                    for k in list {
                        *counts.entry(k).or_default() += 1;
                    }
                }
                let items: Vec<Value> = counts
                    .iter()
                    .map(|(k, c)| json!({ "keyword": k, "count": c }))
                    .collect();
                let human = counts
                    .iter()
                    .map(|(k, c)| {
                        let depth = k.matches('|').count();
                        let leaf = k.rsplit('|').next().unwrap_or(k);
                        if flat {
                            format!("{k} ({c})")
                        } else {
                            format!("{}{leaf} ({c})", "  ".repeat(depth))
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                emit_ok(
                    opts,
                    "meta.keyword.list",
                    json!({ "photos": files.len(), "keywords": items }),
                    &human,
                );
                Ok(exit_code::OK)
            }
        },
        MetaCmd::Copy {
            source,
            targets,
            fields,
            no_keywords,
            merge_keywords,
            skip_empty,
            xmp,
        } => {
            if !source.is_file() {
                return Err(CliError::not_found(format!(
                    "Source photo not found: {}",
                    source.display()
                )));
            }
            let src = load_meta_lenient(&source)?;
            let patch = copy_patch_from(
                &src.iptc,
                &MetaCopyOptions {
                    fields: (!fields.is_empty()).then_some(fields),
                    keywords: !no_keywords,
                    merge_keywords,
                    skip_empty,
                },
            )?;
            let files: Vec<PathBuf> = collect(&targets)?
                .into_iter()
                .filter(|p| p != &source)
                .collect();
            run_patch("meta.copy", &files, &patch, xmp, "rd", opts)
        }
        MetaCmd::Xmp { sub } => match sub {
            XmpCmd::Write { targets, overwrite } => {
                let files = collect(&targets)?;
                let mut items = Vec::new();
                for path in &files {
                    let meta = load_meta_lenient(path)?;
                    let dest = xmp_sidecar_path_for(path);
                    if !opts.dry_run {
                        write_xmp_sidecar(path, &meta, overwrite)?;
                    }
                    items.push(json!({ "path": path, "xmp": dest }));
                }
                let human = format!(
                    "{} {} XMP sidecar(s).",
                    if opts.dry_run {
                        "[dry-run] Would write"
                    } else {
                        "Wrote"
                    },
                    items.len()
                );
                emit_ok(
                    opts,
                    "meta.xmp.write",
                    json!({ "count": items.len(), "items": items }),
                    &human,
                );
                Ok(exit_code::OK)
            }
            XmpCmd::Import { targets, force } => {
                let files = collect(&targets)?;
                let mut items = Vec::new();
                let mut imported = 0usize;
                for path in &files {
                    let Some(data) = load_xmp_sidecar(path)? else {
                        items.push(json!({ "path": path, "imported": false, "reason": "no_xmp" }));
                        continue;
                    };
                    let mut meta = PhotoMeta::load_sidecar(path)?.unwrap_or_default();
                    let mut patch = MetaPatch::default();
                    for f in IPTC_FIELDS {
                        let v = f.get(&data.iptc);
                        if !v.is_empty() && (force || f.get(&meta.iptc).is_empty()) {
                            patch.set.insert(f.id.to_owned(), v.to_owned());
                        }
                    }
                    patch.add_keywords = data.iptc.keywords.clone();
                    if force || meta.rating == 0 {
                        meta.rating = data.rating;
                    }
                    if force || meta.color_tag == rune_editor_core::ColorTag::None {
                        meta.color_tag = data.color_tag;
                    }
                    if force || meta.flag == rune_editor_core::CullFlag::None {
                        meta.flag = data.flag;
                    }
                    rune_editor_core::apply_meta_patch(&mut meta, &patch, actor("rd xmp import"))?;
                    if !opts.dry_run {
                        meta.save_sidecar_in_place(path)?;
                    }
                    imported += 1;
                    items.push(json!({
                        "path": path,
                        "imported": true,
                        "rating": meta.rating,
                        "color_tag": meta.color_tag,
                        "metadata": meta.iptc.to_json(),
                    }));
                }
                emit_ok(
                    opts,
                    "meta.xmp.import",
                    json!({ "count": files.len(), "imported": imported, "items": items }),
                    &format!(
                        "Imported XMP metadata into {imported}/{} photo(s).",
                        files.len()
                    ),
                );
                Ok(exit_code::OK)
            }
        },
    }
}

/// `rd rename` arguments (Capture One Batch Rename).
#[derive(Args, Debug)]
pub struct RenameArgs {
    #[command(flatten)]
    pub targets: MetaTargets,
    /// Naming template: `{ImageName}`, `{Counter}`, `{Date}`, `{Camera}`, `{Lens}`, `{ISO}`,
    /// `{Variant}`, `{Title}`, `{Headline}`, `{Creator}`, `{Copyright}`, `{Credit}`, `{City}`,
    /// `{State}`, `{Country}`, `{JobID}`, `{Keyword}`, `{Rating}`, `{ColorTag}`.
    #[arg(short, long)]
    pub template: String,
    /// First `{Counter}` value.
    #[arg(long, default_value_t = 1)]
    pub start: usize,
    /// Execute the renames (default is a dry-run preview).
    #[arg(long)]
    pub apply: bool,
}

pub fn cmd_rename(args: RenameArgs, opts: &RuntimeOpts) -> Result<u8, CliError> {
    use rune_editor_decode::rename::{RenameError, apply_batch_rename, plan_batch_rename};
    let files = collect(&args.targets)?;
    let map_err = |e: RenameError| match e {
        RenameError::DestinationExists(_) | RenameError::DuplicateDestination(_) => CliError {
            code: "RENAME_COLLISION",
            exit: exit_code::VALIDATION,
            message: e.to_string(),
            hint: Some(
                "Add `{Counter}` or another distinguishing token to the template.".to_owned(),
            ),
        },
        RenameError::NotAPhoto(_) | RenameError::TooMany => CliError::validation(e.to_string()),
        RenameError::Io { .. } => CliError::io(e.to_string()),
    };
    let plan = plan_batch_rename(&files, &args.template, args.start).map_err(map_err)?;
    let execute = args.apply && !opts.dry_run;
    let renamed = if execute {
        apply_batch_rename(&plan).map_err(map_err)?
    } else {
        0
    };
    let human = plan
        .iter()
        .flat_map(|g| g.moves.iter())
        .filter(|m| m.kind == "photo")
        .map(|m| {
            format!(
                "{} → {}",
                m.from.file_name().unwrap_or_default().to_string_lossy(),
                m.to.file_name().unwrap_or_default().to_string_lossy()
            )
        })
        .chain(std::iter::once(if execute {
            format!("Renamed {renamed} photo group(s).")
        } else {
            format!(
                "[dry-run] {} photo group(s) would be renamed; pass --apply to execute.",
                plan.iter().filter(|g| !g.is_noop()).count()
            )
        }))
        .collect::<Vec<_>>()
        .join("\n");
    emit_ok(
        opts,
        "rename",
        json!({
            "applied": execute,
            "groups": plan.len(),
            "renamed": renamed,
            "plan": plan,
        }),
        &human,
    );
    Ok(exit_code::OK)
}
