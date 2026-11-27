//! GUI hooks for Capture One `.costyle` / `.costylepack` import (Style tab →
//! "Import Capture One Style…"). Imported styles land in the regular User Styles list.

use std::path::{Path, PathBuf};

use rune::Tx;
use rune::file_dialog::FileDialogOptions;
use rune_editor_core::costyle::{CostyleSaveOutcome, import_style_file_into_dir};
use rune_editor_core::{default_styles_dir, list_user_styles_in_dir};

use crate::state::AppState;

/// Opens the native file dialog filtered to Capture One style files.
pub fn trigger_import_costyle_dialog(tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Import Capture One Style (.costyle, .costylepack)".into(),
        ..Default::default()
    }
    .filter("Capture One Styles", &["costyle", "costylepack"]);

    tx.open_file(options, |s: &mut AppState, result, tx| match result {
        Ok(Some(path)) => s.import_costyle_path_tx(path, tx),
        Ok(None) => {}
        Err(err) => s.status_message = Some(format!("Style import dialog error: {err}")),
    });
}

/// One-line human summary of an import (shown in the status bar).
pub fn summarize_costyle_import(outcomes: &[CostyleSaveOutcome], warnings: &[String]) -> String {
    let imported: Vec<&CostyleSaveOutcome> =
        outcomes.iter().filter(|o| o.skipped.is_none()).collect();
    let unknown: Vec<&str> = outcomes
        .iter()
        .flat_map(|o| o.report.unknown.iter().map(|n| n.key.as_str()))
        .collect();
    let unsupported: usize = outcomes.iter().map(|o| o.report.unsupported.len()).sum();
    let mapped: usize = imported.iter().map(|o| o.report.mapped.len()).sum();
    let mut msg = if imported.len() == 1 {
        format!(
            "Imported Capture One style '{}' ({mapped} setting(s) mapped)",
            imported[0].name
        )
    } else {
        format!(
            "Imported {}/{} Capture One styles ({mapped} setting(s) mapped)",
            imported.len(),
            outcomes.len()
        )
    };
    let skipped = outcomes.len() - imported.len();
    if skipped > 0 {
        msg.push_str(&format!(", {skipped} skipped (already exist)"));
    }
    if unsupported > 0 {
        msg.push_str(&format!(", {unsupported} unsupported"));
    }
    if !unknown.is_empty() {
        let shown: Vec<&str> = unknown.iter().take(4).copied().collect();
        msg.push_str(&format!(
            ", {} unknown key(s): {}{}",
            unknown.len(),
            shown.join(", "),
            if unknown.len() > shown.len() {
                "…"
            } else {
                ""
            }
        ));
    }
    if !warnings.is_empty() {
        msg.push_str(&format!(", {} warning(s)", warnings.len()));
    }
    msg
}

impl AppState {
    /// Imports into `dir` (never overwriting existing styles) and refreshes the User Styles list.
    pub fn import_costyle_into_dir(&mut self, path: &Path, dir: &Path) -> Result<String, String> {
        let (outcomes, warnings) =
            import_style_file_into_dir(path, dir, false, false).map_err(|e| e.to_string())?;
        if let Ok(list) = list_user_styles_in_dir(dir) {
            self.user_styles = list;
        }
        self.user_styles_open = true;
        Ok(summarize_costyle_import(&outcomes, &warnings))
    }

    pub fn import_costyle_path_tx(&mut self, path: PathBuf, tx: &mut Tx) {
        let dir = default_styles_dir();
        self.status_message = Some(match self.import_costyle_into_dir(&path, &dir) {
            Ok(msg) => msg,
            Err(err) => format!("Capture One style import failed: {err}"),
        });
        self.sync_window_state(tx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gui_import_refreshes_user_style_list() {
        let root = std::env::temp_dir().join(format!("rune-gui-costyle-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("Look.costyle");
        std::fs::write(
            &file,
            r#"<SL Engine="1300"><E K="Name" V="GUI Look"/><E K="Exposure" V="0.4"/><E K="Mystery" V="1"/></SL>"#,
        )
        .unwrap();
        let dir = root.join("styles");
        let mut s = AppState::default();
        let msg = s.import_costyle_into_dir(&file, &dir).unwrap();
        assert!(msg.contains("GUI Look"), "{msg}");
        assert!(msg.contains("Mystery"), "{msg}");
        assert!(s.user_styles.iter().any(|st| st.name == "GUI Look"));
        // Second import skips instead of overwriting.
        let again = s.import_costyle_into_dir(&file, &dir).unwrap();
        assert!(again.contains("skipped"), "{again}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
