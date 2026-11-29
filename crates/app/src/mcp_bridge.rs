//! Live GUI ↔ Local MCP Server bridge.
//!
//! Synchronizes a lock-protected snapshot of the active darkroom canvas so MCP HTTP
//! worker threads can read image/recipe state without blocking the 120Hz UI thread,
//! and routes agent edits back into the UI via `AppHandle::update_if` with full `⌘Z`
//! undo support.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use rune::{AppHandle, Tx};
use rune_editor_core::{ColorTag, CullFlag, DevelopRecipe, PhotoMeta};
use rune_editor_mcp::{ActiveCanvasSnapshot, McpHostBridge};

use crate::state::AppState;

/// Host bridge connecting `rune_editor_mcp::LocalMcpServer` to the live `AppState`.
pub struct GuiMcpBridge {
    pub handle: AppHandle<AppState>,
    pub shared_canvas: Arc<Mutex<ActiveCanvasSnapshot>>,
    pub allow_live_edits: Arc<AtomicBool>,
}

/// Rewrites an agent-spelled `target` to the GUI's own spelling of the open photo when both
/// name the same file (symlinked parents such as `/var` → `/private/var`, relative paths), so
/// the exact-path checks below don't drop a live update whose sidecar MCP already wrote —
/// which would let the next GUI autosave clobber the agent's edit.
fn resolve_live_target(target: Option<&Path>, active: Option<&Path>) -> Option<PathBuf> {
    let tp = target?;
    match active {
        Some(sp) if sp != tp => match (std::fs::canonicalize(tp), std::fs::canonicalize(sp)) {
            (Ok(a), Ok(b)) if a == b => Some(sp.to_path_buf()),
            _ => Some(tp.to_path_buf()),
        },
        _ => Some(tp.to_path_buf()),
    }
}

/// How long an MCP worker waits for the UI thread to report what a live update actually did.
/// Only the worker blocks; the UI thread just sends its answer and never waits.
const LIVE_REPLY_TIMEOUT: Duration = Duration::from_secs(3);

/// Waits (on the MCP worker thread) for the UI closure's reply. A dropped closure (app
/// shutting down) or a stalled UI thread yields `None`, so MCP never reports an update the
/// GUI did not make.
fn await_ui_reply<R>(rx: &mpsc::Receiver<R>, timeout: Duration) -> Option<R> {
    rx.recv_timeout(timeout).ok()
}

impl GuiMcpBridge {
    /// Runs `f` on the UI thread and returns its result, so live-update flags reflect what the
    /// GUI did instead of an optimistic `true`. `f` returns `(needs_render, result)`.
    fn ask_ui<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut AppState, &mut Tx) -> (bool, R) + Send + 'static,
    ) -> Option<R> {
        let (reply, rx) = mpsc::sync_channel(1);
        self.handle.update_if(move |s, tx| {
            let (render, out) = f(s, tx);
            let _ = reply.send(out);
            render
        });
        await_ui_reply(&rx, LIVE_REPLY_TIMEOUT)
    }

    fn live_target(&self, target: Option<&Path>) -> Option<PathBuf> {
        let active = self
            .shared_canvas
            .lock()
            .ok()
            .and_then(|g| g.source_path.clone());
        resolve_live_target(target, active.as_deref())
    }
}

impl McpHostBridge for GuiMcpBridge {
    fn active_canvas(&self) -> Option<ActiveCanvasSnapshot> {
        self.shared_canvas.lock().ok().map(|g| g.clone())
    }

    fn allows_live_edits(&self) -> bool {
        self.allow_live_edits.load(Ordering::Relaxed)
    }

    fn apply_live_recipe(
        &self,
        target_path: Option<&Path>,
        new_recipe: DevelopRecipe,
        summary: String,
    ) -> Result<bool, String> {
        if !self.allow_live_edits.load(Ordering::Relaxed) {
            return Err(
                "Live canvas edits are disabled in Rune Darkroom Settings → Agent & MCP."
                    .to_owned(),
            );
        }

        let target_owned = self.live_target(target_path);
        let shared = self.shared_canvas.clone();
        if let Ok(mut guard) = shared.lock() {
            let matches = match (&target_owned, &guard.source_path) {
                (None, _) => true,
                (Some(tp), Some(sp)) => tp == sp,
                (Some(_), None) => false,
            };
            if !matches {
                return Ok(false);
            }
            guard.recipe = new_recipe.clone();
        }

        self.handle.update_if(move |s, tx| {
            let matches = match (&target_owned, &s.image.source_path) {
                (None, _) => true,
                (Some(tp), Some(sp)) => tp == sp,
                (Some(_), None) => false,
            };
            if !matches {
                return false;
            }
            s.apply_external_mcp_recipe_tx(new_recipe, summary, tx);
            true
        });

        Ok(true)
    }

    fn apply_live_cull(
        &self,
        target_path: Option<&Path>,
        rating: Option<u8>,
        flag: Option<CullFlag>,
        color_tag: Option<ColorTag>,
    ) -> Result<bool, String> {
        let target_owned = self.live_target(target_path);
        if let Ok(mut guard) = self.shared_canvas.lock() {
            let matches = match (&target_owned, &guard.source_path) {
                (None, _) => true,
                (Some(tp), Some(sp)) => tp == sp,
                (Some(_), None) => false,
            };
            if !matches {
                return Ok(false);
            }
            if let Some(r) = rating {
                guard.rating = r.min(5);
            }
            if let Some(f) = flag {
                guard.flag = f;
            }
            if let Some(tag) = color_tag {
                guard.color_tag = tag;
            }
        }

        self.handle.update_if(move |s, tx| {
            let matches = match (&target_owned, &s.image.source_path) {
                (None, _) => true,
                (Some(tp), Some(sp)) => tp == sp,
                (Some(_), None) => false,
            };
            if !matches {
                return false;
            }
            if target_owned.is_some() {
                // MCP already persisted the sidecar for the explicit path; update in-memory
                // state and reload revision/history/variants/color_tag without double-writing.
                if let Some(r) = rating {
                    s.catalog.set_active_rating(r);
                }
                if let Some(f) = flag {
                    s.catalog.set_active_flag(f);
                }
                if let Some(tag) = color_tag {
                    s.catalog.set_active_color_tag(tag);
                }
                if let Some(path) = s.image.source_path.as_deref()
                    && let Ok(Some(disk_meta)) = PhotoMeta::load_sidecar(path)
                    && let Some(entry) = s.catalog.active_entry_mut()
                {
                    entry.meta.revision = disk_meta.revision;
                    entry.meta.history = disk_meta.history;
                    entry.meta.rating = disk_meta.rating;
                    entry.meta.flag = disk_meta.flag;
                    entry.meta.color_tag = disk_meta.color_tag;
                    entry.color_tag = disk_meta.color_tag;
                    entry.meta.active_variant_index = disk_meta.active_variant_index;
                    entry.meta.variants = disk_meta.variants;
                }
                s.bump_all_ui_revs();
                s.sync_window_state(tx);
            } else {
                let mut mutated = false;
                if let Some(r) = rating {
                    mutated |= s.catalog.set_active_rating(r);
                }
                if let Some(f) = flag {
                    mutated |= s.catalog.set_active_flag(f);
                }
                if let Some(tag) = color_tag {
                    mutated |= s.catalog.set_active_color_tag(tag);
                }
                if mutated {
                    if !s.demo_mode
                        && let Some(idx) = s.catalog.active_index
                    {
                        let _ = s.catalog.save_entry_sidecar_mut(idx);
                    }
                    s.bump_all_ui_revs();
                    s.sync_window_state(tx);
                }
            }
            true
        });

        Ok(true)
    }

    fn apply_live_metadata(&self, target_path: &Path) -> Result<bool, String> {
        let target = target_path.to_path_buf();
        let Ok(Some(disk)) = PhotoMeta::load_sidecar(&target) else {
            return Ok(false);
        };
        let changed = self.ask_ui(move |s, tx| {
            let changed = crate::metadata_view::reload_entry_metadata(s, &target, &disk);
            if changed {
                s.bump_all_ui_revs();
                s.sync_window_state(tx);
            }
            (changed, changed)
        });
        Ok(changed.unwrap_or(false))
    }

    fn on_photos_renamed(
        &self,
        renamed: &[(std::path::PathBuf, std::path::PathBuf)],
    ) -> Result<bool, String> {
        let pairs = renamed.to_vec();
        let changed = self.ask_ui(move |s, tx| {
            let changed = crate::metadata_view::apply_renames(s, &pairs);
            if changed {
                s.bump_all_ui_revs();
                s.sync_window_state(tx);
            }
            (changed, changed)
        });
        Ok(changed.unwrap_or(false))
    }

    fn control_slideshow(&self, interval_secs: Option<f32>) -> Result<bool, String> {
        let outcome = self.ask_ui(move |s, tx| {
            let ok = match interval_secs {
                Some(iv) => s.start_slideshow_tx(iv, tx),
                None => {
                    s.stop_slideshow_tx(tx);
                    true
                }
            };
            (true, ok)
        });
        match outcome {
            Some(true) => Ok(true),
            Some(false) => Err(
                "The slideshow did not start: no photos match the current catalog filter."
                    .to_owned(),
            ),
            None => {
                Err("The Rune Darkroom GUI did not respond to the slideshow request.".to_owned())
            }
        }
    }

    fn on_activity(&self, tool_name: &str, ok: bool) {
        let tool = tool_name.to_owned();
        self.handle.update_if(move |s, _| {
            s.mcp_request_count = s.mcp_request_count.saturating_add(1);
            s.mcp_last_activity = Some(format!("{tool} • {}", if ok { "ok" } else { "error" }));
            true
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_reply_is_truthful_when_the_ui_drops_or_stalls() {
        // UI answered: the real result is reported.
        let (tx, rx) = mpsc::sync_channel(1);
        tx.send(false).unwrap();
        assert_eq!(await_ui_reply(&rx, Duration::from_millis(50)), Some(false));
        // Closure dropped without running (shutdown): no optimistic success.
        let (tx, rx) = mpsc::sync_channel::<bool>(1);
        drop(tx);
        assert_eq!(await_ui_reply(&rx, Duration::from_secs(5)), None);
        // UI thread stalled: bounded wait, then `None`.
        let (_tx, rx) = mpsc::sync_channel::<bool>(1);
        assert_eq!(await_ui_reply(&rx, Duration::from_millis(20)), None);
    }

    #[test]
    fn slideshow_start_reports_failure_on_empty_catalog() {
        let mut s = AppState::default();
        s.catalog.load_paths(None, Vec::new());
        assert_eq!(s.catalog.len(), 0);
        assert!(!s.start_slideshow(3.0));
        assert!(!s.slideshow.active);
    }

    #[cfg(unix)]
    #[test]
    fn live_target_follows_gui_spelling_of_the_same_file() {
        let dir = std::env::temp_dir().join(format!("rune_bridge_target_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let canon = std::fs::canonicalize(&dir).unwrap();
        let photo = canon.join("a.jpg");
        std::fs::write(&photo, b"x").unwrap();
        let link = canon.with_file_name(format!("rune_bridge_link_{}", std::process::id()));
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&canon, &link).unwrap();

        let agent = link.join("a.jpg");
        assert_ne!(agent, photo);
        assert_eq!(
            resolve_live_target(Some(&agent), Some(&photo)),
            Some(photo.clone())
        );
        // Different files stay distinct; `None` stays `None`.
        std::fs::write(canon.join("b.jpg"), b"y").unwrap();
        assert_eq!(
            resolve_live_target(Some(&canon.join("b.jpg")), Some(&photo)),
            Some(canon.join("b.jpg"))
        );
        assert_eq!(resolve_live_target(None, Some(&photo)), None);
        let _ = std::fs::remove_file(&link);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
