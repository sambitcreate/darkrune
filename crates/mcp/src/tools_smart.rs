//! MCP `darkrune_smart_adjust` — Capture One-style Smart Adjustments (match exposure / WB of
//! target photos to a reference photo). Child module of `tools` so it shares the proxy cache,
//! target resolution (live GUI canvas aware), and sidecar provenance rules.

use darkrune_core::smart::{SmartAdjustOptions, smart_match, smart_reference};
use serde_json::{Value, json};

use super::*;

/// Maximum number of targets per `darkrune_smart_adjust` call (untrusted-input bound).
pub(crate) const MAX_SMART_TARGETS: usize = 64;

pub(crate) fn smart_tool_definition() -> ToolDef {
    ToolDef {
        name: "darkrune_smart_adjust",
        title: "Smart Adjustments (Match Exposure & White Balance to Reference)",
        description: "Capture One-style Smart Adjustments: measures the developed perceptual brightness (trimmed-mean log luminance on midtones) and neutral balance (grey-world/white-patch hybrid) of a `reference` photo and solves `exposure` (and with `wb: true` also `temperature`/`tint`) for each target so it matches. Omit `reference` to use the active GUI photo; omit `targets` to adjust the active GUI photo. Writes `.darkrune-edit.json` sidecars with history (or updates the live canvas with Cmd+Z undo); `dry_run: true` only reports.",
        input_schema: json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "reference": { "type": "string", "description": "Reference photo path (default: active GUI photo)." },
                "targets": {
                    "type": "array",
                    "items": { "type": "string" },
                    "maxItems": MAX_SMART_TARGETS,
                    "description": "Target photo paths (default: the active GUI photo). The reference itself is skipped."
                },
                "exposure": { "type": "boolean", "default": true, "description": "Match brightness via `exposure`." },
                "wb": { "type": "boolean", "default": false, "description": "Also match white balance (`temperature`/`tint`)." },
                "max_delta": { "type": "number", "minimum": 0.0, "maximum": 10.0, "description": "Cap on absolute exposure change in stops." },
                "dry_run": { "type": "boolean", "default": false },
                "agent": { "type": "string" }
            }
        }),
        output_schema: json!({ "type": "object" }),
        annotations: ToolAnnotations {
            read_only_hint: false,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        },
    }
}

/// Parses MCP `auto` / `auto_tools` (untrusted, bounded) and applies the shared core Auto
/// Adjust runner to `recipe`. Returns `Ok(None)` when `auto` is absent.
pub(crate) fn apply_mcp_auto(
    args: &Value,
    img: &LinearImage,
    recipe: &mut DevelopRecipe,
    src_dims: Option<[u32; 2]>,
) -> Result<Option<darkrune_core::auto_adjust::AutoAdjustOutcome>, Value> {
    use darkrune_core::auto_adjust::{
        AUTO_MODE_HELP, AnalysisImage, AutoAdjustSettings, parse_auto_tools, resolve_auto_modes,
        run_auto_tools,
    };
    let string_list = |key: &str| -> Result<Option<Vec<String>>, Value> {
        match args.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Array(items)) if items.len() <= 16 => items
                .iter()
                .map(|v| {
                    v.as_str().map(str::to_owned).ok_or_else(|| {
                        tool_err(
                            "VALIDATION_ERROR",
                            format!("`{key}` entries must be strings."),
                            None,
                        )
                    })
                })
                .collect::<Result<Vec<_>, _>>()
                .map(Some),
            Some(_) => Err(tool_err(
                "VALIDATION_ERROR",
                format!("`{key}` must be an array of at most 16 strings."),
                None,
            )),
        }
    };
    let Some(modes) = string_list("auto")? else {
        return Ok(None);
    };
    let settings = AutoAdjustSettings::load();
    let all_tools = match string_list("auto_tools")? {
        Some(t) => parse_auto_tools(&t)
            .map_err(|e| tool_err("VALIDATION_ERROR", e, Some(AUTO_MODE_HELP)))?,
        None => settings.tools.clone(),
    };
    let tools = resolve_auto_modes(&modes, &all_tools)
        .map_err(|e| tool_err("VALIDATION_ERROR", e, Some(AUTO_MODE_HELP)))?;
    let analysis = AnalysisImage {
        width: img.width,
        height: img.height,
        rgba16f: &img.rgba16f,
    };
    let outcome = run_auto_tools(
        &tools,
        &img.histogram_proxy,
        Some(&analysis),
        recipe,
        &settings,
    );
    outcome
        .patch
        .apply_to(recipe, src_dims)
        .map_err(|e| tool_err("VALIDATION_ERROR", e.to_string(), None))?;
    if !outcome.applied.is_empty() {
        recipe.preset_name = None;
    }
    Ok(Some(outcome))
}

/// Applies MCP `levels_pick` (Levels Shadow/Highlight eyedroppers + Target Levels) to `recipe`.
pub(crate) fn apply_mcp_levels_pick(
    args: &Value,
    img: &LinearImage,
    recipe: &mut DevelopRecipe,
) -> Result<(), Value> {
    use darkrune_core::auto_adjust::{LevelsPickChannel, LevelsPickRequest, levels_from_picks};
    let Some(lp) = args.get("levels_pick") else {
        return Ok(());
    };
    let err = |m: &str| tool_err("VALIDATION_ERROR", format!("`levels_pick`: {m}"), None);
    let Some(obj) = lp.as_object() else {
        return Err(err("must be an object"));
    };
    if let Some(k) = obj.keys().find(|k| {
        !["black", "white", "channel", "target_black", "target_white"].contains(&k.as_str())
    }) {
        return Err(err(&format!("unknown field `{k}`")));
    }
    let xy = |key: &str| -> Result<Option<[f32; 2]>, Value> {
        match obj.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Array(a)) if a.len() == 2 => {
                let x = a[0].as_f64().map(|v| v as f32);
                let y = a[1].as_f64().map(|v| v as f32);
                match (x, y) {
                    (Some(x), Some(y)) if (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y) => {
                        Ok(Some([x, y]))
                    }
                    _ => Err(err(&format!("`{key}` must be [x, y] within 0..=1"))),
                }
            }
            Some(_) => Err(err(&format!("`{key}` must be [x, y] within 0..=1"))),
        }
    };
    let num = |key: &str, default: f32| -> Result<f32, Value> {
        match obj.get(key) {
            None | Some(Value::Null) => Ok(default),
            Some(v) => v
                .as_f64()
                .map(|f| f as f32)
                .filter(|f| f.is_finite())
                .ok_or_else(|| err(&format!("`{key}` must be a number"))),
        }
    };
    let channel = match obj.get("channel").and_then(Value::as_str) {
        None => LevelsPickChannel::Master,
        Some(c) => {
            LevelsPickChannel::from_slug(c).ok_or_else(|| err("`channel` must be master or rgb"))?
        }
    };
    let before = recipe.clone();
    let sample = |[x, y]: [f32; 2]| sample_raw_linear_rgb_at_uv(img, x, y, &before);
    let req = LevelsPickRequest {
        black: xy("black")?.map(sample),
        white: xy("white")?.map(sample),
        channel,
        target_black: num("target_black", 0.0)?,
        target_white: num("target_white", 1.0)?,
    };
    let patch = levels_from_picks(&before, &req).map_err(|e| err(&e))?;
    RecipePatch {
        levels: Some(patch),
        ..RecipePatch::default()
    }
    .apply_to(recipe, None)
    .map_err(|e| err(&e.to_string()))?;
    recipe.preset_name = None;
    Ok(())
}

impl McpService {
    pub(crate) fn tool_smart_adjust(&self, args: &Value) -> Value {
        const ALLOWED: &[&str] = &[
            "reference",
            "targets",
            "exposure",
            "wb",
            "max_delta",
            "dry_run",
            "agent",
        ];
        let Some(obj) = args.as_object() else {
            return tool_err("VALIDATION_ERROR", "Arguments must be an object.", None);
        };
        if let Some(bad) = obj.keys().find(|k| !ALLOWED.contains(&k.as_str())) {
            return tool_err(
                "UNKNOWN_ARGUMENT",
                format!("Unknown argument '{bad}' on darkrune_smart_adjust."),
                None,
            );
        }
        for key in ["reference", "agent"] {
            if obj.get(key).is_some_and(|v| !v.is_string() && !v.is_null()) {
                return tool_err(
                    "VALIDATION_ERROR",
                    format!("`{key}` must be a string."),
                    None,
                );
            }
        }
        for key in ["exposure", "wb", "dry_run"] {
            if obj
                .get(key)
                .is_some_and(|v| !v.is_boolean() && !v.is_null())
            {
                return tool_err(
                    "VALIDATION_ERROR",
                    format!("`{key}` must be a boolean."),
                    None,
                );
            }
        }
        let bool_arg = |k: &str, d: bool| args.get(k).and_then(Value::as_bool).unwrap_or(d);
        let match_exposure = bool_arg("exposure", true);
        let match_wb = bool_arg("wb", false);
        let dry_run = bool_arg("dry_run", false);
        if !match_exposure && !match_wb {
            return tool_err(
                "VALIDATION_ERROR",
                "Nothing to match: set `exposure: true` and/or `wb: true`.",
                None,
            );
        }
        let max_delta = match args.get("max_delta") {
            None | Some(Value::Null) => None,
            Some(v) => match v.as_f64().map(|f| f as f32) {
                Some(f) if f.is_finite() && (0.0..=10.0).contains(&f) => Some(f),
                _ => {
                    return tool_err(
                        "VALIDATION_ERROR",
                        "`max_delta` must be a number within 0.0..=10.0.",
                        None,
                    );
                }
            },
        };
        let agent_name: String = args
            .get("agent")
            .and_then(Value::as_str)
            .unwrap_or("mcp-agent")
            .chars()
            .take(64)
            .collect();

        let path_args = |p: Option<&str>| match p {
            Some(p) => json!({ "path": p }),
            None => json!({}),
        };
        let reference_path = args.get("reference").and_then(Value::as_str);
        let (ref_path, ref_img, ref_meta, _) =
            match self.resolve_target(&path_args(reference_path), 320) {
                Ok(v) => v,
                Err(e) => return e,
            };
        let Some(reference) = smart_reference(&ref_img.histogram_proxy, &ref_meta.recipe) else {
            return tool_err(
                "VALIDATION_ERROR",
                "Reference photo has too few usable midtone samples to match.",
                None,
            );
        };
        if match_wb && reference.neutral_balance.is_none() {
            return tool_err(
                "VALIDATION_ERROR",
                "Reference photo has no usable neutral samples for `wb` matching.",
                None,
            );
        }

        let targets: Vec<Option<String>> = match args.get("targets") {
            None | Some(Value::Null) => vec![None],
            Some(Value::Array(items)) => {
                if items.is_empty() || items.len() > MAX_SMART_TARGETS {
                    return tool_err(
                        "VALIDATION_ERROR",
                        format!("`targets` must contain 1..={MAX_SMART_TARGETS} paths."),
                        None,
                    );
                }
                let mut out = Vec::with_capacity(items.len());
                for it in items {
                    match it.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        Some(s) => out.push(Some(s.to_owned())),
                        None => {
                            return tool_err(
                                "VALIDATION_ERROR",
                                "Every `targets` entry must be a non-empty path string.",
                                None,
                            );
                        }
                    }
                }
                out
            }
            Some(_) => {
                return tool_err("VALIDATION_ERROR", "`targets` must be an array.", None);
            }
        };

        let opts = SmartAdjustOptions {
            exposure: match_exposure,
            white_balance: match_wb,
            max_exposure_delta: max_delta,
        };
        let mut items = Vec::with_capacity(targets.len());
        let mut failed = 0usize;
        for target in &targets {
            let (path_opt, img, mut meta, is_active) =
                match self.resolve_target(&path_args(target.as_deref()), 320) {
                    Ok(v) => v,
                    Err(e) => {
                        failed += 1;
                        items.push(json!({ "path": target, "error": e["structuredContent"] }));
                        continue;
                    }
                };
            if let (Some(a), Some(b)) = (&path_opt, &ref_path)
                && same_file_path(a, b)
            {
                items.push(json!({ "path": path_opt, "skipped": "reference" }));
                continue;
            }
            let Some(m) = smart_match(&reference, &img.histogram_proxy, &meta.recipe, opts) else {
                failed += 1;
                items.push(json!({ "path": path_opt, "error": "Too few usable midtone samples." }));
                continue;
            };
            let before = meta.recipe.clone();
            if let Err(e) = m
                .patch
                .apply_to(&mut meta.recipe, Some([img.width, img.height]))
            {
                failed += 1;
                items.push(json!({ "path": path_opt, "error": e.to_string() }));
                continue;
            }
            meta.recipe = meta.recipe.sanitized();
            let diffs = recipe_field_diffs(&before, &meta.recipe);
            if !diffs.is_empty() {
                meta.recipe.preset_name = None;
            }
            let mut live_updated = false;
            if !dry_run && !diffs.is_empty() {
                if is_active && !self.host.allows_live_edits() {
                    failed += 1;
                    items.push(json!({ "path": path_opt, "error": "LIVE_CANVAS_DISABLED" }));
                    continue;
                }
                let summary = format!("MCP ({agent_name}): Smart Adjustments");
                if let Some(path) = &path_opt {
                    meta.push_history(
                        EditActor::Agent {
                            name: agent_name.clone(),
                            job_id: None,
                        },
                        summary.clone(),
                        diffs.clone(),
                        Some(before.clone()),
                    );
                    if let Err(e) = meta.save_sidecar(path) {
                        failed += 1;
                        items.push(json!({ "path": path_opt, "error": e.to_string() }));
                        continue;
                    }
                }
                if is_active {
                    match self.host.apply_live_recipe(
                        path_opt.as_deref(),
                        meta.recipe.clone(),
                        summary,
                    ) {
                        Ok(applied) => live_updated = applied,
                        Err(e) => {
                            failed += 1;
                            items.push(json!({ "path": path_opt, "error": e }));
                            continue;
                        }
                    }
                }
            }
            items.push(json!({
                "path": path_opt,
                "live_gui_updated": live_updated,
                "exposure": { "before": m.exposure_before, "after": m.exposure_after },
                "temperature": { "before": m.temperature_before, "after": m.temperature_after },
                "tint": { "before": m.tint_before, "after": m.tint_after },
                "wb_kelvin": temperature_to_kelvin(meta.recipe.temperature),
                "residual_ev": m.residual_ev,
                "residual_balance": m.residual_balance,
                "clamped": m.clamped,
                "changed": diffs,
            }));
        }

        tool_ok(
            json!({
                "ok": failed == 0,
                "dry_run": dry_run,
                "reference": {
                    "path": ref_path,
                    "ev_rel_18pct": reference.ev_rel_18pct,
                    "neutral_balance": reference.neutral_balance,
                    "samples": reference.samples,
                },
                "total": items.len(),
                "failed": failed,
                "items": items,
            }),
            None,
            None,
        )
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::{Value, json};

    use super::MAX_SMART_TARGETS;
    use crate::protocol::JsonRpcRequest;
    use crate::{HeadlessHostBridge, McpService};
    use darkrune_core::{DevelopRecipe, PhotoMeta};
    use darkrune_decode::{ExportFormat, ExportOptions, export_image_with_options};

    fn write_png(path: &std::path::Path, exposure: f32) {
        let img = darkrune_decode::generate_demo_hdr_scene(192, 128);
        let recipe = DevelopRecipe {
            exposure,
            ..DevelopRecipe::default()
        };
        let opts = ExportOptions {
            format: ExportFormat::Png8,
            max_edge: None,
            respect_crop: false,
            output_sharpen: 0.0,
            ..ExportOptions::default()
        };
        export_image_with_options(&img, &recipe, path, &opts).expect("png");
    }

    fn call(svc: &McpService, args: Value) -> Value {
        svc.handle_request(&JsonRpcRequest {
            jsonrpc: "2.0".to_owned(),
            id: Some(json!(1)),
            method: "tools/call".to_owned(),
            params: Some(json!({ "name": "darkrune_smart_adjust", "arguments": args })),
        })
        .expect("response")["result"]
            .clone()
    }

    #[test]
    fn smart_adjust_tool_matches_and_validates() {
        let dir = std::env::temp_dir().join(format!("darkrune_mcp_smart_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let reference = dir.join("ref.png");
        let bright = dir.join("bright.png");
        write_png(&reference, 0.0);
        write_png(&bright, 1.2);
        let svc = McpService::new(Arc::new(HeadlessHostBridge));
        let (r, b) = (reference.to_str().unwrap(), bright.to_str().unwrap());

        let dry = call(
            &svc,
            json!({ "reference": r, "targets": [b, r], "wb": true, "dry_run": true }),
        );
        assert_eq!(dry["isError"], false, "{dry}");
        assert_eq!(dry["structuredContent"]["items"][1]["skipped"], "reference");
        assert!(PhotoMeta::load_sidecar(&bright).unwrap().is_none());

        let res = call(&svc, json!({ "reference": r, "targets": [b] }));
        assert_eq!(res["structuredContent"]["failed"], 0, "{res}");
        let meta = PhotoMeta::load_sidecar(&bright).unwrap().expect("sidecar");
        assert!(
            meta.recipe.exposure < -0.4,
            "exposure {}",
            meta.recipe.exposure
        );
        assert_eq!(meta.history.len(), 1);

        // Untrusted-input bounds.
        let many: Vec<&str> = std::iter::repeat_n(b, MAX_SMART_TARGETS + 1).collect();
        assert_eq!(
            call(&svc, json!({ "reference": r, "targets": many }))["isError"],
            true
        );
        assert_eq!(
            call(
                &svc,
                json!({ "reference": r, "targets": [b], "max_delta": -1 })
            )["isError"],
            true
        );
        assert_eq!(
            call(&svc, json!({ "reference": r, "exposure": false }))["isError"],
            true
        );
        // No active GUI canvas → missing reference is an error, not a silent no-op.
        assert_eq!(call(&svc, json!({ "targets": [b] }))["isError"], true);
        // Strict arguments (schema has `additionalProperties: false`): unknown keys and
        // mistyped flags fail loudly instead of silently writing sidecars.
        assert_eq!(
            call(&svc, json!({ "reference": r, "targets": [b], "bogus": 1 }))["isError"],
            true
        );
        let before = std::fs::read(bright.with_file_name("bright.png.darkrune-edit.json")).ok();
        assert_eq!(
            call(
                &svc,
                json!({ "reference": r, "targets": [b], "dry_run": "true" })
            )["isError"],
            true
        );
        assert_eq!(
            std::fs::read(bright.with_file_name("bright.png.darkrune-edit.json")).ok(),
            before
        );
        assert_eq!(
            call(&svc, json!({ "reference": 7, "targets": [b] }))["isError"],
            true
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn write_rotated_grid(path: &std::path::Path, w: u32, h: u32, deg: f32) {
        use half::f16;
        let (s, c) = deg.to_radians().sin_cos();
        let mut px = vec![f16::from_f32(0.0); (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let (dx, dy) = (
                    x as f32 + 0.5 - w as f32 / 2.0,
                    y as f32 + 0.5 - h as f32 / 2.0,
                );
                let (gx, gy) = (dx * c - dy * s, dx * s + dy * c);
                let on = |v: f32| ((v / 40.0).rem_euclid(1.0) * 40.0 - 20.0).abs() > 18.5;
                let inside = gx.abs() < w as f32 * 0.42 && gy.abs() < h as f32 * 0.42;
                let v = if inside && (on(gx) || on(gy)) {
                    0.7
                } else {
                    0.06
                };
                let i = ((y * w + x) * 4) as usize;
                for k in 0..3 {
                    px[i + k] = f16::from_f32(v);
                }
                px[i + 3] = f16::from_f32(1.0);
            }
        }
        let img = darkrune_decode::LinearImage {
            width: w,
            height: h,
            rgba16f: px,
            histogram_proxy: Vec::new(),
            display_name: "grid".to_owned(),
            source_path: None,
            format_label: "test".to_owned(),
            exif: None,
            camera_calibration: None,
        };
        let opts = ExportOptions {
            format: ExportFormat::Png8,
            max_edge: None,
            respect_crop: false,
            output_sharpen: 0.0,
            ..ExportOptions::default()
        };
        export_image_with_options(&img, &DevelopRecipe::default(), path, &opts).expect("png");
    }

    fn edit(svc: &McpService, args: Value) -> Value {
        svc.handle_request(&JsonRpcRequest {
            jsonrpc: "2.0".to_owned(),
            id: Some(json!(2)),
            method: "tools/call".to_owned(),
            params: Some(json!({ "name": "darkrune_edit_photo", "arguments": args })),
        })
        .expect("response")["result"]
            .clone()
    }

    #[test]
    fn edit_photo_auto_rotate_and_configurable_all() {
        let dir = std::env::temp_dir().join(format!("darkrune_mcp_auto_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let photo = dir.join("tilted.png");
        write_rotated_grid(&photo, 480, 320, -3.0);
        let svc = McpService::new(Arc::new(HeadlessHostBridge));
        let p = photo.to_str().unwrap();

        let res = edit(&svc, json!({ "path": p, "auto": ["rotate"] }));
        assert_eq!(res["isError"], false, "{res}");
        assert_eq!(res["structuredContent"]["auto"]["applied"][0], "rotate");
        let meta = PhotoMeta::load_sidecar(&photo).unwrap().expect("sidecar");
        assert!(
            (meta.recipe.geometry.straighten_deg + 3.0).abs() < 0.4,
            "straighten {}",
            meta.recipe.geometry.straighten_deg
        );

        let res = edit(
            &svc,
            json!({ "path": p, "auto": ["all"], "auto_tools": ["levels"], "dry_run": true }),
        );
        assert_eq!(
            res["structuredContent"]["auto"]["applied"],
            json!(["levels"]),
            "{res}"
        );

        let res = edit(
            &svc,
            json!({ "path": p, "auto": ["dehaze"], "dry_run": true }),
        );
        assert_eq!(res["isError"], false, "{res}");
        let d = res["structuredContent"]["auto"]["dehaze"]["dehaze"]
            .as_f64()
            .expect("dehaze estimate");
        assert!((0.0..=1.0).contains(&d), "{res}");
        let res = edit(&svc, json!({ "path": p, "auto": ["ca"], "dry_run": true }));
        assert_eq!(res["isError"], false, "{res}");
        let auto = &res["structuredContent"]["auto"];
        assert!(
            auto["ca"]["chromatic_aberration"].is_number() || auto["skipped"][0][0] == "ca",
            "{res}"
        );

        assert_eq!(
            edit(&svc, json!({ "path": p, "auto": ["bogus"] }))["isError"],
            true
        );
        assert_eq!(
            edit(&svc, json!({ "path": p, "auto": "all" }))["isError"],
            true
        );
        let many = vec!["wb"; 17];
        assert_eq!(
            edit(&svc, json!({ "path": p, "auto": many }))["isError"],
            true
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn edit_photo_levels_pick_validates_and_applies() {
        let dir = std::env::temp_dir().join(format!("darkrune_mcp_levels_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let photo = dir.join("grid.png");
        write_rotated_grid(&photo, 480, 320, 0.0);
        let svc = McpService::new(Arc::new(HeadlessHostBridge));
        let p = photo.to_str().unwrap();
        let res = edit(
            &svc,
            json!({ "path": p, "levels_pick": { "black": [0.03, 0.03], "white": [0.5, 0.3], "target_white": 0.97 } }),
        );
        assert_eq!(res["isError"], false, "{res}");
        let meta = PhotoMeta::load_sidecar(&photo).unwrap().expect("sidecar");
        assert!(meta.recipe.levels.in_white > meta.recipe.levels.in_black + 0.2);
        assert!((meta.recipe.levels.out_white - 0.97).abs() < 1e-4);
        for bad in [
            json!({ "black": [2.0, 0.1] }),
            json!({ "black": [0.1] }),
            json!({ "white": [0.5, 0.3], "channel": "lab" }),
            json!({ "white": [0.5, 0.3], "target_white": 0.1 }),
            json!({ "white": [0.5, 0.3], "bogus": 1 }),
            json!({}),
            json!("black"),
        ] {
            let r = edit(&svc, json!({ "path": p, "levels_pick": bad }));
            assert_eq!(r["isError"], true, "{bad} → {r}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
