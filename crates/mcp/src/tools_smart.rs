//! MCP `rune_smart_adjust` — Capture One-style Smart Adjustments (match exposure / WB of
//! target photos to a reference photo). Child module of `tools` so it shares the proxy cache,
//! target resolution (live GUI canvas aware), and sidecar provenance rules.

use rune_editor_core::smart::{SmartAdjustOptions, smart_match, smart_reference};
use serde_json::{Value, json};

use super::*;

/// Maximum number of targets per `rune_smart_adjust` call (untrusted-input bound).
pub(crate) const MAX_SMART_TARGETS: usize = 64;

pub(crate) fn smart_tool_definition() -> ToolDef {
    ToolDef {
        name: "rune_smart_adjust",
        title: "Smart Adjustments (Match Exposure & White Balance to Reference)",
        description: "Capture One-style Smart Adjustments: measures the developed perceptual brightness (trimmed-mean log luminance on midtones) and neutral balance (grey-world/white-patch hybrid) of a `reference` photo and solves `exposure` (and with `wb: true` also `temperature`/`tint`) for each target so it matches. Omit `reference` to use the active GUI photo; omit `targets` to adjust the active GUI photo. Writes `.rune-edit.json` sidecars with history (or updates the live canvas with Cmd+Z undo); `dry_run: true` only reports.",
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

impl McpService {
    pub(crate) fn tool_smart_adjust(&self, args: &Value) -> Value {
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
    use rune_editor_core::{DevelopRecipe, PhotoMeta};
    use rune_editor_decode::{ExportFormat, ExportOptions, export_image_with_options};

    fn write_png(path: &std::path::Path, exposure: f32) {
        let img = rune_editor_decode::generate_demo_hdr_scene(192, 128);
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
            params: Some(json!({ "name": "rune_smart_adjust", "arguments": args })),
        })
        .expect("response")["result"]
            .clone()
    }

    #[test]
    fn smart_adjust_tool_matches_and_validates() {
        let dir = std::env::temp_dir().join(format!("rune_mcp_smart_{}", std::process::id()));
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
        let _ = std::fs::remove_dir_all(&dir);
    }
}
