//! `rd creative` — Shared Analog Creative Knowledge Base & Seamless Texture Bank CLI.
//!
//! Subcommands:
//! - `rd creative kb list [--category film|paper|process|rule] [--mood <tag>]`
//! - `rd creative kb search <query> [--category ...] [--mood ...]`
//! - `rd creative kb show <id>`
//! - `rd creative kb suggest <photo>`
//! - `rd creative textures list [--category paper|fiber|grain|grit|base|procedural|user]`
//! - `rd creative textures show <id>`
//! - `rd creative textures import <file> [--name <slug>]`

use std::path::PathBuf;

use clap::Subcommand;
use rune_editor_core::{
    KnowledgeCategory, MAX_TEXTURE_DIM, MAX_USER_TEXTURE_BYTES, PhotoMeta, TextureBank,
    TextureCategory, TextureDescriptor, USER_TEXTURE_PREFIX, analyze_linear_proxy,
    creative_knowledge_base, decode_png_to_r8, default_textures_dir, find_builtin_texture_spec,
    import_user_texture_in_dir, list_builtin_textures, list_user_textures_in_dir,
    sanitize_texture_slug, search_knowledge, suggest_looks_for_analysis,
};
use rune_editor_decode::load_file_proxy;
use serde_json::{Value, json};

use crate::{CliError, RuntimeOpts, emit_ok, exit_code};

#[derive(Subcommand, Debug)]
pub enum CreativeCmd {
    /// Browse, search, and get photo-tailored suggestions from the Analog Creative Knowledge Base.
    Kb {
        #[command(subcommand)]
        sub: CreativeKbCmd,
    },
    /// Inspect and import seamless analog paper, fiber, grain, grit, and procedural textures.
    Textures {
        #[command(subcommand)]
        sub: CreativeTexturesCmd,
    },
}

#[derive(Subcommand, Debug)]
pub enum CreativeKbCmd {
    /// List film stocks, paper substrates, analog processes, and coupled recipe rules.
    List {
        /// Filter by category: `film`, `paper`, `process`, or `rule`.
        #[arg(long)]
        category: Option<String>,
        /// Filter by mood tag (e.g. `warm`, `nocturnal`, `bw`, `zine`, `pastel`).
        #[arg(long)]
        mood: Option<String>,
    },
    /// Search the Creative Knowledge Base by keyword, category, and/or mood.
    Search {
        /// Search query (substring match across IDs, names, descriptions, and rules).
        query: String,
        /// Optional category filter: `film`, `paper`, `process`, or `rule`.
        #[arg(long)]
        category: Option<String>,
        /// Optional mood filter.
        #[arg(long)]
        mood: Option<String>,
    },
    /// Show detailed metadata for a single film stock, paper substrate, analog process, or recipe rule.
    Show {
        /// Knowledge Base entry ID (e.g. `portra_400`, `cotton_rag_fine_art`, `promist_halation`, `special_eight_fill_vs_opacity`).
        id: String,
    },
    /// Analyze a photo and suggest tailored Creative Looks, stocks, substrates, and safety guardrails.
    Suggest {
        /// Path to photo file to analyze.
        photo: PathBuf,
        /// Analysis proxy max edge in pixels (`64..=1600`, default `320`).
        #[arg(long, default_value_t = 320)]
        proxy_edge: u32,
    },
}

#[derive(Subcommand, Debug)]
pub enum CreativeTexturesCmd {
    /// List all built-in seamless tiles, pure-procedural textures, and imported user textures.
    List {
        /// Filter by category: `paper`, `fiber`, `grain`, `grit`, `base`, `procedural`, or `user`.
        #[arg(long)]
        category: Option<String>,
    },
    /// Show metadata and tile statistics for a built-in, procedural (`proc:*`), or user (`user:*`) texture.
    Show {
        /// Texture ID (e.g. `paper_cotton_rag`, `proc:organic_grain`, `user:my_paper`).
        id: String,
    },
    /// Import a PNG texture into `~/.config/rune-darkroom/textures/` as `user:<slug>`.
    Import {
        /// Source PNG texture file (max 8 MiB, max 2048×2048).
        file: PathBuf,
        /// Optional custom texture slug (defaults to the filename stem).
        #[arg(long)]
        name: Option<String>,
    },
}

pub(crate) fn parse_texture_category(raw: &str) -> Result<TextureCategory, CliError> {
    match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
        "paper" => Ok(TextureCategory::Paper),
        "fiber" => Ok(TextureCategory::Fiber),
        "grain" => Ok(TextureCategory::Grain),
        "grit" => Ok(TextureCategory::Grit),
        "base" | "base_substrate" | "substrate" => Ok(TextureCategory::BaseSubstrate),
        "procedural" | "proc" => Ok(TextureCategory::Procedural),
        "user" => Ok(TextureCategory::User),
        other => Err(CliError::validation(format!(
            "Unknown texture category '{other}'. Valid: paper, fiber, grain, grit, base, procedural, user"
        ))),
    }
}

fn parse_kb_category(raw: Option<&str>) -> Result<Option<KnowledgeCategory>, CliError> {
    let Some(s) = raw else {
        return Ok(None);
    };
    KnowledgeCategory::from_cli_str(s).map(Some).ok_or_else(|| {
        CliError::validation(format!(
            "Unknown knowledge category '{s}'. Valid: film, paper, process, rule"
        ))
    })
}

pub fn cmd_creative(sub: CreativeCmd, opts: &RuntimeOpts) -> Result<u8, CliError> {
    match sub {
        CreativeCmd::Kb { sub } => cmd_creative_kb(sub, opts),
        CreativeCmd::Textures { sub } => cmd_creative_textures(sub, opts),
    }
}

fn cmd_creative_kb(sub: CreativeKbCmd, opts: &RuntimeOpts) -> Result<u8, CliError> {
    match sub {
        CreativeKbCmd::List { category, mood } => {
            let cat = parse_kb_category(category.as_deref())?;
            let res = search_knowledge(None, cat, mood.as_deref());
            let human = format_kb_search_human(&res, "Creative Knowledge Base");
            let data = json!({
                "total_hits": res.total_hits(),
                "category": res.category,
                "mood": res.mood,
                "film_stocks": res.film_stocks,
                "paper_substrates": res.paper_substrates,
                "analog_processes": res.analog_processes,
                "recipe_rules": res.recipe_rules,
            });
            emit_ok(opts, "creative.kb.list", data, &human);
            Ok(exit_code::OK)
        }
        CreativeKbCmd::Search {
            query,
            category,
            mood,
        } => {
            let cat = parse_kb_category(category.as_deref())?;
            let res = search_knowledge(Some(&query), cat, mood.as_deref());
            let human = format_kb_search_human(&res, &format!("KB Search: '{query}'"));
            let data = json!({
                "query": query,
                "total_hits": res.total_hits(),
                "category": res.category,
                "mood": res.mood,
                "film_stocks": res.film_stocks,
                "paper_substrates": res.paper_substrates,
                "analog_processes": res.analog_processes,
                "recipe_rules": res.recipe_rules,
            });
            emit_ok(opts, "creative.kb.search", data, &human);
            Ok(exit_code::OK)
        }
        CreativeKbCmd::Show { id } => {
            let needle = id.trim().to_ascii_lowercase();
            let kb = creative_knowledge_base();
            if let Some(stock) = kb.film_stocks.iter().find(|x| {
                x.id.eq_ignore_ascii_case(&needle) || x.name.eq_ignore_ascii_case(&needle)
            }) {
                let human = format!(
                    "Film Stock: {} ({})\nFormat: {} | ISO {} | B&W: {}\nBase Profile: {} | Recommended Texture: {}\nPalette: {}\nContrast: {}\nGrain: {}\nSkin Safety: {}\nMoods: {}",
                    stock.name,
                    stock.id,
                    stock.format,
                    stock.iso,
                    stock.is_bw,
                    stock.base_profile_id,
                    stock.recommended_texture_id,
                    stock.palette_signature,
                    stock.contrast_character,
                    stock.grain_character,
                    stock.skin_safety,
                    stock.moods.join(", "),
                );
                emit_ok(
                    opts,
                    "creative.kb.show",
                    json!({ "category": "film_stock", "entry": stock }),
                    &human,
                );
                return Ok(exit_code::OK);
            }
            if let Some(sub_entry) = kb.paper_substrates.iter().find(|x| {
                x.id.eq_ignore_ascii_case(&needle) || x.name.eq_ignore_ascii_case(&needle)
            }) {
                let human = format!(
                    "Paper Substrate: {} ({})\nPrimary Texture: {} | Secondary: {}\nStack Mode: {} | Luma Class: {:?}\nDescription: {}\nMoods: {}",
                    sub_entry.name,
                    sub_entry.id,
                    sub_entry.primary_texture_id,
                    sub_entry.secondary_texture_id.as_deref().unwrap_or("none"),
                    sub_entry.recommended_stack_mode,
                    sub_entry.luma_class,
                    sub_entry.description,
                    sub_entry.moods.join(", "),
                );
                emit_ok(
                    opts,
                    "creative.kb.show",
                    json!({ "category": "paper_substrate", "entry": sub_entry }),
                    &human,
                );
                return Ok(exit_code::OK);
            }
            if let Some(proc_entry) = kb.analog_processes.iter().find(|x| {
                x.id.eq_ignore_ascii_case(&needle) || x.name.eq_ignore_ascii_case(&needle)
            }) {
                let human = format!(
                    "Analog Process: {} ({})\nStage Hint: {}\nRecommended Layers: {}\nDescription: {}\nPitfalls: {}\nMoods: {}",
                    proc_entry.name,
                    proc_entry.id,
                    proc_entry.stage_hint,
                    proc_entry.recommended_layers.join(", "),
                    proc_entry.description,
                    proc_entry.pitfalls,
                    proc_entry.moods.join(", "),
                );
                emit_ok(
                    opts,
                    "creative.kb.show",
                    json!({ "category": "analog_process", "entry": proc_entry }),
                    &human,
                );
                return Ok(exit_code::OK);
            }
            if let Some(rule) = kb.recipe_rules.iter().find(|x| {
                x.id.eq_ignore_ascii_case(&needle) || x.title.eq_ignore_ascii_case(&needle)
            }) {
                let human = format!(
                    "Coupled Recipe Rule: {} ({})\nStage Order: {}\nSummary: {}\nMechanism: {}\nGuidance: {}",
                    rule.title,
                    rule.id,
                    rule.stage_order,
                    rule.summary,
                    rule.mechanism,
                    rule.parameter_guidance,
                );
                emit_ok(
                    opts,
                    "creative.kb.show",
                    json!({ "category": "recipe_rule", "entry": rule }),
                    &human,
                );
                return Ok(exit_code::OK);
            }
            Err(CliError::not_found(format!(
                "Creative Knowledge Base entry '{id}' not found. Run `rd creative kb list` to view available IDs."
            )))
        }
        CreativeKbCmd::Suggest { photo, proxy_edge } => {
            if !photo.exists() {
                return Err(CliError::not_found(format!(
                    "Photo does not exist: {}",
                    photo.display()
                )));
            }
            let clamped_edge = proxy_edge.clamp(64, 1600);
            let proxy = load_file_proxy(&photo, Some(clamped_edge))?;
            let meta = PhotoMeta::load_sidecar(&photo)?.unwrap_or_default();
            let analysis = analyze_linear_proxy(&proxy.histogram_proxy, &meta.recipe, None);
            let suggestions = suggest_looks_for_analysis(&analysis);

            let mut lines = vec![format!(
                "Creative Look suggestions for {} (key={}, DR={:.1} stops, skin={:.1}%):",
                photo.display(),
                analysis.tone.key,
                analysis.tone.dynamic_range_stops_p01_p99,
                analysis.color.skin_tones.coverage_pct,
            )];
            for (idx, s) in suggestions.iter().enumerate() {
                lines.push(format!(
                    "  {}. {} (`{}`) — score {:.2}, intensity {:.2} | stock: {} | substrate: {}\n     {}",
                    idx + 1,
                    s.look_name,
                    s.look_id,
                    s.score,
                    s.suggested_intensity,
                    s.recommended_stock_id,
                    s.recommended_substrate_id,
                    s.rationale,
                ));
            }
            let data = json!({
                "path": photo,
                "dimensions": [proxy.width, proxy.height],
                "analysis_summary": {
                    "tone_key": analysis.tone.key,
                    "dynamic_range_stops": analysis.tone.dynamic_range_stops_p01_p99,
                    "highlight_clip_pct": analysis.tone.clip_pct.highlight_any,
                    "shadow_clip_pct": analysis.tone.clip_pct.shadow_all,
                    "skin_coverage_pct": analysis.color.skin_tones.coverage_pct,
                    "saturation_mean_pct": analysis.color.saturation_mean_pct,
                },
                "suggestions": suggestions,
            });
            emit_ok(opts, "creative.kb.suggest", data, &lines.join("\n"));
            Ok(exit_code::OK)
        }
    }
}

fn format_kb_search_human(res: &rune_editor_core::KnowledgeSearchResult, heading: &str) -> String {
    let mut lines = vec![format!(
        "{heading}: {} hit(s) ({} stocks, {} papers, {} processes, {} rules)",
        res.total_hits(),
        res.film_stocks.len(),
        res.paper_substrates.len(),
        res.analog_processes.len(),
        res.recipe_rules.len(),
    )];
    if !res.film_stocks.is_empty() {
        lines.push("Film Stocks:".to_owned());
        for s in &res.film_stocks {
            lines.push(format!(
                "  {:22} {} (ISO {}, profile: {}, tex: {})",
                s.id, s.name, s.iso, s.base_profile_id, s.recommended_texture_id
            ));
        }
    }
    if !res.paper_substrates.is_empty() {
        lines.push("Paper Substrates:".to_owned());
        for p in &res.paper_substrates {
            lines.push(format!(
                "  {:24} {} (tex: {}, mode: {})",
                p.id, p.name, p.primary_texture_id, p.recommended_stack_mode
            ));
        }
    }
    if !res.analog_processes.is_empty() {
        lines.push("Analog Processes:".to_owned());
        for p in &res.analog_processes {
            lines.push(format!(
                "  {:22} {} — {}",
                p.id,
                p.name,
                p.recommended_layers.join(", ")
            ));
        }
    }
    if !res.recipe_rules.is_empty() {
        lines.push("Coupled Recipe Rules:".to_owned());
        for r in &res.recipe_rules {
            lines.push(format!("  {:32} {}", r.id, r.summary));
        }
    }
    lines.join("\n")
}

fn cmd_creative_textures(sub: CreativeTexturesCmd, opts: &RuntimeOpts) -> Result<u8, CliError> {
    let user_dir = default_textures_dir();
    match sub {
        CreativeTexturesCmd::List { category } => {
            let cat_filter = category
                .as_deref()
                .map(parse_texture_category)
                .transpose()?;
            let mut textures: Vec<TextureDescriptor> = list_builtin_textures();
            let user_textures = list_user_textures_in_dir(&user_dir)?;
            textures.extend(user_textures);
            if let Some(cat) = cat_filter {
                textures.retain(|t| t.category == cat);
            }
            let lines: Vec<String> = textures
                .iter()
                .map(|t| {
                    format!(
                        "  {:26} {:14} mean={:3} std={:2}  {}",
                        t.id,
                        t.category.as_str(),
                        t.mean_u8,
                        t.std_u8,
                        t.name
                    )
                })
                .collect();
            let human = if lines.is_empty() {
                "No textures matched the requested category.".to_owned()
            } else {
                format!("Textures ({}):\n{}", textures.len(), lines.join("\n"))
            };
            let data = json!({
                "textures_dir": user_dir,
                "category": cat_filter,
                "count": textures.len(),
                "textures": textures,
            });
            emit_ok(opts, "creative.textures.list", data, &human);
            Ok(exit_code::OK)
        }
        CreativeTexturesCmd::Show { id } => {
            let norm = id.trim();
            let descriptor: Option<TextureDescriptor> =
                if let Some(spec) = find_builtin_texture_spec(norm) {
                    list_builtin_textures()
                        .into_iter()
                        .find(|d| d.id == spec.id)
                } else if norm.starts_with(USER_TEXTURE_PREFIX) {
                    list_user_textures_in_dir(&user_dir)?
                        .into_iter()
                        .find(|d| d.id == norm)
                } else {
                    let candidate = format!("{USER_TEXTURE_PREFIX}{norm}");
                    list_user_textures_in_dir(&user_dir)?
                        .into_iter()
                        .find(|d| d.id == candidate)
                };
            let Some(desc) = descriptor else {
                return Err(CliError::not_found(format!(
                    "Texture '{id}' not found. Run `rd creative textures list` to view available textures."
                )));
            };
            let tile = TextureBank::global().resolve_with_user_dir(&desc.id, Some(&user_dir));
            let stats: Value = match &tile {
                Some(t) => json!({
                    "width": t.width,
                    "height": t.height,
                    "measured_mean_u8": (t.mean_u8() * 10.0).round() / 10.0,
                    "measured_std_u8": (t.std_u8() * 10.0).round() / 10.0,
                }),
                None => Value::Null,
            };
            let human = format!(
                "Texture: {} ({})\nCategory: {} | Luma Class: {:?} | Embedded: {}\nDescription: {}",
                desc.name,
                desc.id,
                desc.category.as_str(),
                desc.luma_class,
                desc.embedded,
                desc.description,
            );
            emit_ok(
                opts,
                "creative.textures.show",
                json!({
                    "texture": desc,
                    "tile_stats": stats,
                }),
                &human,
            );
            Ok(exit_code::OK)
        }
        CreativeTexturesCmd::Import { file, name } => {
            if !file.exists() {
                return Err(CliError::not_found(format!(
                    "Texture file does not exist: {}",
                    file.display()
                )));
            }
            if !file.is_file() {
                return Err(CliError::validation(format!(
                    "Texture path is not a regular file: {}",
                    file.display()
                )));
            }
            let meta = std::fs::metadata(&file).map_err(|e| CliError::io(e.to_string()))?;
            if meta.len() as usize > MAX_USER_TEXTURE_BYTES {
                return Err(CliError::validation(format!(
                    "Texture file exceeds maximum allowed size of {} bytes",
                    MAX_USER_TEXTURE_BYTES
                )));
            }
            let bytes = std::fs::read(&file).map_err(|e| CliError::io(e.to_string()))?;
            let raw_name = match name {
                Some(n) => n,
                None => file
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(str::to_owned)
                    .ok_or_else(|| {
                        CliError::validation(
                            "Could not derive texture slug from filename; pass `--name <slug>`.",
                        )
                    })?,
            };
            let slug = sanitize_texture_slug(&raw_name)?;
            let tile = decode_png_to_r8(&bytes, MAX_TEXTURE_DIM)?;
            let (texture_id, saved_path) = if opts.dry_run {
                (
                    format!("{USER_TEXTURE_PREFIX}{slug}"),
                    user_dir.join(format!("{slug}.png")),
                )
            } else {
                import_user_texture_in_dir(&user_dir, &slug, &bytes)?
            };
            let human = format!(
                "{} texture `{texture_id}` ({}x{}, mean={:.1}, std={:.1}) -> {}",
                if opts.dry_run {
                    "[dry-run] Would import"
                } else {
                    "Imported"
                },
                tile.width,
                tile.height,
                tile.mean_u8(),
                tile.std_u8(),
                saved_path.display(),
            );
            emit_ok(
                opts,
                "creative.textures.import",
                json!({
                    "id": texture_id,
                    "slug": slug,
                    "path": saved_path,
                    "width": tile.width,
                    "height": tile.height,
                    "mean_u8": (tile.mean_u8() * 10.0).round() / 10.0,
                    "std_u8": (tile.std_u8() * 10.0).round() / 10.0,
                }),
                &human,
            );
            Ok(exit_code::OK)
        }
    }
}
