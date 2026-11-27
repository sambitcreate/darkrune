//! Minimal GUI hooks for Capture One **Session Templates**: a `File ▸ Session ▸ New Session from
//! Template` picker and `Save Session as Template`. All logic lives in
//! `rune_editor_core::session_template`; this module only wires dialogs and status messages.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rune::file_dialog::FileDialogOptions;
use rune::{MenuItem, Tx};
use rune_editor_core::session_template::{
    SessionTemplateDefaults, create_session_from_template_at, list_session_templates,
    load_session_template, save_session_template, save_template_from_session,
};

use crate::state::AppState;

/// Template names cached briefly so menu rebuilds do not hit the disk every time.
static NAMES: Mutex<Option<(Instant, Vec<String>)>> = Mutex::new(None);
const CACHE_TTL: Duration = Duration::from_secs(3);
const MAX_MENU_TEMPLATES: usize = 12;

fn template_names() -> Vec<String> {
    let mut guard = NAMES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, names)) = guard.as_ref()
        && at.elapsed() < CACHE_TTL
    {
        return names.clone();
    }
    let names: Vec<String> = list_session_templates()
        .map(|l| l.into_iter().map(|t| t.name).collect())
        .unwrap_or_else(|_| vec!["Default".to_owned()]);
    *guard = Some((Instant::now(), names.clone()));
    names
}

fn invalidate_cache() {
    *NAMES.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Submenu items: one entry per template, plus `Save Session as Template`.
pub fn session_template_menu_items(has_session: bool) -> Vec<MenuItem<AppState>> {
    let templates: Vec<MenuItem<AppState>> = template_names()
        .into_iter()
        .take(MAX_MENU_TEMPLATES)
        .enumerate()
        .map(|(i, name)| {
            MenuItem::new(format!("{name}…"), PICK_ACTIONS[i])
                .id(format!("file-session-template-{i}"))
        })
        .collect();
    vec![
        MenuItem::submenu("New Session from Template", templates)
            .id("file-new-session-template-submenu"),
        MenuItem::new("Save Session as Template", |s: &mut AppState, tx| {
            save_current_session_as_template(s, tx)
        })
        .id("file-save-session-template")
        .enabled(has_session),
    ]
}

/// Menu actions must be plain `fn` pointers, so each slot resolves its template by index.
macro_rules! pick_actions {
    ($($i:literal),*) => {
        [$({
            fn pick(_: &mut AppState, tx: &mut Tx) {
                if let Some(name) = template_names().get($i).cloned() {
                    trigger_new_session_from_template(name, tx);
                }
            }
            pick as fn(&mut AppState, &mut Tx)
        }),*]
    };
}

const PICK_ACTIONS: [fn(&mut AppState, &mut Tx); MAX_MENU_TEMPLATES] =
    pick_actions!(0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11);

fn trigger_new_session_from_template(name: String, tx: &mut Tx) {
    let options = FileDialogOptions {
        title: format!("Select Root Folder for New Session (Template: {name})"),
        ..Default::default()
    };
    tx.open_folder(options, move |s: &mut AppState, result, tx| match result {
        Ok(Some(dir)) => create_from_template_tx(s, dir, &name, tx),
        Ok(None) => {}
        Err(err) => s.status_message = Some(format!("Session dialog error: {err}")),
    });
}

fn create_from_template_tx(s: &mut AppState, root: PathBuf, name: &str, tx: &mut Tx) {
    let result =
        load_session_template(name).and_then(|t| create_session_from_template_at(&root, &t, false));
    match result {
        Ok(rep) => {
            s.open_folder_tx(rep.capture.clone(), tx);
            let _ = s.start_hot_folder_watch(rep.capture.clone());
            s.status_message = Some(format!(
                "Created session from template '{}' in {} ({} Smart Album(s) seeded)",
                rep.template,
                root.display(),
                rep.smart_albums_seeded
            ));
            s.sync_window_state(tx);
        }
        Err(err) => s.status_message = Some(format!("Create session failed: {err}")),
    }
}

/// Resolves the session root for the open folder (`<root>/Capture` → `<root>`).
fn session_root_for(folder: &Path) -> PathBuf {
    if let Some(parent) = folder.parent() {
        let named_capture = folder
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("Capture"));
        let parent_defaults = SessionTemplateDefaults::load(parent).ok().flatten();
        let is_template_capture = parent_defaults.as_ref().is_some_and(|d| {
            folder
                .file_name()
                .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(&d.folders.capture))
        });
        if named_capture || is_template_capture {
            return parent.to_path_buf();
        }
    }
    folder.to_path_buf()
}

fn save_current_session_as_template(s: &mut AppState, tx: &mut Tx) {
    let Some(folder) = s.catalog.folder.clone() else {
        s.status_message = Some("Open a session folder first to save it as a template".to_owned());
        return;
    };
    let root = session_root_for(&folder);
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Session".to_owned());
    let result = save_template_from_session(&root, &name)
        .and_then(|t| save_session_template(&t, false).map(|p| (t, p)));
    invalidate_cache();
    s.status_message = Some(match result {
        Ok((t, path)) => format!(
            "Saved session template '{}' ({} extra folder(s), {} Smart Album(s)) → {}",
            t.name,
            t.extra_folders.len(),
            t.smart_albums.len(),
            path.display()
        ),
        Err(err) => format!("Save Session as Template failed: {err}"),
    });
    s.sync_window_state(tx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_root_resolves_capture_folder_to_parent() {
        assert_eq!(
            session_root_for(Path::new("/x/Shoot/Capture")),
            PathBuf::from("/x/Shoot")
        );
        assert_eq!(
            session_root_for(Path::new("/x/Shoot")),
            PathBuf::from("/x/Shoot")
        );
        assert_eq!(PICK_ACTIONS.len(), MAX_MENU_TEMPLATES);
    }
}
