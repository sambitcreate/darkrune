//! Settings → Keyboard Shortcuts → **Export Shortcuts…**: writes the shared
//! `rune_editor_core::shortcut_sheet` HTML cheat sheet (same output as
//! `rd shortcuts --html` and MCP `rune_interop` `shortcuts`) with the live custom bindings.

use std::path::{Path, PathBuf};

use rune::file_dialog::FileDialogOptions;
use rune::{El, Tx};
use rune_editor_core::shortcut_sheet::{shortcut_rows, write_shortcuts_html};
use rune_kit::Kit;

use crate::state::AppState;
use crate::tokens;
use crate::ui::{StudioButton, StudioButtonVariant};

/// Small "Export HTML" button for the Keyboard Shortcuts header.
pub fn export_shortcuts_button(_k: &Kit) -> El {
    let theme = tokens::active_theme();
    StudioButton::new("Export HTML")
        .key("settings-shortcuts-export-html")
        .variant(StudioButtonVariant::Secondary)
        .compact(true)
        .help("Export keyboard shortcuts cheat sheet as an HTML page")
        .on_press_tx(|_s: &mut AppState, tx| trigger_export_shortcuts_dialog(tx))
        .build(theme)
}

/// Opens the native save panel (which itself confirms replacing an existing file).
pub fn trigger_export_shortcuts_dialog(tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Export Keyboard Shortcuts".into(),
        file_name: Some("Rune Darkroom Shortcuts.html".to_owned()),
        ..Default::default()
    }
    .filter("HTML Page", &["html", "htm"]);
    tx.save_file(options, |s: &mut AppState, result, tx| match result {
        Ok(Some(dest)) => {
            s.export_shortcuts_to(&dest, true);
            s.sync_window_state(tx);
        }
        Ok(None) => {}
        Err(err) => s.status_message = Some(format!("Export shortcuts dialog error: {err}")),
    });
}

impl AppState {
    /// Writes the cheat sheet (adding `.html` when the name has no extension).
    pub fn export_shortcuts_to(&mut self, dest: &Path, overwrite: bool) -> Option<PathBuf> {
        let mut dest = dest.to_path_buf();
        if dest.extension().is_none() {
            dest.set_extension("html");
        }
        let rows = shortcut_rows(&self.shortcuts.overrides);
        match write_shortcuts_html(&dest, &rows, overwrite) {
            Ok(p) => {
                self.status_message =
                    Some(format!("Exported keyboard shortcuts to {}", p.display()));
                Some(p)
            }
            Err(e) => {
                self.status_message = Some(format!("Export shortcuts failed: {e}"));
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::ShortcutAction;
    use rune_editor_core::shortcut_sheet::CUSTOMIZABLE_SHORTCUTS;

    #[test]
    fn core_sheet_mirrors_app_shortcut_actions() {
        assert_eq!(ShortcutAction::ALL.len(), CUSTOMIZABLE_SHORTCUTS.len());
        for (a, c) in ShortcutAction::ALL
            .iter()
            .zip(CUSTOMIZABLE_SHORTCUTS.iter())
        {
            assert_eq!(a.id(), c.id);
            assert_eq!(a.label(), c.label);
            assert_eq!(a.default_key(), c.default_key);
        }
    }

    #[test]
    fn export_uses_live_bindings_and_never_silently_overwrites() {
        let dir = std::env::temp_dir().join(format!("rune-gui-shortcuts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = AppState::default();
        s.shortcuts.set_key(ShortcutAction::Brush, "k").unwrap();
        let out = s.export_shortcuts_to(&dir.join("keys"), false).unwrap();
        assert_eq!(out.extension().and_then(|e| e.to_str()), Some("html"));
        let html = std::fs::read_to_string(&out).unwrap();
        assert!(html.contains("<kbd>K</kbd><span class=\"custom\">custom</span>"));
        assert!(s.export_shortcuts_to(&out, false).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
