//! Settings → Keyboard Shortcuts → **Export Shortcuts…**: writes the shared
//! `rune_editor_core::shortcut_sheet` HTML cheat sheet (same output as
//! `rd shortcuts --html` and MCP `rune_interop` `shortcuts`) with the live custom bindings.

use std::path::{Path, PathBuf};

use rune::file_dialog::FileDialogOptions;
use rune::{El, Tx};
use rune_editor_core::shortcut_sheet::{shortcut_rows, write_shortcuts_html};
use rune_kit::Kit;

use crate::state::{AppState, ShortcutAction};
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
    /// Commits a single-key rebinding for `action`, persisting settings or recording the
    /// validation/conflict error inline while remaining in recording mode.
    pub fn set_shortcut_binding(
        &mut self,
        action: ShortcutAction,
        key: &str,
    ) -> Result<(), String> {
        if let Err(err) = self.shortcuts.set_key(action, key) {
            self.recording_shortcut_error = Some(err.clone());
            return Err(err);
        }
        self.recording_shortcut = None;
        self.recording_shortcut_error = None;
        #[cfg(not(test))]
        self.save_app_settings();
        self.status_message = Some(format!(
            "Bound '{}' → {}",
            action.label(),
            self.shortcuts.display_key(action)
        ));
        Ok(())
    }

    pub fn set_shortcut_binding_tx(
        &mut self,
        action: ShortcutAction,
        key: &str,
        tx: &mut Tx,
    ) -> Result<(), String> {
        let res = self.set_shortcut_binding(action, key);
        if res.is_ok() {
            self.sync_window_state(tx);
        } else if let Err(ref err) = res {
            self.status_message = Some(err.clone());
        }
        res
    }

    pub fn reset_shortcut_defaults(&mut self) {
        self.shortcuts.reset_defaults();
        self.recording_shortcut = None;
        self.recording_shortcut_error = None;
        #[cfg(not(test))]
        self.save_app_settings();
        self.status_message = Some("Reset keyboard shortcuts to Capture One defaults".to_owned());
    }

    pub fn reset_shortcut_defaults_tx(&mut self, tx: &mut Tx) {
        self.reset_shortcut_defaults();
        self.sync_window_state(tx);
    }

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

    #[test]
    fn shortcut_conflict_rejection_names_conflicting_action() {
        let mut s = AppState {
            recording_shortcut: Some(ShortcutAction::Brush),
            ..AppState::default()
        };

        // `c` is bound to Crop & Geometry by default — must reject and name the conflicting action.
        let err = s
            .set_shortcut_binding(ShortcutAction::Brush, "c")
            .expect_err("duplicate shortcut key must be rejected");
        assert!(
            err.contains(ShortcutAction::Crop.label()),
            "conflict error must name conflicting action, got: {err}"
        );
        assert_eq!(s.recording_shortcut, Some(ShortcutAction::Brush));
        assert_eq!(s.recording_shortcut_error.as_deref(), Some(err.as_str()));
        assert_eq!(s.shortcuts.key_for(ShortcutAction::Brush), "b");

        // Re-confirming the action's own existing key is allowed and clears recording + error.
        assert!(s.set_shortcut_binding(ShortcutAction::Brush, "b").is_ok());
        assert_eq!(s.recording_shortcut, None);
        assert_eq!(s.recording_shortcut_error, None);
    }

    #[test]
    fn unsupported_recording_key_sets_error_without_firing_underlying_shortcut_and_esc_clears() {
        use rune::{Env, Key, KeyEvent, Mods, Runtime, ScrollBars};

        let mut rt = Runtime::new(
            AppState {
                show_settings: true,
                settings_section: crate::state::SettingsSection::Shortcuts,
                recording_shortcut: Some(ShortcutAction::Brush),
                ..AppState::default()
            },
            crate::view,
            crate::tokens::size::WINDOW_DEFAULT,
            Env::new(true, 1.0),
        );
        rt.set_system_scroll_bars(ScrollBars::Always);
        rt.frame(0.0);

        let initial_grid = rt.state.show_grid_browser;
        let initial_filmstrip = rt.state.show_filmstrip;

        // Unsupported non-text and modifier-held keys must be consumed with inline error
        // without triggering any underlying app shortcut (Command Palette, Grid, Filmstrip, etc.).
        for ev in [
            KeyEvent {
                key: Key::Tab,
                mods: Mods::default(),
            },
            KeyEvent {
                key: Key::Enter,
                mods: Mods::default(),
            },
            KeyEvent {
                key: Key::Text(" ".into()),
                mods: Mods::default(),
            },
            KeyEvent {
                key: Key::Text("f".into()),
                mods: Mods {
                    cmd: true,
                    ..Mods::default()
                },
            },
        ] {
            rt.update(|s, tx| {
                assert!(
                    crate::handle_key(s, &ev, tx),
                    "recording mode must consume unsupported key {ev:?}"
                );
            });
            assert_eq!(rt.state.recording_shortcut, Some(ShortcutAction::Brush));
            assert_eq!(
                rt.state.recording_shortcut_error.as_deref(),
                Some("Press a single letter or punctuation key (Esc to cancel)")
            );
            assert!(!rt.state.command_palette.open);
            assert_eq!(rt.state.show_grid_browser, initial_grid);
            assert_eq!(rt.state.show_filmstrip, initial_filmstrip);
            assert!(rt.state.show_settings);
        }

        // Render settings view and verify inline role("alert") surfaces recording_shortcut_error.
        rt.frame(1.0 / 60.0);
        let has_alert = rt.elements().into_iter().any(|e| {
            e.role == "alert"
                && e.text.as_deref()
                    == Some("Press a single letter or punctuation key (Esc to cancel)")
        });
        assert!(
            has_alert,
            "Settings shortcut row must render recording_shortcut_error as role(\"alert\")"
        );

        // Escape cancels recording and clears the inline error without closing Settings.
        rt.update(|s, tx| {
            assert!(crate::handle_key(
                s,
                &KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
                tx,
            ));
        });
        assert_eq!(rt.state.recording_shortcut, None);
        assert_eq!(rt.state.recording_shortcut_error, None);
        assert!(rt.state.show_settings);
    }
}
