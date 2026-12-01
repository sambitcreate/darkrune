//! MCP `2025-11-25` Creative Knowledge Base, Creative Layer Stack, and Repeatable Looks tools
//! (`darkrune_creative_kb`, `darkrune_creative_stack`, `darkrune_looks`) plus MCP resources
//! (`darkrune://creative/knowledge`, `darkrune://creative/textures`, `darkrune://creative/looks`,
//! `darkrune://creative/schema`).
//!
//! Child module of `tools` so it shares live GUI canvas target resolution, atomic sidecar
//! persistence preserving prior `revision`/`history`, `⌘Z` live undo, and strict security guards.

use std::path::{Path, PathBuf};

use darkrune_core::{
    BlendIfRange, BlendMode, CreativeLayer, CreativeLayerKind, CreativeLayerOp, CreativeLook,
    EditActor, KnowledgeCategory, LOOK_FILE_EXTENSION, LayerMaskItem, LookMacroTarget,
    MAX_CREATIVE_LAYERS, MAX_LOOK_BYTES, MAX_MASKS_PER_LAYER, MaskCombineOp, MaskShape,
    SeedOverride, SeedPolicy, TextureCategory, TextureDescriptor, VariationMode,
    analyze_linear_proxy, apply_creative_ops, apply_look_macro, apply_look_with_seed,
    builtin_looks, compute_macro_value_from_layers, compute_photo_seed, creative_kind_param_schema,
    creative_knowledge_base, delete_user_look_in_dir, export_look_to_path,
    extract_look_from_recipe, find_builtin_texture_spec, import_look_from_path, is_builtin_look_id,
    is_valid_camera_profile_id, is_valid_texture_id, list_builtin_textures, list_user_looks_in_dir,
    list_user_textures_in_dir, look_user_texture_dependencies, photo_seed_key,
    randomize_look_variation, recipe_field_diffs, remix_looks, resolve_look, sanitize_look_slug,
    save_user_look_in_dir, search_knowledge, splitmix64_step, suggest_looks_for_analysis,
    unique_user_look_id_in_dir,
};
use darkrune_decode::{guard_not_source, is_raw_extension};
use serde_json::{Value, json};

use super::*;

pub(crate) fn creative_tool_definitions() -> Vec<ToolDef> {
    let blend_modes: Vec<&str> = BlendMode::ALL.iter().map(|m| m.cli_slug()).collect();
    vec![
        ToolDef {
            name: "darkrune_creative_kb",
            title: "Query Analog Creative Knowledge Base & Textures",
            description: "Read-only lookup across Darkrune's Analog Creative Knowledge Base (20 film stocks, 12 paper substrates, 12 darkroom/optical analog processes, 15 coupled analog recipe rules such as Blend-If headroom, Special-8 fill opacity, and post-texture LUT ordering) plus the 14 built-in seamless analog textures, 6 procedural tiles, and user textures. Use `action: \"suggest_for_photo\"` to analyze a photo (or live GUI canvas) and get tailored Look, stock, substrate, and safety guardrail recommendations.",
            input_schema: json!({
                "type": "object",
                "required": ["action"],
                "additionalProperties": false,
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": [
                            "search",
                            "list_stocks",
                            "list_papers",
                            "list_processes",
                            "list_rules",
                            "list_textures",
                            "get_entry",
                            "suggest_for_photo"
                        ]
                    },
                    "query": { "type": "string", "description": "Substring search query for `search` or `list_rules`." },
                    "category": { "type": "string", "description": "Filter category (`film`/`paper`/`process`/`rule` for KB, or `paper`/`fiber`/`grain`/`grit`/`base`/`procedural`/`user` for `list_textures`)." },
                    "mood": { "type": "string", "description": "Mood filter (e.g. `warm`, `nocturnal`, `bw`, `pastel`, `zine`)." },
                    "id": { "type": "string", "description": "Entry or texture ID for `get_entry`." },
                    "path": { "type": "string", "description": "Photo path for `suggest_for_photo` (omit to analyze the live GUI canvas)." },
                    "proxy_edge": { "type": "integer", "minimum": 64, "maximum": 1600, "default": 320 }
                }
            }),
            output_schema: json!({ "type": "object" }),
            annotations: ToolAnnotations {
                read_only_hint: true,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        },
        ToolDef {
            name: "darkrune_creative_stack",
            title: "Edit Non-Destructive Creative Layer Stack",
            description: "Compose and edit the ordered non-destructive Creative Layer Stack (up to 12 layers: pre-tonemap HDR `halation`, `bloom`, `lens_blur`, `chromatic_dispersion`; post-tonemap `tonal_headroom`, `base_substrate`, `texture_stack`, `analog_grain`, `dust_and_scratches`, `light_leak`, `film_lut`, `gradient_map`, `halftone`, `border_frame`) with Adobe Special-8 `fill_opacity`, underlying-luminance `blend_if_underlying`, composable masks, and deterministic per-layer/global seed rerolling. Syncs live with the open Darkrune viewport (`Cmd+Z` undo) and preserves prior `.darkrune-edit.json` revision/history.",
            input_schema: json!({
                "type": "object",
                "required": ["action"],
                "additionalProperties": false,
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["list", "add", "update", "remove", "reorder", "toggle", "set_mask", "reroll_seed", "clear"]
                    },
                    "path": { "type": "string", "description": "Photo path (omit to target the live GUI canvas)." },
                    "index": { "type": "integer", "minimum": 0, "maximum": MAX_CREATIVE_LAYERS },
                    "id": { "type": "string", "description": "Creative layer ID." },
                    "layer": { "type": "object", "description": "Full `CreativeLayer` payload for `add`." },
                    "name": { "type": "string" },
                    "enabled": { "type": "boolean" },
                    "opacity": { "type": "number", "minimum": 0.0, "maximum": 1.0 },
                    "fill_opacity": { "type": "number", "minimum": 0.0, "maximum": 1.0 },
                    "blend_mode": { "type": "string", "enum": blend_modes },
                    "blend_if_underlying": {
                        "type": ["object", "null"],
                        "additionalProperties": false,
                        "properties": {
                            "black_lo": { "type": "number", "minimum": 0.0, "maximum": 1.0 },
                            "black_hi": { "type": "number", "minimum": 0.0, "maximum": 1.0 },
                            "white_lo": { "type": "number", "minimum": 0.0, "maximum": 1.0 },
                            "white_hi": { "type": "number", "minimum": 0.0, "maximum": 1.0 }
                        }
                    },
                    "seed": {
                        "type": ["integer", "string"],
                        "description": "Unsigned 64-bit seed (accepts integer or decimal string for >2^53 JS precision)."
                    },
                    "kind": { "type": ["object", "string"], "description": "Tagged `CreativeLayerKind` object (`{\"type\": \"halation\", ...}`) or type slug string." },
                    "new_index": { "type": "integer", "minimum": 0, "maximum": MAX_CREATIVE_LAYERS },
                    "from": { "type": "integer", "minimum": 0, "maximum": MAX_CREATIVE_LAYERS },
                    "to": { "type": "integer", "minimum": 0, "maximum": MAX_CREATIVE_LAYERS },
                    "masks": { "type": "array", "maxItems": MAX_MASKS_PER_LAYER, "items": { "type": "object" } },
                    "mask_inverted": { "type": "boolean" },
                    "mask_kind": { "type": "string", "enum": ["filled", "linear", "radial", "luma"] },
                    "mask_op": { "type": "string", "enum": ["add", "subtract", "intersect"], "default": "add" },
                    "dry_run": { "type": "boolean", "default": false },
                    "agent": { "type": "string" }
                }
            }),
            output_schema: json!({ "type": "object" }),
            annotations: ToolAnnotations {
                read_only_hint: false,
                destructive_hint: false,
                idempotent_hint: false,
                open_world_hint: false,
            },
        },
        ToolDef {
            name: "darkrune_looks",
            title: "Manage & Apply Repeatable Creative Looks (.drlook.json)",
            description: "List, inspect, save, apply, adjust macros (`macro`), remix, randomize (`seed`/`subtle`/`wild`), delete, export, and import first-class repeatable `.drlook.json` Creative Looks combining pre-grade conditioning, ordered Creative Layer stacks, and canonical per-photo deterministic seeding. Always preserves crop/geometry, rejects built-in ID collisions, pins user looks to `~/.config/darkrune/looks`, enforces `.drlook.json` extensions + `1 MiB` size cap + `overwrite: false` default, and syncs live with the Darkrune GUI (`Cmd+Z` undo).",
            input_schema: json!({
                "type": "object",
                "required": ["action"],
                "additionalProperties": false,
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["list", "show", "save", "apply", "macro", "remix", "randomize", "delete", "export_look", "import_look"]
                    },
                    "id": { "type": "string", "description": "Look ID or name (`show`, `apply`, `delete`, `export_look`, or optional explicit ID on `save`)." },
                    "name": { "type": "string", "description": "Display name for `save` or optional rename on `import_look`." },
                    "description": { "type": "string" },
                    "tags": { "type": "array", "items": { "type": "string" }, "maxItems": 32 },
                    "mood": { "type": ["string", "array"], "description": "Mood filter string on `list`, or array of mood strings on `save`." },
                    "family": { "type": "string", "description": "Aesthetic family filter for `list`." },
                    "builtin_only": { "type": "boolean", "default": false },
                    "user_only": { "type": "boolean", "default": false },
                    "path": { "type": "string", "description": "Target photo path (omit to target the live GUI canvas)." },
                    "intensity": { "type": "number", "minimum": 0.0, "maximum": 1.0, "default": 1.0 },
                    "target": {
                        "type": "string",
                        "description": "Macro target for `action: \"macro\"` (`look-intensity`, `texture`, `grain`, `matte`, `halation`, `border`, `color`)."
                    },
                    "value": {
                        "type": "number",
                        "minimum": 0.0,
                        "maximum": 2.0,
                        "description": "Macro value for `action: \"macro\"` (`0.0..=1.0` for `look-intensity`; `0.0..=2.0` for stack macros)."
                    },
                    "seed": {
                        "type": ["integer", "string"],
                        "description": "Locked u64 seed (accepts integer or decimal string; conflicts with `per_photo_seed`/`salt`)."
                    },
                    "salt": {
                        "type": ["integer", "string"],
                        "description": "Custom u64 salt mixed with canonical photo filename key (integer or decimal string)."
                    },
                    "per_photo_seed": { "type": "boolean", "default": false },
                    "preserve_wb": { "type": "boolean", "default": false },
                    "seed_policy": { "type": "string", "enum": ["per_photo", "locked"], "default": "per_photo" },
                    "look_a": { "type": "string", "description": "First Look ID for `remix`." },
                    "look_b": { "type": "string", "description": "Second Look ID for `remix`." },
                    "weight": { "type": "number", "minimum": 0.0, "maximum": 1.0, "default": 0.5, "description": "Remix blend weight (0.0 = all look_a, 1.0 = all look_b)." },
                    "mix": { "type": "number", "minimum": 0.0, "maximum": 1.0, "description": "Alias for `weight` on `remix`." },
                    "save_as": { "type": "string", "description": "Optional Look name to persist a `remix` result into user looks." },
                    "auto_suffix": { "type": "boolean", "default": false, "description": "When true on `save`/`remix`/`import_look`, allocate a unique suffix on built-in or existing ID collision." },
                    "scope": { "type": "string", "enum": ["seed", "subtle", "wild"], "default": "seed", "description": "Variation intensity for `randomize`." },
                    "out": { "type": "string", "description": "Destination `.drlook.json` path for `export_look`." },
                    "file": { "type": "string", "description": "Source `.drlook.json` path for `import_look`." },
                    "overwrite": { "type": "boolean", "default": false, "description": "Must be `true` to replace an existing `.drlook.json` file or saved user Look." },
                    "dry_run": { "type": "boolean", "default": false },
                    "agent": { "type": "string" }
                }
            }),
            output_schema: json!({ "type": "object" }),
            annotations: ToolAnnotations {
                read_only_hint: false,
                destructive_hint: false,
                idempotent_hint: false,
                open_world_hint: false,
            },
        },
    ]
}

fn check_allowed_keys(args: &Value, tool_name: &str, allowed: &[&str]) -> Result<(), Value> {
    if let Some(obj) = args.as_object() {
        for key in obj.keys() {
            if !allowed.contains(&key.as_str()) {
                return Err(tool_err(
                    "UNKNOWN_ARGUMENT",
                    format!("Unknown argument '{key}' on {tool_name}."),
                    None,
                ));
            }
        }
    }
    Ok(())
}

fn parse_texture_category_mcp(raw: &str) -> Result<TextureCategory, Value> {
    match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
        "paper" => Ok(TextureCategory::Paper),
        "fiber" => Ok(TextureCategory::Fiber),
        "grain" => Ok(TextureCategory::Grain),
        "grit" => Ok(TextureCategory::Grit),
        "base" | "base_substrate" | "substrate" => Ok(TextureCategory::BaseSubstrate),
        "procedural" | "proc" => Ok(TextureCategory::Procedural),
        "user" => Ok(TextureCategory::User),
        other => Err(tool_err(
            "VALIDATION_ERROR",
            format!("Unknown texture category '{other}'."),
            Some("Valid: paper, fiber, grain, grit, base, procedural, user"),
        )),
    }
}

fn validate_drlook_path_mcp(path: &Path) -> Result<(), Value> {
    if is_raw_extension(path) {
        return Err(tool_err(
            "VALIDATION_ERROR",
            format!(
                "Refusing RAW photo path '{}' for Look import/export.",
                path.display()
            ),
            None,
        ));
    }
    let fname = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !fname.ends_with(LOOK_FILE_EXTENSION) {
        return Err(tool_err(
            "VALIDATION_ERROR",
            format!(
                "Look file path must end with `{LOOK_FILE_EXTENSION}` (got '{}').",
                path.display()
            ),
            None,
        ));
    }
    Ok(())
}

fn validate_creative_layer_kind_strict(kind: &CreativeLayerKind) -> Result<(), Value> {
    let check_tex = |id: &str, field: &str| -> Result<(), Value> {
        if !is_valid_texture_id(id) {
            return Err(tool_err(
                "VALIDATION_ERROR",
                format!("Invalid texture ID '{id}' in `{field}`."),
                Some(
                    "Call `darkrune_creative_kb` with `action: \"list_textures\"` to inspect valid texture IDs.",
                ),
            ));
        }
        Ok(())
    };
    let check_f32 = |v: f32, field: &str, lo: f32, hi: f32| -> Result<(), Value> {
        if !v.is_finite() || v < lo || v > hi {
            return Err(tool_err(
                "VALIDATION_ERROR",
                format!("`{field}` must be finite within {lo}..={hi} (got {v})."),
                None,
            ));
        }
        Ok(())
    };
    let check_rgb = |rgb: [f32; 3], field: &str| -> Result<(), Value> {
        for (i, c) in rgb.iter().enumerate() {
            check_f32(*c, &format!("{field}[{i}]"), 0.0, 1.0)?;
        }
        Ok(())
    };

    match kind {
        CreativeLayerKind::Halation {
            amount,
            threshold,
            radius,
            scatter,
            red_shift,
            tint,
        } => {
            check_f32(*amount, "amount", 0.0, 2.0)?;
            check_f32(*threshold, "threshold", 0.1, 4.0)?;
            check_f32(*radius, "radius", 0.05, 2.0)?;
            check_f32(*scatter, "scatter", 0.0, 1.0)?;
            check_f32(*red_shift, "red_shift", 0.0, 1.0)?;
            check_rgb(*tint, "tint")?;
        }
        CreativeLayerKind::Bloom {
            amount,
            threshold,
            radius,
            warmth,
            contrast_preserve,
        } => {
            check_f32(*amount, "amount", 0.0, 2.0)?;
            check_f32(*threshold, "threshold", 0.05, 4.0)?;
            check_f32(*radius, "radius", 0.05, 2.0)?;
            check_f32(*warmth, "warmth", -1.0, 1.0)?;
            check_f32(*contrast_preserve, "contrast_preserve", 0.0, 1.0)?;
        }
        CreativeLayerKind::LensBlur {
            amount,
            focus_center,
            focus_radius,
            feather,
            tilt_deg,
            ..
        } => {
            check_f32(*amount, "amount", 0.0, 1.0)?;
            check_f32(focus_center[0], "focus_center[0]", 0.0, 1.0)?;
            check_f32(focus_center[1], "focus_center[1]", 0.0, 1.0)?;
            check_f32(*focus_radius, "focus_radius", 0.02, 1.5)?;
            check_f32(*feather, "feather", 0.02, 1.0)?;
            check_f32(*tilt_deg, "tilt_deg", -180.0, 180.0)?;
        }
        CreativeLayerKind::ChromaticDispersion {
            amount,
            radial_falloff,
            angle_deg,
            cyan_red_balance,
        } => {
            check_f32(*amount, "amount", 0.0, 1.0)?;
            check_f32(*radial_falloff, "radial_falloff", 0.0, 1.0)?;
            check_f32(*angle_deg, "angle_deg", -180.0, 180.0)?;
            check_f32(*cyan_red_balance, "cyan_red_balance", -1.0, 1.0)?;
        }
        CreativeLayerKind::TonalHeadroom {
            shadow_lift,
            shadow_range_lo,
            shadow_range_hi,
            highlight_pull,
            highlight_range_lo,
            highlight_range_hi,
        } => {
            check_f32(*shadow_lift, "shadow_lift", 0.0, 1.0)?;
            check_f32(*shadow_range_lo, "shadow_range_lo", 0.0, 0.9)?;
            check_f32(*shadow_range_hi, "shadow_range_hi", 0.01, 1.0)?;
            check_f32(*highlight_pull, "highlight_pull", 0.0, 1.0)?;
            check_f32(*highlight_range_lo, "highlight_range_lo", 0.0, 0.99)?;
            check_f32(*highlight_range_hi, "highlight_range_hi", 0.1, 1.0)?;
        }
        CreativeLayerKind::BaseSubstrate {
            grain_texture_id,
            grain_opacity,
            halftone_texture_id,
            halftone_opacity,
            paper_texture_id,
            paper_opacity,
            scale,
            ..
        } => {
            check_tex(grain_texture_id, "grain_texture_id")?;
            check_f32(*grain_opacity, "grain_opacity", 0.0, 1.0)?;
            check_tex(halftone_texture_id, "halftone_texture_id")?;
            check_f32(*halftone_opacity, "halftone_opacity", 0.0, 1.0)?;
            check_tex(paper_texture_id, "paper_texture_id")?;
            check_f32(*paper_opacity, "paper_opacity", 0.0, 1.0)?;
            check_f32(*scale, "scale", 0.25, 8.0)?;
        }
        CreativeLayerKind::TextureStack {
            texture_id,
            secondary_texture_id,
            mode,
            pass_count,
            scale,
            contrast,
            tint,
            tint_strength,
            ..
        } => {
            check_tex(texture_id, "texture_id")?;
            if let Some(sec) = secondary_texture_id {
                check_tex(sec, "secondary_texture_id")?;
            }
            if let darkrune_core::TextureStackMode::Custom { passes } = mode {
                if passes.len() > darkrune_core::MAX_TEXTURE_PASSES {
                    return Err(tool_err(
                        "VALIDATION_ERROR",
                        format!(
                            "Custom texture stack exceeds maximum {} passes.",
                            darkrune_core::MAX_TEXTURE_PASSES
                        ),
                        None,
                    ));
                }
                for (i, p) in passes.iter().enumerate() {
                    check_tex(&p.texture_id, &format!("mode.passes[{i}].texture_id"))?;
                    check_f32(p.opacity, &format!("mode.passes[{i}].opacity"), 0.0, 1.0)?;
                    check_f32(
                        p.fill_opacity,
                        &format!("mode.passes[{i}].fill_opacity"),
                        0.0,
                        1.0,
                    )?;
                    check_f32(p.scale, &format!("mode.passes[{i}].scale"), 0.25, 8.0)?;
                }
            }
            if *pass_count == 0 || *pass_count as usize > darkrune_core::MAX_TEXTURE_PASSES {
                return Err(tool_err(
                    "VALIDATION_ERROR",
                    format!(
                        "`pass_count` must be 1..={}.",
                        darkrune_core::MAX_TEXTURE_PASSES
                    ),
                    None,
                ));
            }
            check_f32(*scale, "scale", 0.25, 8.0)?;
            check_f32(*contrast, "contrast", -1.0, 1.0)?;
            check_rgb(*tint, "tint")?;
            check_f32(*tint_strength, "tint_strength", 0.0, 1.0)?;
        }
        CreativeLayerKind::AnalogGrain {
            amount,
            size,
            roughness,
            color_chroma,
            shadow_weight,
            highlight_rolloff,
        } => {
            check_f32(*amount, "amount", 0.0, 1.0)?;
            check_f32(*size, "size", 0.0, 1.0)?;
            check_f32(*roughness, "roughness", 0.0, 1.0)?;
            check_f32(*color_chroma, "color_chroma", 0.0, 1.0)?;
            check_f32(*shadow_weight, "shadow_weight", 0.0, 1.0)?;
            check_f32(*highlight_rolloff, "highlight_rolloff", 0.0, 1.0)?;
        }
        CreativeLayerKind::DustAndScratches {
            dust_density,
            hair_density,
            scratch_density,
            brightness,
            size,
            contrast,
        } => {
            check_f32(*dust_density, "dust_density", 0.0, 1.0)?;
            check_f32(*hair_density, "hair_density", 0.0, 1.0)?;
            check_f32(*scratch_density, "scratch_density", 0.0, 1.0)?;
            check_f32(*brightness, "brightness", 0.0, 1.0)?;
            check_f32(*size, "size", 0.1, 2.0)?;
            check_f32(*contrast, "contrast", 0.0, 1.0)?;
        }
        CreativeLayerKind::LightLeak {
            amount,
            position,
            angle_deg,
            spread,
            color_a,
            color_b,
            ..
        } => {
            check_f32(*amount, "amount", 0.0, 1.5)?;
            check_f32(position[0], "position[0]", -0.5, 1.5)?;
            check_f32(position[1], "position[1]", -0.5, 1.5)?;
            check_f32(*angle_deg, "angle_deg", -180.0, 180.0)?;
            check_f32(*spread, "spread", 0.05, 1.5)?;
            check_rgb(*color_a, "color_a")?;
            check_rgb(*color_b, "color_b")?;
        }
        CreativeLayerKind::FilmLut {
            profile_id,
            strength,
            shadow_toe_crush,
            matte_white_cap,
            dither,
        } => {
            if !is_valid_camera_profile_id(profile_id) {
                return Err(tool_err(
                    "VALIDATION_ERROR",
                    format!("Unknown camera profile '{profile_id}' in `film_lut.profile_id`."),
                    None,
                ));
            }
            check_f32(*strength, "strength", 0.0, 1.0)?;
            check_f32(*shadow_toe_crush, "shadow_toe_crush", 0.0, 0.25)?;
            check_f32(*matte_white_cap, "matte_white_cap", 0.75, 1.0)?;
            check_f32(*dither, "dither", 0.0, 0.03)?;
        }
        CreativeLayerKind::GradientMap {
            stops,
            preserve_luma,
        } => {
            if stops.len() < 2 || stops.len() > darkrune_core::MAX_GRADIENT_MAP_STOPS {
                return Err(tool_err(
                    "VALIDATION_ERROR",
                    format!(
                        "`gradient_map.stops` requires 2..={} stops.",
                        darkrune_core::MAX_GRADIENT_MAP_STOPS
                    ),
                    None,
                ));
            }
            for (i, s) in stops.iter().enumerate() {
                check_f32(s.pos, &format!("stops[{i}].pos"), 0.0, 1.0)?;
                check_rgb(s.color, &format!("stops[{i}].color"))?;
            }
            check_f32(*preserve_luma, "preserve_luma", 0.0, 1.0)?;
        }
        CreativeLayerKind::Halftone {
            frequency,
            angle_deg,
            contrast,
            dot_gain,
            ink_color,
            paper_color,
            color_mix,
            ..
        } => {
            check_f32(*frequency, "frequency", 16.0, 400.0)?;
            check_f32(*angle_deg, "angle_deg", -180.0, 180.0)?;
            check_f32(*contrast, "contrast", 0.0, 1.0)?;
            check_f32(*dot_gain, "dot_gain", -0.5, 0.5)?;
            check_rgb(*ink_color, "ink_color")?;
            check_rgb(*paper_color, "paper_color")?;
            check_f32(*color_mix, "color_mix", 0.0, 1.0)?;
        }
        CreativeLayerKind::BorderFrame {
            width,
            aspect_inner,
            roughness,
            corner_radius,
            color,
            inner_shadow,
            ..
        } => {
            check_f32(*width, "width", 0.005, 0.25)?;
            check_f32(*aspect_inner, "aspect_inner", 0.0, 4.0)?;
            check_f32(*roughness, "roughness", 0.0, 1.0)?;
            check_f32(*corner_radius, "corner_radius", 0.0, 0.15)?;
            check_rgb(*color, "color")?;
            check_f32(*inner_shadow, "inner_shadow", 0.0, 1.0)?;
        }
    }
    Ok(())
}

pub(crate) fn validate_creative_layer_strict(layer: &CreativeLayer) -> Result<(), Value> {
    if !layer.opacity.is_finite() || !(0.0..=1.0).contains(&layer.opacity) {
        return Err(tool_err(
            "VALIDATION_ERROR",
            format!(
                "`opacity` must be within 0.0..=1.0 (got {}).",
                layer.opacity
            ),
            None,
        ));
    }
    if !layer.fill_opacity.is_finite() || !(0.0..=1.0).contains(&layer.fill_opacity) {
        return Err(tool_err(
            "VALIDATION_ERROR",
            format!(
                "`fill_opacity` must be within 0.0..=1.0 (got {}).",
                layer.fill_opacity
            ),
            None,
        ));
    }
    if let Some(bi) = layer.blend_if_underlying {
        for (name, v) in [
            ("black_lo", bi.black_lo),
            ("black_hi", bi.black_hi),
            ("white_lo", bi.white_lo),
            ("white_hi", bi.white_hi),
        ] {
            if !v.is_finite() || !(0.0..=1.0).contains(&v) {
                return Err(tool_err(
                    "VALIDATION_ERROR",
                    format!("`blend_if_underlying.{name}` must be within 0.0..=1.0 (got {v})."),
                    None,
                ));
            }
        }
    }
    if layer.masks.len() > MAX_MASKS_PER_LAYER {
        return Err(tool_err(
            "VALIDATION_ERROR",
            format!("Creative layer exceeds maximum {MAX_MASKS_PER_LAYER} masks."),
            None,
        ));
    }
    validate_creative_layer_kind_strict(&layer.kind)
}

const CREATIVE_LAYER_KEYS: &[&str] = &[
    "id",
    "name",
    "enabled",
    "opacity",
    "fill_opacity",
    "blend_mode",
    "blend_if_underlying",
    "seed",
    "masks",
    "mask_inverted",
    "kind",
];

/// Recursively converts decimal-string `u64` values on `"seed"`, `"look_seed"`, and `"salt"`
/// JSON fields into exact `u64` JSON numbers so JS/TS MCP clients (limited to `2^53 - 1`
/// safe floats) can pass full 64-bit unsigned seeds as decimal strings without precision loss.
pub(crate) fn normalize_u64_seed_fields_mcp(val: &mut Value) -> Result<(), Value> {
    match val {
        Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                if matches!(k.as_str(), "seed" | "look_seed" | "salt")
                    && let Value::String(s) = v
                {
                    let trimmed = s.trim();
                    let parsed = trimmed.parse::<u64>().map_err(|_| {
                        tool_err(
                            "VALIDATION_ERROR",
                            format!(
                                "`{k}` string '{s}' must be a valid unsigned 64-bit decimal integer."
                            ),
                            None,
                        )
                    })?;
                    *v = Value::Number(serde_json::Number::from(parsed));
                    continue;
                }
                normalize_u64_seed_fields_mcp(v)?;
            }
        }
        Value::Array(arr) => {
            for item in arr.iter_mut() {
                normalize_u64_seed_fields_mcp(item)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn validate_raw_creative_layer_obj(obj: &serde_json::Map<String, Value>) -> Result<(), Value> {
    for k in obj.keys() {
        if !CREATIVE_LAYER_KEYS.contains(&k.as_str()) {
            return Err(tool_err(
                "VALIDATION_ERROR",
                format!("Unknown key '{k}' inside creative `layer`."),
                None,
            ));
        }
    }
    if let Some(bi_val) = obj.get("blend_if_underlying") {
        let _ = parse_blend_if_value(bi_val)?;
    }
    if let Some(k_obj) = obj.get("kind").and_then(Value::as_object) {
        validate_kind_object_keys(k_obj)?;
    }
    Ok(())
}

/// Strict raw-JSON key validator for `patch.creative_layers` and `patch.creative_ops` so unknown
/// keys are ALWAYS rejected cleanly even inside nested objects, while `blend_if_underlying: null`
/// is preserved for clearing Blend-If ranges.
pub(crate) fn validate_raw_creative_patch_json(patch_val: &Value) -> Result<(), Value> {
    let Some(patch_obj) = patch_val.as_object() else {
        return Ok(());
    };
    if let Some(layers_val) = patch_obj.get("creative_layers")
        && let Some(arr) = layers_val.as_array()
    {
        for item in arr {
            if let Some(obj) = item.as_object() {
                validate_raw_creative_layer_obj(obj)?;
            }
        }
    }
    if let Some(ops_val) = patch_obj.get("creative_ops")
        && let Some(arr) = ops_val.as_array()
    {
        for (idx, op_val) in arr.iter().enumerate() {
            let Some(op_obj) = op_val.as_object() else {
                return Err(tool_err(
                    "VALIDATION_ERROR",
                    format!("`patch.creative_ops[{idx}]` must be an object."),
                    None,
                ));
            };
            let Some(op_name) = op_obj.get("op").and_then(Value::as_str) else {
                return Err(tool_err(
                    "VALIDATION_ERROR",
                    format!("`patch.creative_ops[{idx}]` is missing string `op`."),
                    None,
                ));
            };
            let allowed: &[&str] = match op_name {
                "add" => &["op", "layer", "index"],
                "update" => &[
                    "op",
                    "id",
                    "name",
                    "enabled",
                    "opacity",
                    "fill_opacity",
                    "blend_mode",
                    "blend_if_underlying",
                    "seed",
                    "masks",
                    "mask_inverted",
                    "kind",
                ],
                "remove" => &["op", "id"],
                "reorder" => &["op", "id", "new_index"],
                "toggle" => &["op", "id", "enabled"],
                "reroll_seed" => &["op", "id", "seed"],
                "clear" => &["op"],
                other => {
                    return Err(tool_err(
                        "VALIDATION_ERROR",
                        format!("Unknown `patch.creative_ops[{idx}].op` '{other}'."),
                        None,
                    ));
                }
            };
            for k in op_obj.keys() {
                if !allowed.contains(&k.as_str()) {
                    return Err(tool_err(
                        "VALIDATION_ERROR",
                        format!(
                            "Unknown key '{k}' in `patch.creative_ops[{idx}]` (`op: \"{op_name}\"`)."
                        ),
                        None,
                    ));
                }
            }
            if op_name == "add"
                && let Some(layer_obj) = op_obj.get("layer").and_then(Value::as_object)
            {
                validate_raw_creative_layer_obj(layer_obj)?;
            }
            if op_name == "update" {
                if let Some(bi_val) = op_obj.get("blend_if_underlying") {
                    let _ = parse_blend_if_value(bi_val)?;
                }
                if let Some(k_obj) = op_obj.get("kind").and_then(Value::as_object) {
                    validate_kind_object_keys(k_obj)?;
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn validate_creative_patch_fields(patch: &RecipePatch) -> Result<(), Value> {
    if let Some(ref layers) = patch.creative_layers {
        if layers.len() > MAX_CREATIVE_LAYERS {
            return Err(tool_err(
                "VALIDATION_ERROR",
                format!(
                    "`patch.creative_layers` exceeds maximum {MAX_CREATIVE_LAYERS} layers (got {}).",
                    layers.len()
                ),
                None,
            ));
        }
        for layer in layers {
            validate_creative_layer_strict(layer)?;
        }
    }
    if let Some(ref ops) = patch.creative_ops {
        for op in ops {
            match op {
                CreativeLayerOp::Add { layer, .. } => validate_creative_layer_strict(layer)?,
                CreativeLayerOp::Update { update, .. } => {
                    if let Some(op_v) = update.opacity
                        && (!op_v.is_finite() || !(0.0..=1.0).contains(&op_v))
                    {
                        return Err(tool_err(
                            "VALIDATION_ERROR",
                            format!("`opacity` must be within 0.0..=1.0 (got {op_v})."),
                            None,
                        ));
                    }
                    if let Some(fl_v) = update.fill_opacity
                        && (!fl_v.is_finite() || !(0.0..=1.0).contains(&fl_v))
                    {
                        return Err(tool_err(
                            "VALIDATION_ERROR",
                            format!("`fill_opacity` must be within 0.0..=1.0 (got {fl_v})."),
                            None,
                        ));
                    }
                    if let Some(Some(bi)) = update.blend_if_underlying {
                        for (name, v) in [
                            ("black_lo", bi.black_lo),
                            ("black_hi", bi.black_hi),
                            ("white_lo", bi.white_lo),
                            ("white_hi", bi.white_hi),
                        ] {
                            if !v.is_finite() || !(0.0..=1.0).contains(&v) {
                                return Err(tool_err(
                                    "VALIDATION_ERROR",
                                    format!(
                                        "`blend_if_underlying.{name}` must be within 0.0..=1.0 (got {v})."
                                    ),
                                    None,
                                ));
                            }
                        }
                    }
                    if let Some(ref k) = update.kind {
                        validate_creative_layer_kind_strict(k)?;
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}

fn parse_blend_if_value(val: &Value) -> Result<Option<BlendIfRange>, Value> {
    if val.is_null() {
        return Ok(None);
    }
    let Some(obj) = val.as_object() else {
        return Err(tool_err(
            "VALIDATION_ERROR",
            "`blend_if_underlying` must be an object `{black_lo, black_hi, white_lo, white_hi}` or `null`.",
            None,
        ));
    };
    for key in obj.keys() {
        if !matches!(
            key.as_str(),
            "black_lo" | "black_hi" | "white_lo" | "white_hi"
        ) {
            return Err(tool_err(
                "VALIDATION_ERROR",
                format!("Unknown key '{key}' in `blend_if_underlying`."),
                None,
            ));
        }
    }
    let b0 = parse_opt_f32_range(
        obj.get("black_lo"),
        "blend_if_underlying.black_lo",
        0.0,
        1.0,
    )?
    .unwrap_or(0.0);
    let b1 = parse_opt_f32_range(
        obj.get("black_hi"),
        "blend_if_underlying.black_hi",
        0.0,
        1.0,
    )?
    .unwrap_or(b0);
    let w1 = parse_opt_f32_range(
        obj.get("white_hi"),
        "blend_if_underlying.white_hi",
        0.0,
        1.0,
    )?
    .unwrap_or(1.0);
    let w0 = parse_opt_f32_range(
        obj.get("white_lo"),
        "blend_if_underlying.white_lo",
        0.0,
        1.0,
    )?
    .unwrap_or(w1);
    if !(b0 <= b1 && b1 <= w0 && w0 <= w1) {
        return Err(tool_err(
            "VALIDATION_ERROR",
            format!(
                "`blend_if_underlying` requires monotonic black_lo <= black_hi <= white_lo <= white_hi (got {b0}, {b1}, {w0}, {w1})."
            ),
            None,
        ));
    }
    Ok(Some(BlendIfRange::new(b0, b1, w0, w1).sanitized()))
}

fn parse_kind_value(val: &Value) -> Result<CreativeLayerKind, Value> {
    let kind: CreativeLayerKind = if let Some(s) = val.as_str() {
        let norm = s.trim().to_ascii_lowercase().replace('-', "_");
        serde_json::from_value(json!({ "type": norm })).map_err(|e| {
            tool_err(
                "VALIDATION_ERROR",
                format!("Unknown creative layer kind '{s}': {e}"),
                None,
            )
        })?
    } else if let Some(obj) = val.as_object() {
        // Reject unknown fields inside the tagged CreativeLayerKind payload.
        validate_kind_object_keys(obj)?;
        serde_json::from_value(val.clone()).map_err(|e| {
            tool_err(
                "VALIDATION_ERROR",
                format!("Invalid creative layer `kind`: {e}"),
                None,
            )
        })?
    } else {
        return Err(tool_err(
            "VALIDATION_ERROR",
            "`kind` must be a layer type string or tagged object `{\"type\": \"...\"}`.",
            None,
        ));
    };
    validate_creative_layer_kind_strict(&kind)?;
    Ok(kind)
}

fn validate_kind_object_keys(obj: &serde_json::Map<String, Value>) -> Result<(), Value> {
    let Some(t) = obj.get("type").and_then(Value::as_str) else {
        return Err(tool_err(
            "VALIDATION_ERROR",
            "`kind` object requires a string `type` field.",
            None,
        ));
    };
    let allowed: &[&str] = match t {
        "halation" => &[
            "type",
            "amount",
            "threshold",
            "radius",
            "scatter",
            "red_shift",
            "tint",
        ],
        "bloom" => &[
            "type",
            "amount",
            "threshold",
            "radius",
            "warmth",
            "contrast_preserve",
        ],
        "lens_blur" => &[
            "type",
            "amount",
            "focus_center",
            "focus_radius",
            "feather",
            "tilt_deg",
            "linear_band",
        ],
        "chromatic_dispersion" => &[
            "type",
            "amount",
            "radial_falloff",
            "angle_deg",
            "cyan_red_balance",
        ],
        "tonal_headroom" => &[
            "type",
            "shadow_lift",
            "shadow_range_lo",
            "shadow_range_hi",
            "highlight_pull",
            "highlight_range_lo",
            "highlight_range_hi",
        ],
        "base_substrate" => &[
            "type",
            "grain_texture_id",
            "grain_opacity",
            "halftone_texture_id",
            "halftone_opacity",
            "paper_texture_id",
            "paper_opacity",
            "scale",
            "orthogonal_weave",
        ],
        "texture_stack" => &[
            "type",
            "texture_id",
            "secondary_texture_id",
            "mode",
            "pass_count",
            "scale",
            "contrast",
            "randomize_passes",
            "tint",
            "tint_strength",
        ],
        "analog_grain" => &[
            "type",
            "amount",
            "size",
            "roughness",
            "color_chroma",
            "shadow_weight",
            "highlight_rolloff",
        ],
        "dust_and_scratches" => &[
            "type",
            "dust_density",
            "hair_density",
            "scratch_density",
            "brightness",
            "size",
            "contrast",
        ],
        "light_leak" => &[
            "type",
            "style",
            "amount",
            "position",
            "angle_deg",
            "spread",
            "color_a",
            "color_b",
        ],
        "film_lut" => &[
            "type",
            "profile_id",
            "strength",
            "shadow_toe_crush",
            "matte_white_cap",
            "dither",
        ],
        "gradient_map" => &["type", "stops", "preserve_luma"],
        "halftone" => &[
            "type",
            "pattern",
            "frequency",
            "angle_deg",
            "contrast",
            "dot_gain",
            "ink_color",
            "paper_color",
            "color_mix",
        ],
        "border_frame" => &[
            "type",
            "style",
            "width",
            "aspect_inner",
            "roughness",
            "corner_radius",
            "color",
            "inner_shadow",
        ],
        other => {
            return Err(tool_err(
                "VALIDATION_ERROR",
                format!("Unknown creative layer `kind.type` '{other}'."),
                None,
            ));
        }
    };
    for k in obj.keys() {
        if !allowed.contains(&k.as_str()) {
            return Err(tool_err(
                "VALIDATION_ERROR",
                format!("Unknown key '{k}' in creative layer kind '{t}'."),
                None,
            ));
        }
    }
    Ok(())
}

fn resolve_creative_layer_index(layers: &[CreativeLayer], args: &Value) -> Result<usize, Value> {
    if let Some(idx_u64) = args.get("index").and_then(Value::as_u64) {
        let idx = idx_u64 as usize;
        if idx < layers.len() {
            return Ok(idx);
        }
        return Err(tool_err(
            "VALIDATION_ERROR",
            format!(
                "Creative layer `index` {idx} out of range (stack has {} layer(s)).",
                layers.len()
            ),
            None,
        ));
    }
    if let Some(id) = args.get("id").and_then(Value::as_str).map(str::trim) {
        if let Some(pos) = layers.iter().position(|l| l.id == id) {
            return Ok(pos);
        }
        return Err(tool_err(
            "VALIDATION_ERROR",
            format!("Unknown creative layer `id` '{id}'."),
            None,
        ));
    }
    Err(tool_err(
        "VALIDATION_ERROR",
        "Specify creative layer `index` (0-based) or `id`.",
        None,
    ))
}

fn parse_optional_u64(val: Option<&Value>, field: &str) -> Result<Option<u64>, Value> {
    match val {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n.as_u64().map(Some).ok_or_else(|| {
            tool_err(
                "VALIDATION_ERROR",
                format!("`{field}` must be a non-negative 64-bit integer (or decimal string)."),
                None,
            )
        }),
        Some(Value::String(s)) => s.trim().parse::<u64>().map(Some).map_err(|_| {
            tool_err(
                "VALIDATION_ERROR",
                format!("`{field}` string '{s}' must be a valid unsigned 64-bit decimal integer."),
                None,
            )
        }),
        Some(_) => Err(tool_err(
            "VALIDATION_ERROR",
            format!("`{field}` must be a non-negative 64-bit integer (or decimal string)."),
            None,
        )),
    }
}

fn resolve_mcp_seed_override(
    look: &CreativeLook,
    seed: Option<u64>,
    per_photo_seed: bool,
    salt: Option<u64>,
) -> Result<SeedOverride, Value> {
    if seed.is_some() && (per_photo_seed || salt.is_some()) {
        return Err(tool_err(
            "VALIDATION_ERROR",
            "`seed` (locked) cannot be combined with `per_photo_seed` or `salt`.",
            Some(
                "Pass `seed` for a fixed locked seed, or `per_photo_seed: true` with optional `salt` for deterministic per-photo seeding.",
            ),
        ));
    }
    if let Some(locked) = seed {
        Ok(SeedOverride::Locked(locked))
    } else if let Some(custom_salt) = salt {
        Ok(SeedOverride::Salt(custom_salt))
    } else if per_photo_seed {
        let policy_salt = match look.seed_policy {
            SeedPolicy::Locked { seed: s } => s,
            SeedPolicy::PerPhotoDeterministic { salt: s } => s,
        };
        Ok(SeedOverride::Salt(policy_salt))
    } else {
        Ok(SeedOverride::UsePolicy)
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

fn resolve_save_slug_mcp(
    looks_dir: &Path,
    raw_id: &str,
    auto_suffix: bool,
    overwrite: bool,
) -> Result<String, Value> {
    let slug = sanitize_look_slug(raw_id)
        .map_err(|e| tool_err("VALIDATION_ERROR", e.to_string(), None))?;
    if is_builtin_look_id(&slug) {
        if auto_suffix {
            return unique_user_look_id_in_dir(looks_dir, &slug)
                .map_err(|e| tool_err("VALIDATION_ERROR", e.to_string(), None));
        }
        return Err(tool_err(
            "BUILTIN_ID_COLLISION",
            format!("Cannot save user Look under reserved built-in ID '{slug}'."),
            Some(&format!(
                "Choose a distinct `id`/`name` (e.g. '{slug}_custom') or pass `auto_suffix: true`."
            )),
        ));
    }
    let dest = looks_dir.join(format!("{slug}{LOOK_FILE_EXTENSION}"));
    if dest.exists() && !overwrite {
        if auto_suffix {
            return unique_user_look_id_in_dir(looks_dir, &slug)
                .map_err(|e| tool_err("VALIDATION_ERROR", e.to_string(), None));
        }
        return Err(tool_err(
            "DESTINATION_EXISTS",
            format!(
                "User Look '{slug}' already exists. Pass `overwrite: true` to replace it or `auto_suffix: true` to allocate a unique ID."
            ),
            None,
        ));
    }
    Ok(slug)
}

fn parse_blend_mode_arg(val: Option<&Value>) -> Result<Option<BlendMode>, Value> {
    match val {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_str().and_then(BlendMode::from_cli_str) {
            Some(m) => Ok(Some(m)),
            None => Err(tool_err(
                "VALIDATION_ERROR",
                format!("Invalid `blend_mode`: {v}."),
                Some(
                    "Valid: normal, multiply, screen, overlay, soft_light, hard_light, linear_dodge, color_dodge, color_burn, linear_burn, vivid_light, linear_light, hard_mix, difference, exclusion, color, luminosity",
                ),
            )),
        },
    }
}

impl McpService {
    /// Resolves the canonical filename-based seed key for a target photo or live GUI canvas.
    pub(crate) fn canonical_photo_seed_key(
        &self,
        path_opt: Option<&Path>,
        is_active: bool,
    ) -> Option<String> {
        if let Some(p) = path_opt {
            return Some(photo_seed_key(p));
        }
        if is_active && let Some(snap) = self.host.active_canvas() {
            if let Some(ref p) = snap.source_path {
                return Some(photo_seed_key(p));
            }
            let dn = snap.display_name.trim();
            if !dn.is_empty() {
                return Some(photo_seed_key(Path::new(dn)));
            }
        }
        None
    }

    fn active_baseline_layers(&self, recipe: &DevelopRecipe) -> Vec<CreativeLayer> {
        let looks_dir = self.looks_dir();
        if let Some(active) = &recipe.active_look
            && let Ok(look_def) = resolve_look(&active.id, Some(&looks_dir))
        {
            return scaled_baseline_layers(&look_def, active.intensity);
        }
        recipe.creative_layers.clone()
    }

    /// Serializes `darkrune://creative/knowledge` MCP resource.
    pub(crate) fn resource_creative_knowledge(&self) -> Value {
        json!(creative_knowledge_base())
    }

    /// Serializes `darkrune://creative/textures` MCP resource.
    pub(crate) fn resource_creative_textures(&self) -> Value {
        let dir = self.textures_dir();
        let mut textures = list_builtin_textures();
        if let Ok(user) = list_user_textures_in_dir(&dir) {
            textures.extend(user);
        }
        json!({
            "textures_dir": dir,
            "count": textures.len(),
            "textures": textures,
        })
    }

    /// Serializes `darkrune://creative/looks` MCP resource.
    pub(crate) fn resource_creative_looks(&self) -> Value {
        let dir = self.looks_dir();
        let builtins = builtin_looks();
        let users = list_user_looks_in_dir(&dir).unwrap_or_default();
        json!({
            "looks_dir": dir,
            "builtin_count": builtins.len(),
            "user_count": users.len(),
            "builtin_looks": builtins,
            "user_looks": users,
        })
    }

    /// Serializes `darkrune://creative/schema` MCP resource (single-source per-kind params & 17 blend modes).
    pub(crate) fn resource_creative_schema(&self) -> Value {
        creative_kind_param_schema()
    }

    /// Applies optional `look: { id, intensity?, seed?, per_photo_seed?, salt?, preserve_wb? }`
    /// inside `darkrune_edit_photo` using canonical `photo_seed_key` + `apply_look_with_seed`.
    pub(crate) fn apply_edit_photo_look_arg(
        &self,
        val: &Value,
        recipe: &mut DevelopRecipe,
        photo_key: Option<&str>,
    ) -> Result<(), Value> {
        let Some(obj) = val.as_object() else {
            return Err(tool_err(
                "VALIDATION_ERROR",
                "`look` must be an object `{ \"id\": \"...\", \"intensity\": 1.0, \"seed\": ... }`.",
                None,
            ));
        };
        for key in obj.keys() {
            if !matches!(
                key.as_str(),
                "id" | "intensity" | "seed" | "per_photo_seed" | "salt" | "preserve_wb"
            ) {
                return Err(tool_err(
                    "VALIDATION_ERROR",
                    format!("Unknown key '{key}' in `look`."),
                    Some(
                        "Allowed keys: `id`, `intensity` (0..=1), `seed`, `per_photo_seed`, `salt`, `preserve_wb`.",
                    ),
                ));
            }
        }
        let Some(id) = obj
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return Err(tool_err(
                "VALIDATION_ERROR",
                "`look.id` must be a non-empty Look ID string.",
                None,
            ));
        };
        let intensity =
            parse_opt_f32_range(obj.get("intensity"), "look.intensity", 0.0, 1.0)?.unwrap_or(1.0);
        let seed = parse_optional_u64(obj.get("seed"), "look.seed")?;
        let salt = parse_optional_u64(obj.get("salt"), "look.salt")?;
        let per_photo_seed =
            parse_opt_bool(obj.get("per_photo_seed"), "look.per_photo_seed")?.unwrap_or(false);
        let preserve_wb =
            parse_opt_bool(obj.get("preserve_wb"), "look.preserve_wb")?.unwrap_or(false);
        let looks_dir = self.looks_dir();
        let look = resolve_look(id, Some(&looks_dir)).map_err(|_| {
            tool_err(
                "UNKNOWN_LOOK",
                format!("Look '{id}' not found."),
                Some(
                    "Call `darkrune_looks` with `action: \"list\"` to inspect built-in and saved looks.",
                ),
            )
        })?;
        let seed_override = resolve_mcp_seed_override(&look, seed, per_photo_seed, salt)?;
        apply_look_with_seed(
            recipe,
            &look,
            intensity,
            photo_key,
            preserve_wb,
            seed_override,
        )
        .map_err(|e| tool_err("VALIDATION_ERROR", e.to_string(), None))?;
        Ok(())
    }

    pub(crate) fn tool_creative_kb(&self, args: &Value) -> Value {
        const ALLOWED: &[&str] = &[
            "action",
            "query",
            "category",
            "mood",
            "id",
            "path",
            "proxy_edge",
        ];
        if let Err(e) = check_allowed_keys(args, "darkrune_creative_kb", ALLOWED) {
            return e;
        }
        let Some(action) = args.get("action").and_then(Value::as_str) else {
            return tool_err("VALIDATION_ERROR", "Missing required `action`.", None);
        };
        let kb = creative_knowledge_base();
        let mood = args.get("mood").and_then(Value::as_str);
        let query = args.get("query").and_then(Value::as_str);

        match action {
            "search" => {
                let category = match args.get("category").and_then(Value::as_str) {
                    None => None,
                    Some(s) => match KnowledgeCategory::from_cli_str(s) {
                        Some(c) => Some(c),
                        None => {
                            return tool_err(
                                "VALIDATION_ERROR",
                                format!("Unknown KB category '{s}'."),
                                Some("Valid: film, paper, process, rule"),
                            );
                        }
                    },
                };
                let res = search_knowledge(query, category, mood);
                tool_ok(
                    json!({
                        "ok": true,
                        "action": action,
                        "total_hits": res.total_hits(),
                        "result": res,
                    }),
                    None,
                    None,
                )
            }
            "list_stocks" => {
                let res = search_knowledge(query, Some(KnowledgeCategory::FilmStock), mood);
                tool_ok(
                    json!({
                        "ok": true,
                        "action": action,
                        "count": res.film_stocks.len(),
                        "film_stocks": res.film_stocks,
                    }),
                    None,
                    None,
                )
            }
            "list_papers" => {
                let res = search_knowledge(query, Some(KnowledgeCategory::PaperSubstrate), mood);
                tool_ok(
                    json!({
                        "ok": true,
                        "action": action,
                        "count": res.paper_substrates.len(),
                        "paper_substrates": res.paper_substrates,
                    }),
                    None,
                    None,
                )
            }
            "list_processes" => {
                let res = search_knowledge(query, Some(KnowledgeCategory::AnalogProcess), mood);
                tool_ok(
                    json!({
                        "ok": true,
                        "action": action,
                        "count": res.analog_processes.len(),
                        "analog_processes": res.analog_processes,
                    }),
                    None,
                    None,
                )
            }
            "list_rules" => {
                let res = search_knowledge(query, Some(KnowledgeCategory::RecipeRule), mood);
                tool_ok(
                    json!({
                        "ok": true,
                        "action": action,
                        "count": res.recipe_rules.len(),
                        "recipe_rules": res.recipe_rules,
                    }),
                    None,
                    None,
                )
            }
            "list_textures" => {
                let cat_filter = match args.get("category").and_then(Value::as_str) {
                    None => None,
                    Some(c) => match parse_texture_category_mcp(c) {
                        Ok(cat) => Some(cat),
                        Err(e) => return e,
                    },
                };
                let dir = self.textures_dir();
                let mut textures: Vec<TextureDescriptor> = list_builtin_textures();
                if let Ok(user) = list_user_textures_in_dir(&dir) {
                    textures.extend(user);
                }
                if let Some(cat) = cat_filter {
                    textures.retain(|t| t.category == cat);
                }
                tool_ok(
                    json!({
                        "ok": true,
                        "action": action,
                        "count": textures.len(),
                        "textures": textures,
                    }),
                    None,
                    None,
                )
            }
            "get_entry" => {
                let Some(id) = args
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    return tool_err("VALIDATION_ERROR", "`get_entry` requires `id`.", None);
                };
                if let Some(stock) = kb
                    .film_stocks
                    .iter()
                    .find(|x| x.id.eq_ignore_ascii_case(id))
                {
                    return tool_ok(
                        json!({ "ok": true, "category": "film_stock", "entry": stock }),
                        None,
                        None,
                    );
                }
                if let Some(paper) = kb
                    .paper_substrates
                    .iter()
                    .find(|x| x.id.eq_ignore_ascii_case(id))
                {
                    return tool_ok(
                        json!({ "ok": true, "category": "paper_substrate", "entry": paper }),
                        None,
                        None,
                    );
                }
                if let Some(proc_e) = kb
                    .analog_processes
                    .iter()
                    .find(|x| x.id.eq_ignore_ascii_case(id))
                {
                    return tool_ok(
                        json!({ "ok": true, "category": "analog_process", "entry": proc_e }),
                        None,
                        None,
                    );
                }
                if let Some(rule) = kb
                    .recipe_rules
                    .iter()
                    .find(|x| x.id.eq_ignore_ascii_case(id))
                {
                    return tool_ok(
                        json!({ "ok": true, "category": "recipe_rule", "entry": rule }),
                        None,
                        None,
                    );
                }
                if let Some(spec) = find_builtin_texture_spec(id)
                    && let Some(desc) = list_builtin_textures()
                        .into_iter()
                        .find(|d| d.id == spec.id)
                {
                    return tool_ok(
                        json!({ "ok": true, "category": "texture", "entry": desc }),
                        None,
                        None,
                    );
                }
                let user_dir = self.textures_dir();
                if let Ok(users) = list_user_textures_in_dir(&user_dir)
                    && let Some(desc) = users.into_iter().find(|d| d.id == id)
                {
                    return tool_ok(
                        json!({ "ok": true, "category": "texture", "entry": desc }),
                        None,
                        None,
                    );
                }
                tool_err(
                    "NOT_FOUND",
                    format!("Creative Knowledge Base entry '{id}' not found."),
                    None,
                )
            }
            "suggest_for_photo" => {
                let proxy_edge = args
                    .get("proxy_edge")
                    .and_then(Value::as_u64)
                    .unwrap_or(320)
                    .clamp(64, 1600) as u32;
                let (path_opt, img, meta, is_active) = match self.resolve_target(args, proxy_edge) {
                    Ok(v) => v,
                    Err(e) => return e,
                };
                let analysis = analyze_linear_proxy(&img.histogram_proxy, &meta.recipe, None);
                let suggestions = suggest_looks_for_analysis(&analysis);
                tool_ok(
                    json!({
                        "ok": true,
                        "action": action,
                        "path": path_opt,
                        "active_gui_canvas": is_active,
                        "dimensions": [img.width, img.height],
                        "analysis_summary": {
                            "tone_key": analysis.tone.key,
                            "dynamic_range_stops": analysis.tone.dynamic_range_stops_p01_p99,
                            "highlight_clip_pct": analysis.tone.clip_pct.highlight_any,
                            "shadow_clip_pct": analysis.tone.clip_pct.shadow_all,
                            "skin_coverage_pct": analysis.color.skin_tones.coverage_pct,
                            "saturation_mean_pct": analysis.color.saturation_mean_pct,
                        },
                        "suggestions": suggestions,
                    }),
                    None,
                    None,
                )
            }
            other => tool_err(
                "VALIDATION_ERROR",
                format!("Unknown `darkrune_creative_kb` action '{other}'."),
                None,
            ),
        }
    }

    pub(crate) fn tool_creative_stack(&self, args: &Value) -> Value {
        const ALLOWED: &[&str] = &[
            "action",
            "path",
            "index",
            "id",
            "layer",
            "name",
            "enabled",
            "opacity",
            "fill_opacity",
            "blend_mode",
            "blend_if_underlying",
            "seed",
            "kind",
            "new_index",
            "from",
            "to",
            "masks",
            "mask_inverted",
            "mask_kind",
            "mask_op",
            "dry_run",
            "agent",
        ];
        if let Err(e) = check_allowed_keys(args, "darkrune_creative_stack", ALLOWED) {
            return e;
        }
        let Some(action) = args.get("action").and_then(Value::as_str) else {
            return tool_err("VALIDATION_ERROR", "Missing required `action`.", None);
        };
        let dry_run = match parse_opt_bool(args.get("dry_run"), "dry_run") {
            Ok(v) => v.unwrap_or(false),
            Err(e) => return e,
        };
        let agent_name = args
            .get("agent")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("mcp");

        let (path_opt, _img, mut meta, is_active) = match self.resolve_target(args, 320) {
            Ok(v) => v,
            Err(e) => return e,
        };

        if action == "list" {
            let eff = meta.recipe.look_seed;
            return tool_ok(
                json!({
                    "ok": true,
                    "action": action,
                    "path": path_opt,
                    "active_gui_canvas": is_active,
                    "look_seed": eff,
                    "look_seed_str": eff.to_string(),
                    "seed": eff,
                    "seed_str": eff.to_string(),
                    "active_look": meta.recipe.active_look,
                    "layer_count": meta.recipe.creative_layers.len(),
                    "creative_layers": meta.recipe.creative_layers,
                }),
                None,
                None,
            );
        }

        let before = meta.recipe.clone();
        let mut extra = serde_json::Map::new();

        let commit = |meta: &mut PhotoMeta,
                      before: DevelopRecipe,
                      summary: String,
                      extra: serde_json::Map<String, Value>|
         -> Value {
            meta.recipe = std::mem::take(&mut meta.recipe).sanitized();
            let diffs = recipe_field_diffs(&before, &meta.recipe);
            let mut live_updated = false;
            if !dry_run && !diffs.is_empty() {
                if is_active && !self.host.allows_live_edits() {
                    return tool_err(
                        "LIVE_CANVAS_DISABLED",
                        "Live canvas edits are disabled in Darkrune Settings → Agent & MCP.",
                        None,
                    );
                }
                if let Some(p) = &path_opt {
                    meta.push_history(
                        EditActor::Agent {
                            name: agent_name.to_owned(),
                            job_id: None,
                        },
                        summary.clone(),
                        diffs.clone(),
                        Some(before),
                    );
                    if let Err(e) = meta.save_sidecar_in_place(p) {
                        return tool_err("IO_ERROR", e.to_string(), None);
                    }
                }
                if is_active {
                    match self.host.apply_live_recipe(
                        path_opt.as_deref(),
                        meta.recipe.clone(),
                        summary,
                    ) {
                        Ok(applied) => live_updated = applied,
                        Err(e) => return tool_err("LIVE_CANVAS_DISABLED", e, None),
                    }
                }
            }
            let eff = meta.recipe.look_seed;
            let mut payload = json!({
                "ok": true,
                "action": action,
                "dry_run": dry_run,
                "path": path_opt,
                "live_gui_updated": live_updated,
                "look_seed": eff,
                "look_seed_str": eff.to_string(),
                "seed": eff,
                "seed_str": eff.to_string(),
                "layer_count": meta.recipe.creative_layers.len(),
                "creative_layers": meta.recipe.creative_layers,
                "changed_count": diffs.len(),
                "revision": meta.revision,
            });
            if let Some(obj) = payload.as_object_mut() {
                for (k, v) in extra {
                    obj.insert(k, v);
                }
            }
            tool_ok(payload, None, None)
        };

        match action {
            "add" => {
                if meta.recipe.creative_layers.len() >= MAX_CREATIVE_LAYERS {
                    return tool_err(
                        "VALIDATION_ERROR",
                        format!("Maximum of {MAX_CREATIVE_LAYERS} creative layers reached."),
                        None,
                    );
                }
                let mut layer = if let Some(layer_val) = args.get("layer") {
                    if let Some(obj) = layer_val.as_object()
                        && let Err(e) = validate_raw_creative_layer_obj(obj)
                    {
                        return e;
                    }
                    let mut normalized_layer = layer_val.clone();
                    if let Err(e) = normalize_u64_seed_fields_mcp(&mut normalized_layer) {
                        return e;
                    }
                    match serde_json::from_value::<CreativeLayer>(normalized_layer) {
                        Ok(l) => l,
                        Err(e) => {
                            return tool_err(
                                "VALIDATION_ERROR",
                                format!("Invalid `layer` object: {e}"),
                                None,
                            );
                        }
                    }
                } else if let Some(kind_val) = args.get("kind") {
                    let kind = match parse_kind_value(kind_val) {
                        Ok(k) => k,
                        Err(e) => return e,
                    };
                    let id = args
                        .get("id")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .unwrap_or_else(|| {
                            format!(
                                "{}_{}",
                                kind.type_slug(),
                                meta.recipe.creative_layers.len() + 1
                            )
                        });
                    let name = args
                        .get("name")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .unwrap_or_else(|| kind.type_slug().replace('_', " "));
                    CreativeLayer::new(id, name, kind)
                } else {
                    return tool_err(
                        "VALIDATION_ERROR",
                        "`add` requires either `layer` or `kind`.",
                        None,
                    );
                };

                if let Some(en) = match parse_opt_bool(args.get("enabled"), "enabled") {
                    Ok(v) => v,
                    Err(e) => return e,
                } {
                    layer.enabled = en;
                }
                if let Some(op) =
                    match parse_opt_f32_range(args.get("opacity"), "opacity", 0.0, 1.0) {
                        Ok(v) => v,
                        Err(e) => return e,
                    }
                {
                    layer.opacity = op;
                }
                if let Some(fl) =
                    match parse_opt_f32_range(args.get("fill_opacity"), "fill_opacity", 0.0, 1.0) {
                        Ok(v) => v,
                        Err(e) => return e,
                    }
                {
                    layer.fill_opacity = fl;
                }
                if let Some(bm) = match parse_blend_mode_arg(args.get("blend_mode")) {
                    Ok(v) => v,
                    Err(e) => return e,
                } {
                    layer.blend_mode = bm;
                }
                if let Some(bi_val) = args.get("blend_if_underlying") {
                    layer.blend_if_underlying = match parse_blend_if_value(bi_val) {
                        Ok(v) => v,
                        Err(e) => return e,
                    };
                }
                if let Some(s) = match parse_optional_u64(args.get("seed"), "seed") {
                    Ok(v) => v,
                    Err(e) => return e,
                } {
                    layer.seed = s;
                }
                if let Some(inv) = match parse_opt_bool(args.get("mask_inverted"), "mask_inverted")
                {
                    Ok(v) => v,
                    Err(e) => return e,
                } {
                    layer.mask_inverted = inv;
                }
                if let Err(e) = validate_creative_layer_strict(&layer) {
                    return e;
                }
                let insert_idx = args
                    .get("index")
                    .and_then(Value::as_u64)
                    .map(|n| (n as usize).min(meta.recipe.creative_layers.len()))
                    .unwrap_or(meta.recipe.creative_layers.len());
                if let Err(e) = apply_creative_ops(
                    &mut meta.recipe.creative_layers,
                    &mut meta.recipe.look_seed,
                    &[CreativeLayerOp::Add {
                        layer,
                        index: Some(insert_idx),
                    }],
                ) {
                    return tool_err("VALIDATION_ERROR", e.to_string(), None);
                }
                meta.recipe.preset_name = None;
                let added = meta.recipe.creative_layers[insert_idx].clone();
                extra.insert("index".to_owned(), json!(insert_idx));
                extra.insert("added_id".to_owned(), json!(added.id));
                commit(
                    &mut meta,
                    before,
                    format!(
                        "MCP creative_stack add '{}' ({})",
                        added.name,
                        added.kind.type_slug()
                    ),
                    extra,
                )
            }
            "update" => {
                let idx = match resolve_creative_layer_index(&meta.recipe.creative_layers, args) {
                    Ok(i) => i,
                    Err(e) => return e,
                };
                if let Some(name) = args
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    meta.recipe.creative_layers[idx].name = name.to_owned();
                }
                if let Some(en) = match parse_opt_bool(args.get("enabled"), "enabled") {
                    Ok(v) => v,
                    Err(e) => return e,
                } {
                    meta.recipe.creative_layers[idx].enabled = en;
                }
                if let Some(op) =
                    match parse_opt_f32_range(args.get("opacity"), "opacity", 0.0, 1.0) {
                        Ok(v) => v,
                        Err(e) => return e,
                    }
                {
                    meta.recipe.creative_layers[idx].opacity = op;
                }
                if let Some(fl) =
                    match parse_opt_f32_range(args.get("fill_opacity"), "fill_opacity", 0.0, 1.0) {
                        Ok(v) => v,
                        Err(e) => return e,
                    }
                {
                    meta.recipe.creative_layers[idx].fill_opacity = fl;
                }
                if let Some(bm) = match parse_blend_mode_arg(args.get("blend_mode")) {
                    Ok(v) => v,
                    Err(e) => return e,
                } {
                    meta.recipe.creative_layers[idx].blend_mode = bm;
                }
                if let Some(bi_val) = args.get("blend_if_underlying") {
                    meta.recipe.creative_layers[idx].blend_if_underlying =
                        match parse_blend_if_value(bi_val) {
                            Ok(v) => v,
                            Err(e) => return e,
                        };
                }
                if let Some(s) = match parse_optional_u64(args.get("seed"), "seed") {
                    Ok(v) => v,
                    Err(e) => return e,
                } {
                    meta.recipe.creative_layers[idx].seed = s;
                }
                if let Some(kind_val) = args.get("kind") {
                    match parse_kind_value(kind_val) {
                        Ok(k) => meta.recipe.creative_layers[idx].kind = k,
                        Err(e) => return e,
                    }
                }
                if let Some(inv) = match parse_opt_bool(args.get("mask_inverted"), "mask_inverted")
                {
                    Ok(v) => v,
                    Err(e) => return e,
                } {
                    meta.recipe.creative_layers[idx].mask_inverted = inv;
                }
                if let Err(e) = validate_creative_layer_strict(&meta.recipe.creative_layers[idx]) {
                    return e;
                }
                meta.recipe.creative_layers[idx] = meta.recipe.creative_layers[idx].sanitized();
                meta.recipe.preset_name = None;
                extra.insert("index".to_owned(), json!(idx));
                commit(
                    &mut meta,
                    before,
                    format!("MCP creative_stack update #{idx}"),
                    extra,
                )
            }
            "remove" => {
                let idx = match resolve_creative_layer_index(&meta.recipe.creative_layers, args) {
                    Ok(i) => i,
                    Err(e) => return e,
                };
                let removed = meta.recipe.creative_layers.remove(idx);
                meta.recipe.preset_name = None;
                extra.insert("removed_id".to_owned(), json!(removed.id));
                commit(
                    &mut meta,
                    before,
                    format!("MCP creative_stack remove '{}'", removed.name),
                    extra,
                )
            }
            "reorder" => {
                let len = meta.recipe.creative_layers.len();
                let from_idx = if let Some(f) = args.get("from").and_then(Value::as_u64) {
                    let i = f as usize;
                    if i >= len {
                        return tool_err(
                            "VALIDATION_ERROR",
                            format!("`from` index {i} out of range (stack has {len} layer(s))."),
                            None,
                        );
                    }
                    i
                } else {
                    match resolve_creative_layer_index(&meta.recipe.creative_layers, args) {
                        Ok(i) => i,
                        Err(e) => return e,
                    }
                };
                let to_u64 = args
                    .get("new_index")
                    .or_else(|| args.get("to"))
                    .and_then(Value::as_u64);
                let Some(to_u64) = to_u64 else {
                    return tool_err(
                        "VALIDATION_ERROR",
                        "`reorder` requires `new_index` (or `to`).",
                        None,
                    );
                };
                let to_idx = to_u64 as usize;
                if to_idx >= len {
                    return tool_err(
                        "VALIDATION_ERROR",
                        format!(
                            "Destination index {to_idx} out of range (stack has {len} layer(s))."
                        ),
                        None,
                    );
                }
                let id = meta.recipe.creative_layers[from_idx].id.clone();
                if let Err(e) = apply_creative_ops(
                    &mut meta.recipe.creative_layers,
                    &mut meta.recipe.look_seed,
                    &[CreativeLayerOp::Reorder {
                        id,
                        new_index: to_idx,
                    }],
                ) {
                    return tool_err("VALIDATION_ERROR", e.to_string(), None);
                }
                meta.recipe.preset_name = None;
                extra.insert("from".to_owned(), json!(from_idx));
                extra.insert("to".to_owned(), json!(to_idx));
                commit(
                    &mut meta,
                    before,
                    format!("MCP creative_stack reorder {from_idx} -> {to_idx}"),
                    extra,
                )
            }
            "toggle" => {
                let idx = match resolve_creative_layer_index(&meta.recipe.creative_layers, args) {
                    Ok(i) => i,
                    Err(e) => return e,
                };
                let explicit = match parse_opt_bool(args.get("enabled"), "enabled") {
                    Ok(v) => v,
                    Err(e) => return e,
                };
                let id = meta.recipe.creative_layers[idx].id.clone();
                if let Err(e) = apply_creative_ops(
                    &mut meta.recipe.creative_layers,
                    &mut meta.recipe.look_seed,
                    &[CreativeLayerOp::Toggle {
                        id,
                        enabled: explicit,
                    }],
                ) {
                    return tool_err("VALIDATION_ERROR", e.to_string(), None);
                }
                let now = meta.recipe.creative_layers[idx].enabled;
                meta.recipe.preset_name = None;
                extra.insert("index".to_owned(), json!(idx));
                extra.insert("enabled".to_owned(), json!(now));
                commit(
                    &mut meta,
                    before,
                    format!("MCP creative_stack toggle #{idx} -> {now}"),
                    extra,
                )
            }
            "set_mask" => {
                let idx = match resolve_creative_layer_index(&meta.recipe.creative_layers, args) {
                    Ok(i) => i,
                    Err(e) => return e,
                };
                if let Some(masks_val) = args.get("masks") {
                    let Some(arr) = masks_val.as_array() else {
                        return tool_err(
                            "VALIDATION_ERROR",
                            "`masks` must be an array of LayerMaskItem objects.",
                            None,
                        );
                    };
                    if arr.len() > MAX_MASKS_PER_LAYER {
                        return tool_err(
                            "VALIDATION_ERROR",
                            format!("`masks` exceeds maximum {MAX_MASKS_PER_LAYER} masks."),
                            None,
                        );
                    }
                    let parsed: Vec<LayerMaskItem> = match serde_json::from_value(masks_val.clone())
                    {
                        Ok(v) => v,
                        Err(e) => {
                            return tool_err(
                                "VALIDATION_ERROR",
                                format!("Invalid `masks`: {e}"),
                                None,
                            );
                        }
                    };
                    meta.recipe.creative_layers[idx].masks =
                        parsed.iter().map(LayerMaskItem::sanitized).collect();
                } else if let Some(kind_str) = args.get("mask_kind").and_then(Value::as_str) {
                    if meta.recipe.creative_layers[idx].masks.len() >= MAX_MASKS_PER_LAYER {
                        return tool_err(
                            "VALIDATION_ERROR",
                            format!(
                                "Creative layer #{idx} already has maximum {MAX_MASKS_PER_LAYER} masks."
                            ),
                            None,
                        );
                    }
                    let op_str = args.get("mask_op").and_then(Value::as_str).unwrap_or("add");
                    let Some(combine_op) = MaskCombineOp::from_cli_str(op_str) else {
                        return tool_err(
                            "VALIDATION_ERROR",
                            format!(
                                "Invalid `mask_op` '{op_str}' (expected add, subtract, intersect)."
                            ),
                            None,
                        );
                    };
                    let shape = match kind_str.trim().to_ascii_lowercase().as_str() {
                        "filled" | "full" => MaskShape::Filled,
                        "linear" => MaskShape::LinearGradient {
                            start: [0.5, 0.0],
                            end: [0.5, 0.55],
                            feather: 1.0,
                        },
                        "radial" => MaskShape::RadialGradient {
                            center: [0.5, 0.5],
                            radius: [0.35, 0.35],
                            angle_deg: 0.0,
                            feather: 0.4,
                        },
                        "luma" => MaskShape::LumaRange {
                            low: 0.5,
                            high: 1.0,
                            low_falloff: 0.15,
                            high_falloff: 0.1,
                        },
                        other => {
                            return tool_err(
                                "VALIDATION_ERROR",
                                format!(
                                    "Unknown `mask_kind` '{other}' (valid: filled, linear, radial, luma)."
                                ),
                                None,
                            );
                        }
                    };
                    let mut item = LayerMaskItem::new(shape);
                    item.op = combine_op;
                    meta.recipe.creative_layers[idx]
                        .masks
                        .push(item.sanitized());
                } else if args.get("mask_inverted").is_none() {
                    return tool_err(
                        "VALIDATION_ERROR",
                        "`set_mask` requires `masks`, `mask_kind`, or `mask_inverted`.",
                        None,
                    );
                }
                if let Some(inv) = match parse_opt_bool(args.get("mask_inverted"), "mask_inverted")
                {
                    Ok(v) => v,
                    Err(e) => return e,
                } {
                    meta.recipe.creative_layers[idx].mask_inverted = inv;
                }
                meta.recipe.preset_name = None;
                extra.insert("index".to_owned(), json!(idx));
                extra.insert(
                    "mask_count".to_owned(),
                    json!(meta.recipe.creative_layers[idx].masks.len()),
                );
                commit(
                    &mut meta,
                    before,
                    format!("MCP creative_stack set_mask #{idx}"),
                    extra,
                )
            }
            "reroll_seed" => {
                let seed = match parse_optional_u64(args.get("seed"), "seed") {
                    Ok(v) => v,
                    Err(e) => return e,
                };
                let target_id = if args.get("index").is_some() || args.get("id").is_some() {
                    match resolve_creative_layer_index(&meta.recipe.creative_layers, args) {
                        Ok(i) => Some(meta.recipe.creative_layers[i].id.clone()),
                        Err(e) => return e,
                    }
                } else {
                    None
                };
                if let Err(e) = apply_creative_ops(
                    &mut meta.recipe.creative_layers,
                    &mut meta.recipe.look_seed,
                    &[CreativeLayerOp::RerollSeed {
                        id: target_id.clone(),
                        seed,
                    }],
                ) {
                    return tool_err("VALIDATION_ERROR", e.to_string(), None);
                }
                meta.recipe.preset_name = None;
                let new_seed = match target_id.as_deref() {
                    Some(tid) => meta
                        .recipe
                        .creative_layers
                        .iter()
                        .find(|l| l.id == tid)
                        .map_or(meta.recipe.look_seed, |l| l.seed),
                    None => meta.recipe.look_seed,
                };
                extra.insert("layer_id".to_owned(), json!(target_id));
                extra.insert("seed".to_owned(), json!(new_seed));
                extra.insert("seed_str".to_owned(), json!(new_seed.to_string()));
                commit(
                    &mut meta,
                    before,
                    format!("MCP creative_stack reroll_seed -> {new_seed}"),
                    extra,
                )
            }
            "clear" => {
                let cleared = meta.recipe.creative_layers.len();
                meta.recipe.creative_layers.clear();
                meta.recipe.active_look = None;
                meta.recipe.preset_name = None;
                extra.insert("cleared_count".to_owned(), json!(cleared));
                commit(
                    &mut meta,
                    before,
                    format!("MCP creative_stack clear ({cleared} layer(s))"),
                    extra,
                )
            }
            other => tool_err(
                "VALIDATION_ERROR",
                format!("Unknown `darkrune_creative_stack` action '{other}'."),
                None,
            ),
        }
    }

    pub(crate) fn tool_looks(&self, args: &Value) -> Value {
        const ALLOWED: &[&str] = &[
            "action",
            "id",
            "name",
            "description",
            "tags",
            "mood",
            "family",
            "builtin_only",
            "user_only",
            "path",
            "intensity",
            "target",
            "value",
            "seed",
            "salt",
            "per_photo_seed",
            "preserve_wb",
            "seed_policy",
            "look_a",
            "look_b",
            "weight",
            "mix",
            "save_as",
            "auto_suffix",
            "scope",
            "out",
            "file",
            "overwrite",
            "dry_run",
            "agent",
        ];
        if let Err(e) = check_allowed_keys(args, "darkrune_looks", ALLOWED) {
            return e;
        }
        let Some(action) = args.get("action").and_then(Value::as_str) else {
            return tool_err("VALIDATION_ERROR", "Missing required `action`.", None);
        };
        let dry_run = match parse_opt_bool(args.get("dry_run"), "dry_run") {
            Ok(v) => v.unwrap_or(false),
            Err(e) => return e,
        };
        let overwrite = match parse_opt_bool(args.get("overwrite"), "overwrite") {
            Ok(v) => v.unwrap_or(false),
            Err(e) => return e,
        };
        let auto_suffix = match parse_opt_bool(args.get("auto_suffix"), "auto_suffix") {
            Ok(v) => v.unwrap_or(false),
            Err(e) => return e,
        };
        let agent_name = args
            .get("agent")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("mcp");
        let looks_dir = self.looks_dir();

        match action {
            "list" => {
                let builtin_only = match parse_opt_bool(args.get("builtin_only"), "builtin_only") {
                    Ok(v) => v.unwrap_or(false),
                    Err(e) => return e,
                };
                let user_only = match parse_opt_bool(args.get("user_only"), "user_only") {
                    Ok(v) => v.unwrap_or(false),
                    Err(e) => return e,
                };
                let mut entries: Vec<(CreativeLook, bool)> = Vec::new();
                if !user_only {
                    for l in builtin_looks() {
                        entries.push((l, true));
                    }
                }
                if !builtin_only {
                    match list_user_looks_in_dir(&looks_dir) {
                        Ok(users) => {
                            for l in users {
                                entries.push((l, false));
                            }
                        }
                        Err(e) => return tool_err("IO_ERROR", e.to_string(), None),
                    }
                }
                if let Some(fam) = args.get("family").and_then(Value::as_str) {
                    let needle = fam.trim().to_ascii_lowercase();
                    entries.retain(|(l, _)| {
                        l.dna
                            .aesthetic_family
                            .to_ascii_lowercase()
                            .contains(&needle)
                    });
                }
                if let Some(m) = args.get("mood").and_then(Value::as_str) {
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
                let looks: Vec<Value> = entries
                    .iter()
                    .map(|(l, is_b)| {
                        json!({
                            "id": l.id,
                            "name": l.name,
                            "builtin": is_b,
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
                tool_ok(
                    json!({
                        "ok": true,
                        "action": action,
                        "count": looks.len(),
                        "looks": looks,
                    }),
                    None,
                    None,
                )
            }
            "show" => {
                if let Some(id) = args
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    if let Err(e) = sanitize_look_slug(id) {
                        return tool_err("VALIDATION_ERROR", e.to_string(), None);
                    }
                    let look = match resolve_look(id, Some(&looks_dir)) {
                        Ok(l) => l,
                        Err(_) => {
                            return tool_err(
                                "UNKNOWN_LOOK",
                                format!("Look '{id}' not found."),
                                None,
                            );
                        }
                    };
                    let is_builtin = is_builtin_look_id(&look.id);
                    let user_deps = look_user_texture_dependencies(&look);
                    return tool_ok(
                        json!({
                            "ok": true,
                            "action": action,
                            "builtin": is_builtin,
                            "look": look,
                            "macros": look.macros,
                            "user_texture_dependencies": user_deps,
                        }),
                        None,
                        None,
                    );
                }
                // When `id` is omitted, inspect the target photo (or live GUI canvas) active look & live macros.
                let (path_opt, _img, meta, is_active) = match self.resolve_target(args, 320) {
                    Ok(v) => v,
                    Err(_) => {
                        return tool_err(
                            "VALIDATION_ERROR",
                            "`show` requires `id` (or an active photo / `path`).",
                            None,
                        );
                    }
                };
                let baseline = self.active_baseline_layers(&meta.recipe);
                let resolved_look = meta
                    .recipe
                    .active_look
                    .as_ref()
                    .and_then(|a| resolve_look(&a.id, Some(&looks_dir)).ok());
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
                let eff = meta.recipe.look_seed;
                tool_ok(
                    json!({
                        "ok": true,
                        "action": action,
                        "path": path_opt,
                        "active_gui_canvas": is_active,
                        "active_look": meta.recipe.active_look,
                        "look_seed": eff,
                        "look_seed_str": eff.to_string(),
                        "seed": eff,
                        "seed_str": eff.to_string(),
                        "macros": live_macros,
                        "layer_count": meta.recipe.creative_layers.len(),
                    }),
                    None,
                    None,
                )
            }
            "save" => {
                let Some(name) = args
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    return tool_err("VALIDATION_ERROR", "`save` requires `name`.", None);
                };
                let raw_id = args
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(name);
                let slug = match resolve_save_slug_mcp(&looks_dir, raw_id, auto_suffix, overwrite) {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                let (_path_opt, _img, meta, _is_active) = match self.resolve_target(args, 320) {
                    Ok(v) => v,
                    Err(e) => return e,
                };
                let desc = args
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let mut look = match extract_look_from_recipe(&slug, name, desc, &meta.recipe) {
                    Ok(l) => l,
                    Err(e) => return tool_err("VALIDATION_ERROR", e.to_string(), None),
                };
                if let Some(tags) = args.get("tags").and_then(Value::as_array) {
                    look.tags = tags
                        .iter()
                        .filter_map(Value::as_str)
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty())
                        .take(32)
                        .collect();
                }
                if let Some(moods) = args.get("mood").and_then(Value::as_array) {
                    look.mood = moods
                        .iter()
                        .filter_map(Value::as_str)
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty())
                        .take(32)
                        .collect();
                }
                let explicit_seed = match parse_optional_u64(args.get("seed"), "seed") {
                    Ok(v) => v,
                    Err(e) => return e,
                };
                let policy_str = args
                    .get("seed_policy")
                    .and_then(Value::as_str)
                    .unwrap_or("per_photo");
                look.seed_policy = match policy_str
                    .trim()
                    .to_ascii_lowercase()
                    .replace('-', "_")
                    .as_str()
                {
                    "locked" => SeedPolicy::Locked {
                        seed: explicit_seed.unwrap_or_else(|| {
                            if meta.recipe.look_seed != 0 {
                                meta.recipe.look_seed
                            } else {
                                compute_photo_seed(Some(&slug), 0x4C4F_434B_4544_0001)
                            }
                        }),
                    },
                    "per_photo" | "per_photo_deterministic" => SeedPolicy::PerPhotoDeterministic {
                        salt: explicit_seed.unwrap_or_else(|| {
                            if meta.recipe.look_seed != 0 {
                                meta.recipe.look_seed
                            } else {
                                compute_photo_seed(Some(&slug), 0x5255_4E45_4C4F_4F4B)
                            }
                        }),
                    },
                    other => {
                        return tool_err(
                            "VALIDATION_ERROR",
                            format!(
                                "Unknown `seed_policy` '{other}' (expected per_photo or locked)."
                            ),
                            None,
                        );
                    }
                };
                let dest = looks_dir.join(format!("{slug}{LOOK_FILE_EXTENSION}"));
                let saved_path = if dry_run {
                    dest
                } else {
                    match save_user_look_in_dir(&looks_dir, &look) {
                        Ok(p) => p,
                        Err(e) => return tool_err("IO_ERROR", e.to_string(), None),
                    }
                };
                let user_deps = look_user_texture_dependencies(&look);
                let policy_seed = match look.seed_policy {
                    SeedPolicy::Locked { seed: s } => s,
                    SeedPolicy::PerPhotoDeterministic { salt: s } => s,
                };
                tool_ok(
                    json!({
                        "ok": true,
                        "action": action,
                        "dry_run": dry_run,
                        "id": look.id,
                        "name": look.name,
                        "path": saved_path,
                        "layer_count": look.creative_layers.len(),
                        "seed_policy": look.seed_policy,
                        "seed": policy_seed,
                        "seed_str": policy_seed.to_string(),
                        "user_texture_dependencies": user_deps,
                    }),
                    None,
                    None,
                )
            }
            "apply" => {
                let Some(id) = args
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    return tool_err("VALIDATION_ERROR", "`apply` requires `id`.", None);
                };
                if let Err(e) = sanitize_look_slug(id) {
                    return tool_err("VALIDATION_ERROR", e.to_string(), None);
                }
                let intensity =
                    match parse_opt_f32_range(args.get("intensity"), "intensity", 0.0, 1.0) {
                        Ok(v) => v.unwrap_or(1.0),
                        Err(e) => return e,
                    };
                let seed = match parse_optional_u64(args.get("seed"), "seed") {
                    Ok(v) => v,
                    Err(e) => return e,
                };
                let salt = match parse_optional_u64(args.get("salt"), "salt") {
                    Ok(v) => v,
                    Err(e) => return e,
                };
                let per_photo_seed =
                    match parse_opt_bool(args.get("per_photo_seed"), "per_photo_seed") {
                        Ok(v) => v.unwrap_or(false),
                        Err(e) => return e,
                    };
                let preserve_wb = match parse_opt_bool(args.get("preserve_wb"), "preserve_wb") {
                    Ok(v) => v.unwrap_or(false),
                    Err(e) => return e,
                };
                let look = match resolve_look(id, Some(&looks_dir)) {
                    Ok(l) => l,
                    Err(_) => {
                        return tool_err("UNKNOWN_LOOK", format!("Look '{id}' not found."), None);
                    }
                };
                let seed_override =
                    match resolve_mcp_seed_override(&look, seed, per_photo_seed, salt) {
                        Ok(o) => o,
                        Err(e) => return e,
                    };
                self.apply_look_and_commit(
                    args,
                    &look,
                    intensity,
                    seed_override,
                    preserve_wb,
                    dry_run,
                    agent_name,
                    action,
                    None,
                )
            }
            "macro" => {
                let Some(raw_target) = args
                    .get("target")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    return tool_err(
                        "VALIDATION_ERROR",
                        "`macro` requires `target` (`look-intensity`, `texture`, `grain`, `matte`, `halation`, `border`, or `color`).",
                        None,
                    );
                };
                let Some(raw_value) = args.get("value") else {
                    return tool_err("VALIDATION_ERROR", "`macro` requires `value`.", None);
                };
                let norm_target = raw_target.to_ascii_lowercase().replace('-', "_");
                let (path_opt, _img, mut meta, is_active) = match self.resolve_target(args, 320) {
                    Ok(v) => v,
                    Err(e) => return e,
                };
                let before = meta.recipe.clone();
                let canonical_target: String;
                let applied_value: f32;

                if matches!(norm_target.as_str(), "look_intensity" | "intensity") {
                    applied_value = match parse_opt_f32_range(Some(raw_value), "value", 0.0, 1.0) {
                        Ok(Some(v)) => v,
                        Ok(None) => {
                            return tool_err(
                                "VALIDATION_ERROR",
                                "`value` must be within 0.0..=1.0 for `look-intensity`.",
                                None,
                            );
                        }
                        Err(e) => return e,
                    };
                    canonical_target = "look_intensity".to_owned();
                    if let Some(active) = meta.recipe.active_look.clone() {
                        if let Ok(look_def) = resolve_look(&active.id, Some(&looks_dir)) {
                            let scaled_base = scaled_baseline_layers(&look_def, applied_value);
                            if meta.recipe.creative_layers.is_empty() {
                                meta.recipe.creative_layers = scaled_base.clone();
                            } else {
                                for (idx, layer) in
                                    meta.recipe.creative_layers.iter_mut().enumerate()
                                {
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
                    let Some(macro_target) = LookMacroTarget::from_cli_str(raw_target) else {
                        return tool_err(
                            "VALIDATION_ERROR",
                            format!(
                                "Unknown macro `target` '{raw_target}'. Valid: look-intensity, texture, grain, matte, halation, border, color."
                            ),
                            None,
                        );
                    };
                    applied_value = match parse_opt_f32_range(Some(raw_value), "value", 0.0, 2.0) {
                        Ok(Some(v)) => v,
                        Ok(None) => {
                            return tool_err(
                                "VALIDATION_ERROR",
                                "`value` must be finite within 0.0..=2.0.",
                                None,
                            );
                        }
                        Err(e) => return e,
                    };
                    canonical_target = macro_target.cli_slug().to_owned();
                    let baseline = self.active_baseline_layers(&meta.recipe);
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
                let mut live_updated = false;
                if !dry_run && !diffs.is_empty() {
                    if is_active && !self.host.allows_live_edits() {
                        return tool_err(
                            "LIVE_CANVAS_DISABLED",
                            "Live canvas edits are disabled in Darkrune Settings → Agent & MCP.",
                            None,
                        );
                    }
                    let summary = format!("MCP looks macro {canonical_target}={applied_value:.2}");
                    if let Some(p) = &path_opt {
                        meta.push_history(
                            EditActor::Agent {
                                name: agent_name.to_owned(),
                                job_id: None,
                            },
                            summary.clone(),
                            diffs.clone(),
                            Some(before),
                        );
                        if let Err(e) = meta.save_sidecar_in_place(p) {
                            return tool_err("IO_ERROR", e.to_string(), None);
                        }
                    }
                    if is_active {
                        match self.host.apply_live_recipe(
                            path_opt.as_deref(),
                            meta.recipe.clone(),
                            summary,
                        ) {
                            Ok(applied) => live_updated = applied,
                            Err(e) => return tool_err("LIVE_CANVAS_DISABLED", e, None),
                        }
                    }
                }
                let eff = meta.recipe.look_seed;
                tool_ok(
                    json!({
                        "ok": true,
                        "action": action,
                        "dry_run": dry_run,
                        "path": path_opt,
                        "live_gui_updated": live_updated,
                        "target": canonical_target,
                        "value": applied_value,
                        "active_look": meta.recipe.active_look,
                        "look_seed": eff,
                        "look_seed_str": eff.to_string(),
                        "seed": eff,
                        "seed_str": eff.to_string(),
                        "layer_count": meta.recipe.creative_layers.len(),
                        "creative_layers": meta.recipe.creative_layers,
                        "changed_count": diffs.len(),
                        "revision": meta.revision,
                    }),
                    None,
                    None,
                )
            }
            "remix" => {
                let Some(id_a) = args
                    .get("look_a")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    return tool_err("VALIDATION_ERROR", "`remix` requires `look_a`.", None);
                };
                let Some(id_b) = args
                    .get("look_b")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    return tool_err("VALIDATION_ERROR", "`remix` requires `look_b`.", None);
                };
                if let Err(e) = sanitize_look_slug(id_a) {
                    return tool_err("VALIDATION_ERROR", e.to_string(), None);
                }
                if let Err(e) = sanitize_look_slug(id_b) {
                    return tool_err("VALIDATION_ERROR", e.to_string(), None);
                }
                let weight = match parse_opt_f32_range(
                    args.get("weight").or_else(|| args.get("mix")),
                    "weight",
                    0.0,
                    1.0,
                ) {
                    Ok(v) => v.unwrap_or(0.5),
                    Err(e) => return e,
                };
                let intensity =
                    match parse_opt_f32_range(args.get("intensity"), "intensity", 0.0, 1.0) {
                        Ok(v) => v.unwrap_or(1.0),
                        Err(e) => return e,
                    };
                let seed = match parse_optional_u64(args.get("seed"), "seed") {
                    Ok(v) => v,
                    Err(e) => return e,
                };
                let salt = match parse_optional_u64(args.get("salt"), "salt") {
                    Ok(v) => v,
                    Err(e) => return e,
                };
                let per_photo_seed =
                    match parse_opt_bool(args.get("per_photo_seed"), "per_photo_seed") {
                        Ok(v) => v.unwrap_or(false),
                        Err(e) => return e,
                    };
                let preserve_wb = match parse_opt_bool(args.get("preserve_wb"), "preserve_wb") {
                    Ok(v) => v.unwrap_or(false),
                    Err(e) => return e,
                };
                let look_a = match resolve_look(id_a, Some(&looks_dir)) {
                    Ok(l) => l,
                    Err(_) => {
                        return tool_err("UNKNOWN_LOOK", format!("Look '{id_a}' not found."), None);
                    }
                };
                let look_b = match resolve_look(id_b, Some(&looks_dir)) {
                    Ok(l) => l,
                    Err(_) => {
                        return tool_err("UNKNOWN_LOOK", format!("Look '{id_b}' not found."), None);
                    }
                };
                let save_as = args
                    .get("save_as")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let new_slug = match save_as {
                    Some(n) => match resolve_save_slug_mcp(&looks_dir, n, auto_suffix, overwrite) {
                        Ok(s) => Some(s),
                        Err(e) => return e,
                    },
                    None => None,
                };
                let mixed = remix_looks(&look_a, &look_b, weight, new_slug.as_deref(), save_as);
                let seed_override =
                    match resolve_mcp_seed_override(&mixed, seed, per_photo_seed, salt) {
                        Ok(o) => o,
                        Err(e) => return e,
                    };
                let mut saved_path: Option<PathBuf> = None;
                if let Some(ref slug) = new_slug {
                    let dest = looks_dir.join(format!("{slug}{LOOK_FILE_EXTENSION}"));
                    saved_path = Some(if dry_run {
                        dest
                    } else {
                        match save_user_look_in_dir(&looks_dir, &mixed) {
                            Ok(p) => p,
                            Err(e) => return tool_err("IO_ERROR", e.to_string(), None),
                        }
                    });
                }
                let has_target = args
                    .get("path")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty())
                    || self.host.active_canvas().is_some();
                if has_target {
                    self.apply_look_and_commit(
                        args,
                        &mixed,
                        intensity,
                        seed_override,
                        preserve_wb,
                        dry_run,
                        agent_name,
                        action,
                        saved_path,
                    )
                } else {
                    let user_deps = look_user_texture_dependencies(&mixed);
                    tool_ok(
                        json!({
                            "ok": true,
                            "action": action,
                            "dry_run": dry_run,
                            "saved_path": saved_path,
                            "weight": weight,
                            "seed_override": seed_override_json(seed_override),
                            "user_texture_dependencies": user_deps,
                            "look": mixed,
                        }),
                        None,
                        None,
                    )
                }
            }
            "randomize" => {
                let scope_str = args.get("scope").and_then(Value::as_str).unwrap_or("seed");
                let Some(mode) = VariationMode::from_cli_str(scope_str) else {
                    return tool_err(
                        "VALIDATION_ERROR",
                        format!("Unknown `scope` '{scope_str}' (expected seed, subtle, wild)."),
                        None,
                    );
                };
                let explicit_seed = match parse_optional_u64(args.get("seed"), "seed") {
                    Ok(v) => v,
                    Err(e) => return e,
                };
                let (path_opt, _img, mut meta, is_active) = match self.resolve_target(args, 320) {
                    Ok(v) => v,
                    Err(e) => return e,
                };
                let before = meta.recipe.clone();
                let effective_seed = explicit_seed.unwrap_or_else(|| {
                    let mut st = meta.recipe.look_seed.wrapping_add(0xD1B5_4A32_D192_ED03);
                    splitmix64_step(&mut st)
                });
                let temp = match extract_look_from_recipe("active", "Active", "", &meta.recipe) {
                    Ok(l) => l,
                    Err(e) => return tool_err("VALIDATION_ERROR", e.to_string(), None),
                };
                let varied = randomize_look_variation(&temp, mode, effective_seed);
                meta.recipe.creative_layers = varied.creative_layers;
                meta.recipe.look_seed = match varied.seed_policy {
                    SeedPolicy::Locked { seed: s } => s,
                    SeedPolicy::PerPhotoDeterministic { salt } => salt,
                };
                meta.recipe.preset_name = None;
                meta.recipe = meta.recipe.sanitized();
                let diffs = recipe_field_diffs(&before, &meta.recipe);
                let mut live_updated = false;
                if !dry_run && !diffs.is_empty() {
                    if is_active && !self.host.allows_live_edits() {
                        return tool_err(
                            "LIVE_CANVAS_DISABLED",
                            "Live canvas edits are disabled in Darkrune Settings → Agent & MCP.",
                            None,
                        );
                    }
                    let summary = format!(
                        "MCP looks randomize ({scope_str}, seed={})",
                        meta.recipe.look_seed
                    );
                    if let Some(p) = &path_opt {
                        meta.push_history(
                            EditActor::Agent {
                                name: agent_name.to_owned(),
                                job_id: None,
                            },
                            summary.clone(),
                            diffs.clone(),
                            Some(before),
                        );
                        if let Err(e) = meta.save_sidecar_in_place(p) {
                            return tool_err("IO_ERROR", e.to_string(), None);
                        }
                    }
                    if is_active {
                        match self.host.apply_live_recipe(
                            path_opt.as_deref(),
                            meta.recipe.clone(),
                            summary,
                        ) {
                            Ok(applied) => live_updated = applied,
                            Err(e) => return tool_err("LIVE_CANVAS_DISABLED", e, None),
                        }
                    }
                }
                let eff = meta.recipe.look_seed;
                tool_ok(
                    json!({
                        "ok": true,
                        "action": action,
                        "dry_run": dry_run,
                        "path": path_opt,
                        "live_gui_updated": live_updated,
                        "scope": mode,
                        "look_seed": eff,
                        "look_seed_str": eff.to_string(),
                        "seed": eff,
                        "seed_str": eff.to_string(),
                        "layer_count": meta.recipe.creative_layers.len(),
                        "changed_count": diffs.len(),
                        "revision": meta.revision,
                    }),
                    None,
                    None,
                )
            }
            "delete" => {
                let Some(id) = args
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    return tool_err("VALIDATION_ERROR", "`delete` requires `id`.", None);
                };
                let slug = match sanitize_look_slug(id) {
                    Ok(s) => s,
                    Err(e) => return tool_err("VALIDATION_ERROR", e.to_string(), None),
                };
                if is_builtin_look_id(&slug) {
                    return tool_err(
                        "VALIDATION_ERROR",
                        format!("Cannot delete built-in Look '{slug}'."),
                        None,
                    );
                }
                let deleted = if dry_run {
                    looks_dir
                        .join(format!("{slug}{LOOK_FILE_EXTENSION}"))
                        .exists()
                } else {
                    match delete_user_look_in_dir(&looks_dir, &slug) {
                        Ok(d) => d,
                        Err(e) => return tool_err("IO_ERROR", e.to_string(), None),
                    }
                };
                if !deleted {
                    return tool_err("UNKNOWN_LOOK", format!("User Look '{id}' not found."), None);
                }
                tool_ok(
                    json!({
                        "ok": true,
                        "action": action,
                        "dry_run": dry_run,
                        "id": slug,
                        "deleted": true,
                    }),
                    None,
                    None,
                )
            }
            "export_look" => {
                let Some(id) = args
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    return tool_err("VALIDATION_ERROR", "`export_look` requires `id`.", None);
                };
                let Some(out_str) = args
                    .get("out")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    return tool_err(
                        "VALIDATION_ERROR",
                        "`export_look` requires `out` ending with `.drlook.json`.",
                        None,
                    );
                };
                if let Err(e) = sanitize_look_slug(id) {
                    return tool_err("VALIDATION_ERROR", e.to_string(), None);
                }
                let out_path = PathBuf::from(out_str);
                if let Err(e) = validate_drlook_path_mcp(&out_path) {
                    return e;
                }
                if let Some(active_src) = self.host.active_canvas().and_then(|s| s.source_path)
                    && let Err(e) = guard_not_source(&active_src, &out_path)
                {
                    return tool_err("VALIDATION_ERROR", e.to_string(), None);
                }
                if out_path.exists() && !overwrite {
                    return tool_err(
                        "DESTINATION_EXISTS",
                        format!(
                            "Destination '{}' already exists. Pass `overwrite: true` to replace it.",
                            out_path.display()
                        ),
                        None,
                    );
                }
                let look = match resolve_look(id, Some(&looks_dir)) {
                    Ok(l) => l,
                    Err(_) => {
                        return tool_err("UNKNOWN_LOOK", format!("Look '{id}' not found."), None);
                    }
                };
                let user_deps = look_user_texture_dependencies(&look);
                if !dry_run && let Err(e) = export_look_to_path(&look, &out_path) {
                    return tool_err("IO_ERROR", e.to_string(), None);
                }
                tool_ok(
                    json!({
                        "ok": true,
                        "action": action,
                        "dry_run": dry_run,
                        "id": look.id,
                        "name": look.name,
                        "out": out_path,
                        "user_texture_dependencies": user_deps,
                    }),
                    None,
                    None,
                )
            }
            "import_look" => {
                let Some(file_str) = args
                    .get("file")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    return tool_err(
                        "VALIDATION_ERROR",
                        "`import_look` requires `file` ending with `.drlook.json`.",
                        None,
                    );
                };
                let file_path = PathBuf::from(file_str);
                if let Err(e) = validate_drlook_path_mcp(&file_path) {
                    return e;
                }
                if !file_path.exists() {
                    return tool_err(
                        "INPUT_NOT_FOUND",
                        format!("Look file does not exist: {}", file_path.display()),
                        None,
                    );
                }
                let meta_fs = match std::fs::metadata(&file_path) {
                    Ok(m) => m,
                    Err(e) => return tool_err("IO_ERROR", e.to_string(), None),
                };
                if !meta_fs.is_file() {
                    return tool_err(
                        "VALIDATION_ERROR",
                        format!("Look path is not a regular file: {}", file_path.display()),
                        None,
                    );
                }
                if meta_fs.len() as usize > MAX_LOOK_BYTES {
                    return tool_err(
                        "VALIDATION_ERROR",
                        format!("Look file exceeds maximum size of {MAX_LOOK_BYTES} bytes."),
                        None,
                    );
                }
                let mut look = match import_look_from_path(&file_path) {
                    Ok(l) => l,
                    Err(e) => return tool_err("VALIDATION_ERROR", e.to_string(), None),
                };
                let requested_name = args
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let raw_id = requested_name.unwrap_or(&look.id).to_owned();
                let slug = match resolve_save_slug_mcp(&looks_dir, &raw_id, auto_suffix, overwrite)
                {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                look.id = slug.clone();
                if let Some(name) = requested_name {
                    look.name = name.to_owned();
                }
                if look.creative_layers.len() > MAX_CREATIVE_LAYERS {
                    return tool_err(
                        "VALIDATION_ERROR",
                        format!(
                            "Imported Look exceeds maximum {MAX_CREATIVE_LAYERS} creative layers."
                        ),
                        None,
                    );
                }
                for layer in &look.creative_layers {
                    if let Err(e) = validate_creative_layer_strict(layer) {
                        return e;
                    }
                }
                let dest = looks_dir.join(format!("{slug}{LOOK_FILE_EXTENSION}"));
                let saved_path = if dry_run {
                    dest
                } else {
                    match save_user_look_in_dir(&looks_dir, &look) {
                        Ok(p) => p,
                        Err(e) => return tool_err("IO_ERROR", e.to_string(), None),
                    }
                };
                let user_deps = look_user_texture_dependencies(&look);
                tool_ok(
                    json!({
                        "ok": true,
                        "action": action,
                        "dry_run": dry_run,
                        "id": look.id,
                        "name": look.name,
                        "path": saved_path,
                        "layer_count": look.creative_layers.len(),
                        "user_texture_dependencies": user_deps,
                    }),
                    None,
                    None,
                )
            }
            other => tool_err(
                "VALIDATION_ERROR",
                format!("Unknown `darkrune_looks` action '{other}'."),
                None,
            ),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_look_and_commit(
        &self,
        args: &Value,
        look: &CreativeLook,
        intensity: f32,
        seed_override: SeedOverride,
        preserve_wb: bool,
        dry_run: bool,
        agent_name: &str,
        action: &str,
        saved_path: Option<PathBuf>,
    ) -> Value {
        let (path_opt, _img, mut meta, is_active) = match self.resolve_target(args, 320) {
            Ok(v) => v,
            Err(e) => return e,
        };
        let before = meta.recipe.clone();
        let photo_key = self.canonical_photo_seed_key(path_opt.as_deref(), is_active);
        if let Err(e) = apply_look_with_seed(
            &mut meta.recipe,
            look,
            intensity,
            photo_key.as_deref(),
            preserve_wb,
            seed_override,
        ) {
            return tool_err("VALIDATION_ERROR", e.to_string(), None);
        }
        meta.recipe = meta.recipe.sanitized();
        let diffs = recipe_field_diffs(&before, &meta.recipe);
        let mut live_updated = false;
        if !dry_run && !diffs.is_empty() {
            if is_active && !self.host.allows_live_edits() {
                return tool_err(
                    "LIVE_CANVAS_DISABLED",
                    "Live canvas edits are disabled in Darkrune Settings → Agent & MCP.",
                    None,
                );
            }
            let summary = format!(
                "MCP looks {action} '{}' ({:.0}%)",
                look.name,
                intensity * 100.0
            );
            if let Some(p) = &path_opt {
                meta.push_history(
                    EditActor::Agent {
                        name: agent_name.to_owned(),
                        job_id: None,
                    },
                    summary.clone(),
                    diffs.clone(),
                    Some(before),
                );
                if let Err(e) = meta.save_sidecar_in_place(p) {
                    return tool_err("IO_ERROR", e.to_string(), None);
                }
            }
            if is_active {
                match self
                    .host
                    .apply_live_recipe(path_opt.as_deref(), meta.recipe.clone(), summary)
                {
                    Ok(applied) => live_updated = applied,
                    Err(e) => return tool_err("LIVE_CANVAS_DISABLED", e, None),
                }
            }
        }
        let eff = meta.recipe.look_seed;
        let user_deps = look_user_texture_dependencies(look);
        tool_ok(
            json!({
                "ok": true,
                "action": action,
                "dry_run": dry_run,
                "path": path_opt,
                "photo_seed_key": photo_key,
                "live_gui_updated": live_updated,
                "look_id": look.id,
                "look_name": look.name,
                "intensity": intensity,
                "seed_override": seed_override_json(seed_override),
                "look_seed": eff,
                "look_seed_str": eff.to_string(),
                "seed": eff,
                "seed_str": eff.to_string(),
                "layer_count": meta.recipe.creative_layers.len(),
                "creative_layers": meta.recipe.creative_layers,
                "active_look": meta.recipe.active_look,
                "user_texture_dependencies": user_deps,
                "saved_path": saved_path,
                "changed_count": diffs.len(),
                "revision": meta.revision,
            }),
            None,
            None,
        )
    }
}
