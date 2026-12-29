//! Window placement persistence (`App::on_placement` + `App::window_placement`).
//!
//! Persists the main window's frame, display, maximized, and full-screen state to
//! `~/.config/darkrune/window_placement.json` via atomic write, with safe bounds
//! validation and offscreen monitor refit on reopen.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use rune::WindowPlacement;

use crate::tokens::size;

/// Win32 iconic (minimized) sentinel coordinate; never persist or restore this.
const ICONIC_SENTINEL: i32 = -32_000;
/// Upper bound on reasonable restored window dimensions (physical pixels).
const MAX_RESTORE_EDGE: u32 = 16_384;

/// Serializable snapshot of a non-minimized window frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PersistedWindowPlacement {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    pub maximized: bool,
    pub full_screen: bool,
    pub display: Option<[i32; 4]>,
}

impl PersistedWindowPlacement {
    /// Extracts a persistable snapshot from a live `WindowPlacement`, skipping minimized
    /// or degenerate frames.
    pub(crate) fn from_placement(p: WindowPlacement) -> Option<Self> {
        if p.minimized {
            return None;
        }
        let scale = if p.scale.is_finite() && p.scale >= 0.5 && p.scale <= 8.0 {
            p.scale
        } else {
            1.0
        };
        let ((x, y), (width, height)) = if (p.maximized || p.full_screen)
            && let Some(((rx, ry), (rw, rh))) = p.restore
            && rw > 0
            && rh > 0
            && !(rx <= ICONIC_SENTINEL && ry <= ICONIC_SENTINEL)
        {
            ((rx, ry), (rw, rh))
        } else {
            if p.content_size.0 == 0
                || p.content_size.1 == 0
                || (p.position.0 <= ICONIC_SENTINEL && p.position.1 <= ICONIC_SENTINEL)
            {
                return None;
            }
            (p.position, p.content_size)
        };

        let display = p.work_area.or(p.display).and_then(|((dx, dy), (dw, dh))| {
            let dw = i32::try_from(dw).ok()?;
            let dh = i32::try_from(dh).ok()?;
            (dw > 0 && dh > 0).then_some([dx, dy, dw, dh])
        });

        Some(Self {
            x,
            y,
            width,
            height,
            scale,
            maximized: p.maximized,
            full_screen: p.full_screen,
            display,
        })
    }

    /// Validates and refits the persisted frame so a reopened window is never tiny or
    /// stranded completely offscreen.
    pub(crate) fn to_placement(self) -> Option<WindowPlacement> {
        if !self.scale.is_finite() || self.scale < 0.5 || self.scale > 8.0 {
            return None;
        }
        if self.x <= ICONIC_SENTINEL && self.y <= ICONIC_SENTINEL {
            return None;
        }
        let min_w = (f64::from(size::WINDOW_MIN.0) * self.scale).round() as u32;
        let min_h = (f64::from(size::WINDOW_MIN.1) * self.scale).round() as u32;
        if self.width < min_w || self.height < min_h {
            return None;
        }
        let mut w = self.width.min(MAX_RESTORE_EDGE);
        let mut h = self.height.min(MAX_RESTORE_EDGE);
        let mut x = self.x;
        let mut y = self.y;

        let display_tuple = self.display.and_then(|[dx, dy, dw, dh]| {
            let dw_u = u32::try_from(dw).ok()?;
            let dh_u = u32::try_from(dh).ok()?;
            (dw_u > 0 && dh_u > 0).then_some(((dx, dy), (dw_u, dh_u)))
        });

        // Refit into the recorded display bounds if the saved frame fell outside them.
        if let Some(((dx, dy), (dw, dh))) = display_tuple {
            w = w.min(dw).max(min_w.min(dw));
            h = h.min(dh).max(min_h.min(dh));
            let max_x = dx.saturating_add(dw.saturating_sub(w) as i32);
            let max_y = dy.saturating_add(dh.saturating_sub(h) as i32);
            x = x.clamp(dx, max_x.max(dx));
            y = y.clamp(dy, max_y.max(dy));
        }

        Some(WindowPlacement {
            position: (x, y),
            content_position: (x, y),
            content_size: (w, h),
            scale: self.scale,
            maximized: self.maximized,
            minimized: false,
            full_screen: self.full_screen,
            restore: None,
            display: display_tuple,
            work_area: display_tuple,
        })
    }

    fn to_json(self) -> String {
        let disp = match self.display {
            Some([dx, dy, dw, dh]) => format!(",\n  \"display\": [{dx}, {dy}, {dw}, {dh}]"),
            None => String::new(),
        };
        format!(
            "{{\n  \"x\": {},\n  \"y\": {},\n  \"width\": {},\n  \"height\": {},\n  \"scale\": {},\n  \"maximized\": {},\n  \"full_screen\": {}{}\n}}\n",
            self.x,
            self.y,
            self.width,
            self.height,
            self.scale,
            self.maximized,
            self.full_screen,
            disp,
        )
    }

    fn from_json(raw: &str) -> Option<Self> {
        let x = extract_json_i32(raw, "x")?;
        let y = extract_json_i32(raw, "y")?;
        let width = extract_json_u32(raw, "width")?;
        let height = extract_json_u32(raw, "height")?;
        let scale = extract_json_f64(raw, "scale").unwrap_or(1.0);
        let maximized = extract_json_bool(raw, "maximized").unwrap_or(false);
        let full_screen = extract_json_bool(raw, "full_screen").unwrap_or(false);
        let display = extract_json_i32_array4(raw, "display");
        Some(Self {
            x,
            y,
            width,
            height,
            scale,
            maximized,
            full_screen,
            display,
        })
    }
}

fn find_json_value<'a>(raw: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\"");
    let pos = raw.find(&needle)?;
    let rest = &raw[pos + needle.len()..];
    let colon = rest.find(':')?;
    Some(rest[colon + 1..].trim_start())
}

fn extract_json_token<'a>(raw: &'a str, key: &str) -> Option<&'a str> {
    let val = find_json_value(raw, key)?;
    let end = val
        .find([',', '}', ']', '\n', '\r', ' ', '\t'])
        .unwrap_or(val.len());
    Some(&val[..end])
}

fn extract_json_i32(raw: &str, key: &str) -> Option<i32> {
    extract_json_token(raw, key)?.parse().ok()
}

fn extract_json_u32(raw: &str, key: &str) -> Option<u32> {
    extract_json_token(raw, key)?.parse().ok()
}

fn extract_json_f64(raw: &str, key: &str) -> Option<f64> {
    extract_json_token(raw, key)?.parse().ok()
}

fn extract_json_bool(raw: &str, key: &str) -> Option<bool> {
    match extract_json_token(raw, key)? {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn extract_json_i32_array4(raw: &str, key: &str) -> Option<[i32; 4]> {
    let val = find_json_value(raw, key)?;
    let inner = val.strip_prefix('[')?;
    let end = inner.find(']')?;
    let mut parts = inner[..end]
        .split(',')
        .map(|p| p.trim().parse::<i32>().ok());
    Some([
        parts.next()??,
        parts.next()??,
        parts.next()??,
        parts.next()??,
    ])
}

fn placement_file_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("darkrune").join("window_placement.json"))
}

pub(crate) fn load_from_path(path: &Path) -> Option<WindowPlacement> {
    let raw = std::fs::read_to_string(path).ok()?;
    PersistedWindowPlacement::from_json(&raw)?.to_placement()
}

pub(crate) fn save_to_path(path: &Path, placement: WindowPlacement) -> bool {
    let Some(saved) = PersistedWindowPlacement::from_placement(placement) else {
        return false;
    };
    let json = saved.to_json();
    let Some(parent) = path.parent() else {
        return false;
    };
    if std::fs::create_dir_all(parent).is_err() {
        return false;
    }
    let tmp = parent.join(format!(".window_placement.{}.tmp", std::process::id()));
    let write_ok = std::fs::File::create(&tmp)
        .and_then(|mut f| {
            f.write_all(json.as_bytes())?;
            f.sync_all()
        })
        .is_ok();
    if !write_ok {
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    if std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    true
}

/// Loads the last persisted main-window placement if valid.
pub(crate) fn load_window_placement() -> Option<WindowPlacement> {
    if cfg!(test) || rune::tooling::is_headless() {
        return None;
    }
    let path = placement_file_path()?;
    load_from_path(&path)
}

/// Atomically persists the main window's placement (no-op in tests/headless scenes).
pub(crate) fn save_window_placement(placement: WindowPlacement) {
    if cfg!(test) || rune::tooling::is_headless() {
        return;
    }
    if let Some(path) = placement_file_path() {
        let _ = save_to_path(&path, placement);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placement_roundtrip_and_offscreen_refit() {
        let dir =
            std::env::temp_dir().join(format!("darkrune_placement_test_{}", std::process::id()));
        let path = dir.join("window_placement.json");

        // Minimized placement is ignored.
        let min_p = WindowPlacement {
            minimized: true,
            content_size: (1280, 800),
            scale: 2.0,
            ..Default::default()
        };
        assert!(!save_to_path(&path, min_p));

        // Offscreen window is refit inside its recorded display bounds on load.
        let offscreen = WindowPlacement {
            position: (5000, 4000),
            content_position: (5000, 4000),
            content_size: (2400, 1500),
            scale: 2.0,
            maximized: false,
            minimized: false,
            full_screen: false,
            restore: None,
            display: Some(((0, 0), (3024, 1964))),
            work_area: Some(((0, 0), (3024, 1964))),
        };
        assert!(save_to_path(&path, offscreen));
        let restored = load_from_path(&path).expect("restored placement");
        assert_eq!(restored.content_size, (2400, 1500));
        assert!(restored.position.0 >= 0 && restored.position.0 + 2400 <= 3024);
        assert!(restored.position.1 >= 0 && restored.position.1 + 1500 <= 1964);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
