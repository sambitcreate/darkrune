//! MCP `darkrune_cull_assist` — AI-assisted culling (sharpness / motion / clipping / closed eyes,
//! sort and dry-run-by-default auto-reject) and Auto Dust Removal (`detect_dust`, `copy_dust`)
//! as `dust-*` Spot Heal stamps. Child module of `tools` so it shares target resolution (live
//! GUI canvas aware) and sidecar provenance rules.

use darkrune_core::cull_score::{CullScore, DEFAULT_REJECT_THRESHOLD, sort_by_sharpness};
use darkrune_core::dust::{
    DEFAULT_SENSITIVITY, DUST_EDGE, DustOptions, dust_stamps, merge_dust_into_heal_spots,
};
use darkrune_decode::cull_assist::{detect_dust_in_image, score_image, score_photo};
use serde_json::{Value, json};

use super::*;

/// Maximum photos per `darkrune_cull_assist` call (untrusted-input bound).
pub(crate) const MAX_ASSIST_TARGETS: usize = 64;

pub(crate) fn assist_tool_definition() -> ToolDef {
    ToolDef {
        name: "darkrune_cull_assist",
        title: "AI Assisted Review & Auto Dust Removal",
        description: "Capture One-style AI culling and dust removal. `action: \"score\"` returns per-photo focus sharpness (0–100, peak-tile variance of Laplacian on a 768 px preview), subject sharpness inside Apple Vision face boxes, motion-blur hint, clipped highlight/shadow %, and closed-eyes detection (eye aspect ratio from Vision face landmarks; `face_detection: \"unavailable\"` off macOS). `sort: \"sharpness\"` orders sharpest first. `action: \"auto_reject\"` flags frames below `threshold` (default 25; `include_eyes_closed` optional) as Reject — DRY RUN unless `dry_run: false`. `action: \"detect_dust\"` finds sensor-dust spots and adds them as `dust-*` Spot Heal stamps (replacing previous `dust-*` stamps, keeping manual ones; `dry_run: true` only reports). `action: \"copy_dust\"` copies `from`'s `dust-*` stamps to `targets`. Omit `path`/`paths`/`from` to use the active GUI photo (live canvas, Cmd+Z undo).",
        input_schema: json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["action"],
            "properties": {
                "action": { "type": "string", "enum": ["score", "auto_reject", "detect_dust", "copy_dust"] },
                "paths": { "type": "array", "items": { "type": "string" }, "maxItems": MAX_ASSIST_TARGETS, "description": "Photos to score / auto-reject (default: active GUI photo)." },
                "path": { "type": "string", "description": "Photo for `detect_dust` (default: active GUI photo)." },
                "sort": { "type": "string", "enum": ["input", "sharpness"], "default": "input" },
                "threshold": { "type": "number", "minimum": 0.0, "maximum": 100.0, "default": DEFAULT_REJECT_THRESHOLD },
                "include_eyes_closed": { "type": "boolean", "default": false },
                "sensitivity": { "type": "number", "minimum": 0.0, "maximum": 1.0, "default": DEFAULT_SENSITIVITY },
                "max_spots": { "type": "integer", "minimum": 1, "maximum": MAX_HEAL_SPOTS },
                "from": { "type": "string", "description": "`copy_dust` source photo (default: active GUI photo)." },
                "targets": { "type": "array", "items": { "type": "string" }, "maxItems": MAX_ASSIST_TARGETS },
                "dry_run": { "type": "boolean", "description": "Default `true` for `auto_reject`, `false` for `detect_dust`/`copy_dust`." },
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

fn str_list(args: &Value, key: &str) -> Result<Option<Vec<String>>, Value> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(items)) => {
            if items.is_empty() || items.len() > MAX_ASSIST_TARGETS {
                return Err(tool_err(
                    "VALIDATION_ERROR",
                    format!("`{key}` must contain 1..={MAX_ASSIST_TARGETS} paths."),
                    None,
                ));
            }
            items
                .iter()
                .map(|v| {
                    v.as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .ok_or_else(|| {
                            tool_err(
                                "VALIDATION_ERROR",
                                format!("Every `{key}` entry must be a non-empty path string."),
                                None,
                            )
                        })
                })
                .collect::<Result<Vec<_>, _>>()
                .map(Some)
        }
        Some(_) => Err(tool_err(
            "VALIDATION_ERROR",
            format!("`{key}` must be an array of path strings."),
            None,
        )),
    }
}

fn num_in(args: &Value, key: &str, lo: f64, hi: f64, default: f64) -> Result<f64, Value> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => match v.as_f64() {
            Some(f) if f.is_finite() && (lo..=hi).contains(&f) => Ok(f),
            _ => Err(tool_err(
                "VALIDATION_ERROR",
                format!("`{key}` must be a number within {lo}..={hi}."),
                None,
            )),
        },
    }
}

fn score_item(path: Option<&Path>, s: &CullScore) -> Value {
    json!({
        "path": path,
        "sharpness": s.sharpness,
        "effective_sharpness": s.effective_sharpness(),
        "badges": s.badges(),
        "score": s,
    })
}

impl McpService {
    pub(crate) fn tool_cull_assist(&self, args: &Value) -> Value {
        const ALLOWED: &[&str] = &[
            "action",
            "paths",
            "path",
            "sort",
            "threshold",
            "include_eyes_closed",
            "sensitivity",
            "max_spots",
            "from",
            "targets",
            "dry_run",
            "agent",
        ];
        if let Some(obj) = args.as_object() {
            for key in obj.keys() {
                if !ALLOWED.contains(&key.as_str()) {
                    return tool_err(
                        "UNKNOWN_ARGUMENT",
                        format!("Unknown argument '{key}' on darkrune_cull_assist."),
                        None,
                    );
                }
            }
        }
        let agent: String = args
            .get("agent")
            .and_then(Value::as_str)
            .unwrap_or("mcp-agent")
            .chars()
            .take(64)
            .collect();
        match args.get("action").and_then(Value::as_str) {
            Some("score") => self.assist_score(args, false),
            Some("auto_reject") => self.assist_score(args, true),
            Some("detect_dust") => self.assist_detect_dust(args, &agent),
            Some("copy_dust") => self.assist_copy_dust(args, &agent),
            _ => tool_err(
                "VALIDATION_ERROR",
                "`action` must be one of: score, auto_reject, detect_dust, copy_dust.",
                None,
            ),
        }
    }

    fn assist_score(&self, args: &Value, reject: bool) -> Value {
        let sort_sharp = match args.get("sort").and_then(Value::as_str).unwrap_or("input") {
            "sharpness" => true,
            "input" => false,
            other => {
                return tool_err(
                    "VALIDATION_ERROR",
                    format!("Unknown sort '{other}'. Valid: input, sharpness."),
                    None,
                );
            }
        };
        let threshold = match num_in(
            args,
            "threshold",
            0.0,
            100.0,
            DEFAULT_REJECT_THRESHOLD as f64,
        ) {
            Ok(t) => t as f32,
            Err(e) => return e,
        };
        let eyes = args
            .get("include_eyes_closed")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let dry_run = args.get("dry_run").and_then(Value::as_bool).unwrap_or(true);
        let paths = match str_list(args, "paths") {
            Ok(p) => p,
            Err(e) => return e,
        };

        // (path, is_active, score | error)
        let mut rows: Vec<(Option<PathBuf>, bool, Result<CullScore, String>)> = Vec::new();
        match paths {
            None => {
                let Some(snap) = self.host.active_canvas() else {
                    return tool_err(
                        "MISSING_PATH",
                        "No `paths` provided and no active GUI photo canvas is connected.",
                        None,
                    );
                };
                let res = score_image(&snap.image).ok_or_else(|| "Image too small".to_owned());
                rows.push((snap.source_path.clone(), true, res));
            }
            Some(list) => {
                let active = self.host.active_canvas();
                for p in list {
                    let path = PathBuf::from(&p);
                    if !path.exists() {
                        rows.push((Some(path), false, Err("INPUT_NOT_FOUND".to_owned())));
                        continue;
                    }
                    let is_active = active
                        .as_ref()
                        .and_then(|s| s.source_path.as_deref())
                        .is_some_and(|a| same_file_path(a, &path));
                    let res = score_photo(&path);
                    rows.push((
                        Some(path),
                        is_active,
                        res.score.ok_or_else(|| res.error.unwrap_or_default()),
                    ));
                }
            }
        }
        let mut order: Vec<usize> = (0..rows.len()).collect();
        if sort_sharp {
            let refs: Vec<Option<&CullScore>> = rows.iter().map(|r| r.2.as_ref().ok()).collect();
            order = sort_by_sharpness(&refs);
        }

        let mut items = Vec::with_capacity(rows.len());
        let mut candidates = Vec::new();
        let mut rejected = 0usize;
        let mut failed = 0usize;
        for &i in &order {
            let (path, is_active, res) = &rows[i];
            let s = match res {
                Ok(s) => s,
                Err(e) => {
                    failed += 1;
                    items.push(json!({ "path": path, "error": e }));
                    continue;
                }
            };
            let mut item = score_item(path.as_deref(), s);
            if reject && s.should_reject(threshold, eyes) {
                item["reject_candidate"] = json!(true);
                candidates.push(json!(path));
                if !dry_run {
                    // Already-rejected sidecars are left untouched (no revision bump, not
                    // counted), matching `dr cull --score --auto-reject-below --apply`.
                    let mut already = false;
                    if let Some(p) = path {
                        match PhotoMeta::load_sidecar(p) {
                            Ok(m) => {
                                let mut meta = m.unwrap_or_default();
                                already = meta.flag == CullFlag::Reject;
                                meta.flag = CullFlag::Reject;
                                if !already && let Err(e) = meta.save_sidecar_in_place(p) {
                                    failed += 1;
                                    item["error"] = json!(e.to_string());
                                    items.push(item);
                                    continue;
                                }
                            }
                            Err(e) => {
                                failed += 1;
                                item["error"] = json!(format!("SIDECAR_CORRUPT: {e}"));
                                items.push(item);
                                continue;
                            }
                        }
                    }
                    let live_result = if *is_active || path.is_none() {
                        self.host.apply_live_cull(
                            path.as_deref(),
                            None,
                            Some(CullFlag::Reject),
                            None,
                        )
                    } else {
                        Ok(false)
                    };
                    let live = matches!(live_result, Ok(true));
                    if path.is_none() && !live {
                        // A path-less active canvas has no sidecar: the live GUI update is the
                        // only write, so a failed or refused bridge call means nothing changed.
                        failed += 1;
                        item["error"] = json!(match live_result {
                            Err(e) => format!("LIVE_GUI_UPDATE_FAILED: {e}"),
                            Ok(_) =>
                                "LIVE_GUI_UPDATE_FAILED: the GUI did not apply the Reject flag"
                                    .to_owned(),
                        });
                        item["live_gui_updated"] = json!(false);
                        items.push(item);
                        continue;
                    }
                    item["flag"] = json!(CullFlag::Reject);
                    item["live_gui_updated"] = json!(live);
                    rejected += usize::from(!already);
                }
            }
            items.push(item);
        }
        let mut data = json!({
            "ok": failed == 0,
            "action": if reject { "auto_reject" } else { "score" },
            "sort": if sort_sharp { "sharpness" } else { "input" },
            "face_detector_available": darkrune_decode::vision_faces::is_available(),
            "total": items.len(),
            "failed": failed,
            "items": items,
        });
        if reject {
            data["auto_reject"] = json!({
                "threshold": threshold,
                "include_eyes_closed": eyes,
                "dry_run": dry_run,
                "candidates": candidates,
                "rejected": rejected,
            });
        }
        tool_ok(data, None, None)
    }

    /// Persists a heal-stamp change (sidecar + history, and the live canvas when active).
    fn assist_commit_heal(
        &self,
        path_opt: Option<&Path>,
        is_active: bool,
        meta: &mut PhotoMeta,
        before: DevelopRecipe,
        summary: String,
        agent: &str,
    ) -> Result<(Value, bool), Value> {
        meta.recipe = std::mem::take(&mut meta.recipe).sanitized();
        let diffs = recipe_field_diffs(&before, &meta.recipe);
        if diffs.is_empty() {
            return Ok((json!([]), false));
        }
        meta.recipe.preset_name = None;
        if is_active && !self.host.allows_live_edits() {
            return Err(tool_err(
                "LIVE_CANVAS_DISABLED",
                "Live MCP canvas edits are disabled in Settings → Agent & MCP.",
                None,
            ));
        }
        if let Some(path) = path_opt {
            meta.push_history(
                EditActor::Agent {
                    name: agent.to_owned(),
                    job_id: None,
                },
                summary.clone(),
                diffs.clone(),
                Some(before),
            );
            meta.save_sidecar(path)
                .map_err(|e| tool_err("IO_ERROR", e.to_string(), None))?;
        }
        let mut live = false;
        if is_active {
            live = self
                .host
                .apply_live_recipe(path_opt, meta.recipe.clone(), summary)
                .map_err(|e| tool_err("LIVE_CANVAS_ERROR", e, None))?;
        }
        Ok((json!(diffs), live))
    }

    fn assist_detect_dust(&self, args: &Value, agent: &str) -> Value {
        let sensitivity = match num_in(args, "sensitivity", 0.0, 1.0, DEFAULT_SENSITIVITY as f64) {
            Ok(v) => v as f32,
            Err(e) => return e,
        };
        let max_spots = match num_in(args, "max_spots", 1.0, MAX_HEAL_SPOTS as f64, 16.0) {
            Ok(v) => v as usize,
            Err(e) => return e,
        };
        let dry_run = args
            .get("dry_run")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let target = match args.get("path").and_then(Value::as_str) {
            Some(p) => json!({ "path": p }),
            None => json!({}),
        };
        let (path_opt, img, mut meta, is_active) = match self.resolve_target(&target, DUST_EDGE) {
            Ok(v) => v,
            Err(e) => return e,
        };
        let dust = detect_dust_in_image(
            &img,
            DustOptions {
                sensitivity,
                max_spots,
            },
        );
        let stamps: Vec<_> = dust
            .iter()
            .enumerate()
            .map(|(i, d)| d.to_heal_spot(i + 1))
            .collect();
        let before = meta.recipe.clone();
        let (merged, added) = merge_dust_into_heal_spots(&meta.recipe.heal_spots, &stamps);
        meta.recipe.heal_spots = merged;
        let (changed, live) = if dry_run {
            (json!(recipe_field_diffs(&before, &meta.recipe)), false)
        } else {
            match self.assist_commit_heal(
                path_opt.as_deref(),
                is_active,
                &mut meta,
                before,
                format!("MCP ({agent}): Remove Dust ({added} spots)"),
                agent,
            ) {
                Ok(v) => v,
                Err(e) => return e,
            }
        };
        tool_ok(
            json!({
                "ok": true,
                "action": "detect_dust",
                "path": path_opt,
                "dry_run": dry_run,
                "sensitivity": sensitivity,
                "detected": dust,
                "added": added,
                "heal_spot_count": meta.recipe.heal_spots.len(),
                "heal_spots": meta.recipe.heal_spots,
                "changed": changed,
                "live_gui_updated": live,
            }),
            None,
            None,
        )
    }

    fn assist_copy_dust(&self, args: &Value, agent: &str) -> Value {
        let dry_run = args
            .get("dry_run")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let targets = match str_list(args, "targets") {
            Ok(Some(t)) => t,
            Ok(None) => {
                return tool_err("VALIDATION_ERROR", "`targets` is required.", None);
            }
            Err(e) => return e,
        };
        let from = match args.get("from").and_then(Value::as_str) {
            Some(p) => json!({ "path": p }),
            None => json!({}),
        };
        let (from_path, _, from_meta, _) = match self.resolve_target(&from, 320) {
            Ok(v) => v,
            Err(e) => return e,
        };
        let stamps = dust_stamps(&from_meta.recipe.heal_spots);
        if stamps.is_empty() {
            return tool_err(
                "VALIDATION_ERROR",
                "Source photo has no `dust-*` heal stamps; run `detect_dust` on it first.",
                None,
            );
        }
        let mut items = Vec::with_capacity(targets.len());
        let mut failed = 0usize;
        for t in &targets {
            let tp = PathBuf::from(t);
            if let Some(f) = &from_path
                && same_file_path(f, &tp)
            {
                items.push(json!({ "path": tp, "skipped": "source" }));
                continue;
            }
            if !tp.exists() {
                failed += 1;
                items.push(json!({ "path": tp, "error": "INPUT_NOT_FOUND" }));
                continue;
            }
            let active = self.host.active_canvas();
            let is_active = active
                .as_ref()
                .and_then(|s| s.source_path.as_deref())
                .is_some_and(|a| same_file_path(a, &tp));
            let mut meta = match PhotoMeta::load_sidecar(&tp) {
                Ok(m) => m.unwrap_or_default(),
                Err(e) => {
                    failed += 1;
                    items.push(json!({ "path": tp, "error": format!("SIDECAR_CORRUPT: {e}") }));
                    continue;
                }
            };
            if is_active && let Some(snap) = active {
                meta.recipe = snap.recipe;
            }
            let before = meta.recipe.clone();
            let (merged, added) = merge_dust_into_heal_spots(&meta.recipe.heal_spots, &stamps);
            meta.recipe.heal_spots = merged;
            if dry_run {
                items.push(json!({ "path": tp, "added": added, "dry_run": true }));
                continue;
            }
            match self.assist_commit_heal(
                Some(&tp),
                is_active,
                &mut meta,
                before,
                format!("MCP ({agent}): Copy dust spots ({added})"),
                agent,
            ) {
                Ok((changed, live)) => items.push(json!({
                    "path": tp,
                    "added": added,
                    "heal_spot_count": meta.recipe.heal_spots.len(),
                    "changed": changed,
                    "live_gui_updated": live,
                })),
                Err(e) => {
                    failed += 1;
                    items.push(json!({ "path": tp, "error": e["structuredContent"] }));
                }
            }
        }
        tool_ok(
            json!({
                "ok": failed == 0,
                "action": "copy_dust",
                "from": from_path,
                "dry_run": dry_run,
                "stamps": stamps,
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

    use crate::protocol::JsonRpcRequest;
    use crate::{HeadlessHostBridge, McpService};
    use darkrune_core::PhotoMeta;

    fn call(svc: &McpService, args: Value) -> Value {
        svc.handle_request(&JsonRpcRequest {
            jsonrpc: "2.0".to_owned(),
            id: Some(json!(1)),
            method: "tools/call".to_owned(),
            params: Some(json!({ "name": "darkrune_cull_assist", "arguments": args })),
        })
        .expect("response")["result"]
            .clone()
    }

    fn write_sky(path: &std::path::Path, dust: bool) {
        image::RgbImage::from_fn(900, 600, |x, y| {
            let mut v = 0.35 + 0.4 * x as f32 / 900.0;
            if dust {
                let d2 = (x as f32 - 400.0).powi(2) + (y as f32 - 300.0).powi(2);
                v *= 1.0 - 0.08 * (-d2 / (2.0 * 4.0f32.powi(2))).exp();
            }
            let g = (v.powf(1.0 / 2.2) * 255.0).round() as u8;
            image::Rgb([g, g, g])
        })
        .save(path)
        .unwrap();
    }

    #[test]
    fn score_dust_and_copy_roundtrip_with_safe_defaults() {
        let dir = std::env::temp_dir().join(format!("darkrune-mcp-assist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        write_sky(&a, true);
        write_sky(&b, false);
        let svc = McpService::new(Arc::new(HeadlessHostBridge));

        // Unknown args and oversized lists are rejected.
        let bad = call(&svc, json!({ "action": "score", "paths": [a], "bogus": 1 }));
        assert_eq!(bad["isError"], true);
        let many: Vec<String> = (0..65).map(|i| format!("/tmp/{i}.png")).collect();
        assert_eq!(
            call(&svc, json!({ "action": "score", "paths": many }))["isError"],
            true
        );
        let thr = call(
            &svc,
            json!({ "action": "auto_reject", "paths": [a], "threshold": 500 }),
        );
        assert_eq!(thr["isError"], true);

        // Smooth sky scores as blurry; auto_reject defaults to a dry run.
        let r = call(
            &svc,
            json!({ "action": "auto_reject", "paths": [a, b], "sort": "sharpness" }),
        );
        let d = &r["structuredContent"];
        assert_eq!(d["auto_reject"]["dry_run"], true, "{r}");
        assert_eq!(d["auto_reject"]["candidates"].as_array().unwrap().len(), 2);
        assert!(PhotoMeta::load_sidecar(&a).unwrap().is_none());

        // Dust detection writes one `dust-1` heal stamp with history.
        let r = call(&svc, json!({ "action": "detect_dust", "path": a }));
        assert_eq!(r["structuredContent"]["added"], 1, "{r}");
        let meta = PhotoMeta::load_sidecar(&a).unwrap().unwrap();
        assert_eq!(meta.recipe.heal_spots.len(), 1);
        assert_eq!(meta.recipe.heal_spots[0].id, "dust-1");
        assert!(!meta.history.is_empty());

        // Copy to b (dry run first, then for real).
        let r = call(
            &svc,
            json!({ "action": "copy_dust", "from": a, "targets": [b], "dry_run": true }),
        );
        assert_eq!(r["structuredContent"]["items"][0]["added"], 1);
        assert!(PhotoMeta::load_sidecar(&b).unwrap().is_none());
        let r = call(
            &svc,
            json!({ "action": "copy_dust", "from": a, "targets": [b, a] }),
        );
        assert_eq!(
            r["structuredContent"]["items"][1]["skipped"], "source",
            "{r}"
        );
        let mb = PhotoMeta::load_sidecar(&b).unwrap().unwrap();
        assert_eq!(mb.recipe.heal_spots, meta.recipe.heal_spots);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn auto_reject_pathless_canvas_counts_only_when_live_update_applies() {
        use crate::{ActiveCanvasSnapshot, McpHostBridge};
        use darkrune_core::{ColorTag, CullFlag, DevelopRecipe};

        struct PathlessHost {
            image: Arc<darkrune_decode::LinearImage>,
            live: Result<bool, String>,
        }
        impl McpHostBridge for PathlessHost {
            fn active_canvas(&self) -> Option<ActiveCanvasSnapshot> {
                Some(ActiveCanvasSnapshot {
                    display_name: "Untitled".to_owned(),
                    source_path: None,
                    image: self.image.clone(),
                    is_working_proxy: false,
                    native_dims: None,
                    recipe: DevelopRecipe::default(),
                    rating: 0,
                    flag: CullFlag::None,
                    color_tag: ColorTag::None,
                    demo_mode: true,
                    folder: None,
                    catalog_len: 1,
                })
            }
            fn apply_live_cull(
                &self,
                _target: Option<&std::path::Path>,
                _rating: Option<u8>,
                _flag: Option<CullFlag>,
                _color_tag: Option<ColorTag>,
            ) -> Result<bool, String> {
                self.live.clone()
            }
        }

        let dir =
            std::env::temp_dir().join(format!("darkrune-mcp-pathless-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sky = dir.join("sky.png");
        write_sky(&sky, false);
        let image = Arc::new(darkrune_decode::load_file(&sky).unwrap());
        let args = json!({ "action": "auto_reject", "dry_run": false });

        for live in [Err("bridge closed".to_owned()), Ok(false)] {
            let svc = McpService::new(Arc::new(PathlessHost {
                image: image.clone(),
                live,
            }));
            let r = call(&svc, args.clone());
            let d = &r["structuredContent"];
            assert_eq!(d["auto_reject"]["rejected"], 0, "{r}");
            assert_eq!(d["failed"], 1, "{r}");
            assert_eq!(d["ok"], false, "{r}");
            assert!(
                d["items"][0]["error"]
                    .as_str()
                    .unwrap()
                    .starts_with("LIVE_GUI_UPDATE_FAILED"),
                "{r}"
            );
        }

        let svc = McpService::new(Arc::new(PathlessHost {
            image,
            live: Ok(true),
        }));
        let r = call(&svc, args);
        assert_eq!(r["structuredContent"]["auto_reject"]["rejected"], 1, "{r}");
        assert_eq!(r["structuredContent"]["items"][0]["live_gui_updated"], true);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn auto_reject_is_idempotent_like_dr_cull() {
        let dir = std::env::temp_dir().join(format!("darkrune-mcp-reject-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.png");
        write_sky(&a, false);
        let svc = McpService::new(Arc::new(HeadlessHostBridge));
        let args = json!({ "action": "auto_reject", "paths": [a], "dry_run": false });

        let r = call(&svc, args.clone());
        assert_eq!(r["structuredContent"]["auto_reject"]["rejected"], 1, "{r}");
        let m1 = PhotoMeta::load_sidecar(&a).unwrap().unwrap();
        assert_eq!(m1.flag, darkrune_core::CullFlag::Reject);

        // Already rejected: nothing to write, nothing counted (matches `dr cull --apply`).
        let r = call(&svc, args);
        assert_eq!(r["structuredContent"]["auto_reject"]["rejected"], 0, "{r}");
        let m2 = PhotoMeta::load_sidecar(&a).unwrap().unwrap();
        assert_eq!(
            m2.revision, m1.revision,
            "no-op must not bump the sidecar revision"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
