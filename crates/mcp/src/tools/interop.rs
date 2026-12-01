//! `darkrune_interop` MCP tool: Capture One `.costyle` / `.costylepack` import (Styles interop,
//! Viewer & Culling parity wave). Kept in its own child module so `tools.rs` only carries a
//! dispatch line and a tool-definition registration.

use std::path::{Component, Path, PathBuf};

use darkrune_core::costyle::{import_style_file_into_dir, is_costyle_path};
use darkrune_core::tool_presets::{
    BUILTIN_CURVE_PRESETS, BUILTIN_LEVELS_PRESETS, merge_tool_preset_patches,
    save_user_curve_preset_in_dir, tool_presets_json,
};
use darkrune_core::{EditActor, RecipePatch, default_styles_dir, recipe_field_diffs};
use serde_json::{Value, json};

use super::McpService;
use crate::protocol::{ToolAnnotations, ToolDef, tool_err, tool_ok};

const ACTIONS: &[&str] = &[
    "style_import",
    "tool_preset_list",
    "tool_preset_apply",
    "curve_preset_save",
    "group_similar",
    "slideshow_start",
    "slideshow_stop",
    "color_readout",
    "shortcuts",
];
/// Maximum explicit `paths` accepted by `group_similar`.
const MAX_GROUP_SIMILAR_PATHS: usize = 5000;
/// Every argument accepted by `darkrune_interop` (unknown keys fail loudly, mirroring `deny_unknown_fields`).
const ALLOWED_KEYS: &[&str] = &[
    "action",
    "path",
    "overwrite",
    "dry_run",
    "curve_preset",
    "levels_preset",
    "name",
    "folder",
    "paths",
    "threshold",
    "max_time_gap_secs",
    "ignore_time",
    "interval_secs",
    "x",
    "y",
    "out",
];

/// Validates an untrusted, agent-supplied input file path: non-empty, no `..` components,
/// not a symlink, an existing regular file.
fn validate_input_file(raw: Option<&str>, field: &str) -> Result<PathBuf, Value> {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Err(tool_err(
            "VALIDATION_ERROR",
            format!("Missing string `{field}`."),
            None,
        ));
    };
    if s.contains('\0') {
        return Err(tool_err(
            "VALIDATION_ERROR",
            format!("`{field}` contains a NUL byte."),
            None,
        ));
    }
    let p = PathBuf::from(s);
    if p.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(tool_err(
            "VALIDATION_ERROR",
            format!("`{field}` must not contain `..` components."),
            None,
        ));
    }
    match std::fs::symlink_metadata(&p) {
        Ok(m) if m.file_type().is_symlink() => Err(tool_err(
            "VALIDATION_ERROR",
            format!("`{field}` must not be a symlink."),
            None,
        )),
        Ok(m) if m.is_file() => Ok(p),
        Ok(_) => Err(tool_err(
            "VALIDATION_ERROR",
            format!("`{field}` is not a regular file: {}", p.display()),
            None,
        )),
        Err(_) => Err(tool_err(
            "INPUT_NOT_FOUND",
            format!("File does not exist: {}", p.display()),
            None,
        )),
    }
}

impl McpService {
    pub(super) fn tool_interop(&self, args: &Value) -> Value {
        if let Some(obj) = args.as_object()
            && let Some(bad) = obj.keys().find(|k| !ALLOWED_KEYS.contains(&k.as_str()))
        {
            return tool_err(
                "VALIDATION_ERROR",
                format!("Unknown darkrune_interop argument `{bad}`."),
                None,
            );
        }
        if let Some(obj) = args.as_object()
            && let Some(bad) = ["overwrite", "dry_run", "ignore_time"]
                .into_iter()
                .find(|k| obj.get(*k).is_some_and(|v| !v.is_boolean() && !v.is_null()))
        {
            // A mistyped `"dry_run": "true"` must never silently perform the real write.
            return tool_err(
                "VALIDATION_ERROR",
                format!("`{bad}` must be a boolean."),
                None,
            );
        }
        let hint = format!("Valid: {}", ACTIONS.join(", "));
        let Some(action) = args.get("action").and_then(Value::as_str) else {
            return tool_err(
                "VALIDATION_ERROR",
                "Missing required `action` on darkrune_interop.",
                Some(&hint),
            );
        };
        match action {
            "style_import" => self.interop_style_import(args),
            "tool_preset_list" => tool_ok(
                json!({ "ok": true, "action": action, "presets": tool_presets_json(&self.curve_presets_dir()) }),
                None,
                None,
            ),
            "tool_preset_apply" => self.interop_tool_preset_apply(args),
            "curve_preset_save" => self.interop_curve_preset_save(args),
            "group_similar" => interop_group_similar(args),
            "slideshow_start" | "slideshow_stop" => self.interop_slideshow(action, args),
            "color_readout" => self.interop_color_readout(args),
            "shortcuts" => interop_shortcuts(args),
            other => tool_err(
                "VALIDATION_ERROR",
                format!("Unknown darkrune_interop action '{other}'."),
                Some(&hint),
            ),
        }
    }

    fn interop_style_import(&self, args: &Value) -> Value {
        let path = match validate_input_file(args.get("path").and_then(Value::as_str), "path") {
            Ok(p) => p,
            Err(e) => return e,
        };
        if !is_costyle_path(&path) {
            return tool_err(
                "VALIDATION_ERROR",
                "`path` must end in `.costyle` or `.costylepack`.",
                None,
            );
        }
        let overwrite = args
            .get("overwrite")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let dry_run = args
            .get("dry_run")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let dir = self
            .styles_dir_override
            .clone()
            .unwrap_or_else(default_styles_dir);
        match import_style_file_into_dir(&path, &dir, overwrite, dry_run) {
            Ok((outcomes, warnings)) => {
                let imported = outcomes.iter().filter(|o| o.skipped.is_none()).count();
                let summary = format!(
                    "{} {imported}/{} Capture One style(s) from {}",
                    if dry_run { "Would import" } else { "Imported" },
                    outcomes.len(),
                    display_name(&path)
                );
                tool_ok(
                    json!({
                        "ok": true,
                        "action": "style_import",
                        "dry_run": dry_run,
                        "imported": imported,
                        "count": outcomes.len(),
                        "styles": outcomes,
                        "warnings": warnings,
                    }),
                    Some(summary),
                    None,
                )
            }
            Err(e) => tool_err("VALIDATION_ERROR", e.to_string(), None),
        }
    }
}

impl McpService {
    /// User curve presets live next to the styles directory (`…/darkrune/curve_presets`).
    fn curve_presets_dir(&self) -> PathBuf {
        let styles = self
            .styles_dir_override
            .clone()
            .unwrap_or_else(default_styles_dir);
        styles
            .parent()
            .map(|p| p.join("curve_presets"))
            .unwrap_or_else(|| PathBuf::from(".darkrune-curve-presets"))
    }

    fn interop_tool_preset_apply(&self, args: &Value) -> Value {
        let curve = args.get("curve_preset").and_then(Value::as_str);
        let levels = args.get("levels_preset").and_then(Value::as_str);
        if curve.is_none() && levels.is_none() {
            return tool_err(
                "VALIDATION_ERROR",
                "Provide `curve_preset` and/or `levels_preset` for `tool_preset_apply`.",
                Some("List ids with `{\"action\": \"tool_preset_list\"}`."),
            );
        }
        let mut patch = RecipePatch::default();
        if let Err(e) =
            merge_tool_preset_patches(&mut patch, curve, levels, &self.curve_presets_dir())
        {
            return tool_err("VALIDATION_ERROR", e.to_string(), None);
        }
        let (path_opt, _, mut meta, is_active) = match self.resolve_target(args, 320) {
            Ok(v) => v,
            Err(e) => return e,
        };
        let before = meta.recipe.clone();
        if let Err(e) = patch.apply_to(&mut meta.recipe, None) {
            return tool_err("VALIDATION_ERROR", e.to_string(), None);
        }
        meta.recipe.preset_name = None;
        meta.recipe = std::mem::take(&mut meta.recipe).sanitized();
        let diffs = recipe_field_diffs(&before, &meta.recipe);
        let mut live = false;
        if !diffs.is_empty() {
            if is_active && !self.host.allows_live_edits() {
                return tool_err(
                    "LIVE_CANVAS_DISABLED",
                    "Live canvas edits are disabled in Darkrune Settings → Agent & MCP.",
                    None,
                );
            }
            let summary = format!(
                "MCP tool preset{}{}",
                curve.map(|c| format!(" curve={c}")).unwrap_or_default(),
                levels.map(|l| format!(" levels={l}")).unwrap_or_default()
            );
            if let Some(p) = &path_opt {
                meta.push_history(
                    EditActor::Agent {
                        name: "mcp-interop".to_owned(),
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
                live = self
                    .host
                    .apply_live_recipe(path_opt.as_deref(), meta.recipe.clone(), summary)
                    .unwrap_or(false);
            }
        }
        tool_ok(
            json!({
                "ok": true,
                "action": "tool_preset_apply",
                "path": path_opt,
                "curve_preset": curve,
                "levels_preset": levels,
                "changed_count": diffs.len(),
                "live_gui_updated": live,
            }),
            None,
            None,
        )
    }

    fn interop_slideshow(&self, action: &str, args: &Value) -> Value {
        let interval = if action == "slideshow_start" {
            match args.get("interval_secs") {
                None | Some(Value::Null) => Some(4.0f32),
                Some(v) => match v
                    .as_f64()
                    .filter(|s| s.is_finite() && (1.0..=60.0).contains(s))
                {
                    Some(s) => Some(s as f32),
                    None => {
                        return tool_err(
                            "VALIDATION_ERROR",
                            "`interval_secs` must be within 1..=60.",
                            None,
                        );
                    }
                },
            }
        } else {
            None
        };
        if self.host.active_canvas().is_none() {
            return tool_err(
                "NO_GUI",
                "The slideshow needs the Darkrune GUI (connect via the app's MCP server, or run `dr open <folder> --slideshow`).",
                None,
            );
        }
        match self.host.control_slideshow(interval) {
            Ok(true) => tool_ok(
                json!({ "ok": true, "action": action, "interval_secs": interval }),
                None,
                None,
            ),
            Ok(false) => tool_err(
                "NO_GUI",
                "The connected host does not support the slideshow.",
                None,
            ),
            Err(e) => tool_err("HOST_ERROR", e, None),
        }
    }

    /// Developed color probe at normalized `(x, y)`: sRGB, RGB8, HSL, Lab and naive-GCR CMYK.
    fn interop_color_readout(&self, args: &Value) -> Value {
        let coord = |k: &str| {
            args.get(k)
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && (0.0..=1.0).contains(v))
                .map(|v| v as f32)
        };
        let (Some(x), Some(y)) = (coord("x"), coord("y")) else {
            return tool_err(
                "VALIDATION_ERROR",
                "`color_readout` needs normalized `x` and `y` within 0..=1.",
                None,
            );
        };
        let (path_opt, img, meta, _) = match self.resolve_target(args, 1024) {
            Ok(v) => v,
            Err(e) => return e,
        };
        let raw = darkrune_decode::sample_raw_linear_rgb_at_uv(&img, x, y, &meta.recipe);
        let lin = meta.recipe.compile().evaluate_pixel_linear(raw);
        let srgb = lin.map(darkrune_core::linear_to_srgb);
        let rgb8 = srgb.map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8);
        let (hsl, lab) = darkrune_core::rgb_to_hsl_and_lab(srgb);
        let cmyk = darkrune_core::cmyk::srgb_to_cmyk_percent(srgb);
        tool_ok(
            json!({
                "ok": true,
                "action": "color_readout",
                "path": path_opt,
                "coord": [x, y],
                "srgb": srgb,
                "rgb8": rgb8,
                "hsl": hsl,
                "lab": lab,
                "cmyk": cmyk,
                "cmyk_model": "naive full-GCR from display sRGB (not ICC press)",
            }),
            Some(format!(
                "RGB {} {} {} · {}",
                rgb8[0],
                rgb8[1],
                rgb8[2],
                darkrune_core::cmyk::format_cmyk(cmyk)
            )),
            None,
        )
    }

    fn interop_curve_preset_save(&self, args: &Value) -> Value {
        let Some(name) = args.get("name").and_then(Value::as_str) else {
            return tool_err(
                "VALIDATION_ERROR",
                "Missing string `name` for `curve_preset_save`.",
                None,
            );
        };
        let overwrite = args
            .get("overwrite")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let (_, _, meta, _) = match self.resolve_target(args, 64) {
            Ok(v) => v,
            Err(e) => return e,
        };
        match save_user_curve_preset_in_dir(
            &self.curve_presets_dir(),
            name,
            &meta.recipe.curves,
            overwrite,
        ) {
            Ok(path) => {
                let slug = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                tool_ok(
                    json!({
                        "ok": true,
                        "action": "curve_preset_save",
                        "id": format!("user:{slug}"),
                        "path": path,
                    }),
                    None,
                    None,
                )
            }
            Err(e) => tool_err("VALIDATION_ERROR", e.to_string(), None),
        }
    }
}

/// Validates an agent-supplied directory: no `..`, not a symlink, an existing directory.
fn validate_input_dir(raw: &str) -> Result<PathBuf, Value> {
    let p = PathBuf::from(raw.trim());
    if raw.trim().is_empty() || raw.contains('\0') {
        return Err(tool_err("VALIDATION_ERROR", "Invalid `folder`.", None));
    }
    if p.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(tool_err(
            "VALIDATION_ERROR",
            "`folder` must not contain `..` components.",
            None,
        ));
    }
    match std::fs::symlink_metadata(&p) {
        Ok(m) if m.file_type().is_symlink() => Err(tool_err(
            "VALIDATION_ERROR",
            "`folder` must not be a symlink.",
            None,
        )),
        Ok(m) if m.is_dir() => Ok(p),
        _ => Err(tool_err(
            "INPUT_NOT_FOUND",
            format!("Folder does not exist: {}", p.display()),
            None,
        )),
    }
}

fn interop_group_similar(args: &Value) -> Value {
    use darkrune_core::similarity::{
        DEFAULT_HASH_THRESHOLD, DEFAULT_MAX_TIME_GAP_SECS, SimilarityOptions,
    };
    use darkrune_decode::similarity_scan::{fingerprint_photos, group_fingerprints};

    let threshold = match args.get("threshold") {
        None | Some(Value::Null) => DEFAULT_HASH_THRESHOLD,
        Some(v) => match v.as_u64().filter(|t| *t <= 64) {
            Some(t) => t as u32,
            None => {
                return tool_err(
                    "VALIDATION_ERROR",
                    "`threshold` must be an integer within 0..=64.",
                    None,
                );
            }
        },
    };
    let gap = match args.get("max_time_gap_secs") {
        None | Some(Value::Null) => DEFAULT_MAX_TIME_GAP_SECS,
        Some(v) => match v.as_f64().filter(|g| g.is_finite() && *g >= 0.0) {
            Some(g) => g,
            None => {
                return tool_err(
                    "VALIDATION_ERROR",
                    "`max_time_gap_secs` must be a non-negative number.",
                    None,
                );
            }
        },
    };
    let ignore_time = args
        .get("ignore_time")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let opts = SimilarityOptions {
        threshold,
        max_time_gap_secs: (!ignore_time).then_some(gap),
    };

    let files: Vec<PathBuf> = match (args.get("folder"), args.get("paths")) {
        (Some(f), None) => {
            let Some(raw) = f.as_str() else {
                return tool_err("VALIDATION_ERROR", "`folder` must be a string.", None);
            };
            let dir = match validate_input_dir(raw) {
                Ok(d) => d,
                Err(e) => return e,
            };
            match darkrune_decode::scan_photo_folder(&dir) {
                Ok(v) => v,
                Err(e) => return tool_err("IO_ERROR", e.to_string(), None),
            }
        }
        (None, Some(Value::Array(arr))) => {
            if arr.len() > MAX_GROUP_SIMILAR_PATHS {
                return tool_err(
                    "VALIDATION_ERROR",
                    format!("`paths` accepts at most {MAX_GROUP_SIMILAR_PATHS} entries."),
                    None,
                );
            }
            let mut out = Vec::with_capacity(arr.len());
            for v in arr {
                match validate_input_file(v.as_str(), "paths[]") {
                    Ok(p) => out.push(p),
                    Err(e) => return e,
                }
            }
            out
        }
        _ => {
            return tool_err(
                "VALIDATION_ERROR",
                "Provide exactly one of `folder` (string) or `paths` (array of strings).",
                None,
            );
        }
    };
    if files.len() > MAX_GROUP_SIMILAR_PATHS {
        return tool_err(
            "VALIDATION_ERROR",
            format!(
                "Folder holds {} photos; `group_similar` is capped at {MAX_GROUP_SIMILAR_PATHS}.",
                files.len()
            ),
            None,
        );
    }
    let fps = fingerprint_photos(&files);
    let stacks = group_fingerprints(&fps, &opts);
    let grouped: usize = stacks.iter().map(|s| s.members.len()).sum();
    let unhashed: Vec<&PathBuf> = fps
        .iter()
        .filter(|f| f.hash.is_none())
        .map(|f| &f.path)
        .collect();
    tool_ok(
        json!({
            "ok": true,
            "action": "group_similar",
            "threshold": opts.threshold,
            "max_time_gap_secs": opts.max_time_gap_secs,
            "photo_count": files.len(),
            "grouped_count": grouped,
            "groups": stacks.iter().map(|s| json!({
                "count": s.members.len(),
                "representative": s.members[0],
                "members": s.members,
            })).collect::<Vec<_>>(),
            "unhashed": unhashed,
        }),
        Some(format!(
            "{} similar stack(s) covering {grouped}/{} photo(s)",
            stacks.len(),
            files.len()
        )),
        None,
    )
}

fn display_name(p: &Path) -> String {
    p.file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Tool definition registered in [`super::tool_definitions`].
/// `shortcuts`: keyboard cheat-sheet rows (with the user's settings overrides) and an optional
/// self-contained HTML file at `out` (`.html` / `.htm`, never overwritten unless `overwrite`).
fn interop_shortcuts(args: &Value) -> Value {
    use darkrune_core::shortcut_sheet::{
        default_settings_path, load_shortcut_overrides, shortcut_rows, write_shortcuts_html,
    };
    let overrides = default_settings_path()
        .map(|p| load_shortcut_overrides(&p))
        .unwrap_or_default();
    let rows = shortcut_rows(&overrides);
    let mut written = None;
    if let Some(raw) = args.get("out") {
        let Some(s) = raw.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            return tool_err(
                "VALIDATION_ERROR",
                "`out` must be a non-empty string.",
                None,
            );
        };
        if s.contains('\0') {
            return tool_err("VALIDATION_ERROR", "`out` contains a NUL byte.", None);
        }
        let out = PathBuf::from(s);
        if !out
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .is_some_and(Path::is_dir)
        {
            return tool_err(
                "VALIDATION_ERROR",
                "`out` must be inside an existing directory.",
                None,
            );
        }
        let overwrite = args
            .get("overwrite")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !overwrite && std::fs::symlink_metadata(&out).is_ok() {
            return tool_err(
                "OUTPUT_EXISTS",
                format!("{} already exists.", out.display()),
                Some("Pass `overwrite: true` to replace it."),
            );
        }
        match write_shortcuts_html(&out, &rows, overwrite) {
            Ok(p) => written = Some(p.display().to_string()),
            Err(e) => return tool_err("VALIDATION_ERROR", e.to_string(), None),
        }
    }
    let customized = rows.iter().filter(|r| r.customized).count();
    tool_ok(
        json!({
            "ok": true,
            "action": "shortcuts",
            "rows": rows,
            "customized": customized,
            "html": written,
        }),
        None,
        None,
    )
}

pub(super) fn tool_definition() -> ToolDef {
    let curve_ids: Vec<&str> = BUILTIN_CURVE_PRESETS.iter().map(|p| p.id).collect();
    let levels_ids: Vec<&str> = BUILTIN_LEVELS_PRESETS.iter().map(|p| p.id).collect();
    ToolDef {
        name: "darkrune_interop",
        title: "Styles Interop, Tool Presets & Culling Helpers",
        description: "Capture One interoperability helpers. `style_import`: import a Capture One `.costyle` or `.costylepack` (ZIP) as regular User Style(s); returns a per-key report (`mapped`, `ignored`, `unsupported`, `unknown`) so nothing is silently dropped. Existing styles are never replaced unless `overwrite: true`. `tool_preset_list` / `tool_preset_apply` (`curve_preset`, `levels_preset`; omit `path` for the open GUI photo) / `curve_preset_save` (`name`, saves the photo's current 5-channel curve as `user:<slug>`): per-tool Tone Curve & Levels presets shared with the GUI and `dr edit --curve-preset/--levels-preset`. `group_similar` (read-only; `folder` or `paths`, `threshold` bits 0..=64 default 10, `max_time_gap_secs` default 30, `ignore_time`): Capture One-style Group Similar near-duplicate stacks via perceptual dHash + capture-time proximity. `slideshow_start` (`interval_secs` 1..=60, default 4) / `slideshow_stop`: full-screen GUI slideshow of the filtered photos (GUI-hosted MCP only). `color_readout` (`x`, `y` normalized 0..=1, optional `path`): developed color probe with sRGB/RGB8/HSL/Lab and naive full-GCR CMYK percentages. `shortcuts` (optional `out` `.html` path, `overwrite`): keyboard cheat-sheet rows including the user's custom bindings, optionally written as a self-contained HTML page.",
        input_schema: json!({
            "type": "object",
            "required": ["action"],
            "additionalProperties": false,
            "properties": {
                "action": { "type": "string", "enum": ACTIONS },
                "path": {
                    "type": "string",
                    "description": "`style_import`: local `.costyle` / `.costylepack` file (regular file, no symlinks or `..`). `tool_preset_apply` / `curve_preset_save`: target photo (omit for the open GUI photo)."
                },
                "curve_preset": {
                    "type": "string",
                    "description": format!("`tool_preset_apply`: built-in curve preset ({}) or `user:<slug>`.", curve_ids.join(", "))
                },
                "levels_preset": {
                    "type": "string",
                    "enum": levels_ids,
                    "description": "`tool_preset_apply`: built-in Levels preset."
                },
                "name": {
                    "type": "string",
                    "description": "`curve_preset_save`: user curve preset name."
                },
                "folder": {
                    "type": "string",
                    "description": "`group_similar`: photo folder to scan (non-recursive; no symlinks or `..`)."
                },
                "paths": {
                    "type": "array",
                    "items": { "type": "string" },
                    "maxItems": MAX_GROUP_SIMILAR_PATHS,
                    "description": "`group_similar`: explicit photo files (alternative to `folder`)."
                },
                "threshold": {
                    "type": "integer",
                    "minimum": 0,
                    "maximum": 64,
                    "default": 10,
                    "description": "`group_similar`: max dHash Hamming distance in bits."
                },
                "max_time_gap_secs": {
                    "type": "number",
                    "minimum": 0,
                    "default": 30,
                    "description": "`group_similar`: max capture-time gap between linked frames."
                },
                "interval_secs": {
                    "type": "number",
                    "minimum": 1,
                    "maximum": 60,
                    "default": 4,
                    "description": "`slideshow_start`: seconds per slide."
                },
                "out": {
                    "type": "string",
                    "description": "`shortcuts`: write the HTML cheat sheet here (`.html` / `.htm`, existing directory, no `..`)."
                },
                "x": { "type": "number", "minimum": 0, "maximum": 1, "description": "`color_readout`: normalized x." },
                "y": { "type": "number", "minimum": 0, "maximum": 1, "description": "`color_readout`: normalized y." },
                "ignore_time": {
                    "type": "boolean",
                    "default": false,
                    "description": "`group_similar`: hash-only grouping."
                },
                "overwrite": {
                    "type": "boolean",
                    "default": false,
                    "description": "`style_import` / `curve_preset_save` / `shortcuts`: replace an existing style / preset / HTML file."
                },
                "dry_run": {
                    "type": "boolean",
                    "default": false,
                    "description": "`style_import`: parse and report without writing any style."
                }
            }
        }),
        output_schema: json!({ "type": "object" }),
        annotations: ToolAnnotations {
            read_only_hint: false,
            destructive_hint: false,
            idempotent_hint: false,
            open_world_hint: false,
        },
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::tools::HeadlessHostBridge;

    fn service(dir: &Path) -> McpService {
        McpService::new(Arc::new(HeadlessHostBridge)).with_styles_dir(dir.to_path_buf())
    }

    fn is_err(v: &Value) -> bool {
        v.get("isError").and_then(Value::as_bool).unwrap_or(false)
    }

    #[test]
    fn style_import_validates_paths_and_reports_keys() {
        let root =
            std::env::temp_dir().join(format!("darkrune-mcp-costyle-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let styles = root.join("styles");
        let svc = service(&styles);
        let file = root.join("Agent Look.costyle");
        std::fs::write(
            &file,
            r#"<SL><E K="Exposure" V="0.2"/><E K="Mystery" V="1"/></SL>"#,
        )
        .unwrap();

        let ok = svc.tool_interop(&json!({ "action": "style_import", "path": file }));
        assert!(!is_err(&ok), "{ok}");
        let sc = &ok["structuredContent"];
        assert_eq!(sc["imported"], 1);
        assert_eq!(sc["styles"][0]["report"]["unknown"][0]["key"], "Mystery");
        assert!(styles.join("agent_look.json").exists());

        // Default overwrite:false skips the existing style.
        let again = svc.tool_interop(&json!({ "action": "style_import", "path": file }));
        assert_eq!(again["structuredContent"]["imported"], 0);

        // Untrusted input guards.
        let txt = root.join("x.txt");
        std::fs::write(&txt, "<SL/>").unwrap();
        for bad in [
            json!({ "action": "style_import", "path": txt }),
            json!({ "action": "style_import", "path": format!("{}/../x.costyle", root.display()) }),
            json!({ "action": "style_import" }),
            json!({ "action": "style_import", "path": file, "bogus": true }),
            json!({ "action": "style_import", "path": file, "dry_run": "true" }),
            json!({ "action": "style_import", "path": file, "overwrite": 1 }),
            json!({ "action": "nope" }),
        ] {
            assert!(is_err(&svc.tool_interop(&bad)), "{bad}");
        }
        #[cfg(unix)]
        {
            let link = root.join("link.costyle");
            std::os::unix::fs::symlink(&file, &link).unwrap();
            assert!(is_err(&svc.tool_interop(
                &json!({ "action": "style_import", "path": link })
            )));
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn tool_presets_list_apply_and_save_curve() {
        let root =
            std::env::temp_dir().join(format!("darkrune-mcp-toolpresets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let svc = service(&root.join("styles"));
        let photo = root.join("tiny.png");
        image::RgbImage::from_pixel(8, 8, image::Rgb([120, 120, 120]))
            .save(&photo)
            .unwrap();

        let list = svc.tool_interop(&json!({ "action": "tool_preset_list" }));
        assert!(!is_err(&list), "{list}");
        assert!(
            list["structuredContent"]["presets"]["curve"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["id"] == "film_fade")
        );

        let applied = svc.tool_interop(&json!({
            "action": "tool_preset_apply",
            "path": photo,
            "curve_preset": "film_fade",
            "levels_preset": "faded_print",
        }));
        assert!(!is_err(&applied), "{applied}");
        assert!(
            applied["structuredContent"]["changed_count"]
                .as_u64()
                .unwrap()
                > 0
        );
        let meta = darkrune_core::PhotoMeta::load_sidecar(&photo)
            .unwrap()
            .unwrap();
        assert_eq!(meta.recipe.curves.rgb[0], [0.0, 0.08]);
        assert!((meta.recipe.levels.out_black - 0.07).abs() < 1e-6);
        assert_eq!(meta.history.len(), 1);

        let saved = svc.tool_interop(&json!({
            "action": "curve_preset_save", "path": photo, "name": "Agent Fade"
        }));
        assert!(!is_err(&saved), "{saved}");
        assert_eq!(saved["structuredContent"]["id"], "user:agent_fade");
        // Never silently overwrite.
        let dup = svc.tool_interop(&json!({
            "action": "curve_preset_save", "path": photo, "name": "Agent Fade"
        }));
        assert!(is_err(&dup));
        // User preset applies via `user:` prefix.
        let reapply = svc.tool_interop(&json!({
            "action": "tool_preset_apply", "path": photo, "curve_preset": "user:agent_fade"
        }));
        assert!(!is_err(&reapply), "{reapply}");

        for bad in [
            json!({ "action": "tool_preset_apply", "path": photo }),
            json!({ "action": "tool_preset_apply", "path": photo, "curve_preset": "nope" }),
            json!({ "action": "curve_preset_save", "path": photo }),
            json!({ "action": "curve_preset_save", "path": photo, "name": "../x" }),
        ] {
            assert!(is_err(&svc.tool_interop(&bad)), "{bad}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn group_similar_folder_and_validation() {
        let root =
            std::env::temp_dir().join(format!("darkrune-mcp-similar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let svc = service(&root.join("styles"));
        for (name, bright) in [("a.png", 0u8), ("b.png", 6), ("c.png", 0)] {
            let checker = name == "c.png";
            image::RgbImage::from_fn(64, 48, |x, y| {
                let v = if checker {
                    if (x / 8 + y / 8).is_multiple_of(2) {
                        10
                    } else {
                        240
                    }
                } else {
                    ((x * 4) as u8).saturating_add(bright)
                };
                image::Rgb([v, v, v])
            })
            .save(root.join(name))
            .unwrap();
        }
        let res = svc.tool_interop(&json!({ "action": "group_similar", "folder": root }));
        assert!(!is_err(&res), "{res}");
        let sc = &res["structuredContent"];
        assert_eq!(sc["photo_count"], 3);
        assert_eq!(sc["groups"].as_array().unwrap().len(), 1);
        assert_eq!(sc["groups"][0]["count"], 2);

        let by_paths = svc.tool_interop(&json!({
            "action": "group_similar",
            "paths": [root.join("a.png"), root.join("c.png")],
            "ignore_time": true,
        }));
        assert_eq!(
            by_paths["structuredContent"]["groups"]
                .as_array()
                .unwrap()
                .len(),
            0
        );

        for bad in [
            json!({ "action": "group_similar" }),
            json!({ "action": "group_similar", "folder": root, "paths": [] }),
            json!({ "action": "group_similar", "folder": root, "threshold": 65 }),
            json!({ "action": "group_similar", "folder": root, "max_time_gap_secs": -1 }),
            json!({ "action": "group_similar", "folder": format!("{}/..", root.display()) }),
            json!({ "action": "group_similar", "paths": [root.join("missing.png")] }),
        ] {
            assert!(is_err(&svc.tool_interop(&bad)), "{bad}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn slideshow_requires_gui_and_validates_interval() {
        let svc = service(&std::env::temp_dir().join("darkrune-mcp-slideshow-unused"));
        let r = svc.tool_interop(&json!({ "action": "slideshow_start" }));
        assert!(is_err(&r));
        assert_eq!(r["structuredContent"]["code"], "NO_GUI");
        let bad = svc.tool_interop(&json!({ "action": "slideshow_start", "interval_secs": 0 }));
        assert!(is_err(&bad));
        assert!(is_err(
            &svc.tool_interop(&json!({ "action": "slideshow_stop" }))
        ));
    }

    #[test]
    fn color_readout_reports_cmyk() {
        let root = std::env::temp_dir().join(format!("darkrune-mcp-cmyk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let svc = service(&root.join("styles"));
        let photo = root.join("red.png");
        image::RgbImage::from_pixel(16, 16, image::Rgb([220, 30, 30]))
            .save(&photo)
            .unwrap();
        let r = svc
            .tool_interop(&json!({ "action": "color_readout", "path": photo, "x": 0.5, "y": 0.5 }));
        assert!(!is_err(&r), "{r}");
        let cmyk = r["structuredContent"]["cmyk"].as_array().unwrap();
        let c: Vec<f64> = cmyk.iter().map(|v| v.as_f64().unwrap()).collect();
        assert!(c[1] > 50.0 && c[2] > 50.0 && c[0] < 10.0, "{c:?}");
        for bad in [
            json!({ "action": "color_readout", "path": photo, "x": 1.5, "y": 0.5 }),
            json!({ "action": "color_readout", "path": photo }),
        ] {
            assert!(is_err(&svc.tool_interop(&bad)), "{bad}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn shortcuts_rows_and_safe_html_output() {
        let root =
            std::env::temp_dir().join(format!("darkrune-mcp-shortcuts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let svc = service(&root.join("styles"));
        let rows = svc.tool_interop(&json!({ "action": "shortcuts" }));
        assert!(!is_err(&rows), "{rows}");
        let list = rows["structuredContent"]["rows"].as_array().unwrap();
        assert!(list.iter().any(|r| r["action"] == "Undo"));

        let out = root.join("keys.html");
        let ok = svc.tool_interop(&json!({ "action": "shortcuts", "out": out }));
        assert!(!is_err(&ok), "{ok}");
        assert!(
            std::fs::read_to_string(&out)
                .unwrap()
                .starts_with("<!doctype html>")
        );
        let again = svc.tool_interop(&json!({ "action": "shortcuts", "out": out }));
        assert_eq!(again["structuredContent"]["code"], "OUTPUT_EXISTS");
        let replaced =
            svc.tool_interop(&json!({ "action": "shortcuts", "out": out, "overwrite": true }));
        assert!(!is_err(&replaced), "{replaced}");
        for bad in [
            json!({ "action": "shortcuts", "out": root.join("keys.sh") }),
            json!({ "action": "shortcuts", "out": root.join("missing/keys.html") }),
            json!({ "action": "shortcuts", "out": format!("{}/../keys.html", root.display()) }),
            json!({ "action": "shortcuts", "out": 7 }),
        ] {
            assert!(is_err(&svc.tool_interop(&bad)), "{bad}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
