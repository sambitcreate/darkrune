//! `darkrune_manage_workflow` Session Template actions (`session_template_list|show|save|delete`)
//! and `session_init` with a `template` argument.
//!
//! All inputs are untrusted: argument keys are allow-listed per action, strings are size-capped,
//! `dir` follows exactly the same rules as plain `session_init` (non-empty, no NUL, no `..`,
//! not a symlink or existing file), template names are slug-validated, saves default to
//! `overwrite: false`, and session creation never overwrites existing folders or files.

use std::path::{Component, Path, PathBuf};

use darkrune_core::session_template::{
    SessionTemplate, create_session_from_template_at, delete_session_template_in_dir,
    list_session_templates_in_dir, load_session_template_in_dir, save_session_template_in_dir,
    save_template_from_session,
};
use serde_json::{Value, json};

use crate::protocol::{tool_err, tool_ok};

const MAX_ARG_BYTES: usize = 4096;

/// Returns `Some(result)` when `args` is a Session Template request handled here, else `None`
/// so the caller continues with its existing `darkrune_manage_workflow` handling.
pub fn maybe_handle(args: &Value, templates_dir: &Path) -> Option<Value> {
    let action = args.get("action").and_then(Value::as_str)?;
    let is_tpl_init = action == "session_init" && args.get("template").is_some();
    if !action.starts_with("session_template_") && !is_tpl_init {
        return None;
    }
    Some(handle(action, args, templates_dir))
}

fn allowed_for(action: &str) -> Option<&'static [&'static str]> {
    Some(match action {
        "session_template_list" => &["action"],
        "session_template_show" | "session_template_delete" => &["action", "name"],
        "session_template_save" => &[
            "action",
            "name",
            "dir",
            "description",
            "default_style",
            "default_export_recipe",
            "naming_template",
            "creator",
            "copyright",
            "extra_folders",
            "overwrite",
        ],
        "session_init" => &["action", "dir", "template"],
        _ => return None,
    })
}

fn str_arg(args: &Value, key: &str, required: bool) -> Result<Option<String>, Value> {
    match args.get(key) {
        None | Some(Value::Null) if !required => Ok(None),
        Some(Value::String(s)) => {
            let s = s.trim();
            if s.is_empty() && required {
                return Err(tool_err(
                    "VALIDATION_ERROR",
                    format!("`{key}` must be a non-empty string."),
                    None,
                ));
            }
            if s.len() > MAX_ARG_BYTES || s.contains('\0') {
                return Err(tool_err(
                    "VALIDATION_ERROR",
                    format!("`{key}` is too long or contains NUL bytes."),
                    None,
                ));
            }
            Ok(Some(s.to_owned()).filter(|s| !s.is_empty()))
        }
        _ => Err(tool_err(
            "VALIDATION_ERROR",
            format!(
                "`{key}` must be a {}string.",
                if required { "non-empty " } else { "" }
            ),
            None,
        )),
    }
}

/// Same rules as plain `session_init`: non-empty, no NUL, no `..`, not a symlink / file.
fn validate_dir(args: &Value, must_exist: bool) -> Result<PathBuf, Value> {
    let dir = str_arg(args, "dir", true)?.unwrap_or_default();
    let p = PathBuf::from(&dir);
    if p.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(tool_err(
            "VALIDATION_ERROR",
            "`dir` must not contain parent-directory traversal (`..`).",
            None,
        ));
    }
    match std::fs::symlink_metadata(&p) {
        Ok(md) if md.file_type().is_symlink() || !md.is_dir() => Err(tool_err(
            "VALIDATION_ERROR",
            format!(
                "`dir` must not be a symlink or existing file: {}",
                p.display()
            ),
            None,
        )),
        Err(_) if must_exist => Err(tool_err(
            "INPUT_NOT_FOUND",
            format!("Session folder does not exist: {}", p.display()),
            None,
        )),
        _ => Ok(p),
    }
}

fn core_err(e: darkrune_core::CoreError) -> Value {
    match e {
        darkrune_core::CoreError::Validation(m) => tool_err("VALIDATION_ERROR", m, None),
        darkrune_core::CoreError::UnknownPreset(m) => tool_err(
            "INPUT_NOT_FOUND",
            format!("Unknown {m}"),
            Some("Use `action: \"session_template_list\"` to list templates."),
        ),
        darkrune_core::CoreError::Json(e) => tool_err(
            "VALIDATION_ERROR",
            format!("Invalid template JSON: {e}"),
            None,
        ),
        other => tool_err("IO_ERROR", other.to_string(), None),
    }
}

fn handle(action: &str, args: &Value, templates_dir: &Path) -> Value {
    let Some(obj) = args.as_object() else {
        return tool_err("VALIDATION_ERROR", "Arguments must be an object.", None);
    };
    let Some(allowed) = allowed_for(action) else {
        return tool_err(
            "VALIDATION_ERROR",
            format!("Unknown action '{action}'"),
            Some(
                "Valid template actions: session_template_list, session_template_show, session_template_save, session_template_delete, session_init (with `template`)",
            ),
        );
    };
    for key in obj.keys() {
        if !allowed.contains(&key.as_str()) {
            return tool_err(
                "UNKNOWN_ARGUMENT",
                format!("Unknown argument '{key}' for `{action}` on darkrune_manage_workflow."),
                None,
            );
        }
    }
    match run(action, args, templates_dir) {
        Ok(v) => tool_ok(v, None, None),
        Err(e) => e,
    }
}

fn run(action: &str, args: &Value, templates_dir: &Path) -> Result<Value, Value> {
    match action {
        "session_template_list" => {
            let list = list_session_templates_in_dir(templates_dir).map_err(core_err)?;
            Ok(json!({
                "ok": true,
                "action": action,
                "templates": list.iter().map(SessionTemplate::summary_json).collect::<Vec<_>>(),
            }))
        }
        "session_template_show" => {
            let name = str_arg(args, "name", true)?.unwrap_or_default();
            let t = load_session_template_in_dir(templates_dir, &name).map_err(core_err)?;
            Ok(json!({ "ok": true, "action": action, "template": t }))
        }
        "session_template_delete" => {
            let name = str_arg(args, "name", true)?.unwrap_or_default();
            let deleted = delete_session_template_in_dir(templates_dir, &name).map_err(core_err)?;
            if !deleted {
                return Err(tool_err(
                    "INPUT_NOT_FOUND",
                    format!("No session template named '{name}'"),
                    None,
                ));
            }
            Ok(json!({ "ok": true, "action": action, "name": name, "deleted": true }))
        }
        "session_template_save" => {
            let name = str_arg(args, "name", true)?.unwrap_or_default();
            let dir = validate_dir(args, true)?;
            let overwrite = match args.get("overwrite") {
                None | Some(Value::Null) => false,
                Some(Value::Bool(b)) => *b,
                _ => {
                    return Err(tool_err(
                        "VALIDATION_ERROR",
                        "`overwrite` must be a boolean.",
                        None,
                    ));
                }
            };
            let mut t = save_template_from_session(&dir, &name).map_err(core_err)?;
            if let Some(d) = str_arg(args, "description", false)? {
                t.description = d;
            }
            if let Some(s) = str_arg(args, "default_style", false)? {
                t.default_style = Some(s);
            }
            if let Some(s) = str_arg(args, "default_export_recipe", false)? {
                t.default_export_recipe = Some(s);
            }
            if let Some(s) = str_arg(args, "naming_template", false)? {
                t.naming_template = Some(s);
            }
            if let Some(s) = str_arg(args, "creator", false)? {
                t.default_iptc.creator = s;
            }
            if let Some(s) = str_arg(args, "copyright", false)? {
                t.default_iptc.copyright = s;
            }
            match args.get("extra_folders") {
                None | Some(Value::Null) => {}
                Some(Value::Array(items)) => {
                    if items.len() > darkrune_core::session_template::MAX_EXTRA_FOLDERS {
                        return Err(tool_err(
                            "VALIDATION_ERROR",
                            "Too many `extra_folders` (max 16).",
                            None,
                        ));
                    }
                    for it in items {
                        let Some(s) = it.as_str().filter(|s| s.len() <= MAX_ARG_BYTES) else {
                            return Err(tool_err(
                                "VALIDATION_ERROR",
                                "`extra_folders` must be an array of strings.",
                                None,
                            ));
                        };
                        if !t.extra_folders.iter().any(|x| x.eq_ignore_ascii_case(s)) {
                            t.extra_folders.push(s.to_owned());
                        }
                    }
                }
                _ => {
                    return Err(tool_err(
                        "VALIDATION_ERROR",
                        "`extra_folders` must be an array of strings.",
                        None,
                    ));
                }
            }
            let t = t.validated().map_err(core_err)?;
            let path =
                save_session_template_in_dir(templates_dir, &t, overwrite).map_err(core_err)?;
            Ok(json!({
                "ok": true,
                "action": action,
                "path": path,
                "template": t.summary_json(),
            }))
        }
        "session_init" => {
            let template = str_arg(args, "template", true)?.unwrap_or_default();
            let dir = validate_dir(args, false)?;
            let t = load_session_template_in_dir(templates_dir, &template).map_err(core_err)?;
            let rep = create_session_from_template_at(&dir, &t, false).map_err(core_err)?;
            let mut v = serde_json::to_value(&rep).unwrap_or_default();
            v["ok"] = json!(true);
            v["action"] = json!(action);
            Ok(v)
        }
        _ => Err(tool_err(
            "VALIDATION_ERROR",
            format!("Unknown action '{action}'"),
            None,
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let p = std::env::temp_dir().join(format!(
            "darkrune_mcp_tpl_{tag}_{}_{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn call(args: Value, dir: &Path) -> Value {
        maybe_handle(&args, dir).expect("handled")
    }

    #[test]
    fn mcp_session_template_actions_end_to_end() {
        let base = tmp("e2e");
        let tdir = base.join("templates");
        // Non-template actions pass through untouched.
        assert!(maybe_handle(&json!({ "action": "session_init", "dir": "/x" }), &tdir).is_none());
        assert!(maybe_handle(&json!({ "action": "style_list" }), &tdir).is_none());

        let src = base.join("src");
        let r = call(
            json!({ "action": "session_init", "dir": src, "template": "Default" }),
            &tdir,
        );
        assert_eq!(r["isError"], false, "{r}");
        std::fs::create_dir(src.join("Retouch")).unwrap();
        let mut settings = darkrune_core::albums::SessionSettings::default();
        settings
            .upsert(&darkrune_core::albums::SmartAlbum {
                name: "Five Stars".into(),
                match_mode: darkrune_core::albums::MatchMode::All,
                rules: vec![darkrune_core::albums::AlbumRule::MinRating(5)],
            })
            .unwrap();
        settings.save(&src).unwrap();

        let save = json!({
            "action": "session_template_save", "name": "Agency", "dir": src,
            "default_style": "warm-film", "creator": "Agent", "extra_folders": ["Proofs"]
        });
        let r = call(save.clone(), &tdir);
        assert_eq!(r["isError"], false, "{r}");
        // overwrite defaults to false.
        assert_eq!(call(save.clone(), &tdir)["isError"], true);
        let mut save_ow = save.clone();
        save_ow["overwrite"] = json!(true);
        assert_eq!(call(save_ow, &tdir)["isError"], false);

        let r = call(json!({ "action": "session_template_list" }), &tdir);
        let names: Vec<String> = r["structuredContent"]["templates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(names, vec!["Default".to_owned(), "Agency".to_owned()]);
        let r = call(
            json!({ "action": "session_template_show", "name": "agency" }),
            &tdir,
        );
        assert_eq!(
            r["structuredContent"]["template"]["default_iptc"]["creator"],
            "Agent"
        );

        let dst = base.join("dst");
        let r = call(
            json!({ "action": "session_init", "dir": dst, "template": "Agency" }),
            &tdir,
        );
        assert_eq!(r["isError"], false, "{r}");
        assert_eq!(r["structuredContent"]["smart_albums_seeded"], 1);
        for d in ["Capture", "Selects", "Output", "Trash", "Retouch", "Proofs"] {
            assert!(dst.join(d).is_dir(), "{d}");
        }

        // Strict validation.
        for bad in [
            json!({ "action": "session_init", "dir": "/tmp/../escape", "template": "Default" }),
            json!({ "action": "session_init", "dir": dst, "template": "../evil" }),
            json!({ "action": "session_init", "dir": dst, "template": "" }),
            json!({ "action": "session_init", "dir": dst, "template": 3 }),
            json!({ "action": "session_init", "dir": dst, "template": "Agency", "path": "x" }),
            json!({ "action": "session_template_save", "name": "X", "dir": base.join("missing") }),
            json!({ "action": "session_template_save", "name": "Default", "dir": src }),
            json!({ "action": "session_template_save", "name": "Y", "dir": src, "extra_folders": ["../up"] }),
            json!({ "action": "session_template_save", "name": "Y", "dir": src, "overwrite": "yes" }),
            json!({ "action": "session_template_delete", "name": "Default" }),
            json!({ "action": "session_template_delete", "name": "nope" }),
            json!({ "action": "session_template_bogus" }),
        ] {
            assert_eq!(call(bad.clone(), &tdir)["isError"], true, "{bad}");
        }
        let photo = src.join("Capture").join("a.jpg");
        std::fs::write(&photo, b"x").unwrap();
        assert_eq!(
            call(
                json!({ "action": "session_init", "dir": photo, "template": "Default" }),
                &tdir
            )["isError"],
            true
        );
        assert_eq!(std::fs::read(&photo).unwrap(), b"x");

        let r = call(
            json!({ "action": "session_template_delete", "name": "Agency" }),
            &tdir,
        );
        assert_eq!(r["isError"], false);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Through the real `tools/call` dispatch: `session_init` + built-in `Default` template,
    /// `tools/list` advertises the new actions, and plain `session_init` still works.
    #[test]
    fn mcp_dispatch_session_init_with_default_template() {
        use std::sync::Arc;

        use crate::protocol::JsonRpcRequest;
        use crate::tools::{HeadlessHostBridge, McpService};

        let svc = McpService::new(Arc::new(HeadlessHostBridge));
        let call = |id: u64, method: &str, params: Value| {
            svc.handle_request(&JsonRpcRequest {
                jsonrpc: "2.0".to_owned(),
                id: Some(json!(id)),
                method: method.to_owned(),
                params: Some(params),
            })
            .unwrap()
        };
        let list = call(1, "tools/list", json!({}));
        let text = list.to_string();
        assert!(
            text.contains("session_template_save"),
            "tools/list advertises templates"
        );

        let base = tmp("dispatch");
        let sess = base.join("sess");
        let r = call(
            2,
            "tools/call",
            json!({ "name": "darkrune_manage_workflow",
                    "arguments": { "action": "session_init", "dir": sess, "template": "Default" } }),
        );
        assert_eq!(r["result"]["isError"], false, "{r}");
        for d in ["Capture", "Selects", "Output", "Trash"] {
            assert!(sess.join(d).is_dir());
        }
        let r = call(
            3,
            "tools/call",
            json!({ "name": "darkrune_manage_workflow",
                    "arguments": { "action": "session_init", "dir": "/tmp/../escape", "template": "Default" } }),
        );
        assert_eq!(r["result"]["isError"], true);
        let plain = base.join("plain");
        let r = call(
            4,
            "tools/call",
            json!({ "name": "darkrune_manage_workflow",
                    "arguments": { "action": "session_init", "dir": plain } }),
        );
        assert_eq!(r["result"]["isError"], false, "{r}");
        assert!(plain.join("Trash").is_dir());
        let _ = std::fs::remove_dir_all(&base);
    }
}
