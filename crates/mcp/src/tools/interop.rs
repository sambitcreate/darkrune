//! `rune_interop` MCP tool: Capture One `.costyle` / `.costylepack` import (Styles interop,
//! Viewer & Culling parity wave). Kept in its own child module so `tools.rs` only carries a
//! dispatch line and a tool-definition registration.

use std::path::{Component, Path, PathBuf};

use rune_editor_core::costyle::{import_style_file_into_dir, is_costyle_path};
use rune_editor_core::default_styles_dir;
use serde_json::{Value, json};

use super::McpService;
use crate::protocol::{ToolAnnotations, ToolDef, tool_err, tool_ok};

const ACTIONS: &[&str] = &["style_import"];
/// Every argument accepted by `rune_interop` (unknown keys fail loudly, mirroring `deny_unknown_fields`).
const ALLOWED_KEYS: &[&str] = &["action", "path", "overwrite", "dry_run"];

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
                format!("Unknown rune_interop argument `{bad}`."),
                None,
            );
        }
        let Some(action) = args.get("action").and_then(Value::as_str) else {
            return tool_err(
                "VALIDATION_ERROR",
                "Missing required `action` on rune_interop.",
                Some("Valid: style_import"),
            );
        };
        match action {
            "style_import" => self.interop_style_import(args),
            other => tool_err(
                "VALIDATION_ERROR",
                format!("Unknown rune_interop action '{other}'."),
                Some("Valid: style_import"),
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

fn display_name(p: &Path) -> String {
    p.file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Tool definition registered in [`super::tool_definitions`].
pub(super) fn tool_definition() -> ToolDef {
    ToolDef {
        name: "rune_interop",
        title: "Styles Interop, Tool Presets & Culling Helpers",
        description: "Capture One interoperability helpers. `style_import`: import a Capture One `.costyle` or `.costylepack` (ZIP) as regular User Style(s); returns a per-key report (`mapped`, `ignored`, `unsupported`, `unknown`) so nothing is silently dropped. Existing styles are never replaced unless `overwrite: true`.",
        input_schema: json!({
            "type": "object",
            "required": ["action"],
            "additionalProperties": false,
            "properties": {
                "action": { "type": "string", "enum": ACTIONS },
                "path": {
                    "type": "string",
                    "description": "`style_import`: local `.costyle` / `.costylepack` file (regular file, no symlinks or `..`)."
                },
                "overwrite": {
                    "type": "boolean",
                    "default": false,
                    "description": "`style_import`: replace existing User Styles with the same slug."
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
        let root = std::env::temp_dir().join(format!("rune-mcp-costyle-{}", std::process::id()));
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
}
