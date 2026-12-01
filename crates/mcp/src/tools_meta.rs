//! MCP `darkrune_metadata` tool: IPTC fields, hierarchical keywords, Copy Metadata, XMP sync.
//!
//! All inputs are untrusted: argument keys are allow-listed, path counts / string sizes are
//! capped, paths must be existing supported photos without `..` components, and only
//! `.darkrune-edit.json` / `<stem>.xmp` sidecars are ever written (never the photo).

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use darkrune_core::xmp::{load_xmp_sidecar, photo_meta_from_xmp};
use darkrune_core::{
    EditActor, MetaCopyOptions, MetaPatch, MetaWriteOptions, PhotoMeta, apply_meta_patch_to_file,
    copy_patch_from, iptc_schema_json,
};
use darkrune_decode::is_supported_photo;
use serde_json::{Value, json};

use crate::protocol::{ToolAnnotations, ToolDef, tool_err, tool_ok};
use crate::tools::McpHostBridge;

/// Maximum photos accepted per `darkrune_metadata` call.
pub const MAX_META_PATHS: usize = 500;
const MAX_STRING_BYTES: usize = 16 * 1024;

const ALLOWED_ARGS: &[&str] = &[
    "action",
    "path",
    "paths",
    "set",
    "keywords",
    "add_keywords",
    "remove_keywords",
    "clear_keywords",
    "source",
    "fields",
    "merge_keywords",
    "skip_empty",
    "copy_keywords",
    "xmp",
    "xmp_overwrite",
    "dry_run",
    "agent",
];

fn validate_photo_path(raw: &str) -> Result<PathBuf, Value> {
    if raw.len() > 4096 || raw.contains('\0') {
        return Err(tool_err("VALIDATION_ERROR", "Invalid path.", None));
    }
    let p = PathBuf::from(raw);
    if p.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(tool_err(
            "VALIDATION_ERROR",
            format!("Path traversal (`..`) is not allowed: {raw}"),
            None,
        ));
    }
    match std::fs::symlink_metadata(&p) {
        Ok(md) if md.file_type().is_file() => {}
        Ok(_) => {
            return Err(tool_err(
                "VALIDATION_ERROR",
                format!("Not a regular file: {raw}"),
                None,
            ));
        }
        Err(_) => {
            return Err(tool_err(
                "INPUT_NOT_FOUND",
                format!("Not found: {raw}"),
                None,
            ));
        }
    }
    if !is_supported_photo(&p) {
        return Err(tool_err(
            "VALIDATION_ERROR",
            format!("Unsupported photo format: {raw}"),
            None,
        ));
    }
    Ok(p)
}

fn string_list(args: &Value, key: &str) -> Result<Vec<String>, Value> {
    let Some(v) = args.get(key) else {
        return Ok(Vec::new());
    };
    let Some(arr) = v.as_array() else {
        return Err(tool_err(
            "VALIDATION_ERROR",
            format!("`{key}` must be an array of strings."),
            None,
        ));
    };
    if arr.len() > darkrune_core::metadata::MAX_PATCH_ENTRIES {
        return Err(tool_err(
            "VALIDATION_ERROR",
            format!("`{key}` has too many entries."),
            None,
        ));
    }
    arr.iter()
        .map(|x| match x.as_str() {
            Some(s) if s.len() <= MAX_STRING_BYTES => Ok(s.to_owned()),
            _ => Err(tool_err(
                "VALIDATION_ERROR",
                format!("`{key}` entries must be strings <= 16 KiB."),
                None,
            )),
        })
        .collect()
}

fn opt_bool(args: &Value, key: &str) -> Result<bool, Value> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(tool_err(
            "VALIDATION_ERROR",
            format!("`{key}` must be a boolean."),
            None,
        )),
    }
}

/// Resolves explicit `path` / `paths`, or falls back to the photo open in the GUI.
fn resolve_targets(host: &dyn McpHostBridge, args: &Value) -> Result<(Vec<PathBuf>, bool), Value> {
    let mut raw: Vec<String> = string_list(args, "paths")?;
    if let Some(p) = args.get("path") {
        match p.as_str() {
            Some(s) if !s.is_empty() => raw.push(s.to_owned()),
            Some(_) => {}
            None => {
                return Err(tool_err(
                    "VALIDATION_ERROR",
                    "`path` must be a string.",
                    None,
                ));
            }
        }
    }
    if raw.len() > MAX_META_PATHS {
        return Err(tool_err(
            "VALIDATION_ERROR",
            format!("At most {MAX_META_PATHS} paths per call."),
            None,
        ));
    }
    if raw.is_empty() {
        let Some(active) = host.active_canvas().and_then(|c| c.source_path) else {
            return Err(tool_err(
                "VALIDATION_ERROR",
                "Missing `path`/`paths` and no on-disk photo is open in Darkrune.",
                None,
            ));
        };
        return Ok((vec![active], true));
    }
    let mut out = Vec::with_capacity(raw.len());
    for r in &raw {
        out.push(validate_photo_path(r)?);
    }
    out.dedup();
    Ok((out, false))
}

fn load_lenient(path: &Path) -> Result<PhotoMeta, Value> {
    match PhotoMeta::load_sidecar(path) {
        Ok(Some(m)) => Ok(m),
        Ok(None) => Ok(load_xmp_sidecar(path)
            .ok()
            .flatten()
            .map(photo_meta_from_xmp)
            .unwrap_or_default()),
        Err(e) => Err(tool_err(
            "SIDECAR_CORRUPT",
            format!("Corrupt sidecar for '{}': {e}", path.display()),
            None,
        )),
    }
}

fn build_patch(args: &Value) -> Result<MetaPatch, Value> {
    let mut patch = MetaPatch::default();
    if let Some(set) = args.get("set") {
        let Some(obj) = set.as_object() else {
            return Err(tool_err(
                "VALIDATION_ERROR",
                "`set` must be an object of field → string.",
                None,
            ));
        };
        let mut map = BTreeMap::new();
        for (k, v) in obj {
            let Some(s) = v.as_str().filter(|s| s.len() <= MAX_STRING_BYTES) else {
                return Err(tool_err(
                    "VALIDATION_ERROR",
                    format!("`set.{k}` must be a string <= 16 KiB."),
                    None,
                ));
            };
            let Some(f) = darkrune_core::find_iptc_field(k) else {
                return Err(tool_err(
                    "UNKNOWN_FIELD",
                    format!("Unknown metadata field '{k}'."),
                    Some("Call `darkrune_metadata` with `action: \"schema\"` for valid field ids."),
                ));
            };
            map.insert(f.id.to_owned(), s.to_owned());
        }
        patch.set = map;
    }
    if args.get("keywords").is_some() {
        patch.keywords = Some(string_list(args, "keywords")?);
    }
    patch.add_keywords = string_list(args, "add_keywords")?;
    patch.remove_keywords = string_list(args, "remove_keywords")?;
    patch.clear_keywords = opt_bool(args, "clear_keywords")?;
    patch
        .validate()
        .map_err(|e| tool_err("VALIDATION_ERROR", e.to_string(), None))?;
    Ok(patch)
}

/// Executes `darkrune_metadata`.
pub fn tool_metadata(host: &dyn McpHostBridge, args: &Value) -> Value {
    if let Some(obj) = args.as_object() {
        for key in obj.keys() {
            if !ALLOWED_ARGS.contains(&key.as_str()) {
                return tool_err(
                    "UNKNOWN_ARGUMENT",
                    format!("Unknown argument '{key}' on darkrune_metadata."),
                    None,
                );
            }
        }
    } else {
        return tool_err("VALIDATION_ERROR", "Arguments must be an object.", None);
    }
    let action = match args.get("action") {
        None | Some(Value::Null) => "get",
        Some(Value::String(a)) => a.as_str(),
        Some(_) => {
            return tool_err("VALIDATION_ERROR", "`action` must be a string.", None);
        }
    };
    if action == "schema" {
        return tool_ok(
            json!({ "ok": true, "schema": iptc_schema_json() }),
            None,
            None,
        );
    }
    let (targets, is_live) = match resolve_targets(host, args) {
        Ok(t) => t,
        Err(e) => return e,
    };
    let dry_run = match opt_bool(args, "dry_run") {
        Ok(b) => b,
        Err(e) => return e,
    };
    let agent = args
        .get("agent")
        .and_then(Value::as_str)
        .map(|s| darkrune_core::metadata::sanitize_meta_text(s, 64, false))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "mcp".to_owned());

    match action {
        "get" | "list_keywords" => {
            let mut items = Vec::new();
            let mut counts: BTreeMap<String, usize> = BTreeMap::new();
            for p in &targets {
                let meta = match load_lenient(p) {
                    Ok(m) => m,
                    Err(e) => return e,
                };
                for k in meta.iptc.hierarchical_keywords_expanded() {
                    *counts.entry(k).or_default() += 1;
                }
                items.push(json!({
                    "path": p,
                    "rating": meta.rating,
                    "flag": meta.flag,
                    "color_tag": meta.color_tag,
                    "revision": meta.revision,
                    "metadata": meta.iptc.to_json(),
                }));
            }
            let kw: Vec<Value> = counts
                .iter()
                .map(|(k, c)| json!({ "keyword": k, "count": c }))
                .collect();
            if action == "list_keywords" {
                tool_ok(
                    json!({ "ok": true, "photos": targets.len(), "keywords": kw }),
                    None,
                    None,
                )
            } else {
                tool_ok(
                    json!({ "ok": true, "count": items.len(), "items": items }),
                    None,
                    None,
                )
            }
        }
        "set" | "add_keywords" | "remove_keywords" | "copy" | "write_xmp" => {
            if is_live && !host.allows_live_edits() && !dry_run {
                return tool_err(
                    "LIVE_EDITS_DISABLED",
                    "Live canvas edits are disabled in Darkrune Settings → Agent & MCP.",
                    Some("Pass an explicit `path` or enable live edits."),
                );
            }
            let patch = match action {
                "copy" => {
                    let Some(src_raw) = args.get("source").and_then(Value::as_str) else {
                        return tool_err(
                            "VALIDATION_ERROR",
                            "`copy` requires `source` photo path.",
                            None,
                        );
                    };
                    let src = match validate_photo_path(src_raw) {
                        Ok(p) => p,
                        Err(e) => return e,
                    };
                    let src_meta = match load_lenient(&src) {
                        Ok(m) => m,
                        Err(e) => return e,
                    };
                    let fields = match string_list(args, "fields") {
                        Ok(f) => f,
                        Err(e) => return e,
                    };
                    let copy_kw = match args.get("copy_keywords") {
                        None => true,
                        Some(_) => match opt_bool(args, "copy_keywords") {
                            Ok(b) => b,
                            Err(e) => return e,
                        },
                    };
                    let (merge, skip) = match (
                        opt_bool(args, "merge_keywords"),
                        opt_bool(args, "skip_empty"),
                    ) {
                        (Ok(a), Ok(b)) => (a, b),
                        (Err(e), _) | (_, Err(e)) => return e,
                    };
                    match copy_patch_from(
                        &src_meta.iptc,
                        &MetaCopyOptions {
                            fields: (!fields.is_empty()).then_some(fields),
                            keywords: copy_kw,
                            merge_keywords: merge,
                            skip_empty: skip,
                        },
                    ) {
                        Ok(p) => p,
                        Err(e) => return tool_err("VALIDATION_ERROR", e.to_string(), None),
                    }
                }
                "write_xmp" => MetaPatch::default(),
                _ => match build_patch(args) {
                    Ok(mut p) => {
                        if action == "add_keywords" && p.add_keywords.is_empty() {
                            p.add_keywords = p.keywords.take().unwrap_or_default();
                        }
                        if action == "remove_keywords" && p.remove_keywords.is_empty() {
                            p.remove_keywords = p.keywords.take().unwrap_or_default();
                        }
                        p
                    }
                    Err(e) => return e,
                },
            };
            let (write_xmp, xmp_overwrite) =
                match (opt_bool(args, "xmp"), opt_bool(args, "xmp_overwrite")) {
                    (Ok(a), Ok(b)) => (a || action == "write_xmp", b),
                    (Err(e), _) | (_, Err(e)) => return e,
                };
            let source_path = args
                .get("source")
                .and_then(Value::as_str)
                .map(PathBuf::from);
            let mut items = Vec::new();
            let mut changed = 0usize;
            let mut live_updated = false;
            for p in &targets {
                if action == "copy" && source_path.as_deref() == Some(p.as_path()) {
                    continue;
                }
                let res = match apply_meta_patch_to_file(
                    p,
                    &patch,
                    EditActor::Agent {
                        name: agent.clone(),
                        job_id: None,
                    },
                    MetaWriteOptions {
                        dry_run,
                        write_xmp,
                        xmp_overwrite_foreign: xmp_overwrite,
                    },
                ) {
                    Ok(r) => r,
                    Err(e) => {
                        return tool_err(
                            "META_WRITE_FAILED",
                            format!("{}: {e}", p.display()),
                            None,
                        );
                    }
                };
                if !res.diffs.is_empty() {
                    changed += 1;
                    if !dry_run {
                        live_updated |= host.apply_live_metadata(p).unwrap_or(false);
                    }
                }
                items.push(json!({
                    "path": p,
                    "changed": !res.diffs.is_empty(),
                    "diffs": res.diffs,
                    "revision": res.meta.revision,
                    "xmp": res.xmp,
                    "metadata": res.meta.iptc.to_json(),
                }));
            }
            host.on_activity("darkrune_metadata", true);
            tool_ok(
                json!({
                    "ok": true,
                    "action": action,
                    "dry_run": dry_run,
                    "count": items.len(),
                    "changed": changed,
                    "live_gui_updated": live_updated,
                    "items": items,
                }),
                None,
                None,
            )
        }
        other => tool_err(
            "VALIDATION_ERROR",
            format!("Unknown `action` '{other}'."),
            Some(
                "Valid: schema, get, set, add_keywords, remove_keywords, list_keywords, copy, write_xmp",
            ),
        ),
    }
}

/// MCP tool descriptor for `darkrune_metadata`.
pub fn metadata_tool_def() -> ToolDef {
    ToolDef {
        name: "darkrune_metadata",
        title: "IPTC Metadata, Keywords & XMP",
        description: "Read and edit IPTC descriptive metadata (title, headline, caption, creator, creator_job_title, copyright, credit, source, usage_terms, city, state, country, job_id, instructions) and hierarchical keywords (`Places|Europe|Paris`) stored in `.darkrune-edit.json` sidecars; batch over `paths` (<= 500), Copy Metadata from a `source` photo, list keyword counts, and opt-in `<stem>.xmp` sidecar sync (`xmp: true`; refuses to overwrite another app's XMP unless `xmp_overwrite: true`). Never modifies the photo. Omit `path` to target the photo open in the GUI.",
        input_schema: json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["schema", "get", "set", "add_keywords", "remove_keywords", "list_keywords", "copy", "write_xmp"],
                    "default": "get"
                },
                "path": { "type": "string" },
                "paths": { "type": "array", "items": { "type": "string" }, "maxItems": MAX_META_PATHS },
                "set": {
                    "type": "object",
                    "description": "Field id → value (empty string clears). Ids: title, headline, caption, creator, creator_job_title, copyright, credit, source, usage_terms, city, state, country, job_id, instructions.",
                    "additionalProperties": { "type": "string" }
                },
                "keywords": { "type": "array", "items": { "type": "string" }, "description": "Replace the keyword list (or the keywords to add/remove for the keyword actions)." },
                "add_keywords": { "type": "array", "items": { "type": "string" } },
                "remove_keywords": { "type": "array", "items": { "type": "string" }, "description": "Exact path, hierarchy prefix (removes descendants), or bare leaf name." },
                "clear_keywords": { "type": "boolean", "default": false },
                "source": { "type": "string", "description": "Source photo for `action: \"copy\"`." },
                "fields": { "type": "array", "items": { "type": "string" }, "description": "Restrict `copy` to these field ids." },
                "copy_keywords": { "type": "boolean", "default": true },
                "merge_keywords": { "type": "boolean", "default": false },
                "skip_empty": { "type": "boolean", "default": false },
                "xmp": { "type": "boolean", "default": false, "description": "Also write `<stem>.xmp` sidecars." },
                "xmp_overwrite": { "type": "boolean", "default": false },
                "dry_run": { "type": "boolean", "default": false },
                "agent": { "type": "string", "description": "Agent name recorded in provenance history." }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::HeadlessHostBridge;

    fn tmpdir(tag: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("darkrune_mcp_meta_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn set_get_keywords_copy_and_xmp() {
        let d = tmpdir("flow");
        let a = d.join("a.jpg");
        let b = d.join("b.jpg");
        std::fs::write(&a, b"jpeg-a").unwrap();
        std::fs::write(&b, b"jpeg-b").unwrap();
        let host = HeadlessHostBridge;

        let r = tool_metadata(
            &host,
            &json!({
                "action": "set",
                "path": a.to_str().unwrap(),
                "set": { "title": "Hello\u{0007}", "author": "Ada" },
                "add_keywords": ["Places|Europe|Paris", "Travel"]
            }),
        );
        assert_ne!(r["isError"], json!(true), "{r}");
        let meta = PhotoMeta::load_sidecar(&a).unwrap().unwrap();
        assert_eq!(meta.iptc.title, "Hello");
        assert_eq!(meta.iptc.creator, "Ada");
        assert_eq!(meta.revision, 1);
        assert_eq!(meta.history.len(), 1);

        let r = tool_metadata(
            &host,
            &json!({ "action": "remove_keywords", "path": a.to_str().unwrap(), "keywords": ["travel"] }),
        );
        assert_ne!(r["isError"], json!(true), "{r}");
        let meta = PhotoMeta::load_sidecar(&a).unwrap().unwrap();
        assert_eq!(meta.iptc.keywords, vec!["Places|Europe|Paris"]);
        assert_eq!(meta.revision, 2);

        let r = tool_metadata(
            &host,
            &json!({ "action": "copy", "source": a.to_str().unwrap(), "paths": [b.to_str().unwrap()], "xmp": true }),
        );
        assert_ne!(r["isError"], json!(true), "{r}");
        let mb = PhotoMeta::load_sidecar(&b).unwrap().unwrap();
        assert_eq!(mb.iptc.title, "Hello");
        assert!(d.join("b.xmp").is_file());
        assert_eq!(std::fs::read(&b).unwrap(), b"jpeg-b");

        let r = tool_metadata(
            &host,
            &json!({ "action": "list_keywords", "paths": [a.to_str().unwrap(), b.to_str().unwrap()] }),
        );
        let kws = r["structuredContent"]["keywords"].as_array().unwrap();
        assert!(
            kws.iter()
                .any(|k| k["keyword"] == "Places" && k["count"] == 2)
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn rejects_untrusted_inputs() {
        let d = tmpdir("bad");
        let a = d.join("a.jpg");
        std::fs::write(&a, b"x").unwrap();
        let host = HeadlessHostBridge;
        let is_err = |v: Value| v.get("isError").and_then(Value::as_bool) == Some(true);
        assert!(is_err(tool_metadata(&host, &json!({ "bogus": 1 }))));
        assert!(is_err(tool_metadata(
            &host,
            &json!({ "action": "set", "path": a.to_str().unwrap(), "set": { "exposure": "1" } })
        )));
        let trav = format!(
            "{}/../{}/a.jpg",
            d.display(),
            d.file_name().unwrap().to_string_lossy()
        );
        assert!(is_err(tool_metadata(
            &host,
            &json!({ "action": "get", "path": trav })
        )));
        assert!(is_err(tool_metadata(
            &host,
            &json!({ "action": "set", "path": d.join("a.darkrune-edit.json").to_str().unwrap(), "set": {"title": "x"} })
        )));
        let many: Vec<String> = (0..600).map(|_| a.to_string_lossy().into_owned()).collect();
        assert!(is_err(tool_metadata(
            &host,
            &json!({ "action": "get", "paths": many })
        )));
        // No path and headless → error.
        assert!(is_err(tool_metadata(&host, &json!({ "action": "get" }))));
        // Dry run writes nothing.
        let r = tool_metadata(
            &host,
            &json!({ "action": "set", "path": a.to_str().unwrap(), "set": {"title": "x"}, "dry_run": true }),
        );
        assert_ne!(r["isError"], json!(true), "{r}");
        assert!(PhotoMeta::load_sidecar(&a).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&d);
    }
}

/// Executes `darkrune_batch_rename` (dry-run unless `apply: true`).
pub fn tool_batch_rename(host: &dyn McpHostBridge, args: &Value) -> Value {
    use darkrune_decode::rename::{RenameError, apply_batch_rename, plan_batch_rename};
    const ALLOWED: &[&str] = &["paths", "path", "template", "start", "apply"];
    let Some(obj) = args.as_object() else {
        return tool_err("VALIDATION_ERROR", "Arguments must be an object.", None);
    };
    for key in obj.keys() {
        if !ALLOWED.contains(&key.as_str()) {
            return tool_err(
                "UNKNOWN_ARGUMENT",
                format!("Unknown argument '{key}' on darkrune_batch_rename."),
                None,
            );
        }
    }
    let Some(template) = args
        .get("template")
        .and_then(Value::as_str)
        .filter(|t| !t.trim().is_empty() && t.len() <= 256)
    else {
        return tool_err(
            "VALIDATION_ERROR",
            "`template` is required (non-empty, <= 256 bytes).",
            None,
        );
    };
    let start = match args.get("start") {
        None => 1,
        Some(v) => match v.as_u64() {
            Some(n) if n <= 1_000_000 => n as usize,
            _ => {
                return tool_err(
                    "VALIDATION_ERROR",
                    "`start` must be an integer in 0..=1000000.",
                    None,
                );
            }
        },
    };
    let apply = match opt_bool(args, "apply") {
        Ok(b) => b,
        Err(e) => return e,
    };
    let (targets, is_live) = match resolve_targets(host, args) {
        Ok(t) => t,
        Err(e) => return e,
    };
    if is_live && apply && !host.allows_live_edits() {
        return tool_err(
            "LIVE_EDITS_DISABLED",
            "Live canvas edits are disabled in Darkrune Settings → Agent & MCP.",
            Some("Pass explicit `path`/`paths` or enable live edits."),
        );
    }
    let code = |e: &RenameError| match e {
        RenameError::DestinationExists(_) | RenameError::DuplicateDestination(_) => {
            "RENAME_COLLISION"
        }
        RenameError::Io { .. } => "IO_ERROR",
        _ => "VALIDATION_ERROR",
    };
    let plan = match plan_batch_rename(&targets, template, start) {
        Ok(p) => p,
        Err(e) => {
            return tool_err(
                code(&e),
                e.to_string(),
                Some("Add `{Counter}` or another distinguishing token to the template."),
            );
        }
    };
    let mut renamed = 0;
    if apply {
        renamed = match apply_batch_rename(&plan) {
            Ok(n) => n,
            Err(e) => return tool_err(code(&e), e.to_string(), None),
        };
        let pairs: Vec<(PathBuf, PathBuf)> = plan
            .iter()
            .flat_map(|g| g.moves.iter())
            .filter(|m| m.kind == "photo" && m.from != m.to)
            .map(|m| (m.from.clone(), m.to.clone()))
            .collect();
        let _ = host.on_photos_renamed(&pairs);
    }
    host.on_activity("darkrune_batch_rename", true);
    tool_ok(
        json!({
            "ok": true,
            "applied": apply,
            "groups": plan.len(),
            "renamed": renamed,
            "plan": plan,
        }),
        None,
        None,
    )
}

/// MCP tool descriptor for `darkrune_batch_rename`.
pub fn batch_rename_tool_def() -> ToolDef {
    ToolDef {
        name: "darkrune_batch_rename",
        title: "Batch Rename Photos",
        description: "Capture One-style Batch Rename. Expands `template` per photo with Dynamic Naming tokens ({ImageName}, {Counter}, {Date}, {Camera}, {Lens}, {ISO}, {Variant}) and IPTC tokens ({Title}, {Headline}, {Creator}, {Copyright}, {Credit}, {City}, {State}, {Country}, {JobID}, {Keyword}, {Rating}, {ColorTag}). Dry-run preview by default; pass `apply: true` to execute. Files stay in their folder, RAW+JPEG same-stem pairs and `.darkrune-edit.json` / `.xmp` sidecars move together, and any collision aborts the plan (never overwrites).",
        input_schema: json!({
            "type": "object",
            "required": ["template"],
            "additionalProperties": false,
            "properties": {
                "template": { "type": "string", "maxLength": 256 },
                "path": { "type": "string" },
                "paths": { "type": "array", "items": { "type": "string" }, "maxItems": MAX_META_PATHS },
                "start": { "type": "integer", "minimum": 0, "maximum": 1000000, "default": 1 },
                "apply": { "type": "boolean", "default": false }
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
mod rename_tests {
    use super::*;
    use crate::tools::HeadlessHostBridge;

    #[test]
    fn rename_dry_run_then_apply() {
        let d = std::env::temp_dir().join(format!("darkrune_mcp_rename_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let a = d.join("a.jpg");
        std::fs::write(&a, b"a").unwrap();
        let host = HeadlessHostBridge;
        let args =
            json!({ "paths": [a.to_str().unwrap()], "template": "Trip_{Counter}", "start": 7 });
        let r = tool_batch_rename(&host, &args);
        assert_ne!(r["isError"], json!(true), "{r}");
        assert!(a.is_file(), "dry-run must not rename");
        let mut args = args;
        args["apply"] = json!(true);
        let r = tool_batch_rename(&host, &args);
        assert_ne!(r["isError"], json!(true), "{r}");
        assert!(d.join("Trip_0007.jpg").is_file());
        // Collision on second run (a.jpg gone → not found).
        let r = tool_batch_rename(&host, &args);
        assert_eq!(r["isError"], json!(true));
        let r = tool_batch_rename(&host, &json!({ "template": "", "paths": [] }));
        assert_eq!(r["isError"], json!(true));
        let _ = std::fs::remove_dir_all(&d);
    }

    struct LockedLiveHost(PathBuf);
    impl McpHostBridge for LockedLiveHost {
        fn allows_live_edits(&self) -> bool {
            false
        }
        fn active_canvas(&self) -> Option<crate::ActiveCanvasSnapshot> {
            Some(crate::ActiveCanvasSnapshot {
                display_name: "live.jpg".to_owned(),
                source_path: Some(self.0.clone()),
                image: std::sync::Arc::new(darkrune_decode::generate_demo_hdr_scene(8, 8)),
                is_working_proxy: false,
                native_dims: None,
                recipe: darkrune_core::DevelopRecipe::default(),
                rating: 0,
                flag: darkrune_core::CullFlag::None,
                color_tag: darkrune_core::ColorTag::None,
                demo_mode: false,
                folder: None,
                catalog_len: 1,
            })
        }
    }

    #[test]
    fn rename_of_live_photo_respects_live_edits_toggle() {
        let d =
            std::env::temp_dir().join(format!("darkrune_mcp_rename_live_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let a = d.join("live.jpg");
        std::fs::write(&a, b"a").unwrap();
        let host = LockedLiveHost(a.clone());
        // Dry-run preview of the open photo is still allowed.
        let r = tool_batch_rename(&host, &json!({ "template": "X_{Counter}" }));
        assert_ne!(r["isError"], json!(true), "{r}");
        let r = tool_batch_rename(&host, &json!({ "template": "X_{Counter}", "apply": true }));
        assert_eq!(r["isError"], json!(true), "{r}");
        assert!(
            a.is_file(),
            "live photo must not be renamed while live edits are off"
        );
        let _ = std::fs::remove_dir_all(&d);
    }
}

/// Maximum photos scanned per `darkrune_albums` call.
const MAX_ALBUM_SCAN: usize = 20_000;

fn validate_folder(args: &Value) -> Result<PathBuf, Value> {
    let Some(raw) = args.get("folder").and_then(Value::as_str) else {
        return Err(tool_err("VALIDATION_ERROR", "`folder` is required.", None));
    };
    if raw.is_empty() || raw.len() > 4096 || raw.contains('\0') {
        return Err(tool_err("VALIDATION_ERROR", "Invalid `folder`.", None));
    }
    let p = PathBuf::from(raw);
    if p.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(tool_err(
            "VALIDATION_ERROR",
            "Path traversal (`..`) is not allowed in `folder`.",
            None,
        ));
    }
    match std::fs::symlink_metadata(&p) {
        Ok(md) if md.file_type().is_dir() => Ok(p),
        _ => Err(tool_err(
            "INPUT_NOT_FOUND",
            format!("Folder not found (or is a symlink): {raw}"),
            None,
        )),
    }
}

/// Executes `darkrune_albums` (faceted counts + Smart Albums).
pub fn tool_albums(host: &dyn McpHostBridge, args: &Value) -> Value {
    use darkrune_core::albums::{
        SessionSettings, SmartAlbum, album_rule_schema_json, compute_facets,
    };
    use darkrune_decode::facets::{album_members, photo_facts_many};
    const ALLOWED: &[&str] = &["action", "folder", "recursive", "name", "album"];
    let Some(obj) = args.as_object() else {
        return tool_err("VALIDATION_ERROR", "Arguments must be an object.", None);
    };
    for key in obj.keys() {
        if !ALLOWED.contains(&key.as_str()) {
            return tool_err(
                "UNKNOWN_ARGUMENT",
                format!("Unknown argument '{key}' on darkrune_albums."),
                None,
            );
        }
    }
    let action = args.get("action").and_then(Value::as_str).unwrap_or("list");
    if action == "schema" {
        return tool_ok(
            json!({ "ok": true, "schema": album_rule_schema_json() }),
            None,
            None,
        );
    }
    let folder = match validate_folder(args) {
        Ok(f) => f,
        Err(e) => return e,
    };
    let recursive = match opt_bool(args, "recursive") {
        Ok(b) => b,
        Err(e) => return e,
    };
    let name = args
        .get("name")
        .and_then(Value::as_str)
        .filter(|n| n.len() <= 256)
        .map(str::to_owned);
    let mut settings = match SessionSettings::load(&folder) {
        Ok(s) => s,
        Err(e) => return tool_err("SESSION_FILE_INVALID", e.to_string(), None),
    };
    let scan = || -> Result<Vec<darkrune_core::albums::PhotoFacts>, Value> {
        let paths = darkrune_decode::scan_photo_folder_with_options(
            &folder,
            &darkrune_decode::ScanOptions {
                recursive,
                extensions: Vec::new(),
            },
        )
        .map_err(|e| tool_err("IO_ERROR", e.to_string(), None))?;
        if paths.len() > MAX_ALBUM_SCAN {
            return Err(tool_err(
                "VALIDATION_ERROR",
                format!("Folder has more than {MAX_ALBUM_SCAN} photos."),
                None,
            ));
        }
        Ok(photo_facts_many(&paths))
    };
    let result = match action {
        "facets" => {
            let mut facts = match scan() {
                Ok(f) => f,
                Err(e) => return e,
            };
            if let Some(n) = &name {
                let Some(album) = settings.find(n) else {
                    return tool_err("NOT_FOUND", format!("No Smart Album named '{n}'."), None);
                };
                facts.retain(|f| album.matches(f));
            }
            json!({ "ok": true, "facets": compute_facets(&facts) })
        }
        "list" => {
            let facts = if settings.smart_albums.is_empty() {
                Vec::new()
            } else {
                match scan() {
                    Ok(f) => f,
                    Err(e) => return e,
                }
            };
            let albums: Vec<Value> = settings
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
            json!({ "ok": true, "albums": albums })
        }
        "show" => {
            let Some(n) = &name else {
                return tool_err("VALIDATION_ERROR", "`show` requires `name`.", None);
            };
            let Some(album) = settings.find(n).cloned() else {
                return tool_err("NOT_FOUND", format!("No Smart Album named '{n}'."), None);
            };
            let facts = match scan() {
                Ok(f) => f,
                Err(e) => return e,
            };
            let members = album_members(&album, &facts);
            json!({ "ok": true, "album": album, "count": members.len(), "paths": members })
        }
        "save" => {
            let Some(raw) = args.get("album") else {
                return tool_err("VALIDATION_ERROR", "`save` requires `album`.", None);
            };
            let album: SmartAlbum = match serde_json::from_value(raw.clone()) {
                Ok(a) => a,
                Err(e) => {
                    return tool_err(
                        "VALIDATION_ERROR",
                        format!("Invalid album: {e}"),
                        Some(
                            "Call `darkrune_albums` with `action: \"schema\"` for the rule format.",
                        ),
                    );
                }
            };
            if let Err(e) = settings.upsert(&album) {
                return tool_err("VALIDATION_ERROR", e.to_string(), None);
            }
            if let Err(e) = settings.save(&folder) {
                return tool_err("IO_ERROR", e.to_string(), None);
            }
            json!({ "ok": true, "saved": album.validated().map(|a| a.name).unwrap_or_default() })
        }
        "delete" => {
            let Some(n) = &name else {
                return tool_err("VALIDATION_ERROR", "`delete` requires `name`.", None);
            };
            if !settings.remove(n) {
                return tool_err("NOT_FOUND", format!("No Smart Album named '{n}'."), None);
            }
            if let Err(e) = settings.save(&folder) {
                return tool_err("IO_ERROR", e.to_string(), None);
            }
            json!({ "ok": true, "deleted": n })
        }
        other => {
            return tool_err(
                "VALIDATION_ERROR",
                format!("Unknown `action` '{other}'."),
                Some("Valid: schema, facets, list, show, save, delete"),
            );
        }
    };
    host.on_activity("darkrune_albums", true);
    tool_ok(result, None, None)
}

/// MCP tool descriptor for `darkrune_albums`.
pub fn albums_tool_def() -> ToolDef {
    ToolDef {
        name: "darkrune_albums",
        title: "Faceted Filters & Smart Albums",
        description: "Faceted counts for a session folder (camera, lens, ISO bucket, capture month, orientation, rating, flag, color tag, ancestor-expanded keyword) and persisted Smart Albums (named all/any boolean rules over min_rating, rating, flag, color_tag, keyword, camera, lens, iso_at_least, iso_at_most, date, orientation, text) stored in `<folder>/.darkrune-session.json`. Actions: `schema`, `facets` (optionally within album `name`), `list`, `show` (member paths), `save` (`album` object), `delete`.",
        input_schema: json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "action": { "type": "string", "enum": ["schema", "facets", "list", "show", "save", "delete"], "default": "list" },
                "folder": { "type": "string", "description": "Session folder (no `..`, not a symlink)." },
                "recursive": { "type": "boolean", "default": false },
                "name": { "type": "string" },
                "album": {
                    "type": "object",
                    "description": "{\"name\": \"Best\", \"match_mode\": \"all\"|\"any\", \"rules\": [{\"field\": \"min_rating\", \"value\": 4}, {\"field\": \"keyword\", \"value\": \"Places|Paris\"}]}"
                }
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

#[cfg(test)]
mod album_tests {
    use super::*;
    use crate::tools::HeadlessHostBridge;

    #[test]
    fn albums_save_list_show_facets_delete() {
        let d = std::env::temp_dir().join(format!("darkrune_mcp_albums_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let a = d.join("a.png");
        let b = d.join("b.png");
        image::RgbImage::new(8, 4).save(&a).unwrap();
        image::RgbImage::new(8, 4).save(&b).unwrap();
        let mut meta = PhotoMeta {
            rating: 5,
            ..PhotoMeta::default()
        };
        meta.iptc.add_keyword("Places|Paris");
        meta.save_sidecar_in_place(&a).unwrap();
        let host = HeadlessHostBridge;
        let f = d.to_str().unwrap();
        let ok = |v: &Value| v["isError"] != json!(true);

        let r = tool_albums(
            &host,
            &json!({ "action": "save", "folder": f, "album": {
                "name": "Best", "rules": [{ "field": "min_rating", "value": 4 }, { "field": "keyword", "value": "Paris" }]
            }}),
        );
        assert!(ok(&r), "{r}");
        let r = tool_albums(&host, &json!({ "action": "list", "folder": f }));
        assert_eq!(
            r["structuredContent"]["albums"][0]["count"],
            json!(1),
            "{r}"
        );
        let r = tool_albums(
            &host,
            &json!({ "action": "show", "folder": f, "name": "best" }),
        );
        assert_eq!(r["structuredContent"]["count"], json!(1));
        let r = tool_albums(&host, &json!({ "action": "facets", "folder": f }));
        assert_eq!(r["structuredContent"]["facets"]["total"], json!(2));
        assert_eq!(
            r["structuredContent"]["facets"]["orientation"]["landscape"],
            json!(2)
        );
        // Invalid inputs.
        assert!(!ok(&tool_albums(
            &host,
            &json!({ "action": "save", "folder": f, "album": { "name": "x", "rules": [{ "field": "evil", "value": 1 }] } })
        )));
        assert!(!ok(&tool_albums(
            &host,
            &json!({ "action": "list", "folder": format!("{f}/../x") })
        )));
        assert!(!ok(&tool_albums(
            &host,
            &json!({ "action": "list", "folder": f, "extra": 1 })
        )));
        let r = tool_albums(
            &host,
            &json!({ "action": "delete", "folder": f, "name": "Best" }),
        );
        assert!(ok(&r));
        let _ = std::fs::remove_dir_all(&d);
    }
}
