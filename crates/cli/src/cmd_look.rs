//! `rd look` — First-class repeatable Creative Looks (`.rlook.json`) CLI.
//!
//! Subcommands:
//! - `rd look list [--family ...] [--mood ...] [--builtin-only | --user-only]`
//! - `rd look show <id_or_photo>`
//! - `rd look save <photo> --name <name> [--description ...] [--tags a,b] [--mood a,b] [--seed-policy locked|per-photo] [--auto-suffix] [--overwrite]`
//! - `rd look apply <look_id> <paths...> [--intensity 1.0] [--seed <u64> | --per-photo-seed [--salt <u64>]] [--dry-run] [--recursive] [--picks]`
//! - `rd look macro <photo> --target <look-intensity|texture|grain|matte|halation|border|color> --value <f32>`
//! - `rd look remix <look_a> <look_b> <paths...> [--weight 0.5] [--seed <u64> | --per-photo-seed [--salt <u64>]] [--save-as <name>]`
//! - `rd look randomize <photo> [--scope seed|subtle|wild] [--seed <u64>]`
//! - `rd look export <id> -o <file.rlook.json> [--overwrite]`
//! - `rd look import <file.rlook.json> [--name <name>] [--auto-suffix] [--overwrite]`
//! - `rd look delete <id>`

use std::path::{Path, PathBuf};

use clap::Subcommand;
use rune_editor_core::{
    CreativeLayer, CreativeLayerKind, CreativeLook, CullFlag, EditActor, LOOK_FILE_EXTENSION,
    LookMacroTarget, MAX_CREATIVE_LAYERS, PhotoMeta, SeedOverride, SeedPolicy, VariationMode,
    apply_look_macro, apply_look_with_seed, builtin_looks, compute_macro_value_from_layers,
    compute_photo_seed, default_looks_dir, delete_user_look_in_dir, export_look_to_path,
    extract_look_from_recipe, import_look_from_path, is_builtin_look_id, list_user_looks_in_dir,
    look_user_texture_dependencies, photo_seed_key, randomize_look_variation, recipe_field_diffs,
    remix_looks, resolve_look, sanitize_look_slug, save_user_look_in_dir, splitmix64_step,
    unique_user_look_id_in_dir,
};
use rune_editor_decode::{guard_not_source, is_raw_extension, is_supported_photo};
use serde_json::{Value, json};

use crate::{CliError, RuntimeOpts, commands::expand_input_paths, emit_ok, exit_code};

#[derive(Subcommand, Debug)]
pub enum LookCmd {
    /// List all curated built-in Looks and saved user `.rlook.json` Looks.
    List {
        /// Filter by aesthetic family substring (e.g. `Editorial`, `Nocturnal`, `Zine`).
        #[arg(long)]
        family: Option<String>,
        /// Filter by mood tag (e.g. `warm`, `bw`, `nocturnal`, `pastel`).
        #[arg(long)]
        mood: Option<String>,
        /// Show only built-in looks.
        #[arg(long, conflicts_with = "user_only")]
        builtin_only: bool,
        /// Show only saved user looks.
        #[arg(long, conflicts_with = "builtin_only")]
        user_only: bool,
    },
    /// Show full DNA, pre-grade patch, creative layers, and macros for a Look (or active look & live macro values on a photo).
    Show {
        /// Look ID, name, `.rlook.json` path, or photo path to inspect active look macros.
        id: String,
    },
    /// Save a photo's current develop grade + creative stack as a repeatable `.rlook.json` Look.
    Save {
        /// Source photo whose sidecar recipe + creative stack will be extracted.
        photo: PathBuf,
        /// Display name for the saved Look.
        #[arg(long)]
        name: String,
        /// Optional explicit slug ID (derived from `--name` when omitted).
        #[arg(long)]
        id: Option<String>,
        /// Optional description.
        #[arg(long, default_value = "")]
        description: String,
        /// Comma-separated tags.
        #[arg(long, value_delimiter = ',')]
        tags: Vec<String>,
        /// Comma-separated mood descriptors.
        #[arg(long, value_delimiter = ',')]
        mood: Vec<String>,
        /// Seed policy: `per-photo` (default, deterministic per photo) or `locked` (fixed seed).
        #[arg(long = "seed-policy", default_value = "per-photo")]
        seed_policy: String,
        /// Optional explicit seed / salt for the seed policy.
        #[arg(long)]
        seed: Option<u64>,
        /// Automatically append a unique suffix (e.g. `_custom` or `_2`) on built-in or existing ID collision.
        #[arg(long = "auto-suffix")]
        auto_suffix: bool,
        /// Allow overwriting an existing user Look with the same ID.
        #[arg(long)]
        overwrite: bool,
    },
    /// Apply a built-in, user, or `.rlook.json` Look non-destructively to one or more photos (preserving crop/geometry).
    Apply {
        /// Look ID, name, or `.rlook.json` path.
        look_id: String,
        /// One or more photo files or directories.
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        /// Look blend intensity (`0.0..=1.0`, default `1.0`).
        #[arg(long, default_value_t = 1.0)]
        intensity: f32,
        /// Force a locked `look_seed` across all photos (conflicts with `--per-photo-seed` / `--salt`).
        #[arg(long, conflicts_with_all = ["per_photo_seed", "salt"])]
        seed: Option<u64>,
        /// Force deterministic per-photo seed hashing using canonical filename keys even for `locked` looks.
        #[arg(long = "per-photo-seed")]
        per_photo_seed: bool,
        /// Custom salt mixed deterministically with each photo's canonical seed key (`--per-photo-seed` implied).
        #[arg(long)]
        salt: Option<u64>,
        /// Preserve each photo's existing white balance (temperature/tint/preset).
        #[arg(long = "preserve-wb")]
        preserve_wb: bool,
        /// Recurse into subdirectories.
        #[arg(short, long)]
        recursive: bool,
        /// Apply only to photos flagged as Pick.
        #[arg(long)]
        picks: bool,
        /// Apply only to photos with star rating >= N.
        #[arg(long)]
        min_rating: Option<u8>,
        /// Provenance actor label.
        #[arg(long, default_value = "look")]
        agent: String,
    },
    /// Adjust a Look macro control (`look-intensity`, `texture`, `grain`, `matte`, `halation`, `border`, `color`) on a photo.
    Macro {
        /// Photo file path.
        photo: PathBuf,
        /// Macro target: `look-intensity`, `texture`, `grain`, `matte`, `halation`, `border`, or `color`.
        #[arg(long)]
        target: String,
        /// Macro value (`0.0..=1.0` for `look-intensity`; `0.0..=2.0` for stack macros).
        #[arg(long)]
        value: f32,
        /// Provenance actor label.
        #[arg(long, default_value = "look")]
        agent: String,
    },
    /// Remix two Looks (`weight` 0.0 = all A, 1.0 = all B), apply to photos, and/or save as a new Look.
    Remix {
        /// First Look ID / name / `.rlook.json`.
        look_a: String,
        /// Second Look ID / name / `.rlook.json`.
        look_b: String,
        /// Optional photo files or directories to apply the remixed Look to.
        paths: Vec<PathBuf>,
        /// Remix balance (`0.0..=1.0`, default `0.5`).
        #[arg(long, default_value_t = 0.5)]
        weight: f32,
        /// Application intensity (`0.0..=1.0`, default `1.0`).
        #[arg(long, default_value_t = 1.0)]
        intensity: f32,
        /// Force a locked `look_seed` across all photos (conflicts with `--per-photo-seed` / `--salt`).
        #[arg(long, conflicts_with_all = ["per_photo_seed", "salt"])]
        seed: Option<u64>,
        /// Force deterministic per-photo seeding across multiple photos.
        #[arg(long = "per-photo-seed")]
        per_photo_seed: bool,
        /// Custom salt mixed deterministically with each photo's canonical seed key.
        #[arg(long)]
        salt: Option<u64>,
        /// Preserve existing white balance.
        #[arg(long = "preserve-wb")]
        preserve_wb: bool,
        /// Save the remixed Look into `~/.config/rune-darkroom/looks/` under this name.
        #[arg(long = "save-as")]
        save_as: Option<String>,
        /// Automatically append a unique suffix if `--save-as` collides with a built-in or existing user Look.
        #[arg(long = "auto-suffix")]
        auto_suffix: bool,
        /// Recurse into subdirectories.
        #[arg(short, long)]
        recursive: bool,
        /// Apply only to photos flagged as Pick.
        #[arg(long)]
        picks: bool,
        /// Apply only to photos with star rating >= N.
        #[arg(long)]
        min_rating: Option<u8>,
        /// Provenance actor label.
        #[arg(long, default_value = "look")]
        agent: String,
    },
    /// Produce a deterministic randomized variation (`seed`, `subtle`, or `wild`) of a photo's creative stack.
    Randomize {
        /// Photo file path.
        photo: PathBuf,
        /// Randomization scope: `seed`, `subtle`, or `wild`.
        #[arg(long, default_value = "seed")]
        scope: String,
        /// Optional explicit seed (deterministically advanced when omitted).
        #[arg(long)]
        seed: Option<u64>,
        /// Provenance actor label.
        #[arg(long, default_value = "look")]
        agent: String,
    },
    /// Export a built-in or user Look to a portable `.rlook.json` file.
    Export {
        /// Look ID or name.
        id: String,
        /// Destination `.rlook.json` path.
        #[arg(short, long = "out")]
        out: PathBuf,
        /// Allow overwriting an existing `.rlook.json` file (default: false).
        #[arg(long)]
        overwrite: bool,
    },
    /// Import a `.rlook.json` file into `~/.config/rune-darkroom/looks/`.
    Import {
        /// Source `.rlook.json` file.
        file: PathBuf,
        /// Optional custom Look name / slug override.
        #[arg(long)]
        name: Option<String>,
        /// Automatically append a unique suffix on built-in or existing user Look ID collision.
        #[arg(long = "auto-suffix")]
        auto_suffix: bool,
        /// Allow overwriting an existing saved user Look (default: false).
        #[arg(long)]
        overwrite: bool,
    },
    /// Delete a saved user Look from `~/.config/rune-darkroom/looks/`.
    Delete {
        /// User Look ID or name.
        id: String,
    },
}

/// Resolves a Look by built-in ID, saved user Look ID/name, or `.rlook.json` file path.
pub(crate) fn resolve_look_or_file(id: &str) -> Result<CreativeLook, CliError> {
    if let Ok(found) = resolve_look(id, None) {
        return Ok(found);
    }
    let path = Path::new(id);
    if path.is_file() {
        validate_rlook_extension(path)?;
        return Ok(import_look_from_path(path)?);
    }
    Err(CliError::not_found(format!(
        "Look '{id}' not found. Run `rd look list` to view available built-in and saved looks."
    )))
}

fn validate_rlook_extension(path: &Path) -> Result<(), CliError> {
    let fname = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if is_raw_extension(path) {
        return Err(CliError::validation(format!(
            "Refusing to read/write RAW photo path as a Look file: {}",
            path.display()
        )));
    }
    if !fname.ends_with(LOOK_FILE_EXTENSION) {
        return Err(CliError::validation(format!(
            "Look files must use the `{LOOK_FILE_EXTENSION}` extension (got '{}')",
            path.display()
        )));
    }
    Ok(())
}

fn check_unit(v: f32, flag: &str) -> Result<f32, CliError> {
    if !v.is_finite() || !(0.0..=1.0).contains(&v) {
        return Err(CliError::validation(format!(
            "--{flag} must be within 0.0..=1.0 (got {v})"
        )));
    }
    Ok(v)
}

fn check_macro_value(v: f32, max: f32) -> Result<f32, CliError> {
    if !v.is_finite() || !(0.0..=max).contains(&v) {
        return Err(CliError::validation(format!(
            "--value must be finite within 0.0..={max} (got {v})"
        )));
    }
    Ok(v)
}

fn resolve_cli_seed_override(
    look: &CreativeLook,
    seed: Option<u64>,
    per_photo_seed: bool,
    salt: Option<u64>,
) -> SeedOverride {
    if let Some(locked) = seed {
        SeedOverride::Locked(locked)
    } else if let Some(custom_salt) = salt {
        SeedOverride::Salt(custom_salt)
    } else if per_photo_seed {
        let policy_salt = match look.seed_policy {
            SeedPolicy::Locked { seed: s } => s,
            SeedPolicy::PerPhotoDeterministic { salt: s } => s,
        };
        SeedOverride::Salt(policy_salt)
    } else {
        SeedOverride::UsePolicy
    }
}

fn seed_override_json(seed_override: SeedOverride) -> Value {
    match seed_override {
        SeedOverride::UsePolicy => json!({ "mode": "use_policy" }),
        SeedOverride::Locked(s) => json!({
            "mode": "locked",
            "seed": s,
            "seed_str": s.to_string(),
        }),
        SeedOverride::Salt(s) => json!({
            "mode": "salt",
            "salt": s,
            "salt_str": s.to_string(),
        }),
    }
}

fn scaled_baseline_layers(look: &CreativeLook, intensity: f32) -> Vec<CreativeLayer> {
    let s = if intensity.is_finite() {
        intensity.clamp(0.0, 1.0)
    } else {
        1.0
    };
    look.sanitized()
        .creative_layers
        .iter()
        .take(MAX_CREATIVE_LAYERS)
        .map(|l| {
            let mut scaled = l.sanitized();
            if !matches!(scaled.kind, CreativeLayerKind::BorderFrame { .. }) {
                scaled.opacity = (scaled.opacity * s).clamp(0.0, 1.0);
            } else if s <= 1e-4 {
                scaled.opacity = 0.0;
            }
            scaled
        })
        .collect()
}

fn active_baseline_layers(recipe: &rune_editor_core::DevelopRecipe) -> Vec<CreativeLayer> {
    if let Some(active) = &recipe.active_look
        && let Ok(look_def) = resolve_look(&active.id, None)
    {
        return scaled_baseline_layers(&look_def, active.intensity);
    }
    recipe.creative_layers.clone()
}

fn resolve_save_slug(
    looks_dir: &Path,
    raw_id: &str,
    auto_suffix: bool,
    overwrite: bool,
) -> Result<String, CliError> {
    let slug = sanitize_look_slug(raw_id)?;
    if is_builtin_look_id(&slug) {
        if auto_suffix {
            return Ok(unique_user_look_id_in_dir(looks_dir, &slug)?);
        }
        return Err(CliError::validation(format!(
            "Cannot save user Look under reserved built-in ID '{slug}'. Choose a distinct `--id`/`--name` (e.g. '{slug}_custom') or pass `--auto-suffix`."
        )));
    }
    let dest = looks_dir.join(format!("{slug}{LOOK_FILE_EXTENSION}"));
    if dest.exists() && !overwrite {
        if auto_suffix {
            return Ok(unique_user_look_id_in_dir(looks_dir, &slug)?);
        }
        return Err(CliError::validation(format!(
            "Look '{slug}' already exists at {}. Pass `--overwrite` to replace it or `--auto-suffix` to allocate a unique ID.",
            dest.display()
        )));
    }
    Ok(slug)
}

#[allow(clippy::too_many_arguments)]
fn apply_look_to_targets(
    look: &CreativeLook,
    paths: &[PathBuf],
    intensity: f32,
    seed_override: SeedOverride,
    preserve_wb: bool,
    recursive: bool,
    picks: bool,
    min_rating: Option<u8>,
    agent: &str,
    action_label: &str,
    opts: &RuntimeOpts,
) -> Result<Vec<Value>, CliError> {
    let files = expand_input_paths(paths, recursive, &[])?;
    if files.is_empty() {
        return Err(CliError::not_found(
            "No supported photos found for look application.",
        ));
    }
    let user_deps = look_user_texture_dependencies(look);
    let mut items = Vec::with_capacity(files.len());
    for path in &files {
        let mut meta = PhotoMeta::load_sidecar(path)?.unwrap_or_default();
        if picks && meta.flag != CullFlag::Pick {
            continue;
        }
        if let Some(min_r) = min_rating
            && meta.rating < min_r
        {
            continue;
        }
        let before = meta.recipe.clone();
        let photo_key = photo_seed_key(path);
        apply_look_with_seed(
            &mut meta.recipe,
            look,
            intensity,
            Some(&photo_key),
            preserve_wb,
            seed_override,
        )?;
        meta.recipe = meta.recipe.sanitized();
        let diffs = recipe_field_diffs(&before, &meta.recipe);
        if !opts.dry_run && !diffs.is_empty() {
            meta.push_history(
                EditActor::Agent {
                    name: agent.to_owned(),
                    job_id: None,
                },
                format!(
                    "rd look {action_label} '{}' ({:.0}%)",
                    look.name,
                    intensity * 100.0
                ),
                diffs.clone(),
                Some(before),
            );
            meta.save_sidecar_in_place(path)?;
        }
        let eff_seed = meta.recipe.look_seed;
        let mut entry = json!({
            "path": path,
            "photo_seed_key": photo_key,
            "look_id": look.id,
            "look_seed": eff_seed,
            "look_seed_str": eff_seed.to_string(),
            "seed": eff_seed,
            "seed_str": eff_seed.to_string(),
            "creative_layer_count": meta.recipe.creative_layers.len(),
            "changed_count": diffs.len(),
            "revision": meta.revision,
        });
        if opts.dry_run
            && let Some(obj) = entry.as_object_mut()
        {
            obj.insert(
                "creative_layers".to_owned(),
                json!(meta.recipe.creative_layers),
            );
            obj.insert("active_look".to_owned(), json!(meta.recipe.active_look));
            obj.insert("user_texture_dependencies".to_owned(), json!(user_deps));
        }
        items.push(entry);
    }
    Ok(items)
}

pub fn cmd_look(sub: LookCmd, opts: &RuntimeOpts) -> Result<u8, CliError> {
    let looks_dir = default_looks_dir();
    match sub {
        LookCmd::List {
            family,
            mood,
            builtin_only,
            user_only,
        } => {
            let mut entries: Vec<(CreativeLook, bool)> = Vec::new();
            if !user_only {
                for l in builtin_looks() {
                    entries.push((l, true));
                }
            }
            if !builtin_only {
                for l in list_user_looks_in_dir(&looks_dir)? {
                    entries.push((l, false));
                }
            }
            if let Some(ref fam) = family {
                let needle = fam.trim().to_ascii_lowercase();
                entries.retain(|(l, _)| {
                    l.dna
                        .aesthetic_family
                        .to_ascii_lowercase()
                        .contains(&needle)
                });
            }
            if let Some(ref m) = mood {
                let needle = m.trim().to_ascii_lowercase();
                entries.retain(|(l, _)| {
                    l.mood
                        .iter()
                        .any(|x| x.to_ascii_lowercase().contains(&needle))
                        || l.tags
                            .iter()
                            .any(|x| x.to_ascii_lowercase().contains(&needle))
                });
            }
            let items: Vec<Value> = entries
                .iter()
                .map(|(l, is_builtin)| {
                    json!({
                        "id": l.id,
                        "name": l.name,
                        "builtin": is_builtin,
                        "aesthetic_family": l.dna.aesthetic_family,
                        "stock_id": l.dna.stock_id,
                        "substrate_id": l.dna.substrate_id,
                        "mood": l.mood,
                        "tags": l.tags,
                        "layer_count": l.creative_layers.len(),
                        "description": l.description,
                    })
                })
                .collect();
            let mut lines = vec![format!("Creative Looks ({}):", items.len())];
            for (l, is_builtin) in &entries {
                lines.push(format!(
                    "  {:26} {:24} [{}] ({} layers) — {}",
                    l.id,
                    l.name,
                    if *is_builtin { "built-in" } else { "user" },
                    l.creative_layers.len(),
                    l.dna.aesthetic_family,
                ));
            }
            emit_ok(
                opts,
                "look.list",
                json!({
                    "looks_dir": looks_dir,
                    "count": items.len(),
                    "looks": items,
                }),
                &lines.join("\n"),
            );
            Ok(exit_code::OK)
        }
        LookCmd::Show { id } => {
            let as_path = Path::new(&id);
            if resolve_look(&id, None).is_err()
                && as_path.is_file()
                && is_supported_photo(as_path)
                && !as_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|n| n.to_ascii_lowercase().ends_with(LOOK_FILE_EXTENSION))
            {
                let meta = PhotoMeta::load_sidecar(as_path)?.unwrap_or_default();
                let resolved_look = meta
                    .recipe
                    .active_look
                    .as_ref()
                    .and_then(|a| resolve_look(&a.id, None).ok());
                let baseline = active_baseline_layers(&meta.recipe);
                let live_macros: Vec<Value> = if let Some(ref look_def) = resolved_look {
                    look_def
                        .macros
                        .iter()
                        .map(|m| {
                            let cur = compute_macro_value_from_layers(
                                &meta.recipe.creative_layers,
                                &baseline,
                                m.target,
                            );
                            json!({
                                "id": m.id,
                                "label": m.label,
                                "target": m.target.cli_slug(),
                                "value": cur,
                                "default_value": m.default_value,
                                "min": m.min,
                                "max": m.max,
                            })
                        })
                        .collect()
                } else {
                    LookMacroTarget::ALL
                        .iter()
                        .map(|&t| {
                            let cur = compute_macro_value_from_layers(
                                &meta.recipe.creative_layers,
                                &baseline,
                                t,
                            );
                            json!({
                                "id": t.cli_slug(),
                                "label": t.label(),
                                "target": t.cli_slug(),
                                "value": cur,
                                "default_value": 1.0,
                                "min": 0.0,
                                "max": 2.0,
                            })
                        })
                        .collect()
                };
                let eff_seed = meta.recipe.look_seed;
                let mut lines = vec![format!(
                    "Photo: {} | Active Look: {} | Seed: {}",
                    as_path.display(),
                    meta.recipe
                        .active_look
                        .as_ref()
                        .map(|a| format!("{} (`{}` @ {:.0}%)", a.name, a.id, a.intensity * 100.0))
                        .unwrap_or_else(|| "none".to_owned()),
                    eff_seed,
                )];
                lines.push("Active Macros:".to_owned());
                for m in &live_macros {
                    lines.push(format!(
                        "  {:18} {:18} value={:.2} (default {:.2}, range {:.2}..={:.2})",
                        m["target"].as_str().unwrap_or(""),
                        m["label"].as_str().unwrap_or(""),
                        m["value"].as_f64().unwrap_or(1.0),
                        m["default_value"].as_f64().unwrap_or(1.0),
                        m["min"].as_f64().unwrap_or(0.0),
                        m["max"].as_f64().unwrap_or(2.0),
                    ));
                }
                emit_ok(
                    opts,
                    "look.show",
                    json!({
                        "photo": as_path,
                        "active_look": meta.recipe.active_look,
                        "look_seed": eff_seed,
                        "look_seed_str": eff_seed.to_string(),
                        "seed": eff_seed,
                        "seed_str": eff_seed.to_string(),
                        "creative_layer_count": meta.recipe.creative_layers.len(),
                        "macros": live_macros,
                    }),
                    &lines.join("\n"),
                );
                return Ok(exit_code::OK);
            }

            let look = resolve_look_or_file(&id)?;
            let is_builtin = is_builtin_look_id(&look.id);
            let user_deps = look_user_texture_dependencies(&look);
            let mut human_lines = vec![format!(
                "Look: {} ({}) [{}]\nFamily: {} | Stock: {} | Substrate: {}\nLayers: {} | Mood: {}\nDescription: {}",
                look.name,
                look.id,
                if is_builtin { "built-in" } else { "user" },
                look.dna.aesthetic_family,
                look.dna.stock_id.as_deref().unwrap_or("none"),
                look.dna.substrate_id.as_deref().unwrap_or("none"),
                look.creative_layers.len(),
                look.mood.join(", "),
                look.description,
            )];
            if !look.macros.is_empty() {
                human_lines.push("Macros:".to_owned());
                for m in &look.macros {
                    human_lines.push(format!(
                        "  {:18} {:18} default={:.2} range={:.2}..={:.2} — {}",
                        m.target.cli_slug(),
                        m.label,
                        m.default_value,
                        m.min,
                        m.max,
                        m.description,
                    ));
                }
            }
            if !user_deps.is_empty() {
                human_lines.push(format!(
                    "User Texture Dependencies: {}",
                    user_deps.join(", ")
                ));
            }
            emit_ok(
                opts,
                "look.show",
                json!({
                    "builtin": is_builtin,
                    "look": look,
                    "macros": look.macros,
                    "user_texture_dependencies": user_deps,
                }),
                &human_lines.join("\n"),
            );
            Ok(exit_code::OK)
        }
        LookCmd::Save {
            photo,
            name,
            id,
            description,
            tags,
            mood,
            seed_policy,
            seed,
            auto_suffix,
            overwrite,
        } => {
            if !photo.exists() {
                return Err(CliError::not_found(format!(
                    "Photo does not exist: {}",
                    photo.display()
                )));
            }
            let meta = PhotoMeta::load_sidecar(&photo)?.unwrap_or_default();
            let raw_id = id.as_deref().unwrap_or(&name);
            let slug = resolve_save_slug(&looks_dir, raw_id, auto_suffix, overwrite)?;
            let mut look = extract_look_from_recipe(&slug, &name, &description, &meta.recipe)?;
            if !tags.is_empty() {
                look.tags = tags;
            }
            if !mood.is_empty() {
                look.mood = mood;
            }
            look.seed_policy = match seed_policy
                .trim()
                .to_ascii_lowercase()
                .replace('-', "_")
                .as_str()
            {
                "locked" => SeedPolicy::Locked {
                    seed: seed.unwrap_or_else(|| {
                        if meta.recipe.look_seed != 0 {
                            meta.recipe.look_seed
                        } else {
                            compute_photo_seed(Some(&slug), 0x4C4F_434B_4544_0001)
                        }
                    }),
                },
                "per_photo" | "per_photo_deterministic" => SeedPolicy::PerPhotoDeterministic {
                    salt: seed.unwrap_or_else(|| {
                        if meta.recipe.look_seed != 0 {
                            meta.recipe.look_seed
                        } else {
                            compute_photo_seed(Some(&slug), 0x5255_4E45_4C4F_4F4B)
                        }
                    }),
                },
                other => {
                    return Err(CliError::validation(format!(
                        "Unknown --seed-policy '{other}'. Valid: locked, per-photo"
                    )));
                }
            };
            let dest = looks_dir.join(format!("{slug}{LOOK_FILE_EXTENSION}"));
            let saved_path = if opts.dry_run {
                dest
            } else {
                save_user_look_in_dir(&looks_dir, &look)?
            };
            let user_deps = look_user_texture_dependencies(&look);
            let policy_seed = match look.seed_policy {
                SeedPolicy::Locked { seed: s } => s,
                SeedPolicy::PerPhotoDeterministic { salt: s } => s,
            };
            let human = format!(
                "{} Look '{}' (`{}`) ({} creative layer(s)) -> {}",
                if opts.dry_run {
                    "[dry-run] Would save"
                } else {
                    "Saved"
                },
                look.name,
                look.id,
                look.creative_layers.len(),
                saved_path.display()
            );
            emit_ok(
                opts,
                "look.save",
                json!({
                    "id": look.id,
                    "name": look.name,
                    "path": saved_path,
                    "seed_policy": look.seed_policy,
                    "seed": policy_seed,
                    "seed_str": policy_seed.to_string(),
                    "layer_count": look.creative_layers.len(),
                    "user_texture_dependencies": user_deps,
                }),
                &human,
            );
            Ok(exit_code::OK)
        }
        LookCmd::Apply {
            look_id,
            paths,
            intensity,
            seed,
            per_photo_seed,
            salt,
            preserve_wb,
            recursive,
            picks,
            min_rating,
            agent,
        } => {
            let intensity = check_unit(intensity, "intensity")?;
            let look = resolve_look_or_file(&look_id)?;
            let seed_override = resolve_cli_seed_override(&look, seed, per_photo_seed, salt);
            let user_deps = look_user_texture_dependencies(&look);
            let items = apply_look_to_targets(
                &look,
                &paths,
                intensity,
                seed_override,
                preserve_wb,
                recursive,
                picks,
                min_rating,
                &agent,
                "apply",
                opts,
            )?;
            let human = format!(
                "{} Look '{}' onto {} photo(s) (intensity {:.0}%)",
                if opts.dry_run {
                    "[dry-run] Would apply"
                } else {
                    "Applied"
                },
                look.name,
                items.len(),
                intensity * 100.0,
            );
            emit_ok(
                opts,
                "look.apply",
                json!({
                    "look_id": look.id,
                    "look_name": look.name,
                    "intensity": intensity,
                    "seed_override": seed_override_json(seed_override),
                    "user_texture_dependencies": user_deps,
                    "count": items.len(),
                    "items": items,
                }),
                &human,
            );
            Ok(exit_code::OK)
        }
        LookCmd::Macro {
            photo,
            target,
            value,
            agent,
        } => {
            if !photo.exists() {
                return Err(CliError::not_found(format!(
                    "Photo does not exist: {}",
                    photo.display()
                )));
            }
            let norm_target = target.trim().to_ascii_lowercase().replace('-', "_");
            let mut meta = PhotoMeta::load_sidecar(&photo)?.unwrap_or_default();
            let before = meta.recipe.clone();
            let canonical_target: String;
            let applied_value: f32;

            if matches!(norm_target.as_str(), "look_intensity" | "intensity") {
                applied_value = check_unit(value, "value")?;
                canonical_target = "look_intensity".to_owned();
                if let Some(active) = meta.recipe.active_look.clone() {
                    if let Ok(look_def) = resolve_look(&active.id, None) {
                        let scaled_base = scaled_baseline_layers(&look_def, applied_value);
                        if meta.recipe.creative_layers.is_empty() {
                            meta.recipe.creative_layers = scaled_base.clone();
                        } else {
                            for (idx, layer) in meta.recipe.creative_layers.iter_mut().enumerate() {
                                if let Some(b) = scaled_base
                                    .iter()
                                    .find(|b| {
                                        b.id == layer.id
                                            && std::mem::discriminant(&b.kind)
                                                == std::mem::discriminant(&layer.kind)
                                    })
                                    .or_else(|| {
                                        scaled_base.get(idx).filter(|b| {
                                            std::mem::discriminant(&b.kind)
                                                == std::mem::discriminant(&layer.kind)
                                        })
                                    })
                                {
                                    layer.opacity = b.opacity;
                                } else if !matches!(
                                    layer.kind,
                                    CreativeLayerKind::BorderFrame { .. }
                                ) {
                                    let ratio = if active.intensity > 1e-4 {
                                        applied_value / active.intensity
                                    } else {
                                        applied_value
                                    };
                                    layer.opacity = (layer.opacity * ratio).clamp(0.0, 1.0);
                                }
                            }
                        }
                        for (mk, mv) in &active.macro_values {
                            if let Some(t) = LookMacroTarget::from_cli_str(mk) {
                                apply_look_macro(&mut meta.recipe, &scaled_base, t, *mv);
                            }
                        }
                    } else {
                        let ratio = if active.intensity > 1e-4 {
                            applied_value / active.intensity
                        } else {
                            applied_value
                        };
                        for layer in &mut meta.recipe.creative_layers {
                            if !matches!(layer.kind, CreativeLayerKind::BorderFrame { .. }) {
                                layer.opacity = (layer.opacity * ratio).clamp(0.0, 1.0);
                            } else if applied_value <= 1e-4 {
                                layer.opacity = 0.0;
                            }
                        }
                    }
                    if let Some(a) = meta.recipe.active_look.as_mut() {
                        a.intensity = applied_value;
                    }
                } else {
                    for layer in &mut meta.recipe.creative_layers {
                        if !matches!(layer.kind, CreativeLayerKind::BorderFrame { .. }) {
                            layer.opacity = (layer.opacity * applied_value).clamp(0.0, 1.0);
                        } else if applied_value <= 1e-4 {
                            layer.opacity = 0.0;
                        }
                    }
                }
            } else {
                let macro_target = LookMacroTarget::from_cli_str(&target).ok_or_else(|| {
                    CliError::validation(format!(
                        "Unknown macro --target '{target}'. Valid: look-intensity, texture, grain, matte, halation, border, color"
                    ))
                })?;
                applied_value = check_macro_value(value, 2.0)?;
                canonical_target = macro_target.cli_slug().to_owned();
                let baseline = active_baseline_layers(&meta.recipe);
                apply_look_macro(&mut meta.recipe, &baseline, macro_target, applied_value);
                if let Some(active) = meta.recipe.active_look.as_mut() {
                    if let Some(slot) = active
                        .macro_values
                        .iter_mut()
                        .find(|(k, _)| k == &canonical_target)
                    {
                        slot.1 = applied_value;
                    } else {
                        active
                            .macro_values
                            .push((canonical_target.clone(), applied_value));
                    }
                    active.edited = true;
                }
            }

            meta.recipe = meta.recipe.sanitized();
            let diffs = recipe_field_diffs(&before, &meta.recipe);
            if !opts.dry_run && !diffs.is_empty() {
                meta.push_history(
                    EditActor::Agent {
                        name: agent,
                        job_id: None,
                    },
                    format!("rd look macro {canonical_target}={applied_value:.2}"),
                    diffs.clone(),
                    Some(before),
                );
                meta.save_sidecar_in_place(&photo)?;
            }
            let eff_seed = meta.recipe.look_seed;
            let mut payload = json!({
                "path": photo,
                "target": canonical_target,
                "value": applied_value,
                "active_look": meta.recipe.active_look,
                "look_seed": eff_seed,
                "look_seed_str": eff_seed.to_string(),
                "seed": eff_seed,
                "seed_str": eff_seed.to_string(),
                "creative_layer_count": meta.recipe.creative_layers.len(),
                "changed_count": diffs.len(),
                "revision": meta.revision,
            });
            if opts.dry_run
                && let Some(obj) = payload.as_object_mut()
            {
                obj.insert(
                    "creative_layers".to_owned(),
                    json!(meta.recipe.creative_layers),
                );
            }
            emit_ok(
                opts,
                "look.macro",
                payload,
                &format!(
                    "{} Look macro `{}` = {:.2} on {}",
                    if opts.dry_run {
                        "[dry-run] Would set"
                    } else {
                        "Set"
                    },
                    canonical_target,
                    applied_value,
                    photo.display()
                ),
            );
            Ok(exit_code::OK)
        }
        LookCmd::Remix {
            look_a,
            look_b,
            paths,
            weight,
            intensity,
            seed,
            per_photo_seed,
            salt,
            preserve_wb,
            save_as,
            auto_suffix,
            recursive,
            picks,
            min_rating,
            agent,
        } => {
            let weight = check_unit(weight, "weight")?;
            let intensity = check_unit(intensity, "intensity")?;
            if paths.is_empty() && save_as.is_none() {
                return Err(CliError::validation(
                    "Provide at least one photo path or `--save-as <name>` to save the remixed Look.",
                ));
            }
            let a = resolve_look_or_file(&look_a)?;
            let b = resolve_look_or_file(&look_b)?;
            let new_slug = match save_as.as_deref() {
                Some(name) => Some(resolve_save_slug(&looks_dir, name, auto_suffix, false)?),
                None => None,
            };
            let mixed = remix_looks(&a, &b, weight, new_slug.as_deref(), save_as.as_deref());
            let seed_override = resolve_cli_seed_override(&mixed, seed, per_photo_seed, salt);
            let user_deps = look_user_texture_dependencies(&mixed);
            let mut saved_path: Option<PathBuf> = None;
            if let Some(ref slug) = new_slug {
                let target = looks_dir.join(format!("{slug}{LOOK_FILE_EXTENSION}"));
                saved_path = Some(if opts.dry_run {
                    target
                } else {
                    save_user_look_in_dir(&looks_dir, &mixed)?
                });
            }
            let items = if !paths.is_empty() {
                apply_look_to_targets(
                    &mixed,
                    &paths,
                    intensity,
                    seed_override,
                    preserve_wb,
                    recursive,
                    picks,
                    min_rating,
                    &agent,
                    "remix",
                    opts,
                )?
            } else {
                Vec::new()
            };
            let human = format!(
                "Remixed '{}' + '{}' (weight {:.0}%): applied to {} photo(s){}",
                a.name,
                b.name,
                weight * 100.0,
                items.len(),
                saved_path
                    .as_ref()
                    .map(|p| format!(", saved to {}", p.display()))
                    .unwrap_or_default()
            );
            emit_ok(
                opts,
                "look.remix",
                json!({
                    "look": mixed,
                    "weight": weight,
                    "intensity": intensity,
                    "seed_override": seed_override_json(seed_override),
                    "user_texture_dependencies": user_deps,
                    "saved_path": saved_path,
                    "count": items.len(),
                    "items": items,
                }),
                &human,
            );
            Ok(exit_code::OK)
        }
        LookCmd::Randomize {
            photo,
            scope,
            seed,
            agent,
        } => {
            if !photo.exists() {
                return Err(CliError::not_found(format!(
                    "Photo does not exist: {}",
                    photo.display()
                )));
            }
            let mode = VariationMode::from_cli_str(&scope).ok_or_else(|| {
                CliError::validation(format!(
                    "Unknown --scope '{scope}'. Valid: seed, subtle, wild"
                ))
            })?;
            let mut meta = PhotoMeta::load_sidecar(&photo)?.unwrap_or_default();
            let before = meta.recipe.clone();
            let effective_seed = seed.unwrap_or_else(|| {
                let mut st = meta.recipe.look_seed.wrapping_add(0xD1B5_4A32_D192_ED03);
                splitmix64_step(&mut st)
            });
            let temp_look = extract_look_from_recipe("active", "Active", "", &meta.recipe)?;
            let varied = randomize_look_variation(&temp_look, mode, effective_seed);
            meta.recipe.creative_layers = varied.creative_layers;
            meta.recipe.look_seed = match varied.seed_policy {
                SeedPolicy::Locked { seed: s } => s,
                SeedPolicy::PerPhotoDeterministic { salt } => salt,
            };
            meta.recipe.preset_name = None;
            meta.recipe = meta.recipe.sanitized();
            let diffs = recipe_field_diffs(&before, &meta.recipe);
            if !opts.dry_run && !diffs.is_empty() {
                meta.push_history(
                    EditActor::Agent {
                        name: agent,
                        job_id: None,
                    },
                    format!(
                        "rd look randomize ({scope}, seed={})",
                        meta.recipe.look_seed
                    ),
                    diffs.clone(),
                    Some(before),
                );
                meta.save_sidecar_in_place(&photo)?;
            }
            let eff = meta.recipe.look_seed;
            emit_ok(
                opts,
                "look.randomize",
                json!({
                    "path": photo,
                    "scope": mode,
                    "look_seed": eff,
                    "look_seed_str": eff.to_string(),
                    "seed": eff,
                    "seed_str": eff.to_string(),
                    "layer_count": meta.recipe.creative_layers.len(),
                    "changed_count": diffs.len(),
                    "revision": meta.revision,
                }),
                &format!(
                    "Randomized creative stack ({scope}) -> look_seed={} on {}",
                    eff,
                    photo.display()
                ),
            );
            Ok(exit_code::OK)
        }
        LookCmd::Export { id, out, overwrite } => {
            validate_rlook_extension(&out)?;
            if let Ok(canon_out) = std::fs::canonicalize(&out) {
                let _ = guard_not_source(&canon_out, &out);
            }
            if out.exists() && !overwrite {
                return Err(CliError::validation(format!(
                    "Destination already exists: {}. Pass `--overwrite` to replace it.",
                    out.display()
                )));
            }
            let look = resolve_look_or_file(&id)?;
            let user_deps = look_user_texture_dependencies(&look);
            if !opts.dry_run {
                export_look_to_path(&look, &out)?;
            }
            let deps_note = if user_deps.is_empty() {
                String::new()
            } else {
                format!("\nUser texture dependencies: {}", user_deps.join(", "))
            };
            emit_ok(
                opts,
                "look.export",
                json!({
                    "id": look.id,
                    "name": look.name,
                    "path": out,
                    "user_texture_dependencies": user_deps,
                }),
                &format!(
                    "{} Look '{}' -> {}{deps_note}",
                    if opts.dry_run {
                        "[dry-run] Would export"
                    } else {
                        "Exported"
                    },
                    look.name,
                    out.display()
                ),
            );
            Ok(exit_code::OK)
        }
        LookCmd::Import {
            file,
            name,
            auto_suffix,
            overwrite,
        } => {
            if !file.exists() {
                return Err(CliError::not_found(format!(
                    "Look file does not exist: {}",
                    file.display()
                )));
            }
            validate_rlook_extension(&file)?;
            let mut look = import_look_from_path(&file)?;
            let raw_id = name.as_deref().unwrap_or(&look.id).to_owned();
            let slug = resolve_save_slug(&looks_dir, &raw_id, auto_suffix, overwrite)?;
            look.id = slug.clone();
            if let Some(n) = name {
                look.name = n.trim().to_owned();
            }
            let dest = looks_dir.join(format!("{slug}{LOOK_FILE_EXTENSION}"));
            let saved_path = if opts.dry_run {
                dest
            } else {
                save_user_look_in_dir(&looks_dir, &look)?
            };
            let user_deps = look_user_texture_dependencies(&look);
            emit_ok(
                opts,
                "look.import",
                json!({
                    "id": look.id,
                    "name": look.name,
                    "path": saved_path,
                    "layer_count": look.creative_layers.len(),
                    "user_texture_dependencies": user_deps,
                }),
                &format!(
                    "{} Look '{}' (`{}`) -> {}",
                    if opts.dry_run {
                        "[dry-run] Would import"
                    } else {
                        "Imported"
                    },
                    look.name,
                    look.id,
                    saved_path.display()
                ),
            );
            Ok(exit_code::OK)
        }
        LookCmd::Delete { id } => {
            let slug = sanitize_look_slug(&id)?;
            if is_builtin_look_id(&slug) {
                return Err(CliError::validation(format!(
                    "Cannot delete built-in Look '{slug}'."
                )));
            }
            let deleted = if opts.dry_run {
                looks_dir
                    .join(format!("{slug}{LOOK_FILE_EXTENSION}"))
                    .exists()
            } else {
                delete_user_look_in_dir(&looks_dir, &slug)?
            };
            if !deleted {
                return Err(CliError::not_found(format!(
                    "User Look '{id}' not found in {}",
                    looks_dir.display()
                )));
            }
            emit_ok(
                opts,
                "look.delete",
                json!({ "id": slug, "deleted": true }),
                &format!("Deleted user Look '{slug}'"),
            );
            Ok(exit_code::OK)
        }
    }
}
