//! Keyboard-shortcut cheat sheet shared by the GUI (Settings → Export Shortcuts…), the CLI
//! (`dr shortcuts [--html out.html]`) and MCP (`darkrune_interop` `shortcuts`).
//!
//! The customizable single-key bindings mirror `crates/app` `ShortcutAction` (a parity test in
//! the app keeps ids / labels / default keys in lockstep); user overrides are read from the
//! `"shortcuts"` object in `~/.config/darkrune/settings.json`. The output is a
//! self-contained, print-friendly HTML page (no scripts, no external resources).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::CoreError;
use crate::session::atomic_write_bytes;

/// Maximum settings file size read for overrides.
const MAX_SETTINGS_BYTES: u64 = 1024 * 1024;
/// Maximum number of override entries honoured.
const MAX_OVERRIDES: usize = 256;

/// A user-rebindable single-key shortcut (mirrors the app's `ShortcutAction`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CustomizableShortcut {
    pub id: &'static str,
    pub label: &'static str,
    pub section: &'static str,
    pub default_key: &'static str,
}

const TOOLS: &str = "Tools & Masks";
const VIEW: &str = "View & Overlays";
const CULL: &str = "Culling & Navigation";
const EDIT: &str = "Editing";
const FILE: &str = "File & Windows";
const SLIDESHOW: &str = "Slideshow";

/// Section display order.
pub const SHORTCUT_SECTIONS: [&str; 6] = [TOOLS, VIEW, CULL, EDIT, FILE, SLIDESHOW];

/// Customizable bindings in `ShortcutAction::ALL` order.
pub const CUSTOMIZABLE_SHORTCUTS: [CustomizableShortcut; 16] = [
    cs("ai_select", "AI Select Mask (Layers)", TOOLS, "w"),
    cs("brush", "Mask Brush", TOOLS, "b"),
    cs("eraser", "Mask Eraser (Layers)", TOOLS, "e"),
    cs("linear_mask", "Linear Gradient Mask", TOOLS, "l"),
    cs("radial_mask", "Radial Gradient Mask (Layers)", TOOLS, "t"),
    cs("heal", "Spot Heal (Layers)", TOOLS, "q"),
    cs("clone", "Clone Stamp (Layers)", TOOLS, "s"),
    cs("crop", "Crop & Geometry", TOOLS, "c"),
    cs("red_mask_overlay", "Red Mask Overlay", VIEW, "m"),
    cs("loupe", "GPU Loupe Magnifier", VIEW, "o"),
    cs("compare_split", "Before / After Split", VIEW, "\\"),
    cs("grid_browser", "Grid Browser", VIEW, "g"),
    cs("pick_flag", "Flag as Pick", CULL, "p"),
    cs("reject_flag", "Flag as Reject", CULL, "x"),
    cs("filmstrip", "Toggle Filmstrip", CULL, "f"),
    cs("inspector", "Toggle Inspector", CULL, "i"),
];

const fn cs(
    id: &'static str,
    label: &'static str,
    section: &'static str,
    default_key: &'static str,
) -> CustomizableShortcut {
    CustomizableShortcut {
        id,
        label,
        section,
        default_key,
    }
}

/// A fixed (non-rebindable) shortcut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FixedShortcut {
    pub section: &'static str,
    pub keys: &'static str,
    pub action: &'static str,
}

const fn fx(section: &'static str, keys: &'static str, action: &'static str) -> FixedShortcut {
    FixedShortcut {
        section,
        keys,
        action,
    }
}

/// Fixed bindings handled in the app's `handle_key` / slideshow key handler.
pub const FIXED_SHORTCUTS: &[FixedShortcut] = &[
    fx(VIEW, "⌥L", "Toggle Loupe"),
    fx(VIEW, "⌥M", "Grayscale Mask Overlay"),
    fx(VIEW, "⌘E", "Exposure Warning"),
    fx(VIEW, "⌘M", "Focus Mask"),
    fx(VIEW, "⇧⌘M", "Cycle Proof Margin"),
    fx(VIEW, "⌘0", "Zoom to Fit"),
    fx(VIEW, "⌘+ / ⌘-", "Zoom In / Out"),
    fx(VIEW, "⌥⌘1", "Zoom 150%"),
    fx(VIEW, "⌥⌘2", "Zoom 200%"),
    fx(VIEW, "⌘↩", "Compare Variant"),
    fx(CULL, "← / →", "Previous / Next Photo"),
    fx(CULL, "0 – 5", "Star Rating"),
    fx(CULL, "⌥0 – ⌥7", "Color Tag (None, Red … Pink)"),
    fx(CULL, "⌘J", "Move to Selects"),
    fx(
        EDIT,
        "Hold Q W E R A S D Z T Y",
        "Speed Edit: hold + drag (Exposure, Contrast, Brightness, Saturation, Highlights, Shadows, Whites, Clarity, Temperature, Tint); Layers tools take W E T Q S on the Layers tab",
    ),
    fx(EDIT, "⌘Z", "Undo"),
    fx(EDIT, "⇧⌘Z", "Redo"),
    fx(EDIT, "⌘R", "Reset Adjustments"),
    fx(EDIT, "⇧⌘C", "Copy Adjustments"),
    fx(EDIT, "⇧⌘V", "Paste Adjustments"),
    fx(EDIT, "Esc", "Cancel Picker / Exit Tool"),
    fx(EDIT, "⌥O", "Remove Dust (auto Spot Heal)"),
    fx(FILE, "⌘O", "Open Photos"),
    fx(FILE, "⇧⌘O", "Open Folder"),
    fx(FILE, "⌘S", "Save Sidecar"),
    fx(FILE, "⇧⌘E", "Export Panel"),
    fx(FILE, "⌥⌘E", "Export…"),
    fx(FILE, "⇧⌘W", "Edit With External Editor"),
    fx(FILE, "⌘,", "Settings"),
    fx(SLIDESHOW, "Space", "Pause / Resume"),
    fx(SLIDESHOW, "← / →", "Previous / Next Slide"),
    fx(SLIDESHOW, "Esc", "Exit Slideshow"),
];

/// One cheat-sheet row (JSON output of `dr shortcuts` / MCP).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ShortcutRow {
    pub section: String,
    pub keys: String,
    pub action: String,
    /// Settings id for customizable bindings (`None` for fixed ones).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub customized: bool,
}

/// Validates a user override exactly like the app's `ShortcutBindings::set_key`.
pub fn validate_shortcut_key(raw: &str) -> Option<String> {
    let norm = raw.trim().to_ascii_lowercase();
    let mut chars = norm.chars();
    let c = chars.next()?;
    if chars.next().is_some() || matches!(c, '0'..='5') {
        return None;
    }
    (c.is_ascii_alphanumeric() || matches!(c, '\\' | '[' | ']' | '/' | '.' | ',' | ';'))
        .then_some(norm)
}

fn display_key(k: &str) -> String {
    k.to_ascii_uppercase()
}

/// Builds every row in section order, applying valid overrides (invalid ones are ignored).
pub fn shortcut_rows(overrides: &BTreeMap<String, String>) -> Vec<ShortcutRow> {
    let mut rows = Vec::new();
    for section in SHORTCUT_SECTIONS {
        for c in CUSTOMIZABLE_SHORTCUTS
            .iter()
            .filter(|c| c.section == section)
        {
            let key = overrides
                .get(c.id)
                .and_then(|v| validate_shortcut_key(v))
                .unwrap_or_else(|| c.default_key.to_owned());
            rows.push(ShortcutRow {
                section: section.to_owned(),
                keys: display_key(&key),
                action: c.label.to_owned(),
                id: Some(c.id.to_owned()),
                customized: key != c.default_key,
            });
        }
        for f in FIXED_SHORTCUTS.iter().filter(|f| f.section == section) {
            rows.push(ShortcutRow {
                section: section.to_owned(),
                keys: f.keys.to_owned(),
                action: f.action.to_owned(),
                id: None,
                customized: false,
            });
        }
    }
    rows
}

/// `~/.config/darkrune/settings.json` (same location the app and MCP settings use).
pub fn default_settings_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        PathBuf::from(home)
            .join(".config")
            .join("darkrune")
            .join("settings.json"),
    )
}

/// Reads shortcut overrides from a settings file (missing / oversized / malformed → empty).
pub fn load_shortcut_overrides(path: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Ok(meta) = std::fs::metadata(path) else {
        return out;
    };
    if !meta.is_file() || meta.len() > MAX_SETTINGS_BYTES {
        return out;
    }
    let Ok(text) = std::fs::read_to_string(path) else {
        return out;
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return out;
    };
    if let Some(obj) = value.get("shortcuts").and_then(|v| v.as_object()) {
        for (k, v) in obj.iter().take(MAX_OVERRIDES) {
            if let Some(v) = v.as_str()
                && CUSTOMIZABLE_SHORTCUTS.iter().any(|c| c.id == k)
            {
                out.insert(k.clone(), v.to_owned());
            }
        }
    }
    out
}

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

const SHEET_CSS: &str = r#":root{--bg:#f7f7f5;--card:#fff;--text:#1c1c1c;--muted:#6b6b6b;--line:#e4e4e0;--key:#f0f0ec;--accent:#3b5bdb}
@media (prefers-color-scheme:dark){:root{--bg:#121212;--card:#1b1b1b;--text:#eaeaea;--muted:#9a9a9a;--line:#2c2c2c;--key:#262626;--accent:#8ea2ff}}
*{box-sizing:border-box}body{margin:0;background:var(--bg);color:var(--text);font:14px/1.45 -apple-system,BlinkMacSystemFont,"SF Pro Text","Helvetica Neue",Arial,sans-serif}
main{max-width:1100px;margin:0 auto;padding:32px 16px 48px}h1{font-size:22px;margin:0 0 4px}p.sub{color:var(--muted);margin:0 0 24px}
.grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(320px,1fr));gap:16px}
section{background:var(--card);border:1px solid var(--line);border-radius:10px;padding:14px 16px;break-inside:avoid}
h2{font-size:12px;letter-spacing:.08em;text-transform:uppercase;color:var(--muted);margin:0 0 8px}
table{width:100%;border-collapse:collapse}td{padding:5px 0;border-top:1px solid var(--line);vertical-align:top}tr:first-child td{border-top:0}
td.k{width:42%;padding-right:12px}kbd{display:inline-block;font:12px/1.2 ui-monospace,"SF Mono",Menlo,monospace;background:var(--key);border:1px solid var(--line);border-radius:5px;padding:2px 6px}
.custom{color:var(--accent);font-size:11px;margin-left:6px}
@media print{body{background:#fff;color:#000}section{border-color:#ccc}main{padding:0}}"#;

/// Renders the self-contained HTML cheat sheet.
pub fn render_shortcuts_html(rows: &[ShortcutRow]) -> String {
    let customized = rows.iter().filter(|r| r.customized).count();
    let mut html = String::with_capacity(16 * 1024);
    html.push_str("<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">");
    html.push_str("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">");
    html.push_str("<title>Darkrune Shortcuts</title><style>");
    html.push_str(SHEET_CSS);
    html.push_str("</style></head><body><main><h1>Darkrune — Keyboard Shortcuts</h1>");
    html.push_str(&format!(
        "<p class=\"sub\">{} shortcuts · {} customized · ⌘ = Command (Ctrl on Windows/Linux), ⌥ = Option/Alt, ⇧ = Shift</p><div class=\"grid\">",
        rows.len(),
        customized
    ));
    for section in SHORTCUT_SECTIONS {
        let items: Vec<&ShortcutRow> = rows.iter().filter(|r| r.section == section).collect();
        if items.is_empty() {
            continue;
        }
        html.push_str(&format!("<section><h2>{}</h2><table>", esc(section)));
        for r in items {
            html.push_str(&format!(
                "<tr><td class=\"k\"><kbd>{}</kbd>{}</td><td>{}</td></tr>",
                esc(&r.keys),
                if r.customized {
                    "<span class=\"custom\">custom</span>"
                } else {
                    ""
                },
                esc(&r.action)
            ));
        }
        html.push_str("</table></section>");
    }
    html.push_str("</div></main></body></html>\n");
    html
}

/// Writes the cheat sheet atomically. `out` must end in `.html` / `.htm`; an existing file is
/// only replaced with `overwrite` (and never through a symlink).
pub fn write_shortcuts_html(
    out: &Path,
    rows: &[ShortcutRow],
    overwrite: bool,
) -> Result<PathBuf, CoreError> {
    let ext_ok = out
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"));
    if !ext_ok {
        return Err(CoreError::Validation(
            "Shortcut sheet output must end in .html or .htm".to_owned(),
        ));
    }
    if out
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(CoreError::Validation(
            "Output path must not contain '..'".to_owned(),
        ));
    }
    if let Ok(meta) = std::fs::symlink_metadata(out) {
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(CoreError::Validation(format!(
                "Refusing to write through a symlink or non-file: {}",
                out.display()
            )));
        }
        if !overwrite {
            return Err(CoreError::Validation(format!(
                "{} already exists (pass overwrite to replace it)",
                out.display()
            )));
        }
    }
    atomic_write_bytes(out, render_shortcuts_html(rows).as_bytes())?;
    Ok(out.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_apply_only_valid_overrides_and_html_escapes() {
        let mut ov = BTreeMap::new();
        ov.insert("brush".to_owned(), "k".to_owned());
        ov.insert("crop".to_owned(), "3".to_owned()); // reserved for ratings → ignored
        ov.insert("loupe".to_owned(), "<".to_owned()); // unsupported → ignored
        let rows = shortcut_rows(&ov);
        let brush = rows
            .iter()
            .find(|r| r.id.as_deref() == Some("brush"))
            .unwrap();
        assert_eq!((brush.keys.as_str(), brush.customized), ("K", true));
        let crop = rows
            .iter()
            .find(|r| r.id.as_deref() == Some("crop"))
            .unwrap();
        assert_eq!((crop.keys.as_str(), crop.customized), ("C", false));
        assert_eq!(
            rows.len(),
            CUSTOMIZABLE_SHORTCUTS.len() + FIXED_SHORTCUTS.len()
        );
        let html = render_shortcuts_html(&rows);
        assert!(html.starts_with("<!doctype html>"));
        assert!(html.contains("Before / After Split") && html.contains("<kbd>\\</kbd>"));
        assert!(html.contains("&amp;") && !html.contains("<script"));
        assert!(html.contains("1 customized"));
    }

    #[test]
    fn settings_overrides_and_safe_write() {
        let dir = std::env::temp_dir().join(format!("rune-shortcut-sheet-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let settings = dir.join("settings.json");
        std::fs::write(
            &settings,
            r#"{"mcp_enabled":true,"shortcuts":{"brush":"k","bogus":"z","heal":5}}"#,
        )
        .unwrap();
        let ov = load_shortcut_overrides(&settings);
        assert_eq!(ov.len(), 1);
        assert_eq!(ov.get("brush").map(String::as_str), Some("k"));
        assert!(load_shortcut_overrides(&dir.join("missing.json")).is_empty());

        let rows = shortcut_rows(&ov);
        let out = dir.join("sheet.html");
        write_shortcuts_html(&out, &rows, false).unwrap();
        assert!(
            std::fs::read_to_string(&out)
                .unwrap()
                .contains("Mask Brush")
        );
        assert!(
            write_shortcuts_html(&out, &rows, false).is_err(),
            "no silent overwrite"
        );
        write_shortcuts_html(&out, &rows, true).unwrap();
        assert!(write_shortcuts_html(&dir.join("sheet.txt"), &rows, false).is_err());
        assert!(write_shortcuts_html(&dir.join("../x.html"), &rows, false).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
