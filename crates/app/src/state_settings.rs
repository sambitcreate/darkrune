//! Persistent settings (`PersistedAppSettings`), dual Light/Dark `UiAppearanceConfig`,
//! workspace layout persistence, and Local MCP toggle methods on `AppState`.

use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use darkrune_core::{CullFilter, WorkspaceLayoutConfig};
use darkrune_mcp::McpSettings;
use rune::{Haptic, Tx};

use crate::state::{AppState, ProofMargin, SettingsSection, ShortcutAction, ShortcutBindings};
use crate::ui::{
    AccentPreset, AmbientLightingMode, AmbientShadowMode, CanvasMat, CardSurface, CornerRoundness,
    InspectorNavStyle, SliderStyle, ThemeMode, UiAppearanceConfig,
};

/// Unified persisted settings written to `~/.config/darkrune/settings.json`
/// (100% backward-compatible with `McpSettings` JSON schema).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistedAppSettings {
    pub mcp: McpSettings,
    pub proof_margin: ProofMargin,
    pub hot_folder_style: Option<String>,
    pub shortcuts: ShortcutBindings,
    /// Configurable Auto Adjust (`⌘L`) checklist (`settings.json → auto_adjust`).
    pub auto_adjust: darkrune_core::auto_adjust::AutoAdjustSettings,
    /// Studio UI Appearance & Style Lab preferences (`settings.json → appearance`).
    pub appearance: UiAppearanceConfig,
    /// Customizable Left/Right darkroom workspace layout (`settings.json → workspace`).
    pub workspace: WorkspaceLayoutConfig,
}

impl Default for PersistedAppSettings {
    fn default() -> Self {
        Self {
            mcp: McpSettings::default(),
            proof_margin: ProofMargin::Compact,
            hot_folder_style: None,
            shortcuts: ShortcutBindings::default(),
            auto_adjust: Default::default(),
            appearance: UiAppearanceConfig::default(),
            workspace: WorkspaceLayoutConfig::default(),
        }
    }
}

fn escape_json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {}
            c => out.push(c),
        }
    }
    out
}

fn unescape_json_str(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if let Some(esc) = chars.next() {
                match esc {
                    '\\' => out.push('\\'),
                    '"' => out.push('"'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    other => out.push(other),
                }
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn extract_object_strings_in_slice(slice: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let Some(open) = slice.find('{') else {
        return map;
    };
    let body = &slice[open + 1..];
    let Some(close) = body.rfind('}') else {
        return map;
    };
    let obj = &body[..close];
    let mut idx = 0;
    let bytes = obj.as_bytes();
    while idx < bytes.len() {
        let Some(k_start) = obj[idx..].find('"') else {
            break;
        };
        let k_abs = idx + k_start + 1;
        let Some(k_end) = obj[k_abs..].find('"') else {
            break;
        };
        let k_str = unescape_json_str(&obj[k_abs..k_abs + k_end]);
        idx = k_abs + k_end + 1;
        let Some(colon) = obj[idx..].find(':') else {
            break;
        };
        idx += colon + 1;
        let val_slice = obj[idx..].trim_start();
        if !val_slice.starts_with('"') {
            break;
        }
        let v_rel_start = obj.len() - val_slice.len() + 1;
        let v_inner = &obj[v_rel_start..];
        let mut escaped = false;
        let mut v_end = None;
        for (i, ch) in v_inner.char_indices() {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                v_end = Some(i);
                break;
            }
        }
        let Some(ve) = v_end else {
            break;
        };
        let v_str = unescape_json_str(&v_inner[..ve]);
        map.insert(k_str, v_str);
        idx = v_rel_start + ve + 1;
    }
    map
}

impl PersistedAppSettings {
    pub fn to_json_pretty(&self) -> String {
        let mut out = String::from("{\n");
        out.push_str(&format!("  \"enabled\": {},\n", self.mcp.enabled));
        out.push_str(&format!("  \"port\": {},\n", self.mcp.port));
        out.push_str(&format!(
            "  \"allow_live_canvas_edits\": {},\n",
            self.mcp.allow_live_canvas_edits
        ));
        out.push_str(&format!(
            "  \"proof_margin\": \"{}\",\n",
            self.proof_margin.slug()
        ));
        if let Some(style) = self.hot_folder_style.as_deref() {
            out.push_str(&format!(
                "  \"hot_folder_style\": \"{}\",\n",
                escape_json_str(style)
            ));
        } else {
            out.push_str("  \"hot_folder_style\": null,\n");
        }
        out.push_str(&format!(
            "  \"auto_adjust\": {},\n",
            self.auto_adjust.to_json_compact()
        ));
        out.push_str(&format!(
            "  \"appearance\": {},\n",
            self.appearance.to_json_object_indented(2)
        ));
        out.push_str(&format!(
            "  \"workspace\": {},\n",
            self.workspace.to_json_pretty_indented(2)
        ));
        out.push_str("  \"shortcuts\": {");
        if !self.shortcuts.overrides.is_empty() {
            out.push('\n');
            let len = self.shortcuts.overrides.len();
            for (i, (k, v)) in self.shortcuts.overrides.iter().enumerate() {
                let comma = if i + 1 < len { "," } else { "" };
                out.push_str(&format!(
                    "    \"{}\": \"{}\"{comma}\n",
                    escape_json_str(k),
                    escape_json_str(v)
                ));
            }
            out.push_str("  }\n");
        } else {
            out.push_str("}\n");
        }
        out.push_str("}\n");
        out
    }

    pub fn from_json_str(text: &str, mcp: McpSettings) -> Self {
        let proof_margin = crate::ui::appearance::extract_top_level_string(text, "proof_margin")
            .and_then(|s| ProofMargin::from_slug(&s))
            .unwrap_or_default();
        let hot_folder_style =
            crate::ui::appearance::extract_top_level_string(text, "hot_folder_style");
        let mut shortcuts = ShortcutBindings::default();
        if let Some((start, end)) =
            crate::ui::appearance::find_top_level_key_value_span(text, "shortcuts")
        {
            for (k, v) in extract_object_strings_in_slice(&text[start..end]) {
                if let Some(action) = ShortcutAction::from_id(&k) {
                    let _ = shortcuts.set_key(action, &v);
                }
            }
        }
        Self {
            mcp,
            proof_margin,
            hot_folder_style,
            shortcuts,
            auto_adjust: darkrune_core::auto_adjust::AutoAdjustSettings::from_settings_json(text),
            appearance: UiAppearanceConfig::from_settings_json(text),
            workspace: WorkspaceLayoutConfig::from_settings_json(text),
        }
    }

    pub fn load() -> Self {
        let mcp = McpSettings::load();
        let Some(path) = WorkspaceLayoutConfig::config_path() else {
            return Self {
                mcp,
                ..Self::default()
            };
        };
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self {
                mcp,
                ..Self::default()
            };
        };
        Self::from_json_str(&text, mcp)
    }

    pub fn save_to_path(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let json = self.to_json_pretty();
        darkrune_core::session::atomic_write_bytes(path, json.as_bytes()).map_err(|e| e.to_string())
    }

    pub fn save(&self) -> Result<PathBuf, String> {
        let path = WorkspaceLayoutConfig::config_path()
            .ok_or_else(|| "Could not determine HOME directory for settings".to_owned())?;
        self.save_to_path(&path)?;
        Ok(path)
    }
}

impl AppState {
    /// Builds the canonical `PersistedAppSettings` snapshot shared by `save_app_settings`
    /// and the Settings → Security live `settings.json` preview.
    pub fn persisted_settings(&self) -> PersistedAppSettings {
        PersistedAppSettings {
            mcp: self.mcp_settings.clone(),
            proof_margin: self.proof_margin,
            hot_folder_style: self.hot_folder_style.clone(),
            shortcuts: self.shortcuts.clone(),
            auto_adjust: self.smart.auto_settings.clone(),
            appearance: self.appearance,
            workspace: self.workspace.config.clone(),
        }
    }

    pub fn save_app_settings(&self) {
        if !cfg!(test) && !self.ephemeral_scene {
            let _ = self.persisted_settings().save();
        }
    }

    /// Deterministic fingerprint of all state fields read by `menu::build_menu_items` so
    /// `sync_native_menu` skips redundant AppKit `NSMenu` rebuilds on slider releases.
    pub(crate) fn menu_state_hash(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.history.can_undo().hash(&mut h);
        self.history.can_redo().hash(&mut h);
        self.catalog.has_clipboard().hash(&mut h);
        self.is_dirty().hash(&mut h);
        self.demo_mode.hash(&mut h);
        self.show_settings.hash(&mut h);
        self.show_export.hash(&mut h);
        self.show_grid_browser.hash(&mut h);
        self.show_filmstrip.hash(&mut h);
        self.show_inspector.hash(&mut h);
        self.show_about.hash(&mut h);
        self.updater_available.hash(&mut h);
        self.camera.split_compare.hash(&mut h);
        self.camera.show_original.hash(&mut h);
        self.camera.crop_mode.hash(&mut h);
        self.camera.loupe_enabled.hash(&mut h);
        self.camera.exposure_warning.hash(&mut h);
        self.camera.focus_mask.hash(&mut h);
        self.camera.mask_overlay_mode.hash(&mut h);
        std::mem::discriminant(&self.camera.soft_proof.profile).hash(&mut h);
        self.camera.soft_proof.gamut_warning.hash(&mut h);
        self.active_tab.index().hash(&mut h);
        std::mem::discriminant(&self.active_tool).hash(&mut h);
        self.active_layer_index.is_some().hash(&mut h);
        self.compare_reference.is_some().hash(&mut h);
        self.appearance.ambient_lighting.hash(&mut h);
        self.appearance.ambient_shadows.hash(&mut h);
        self.appearance.theme_mode.hash(&mut h);
        crate::tokens::last_resolved_dark().hash(&mut h);
        self.workspace.edit_mode.hash(&mut h);
        self.workspace.config.inspector_side.hash(&mut h);
        (self.catalog.len() > 1).hash(&mut h);
        std::mem::discriminant(&self.catalog.filter).hash(&mut h);
        if let CullFilter::MinRating(r) = self.catalog.filter {
            r.hash(&mut h);
        }
        self.auto_advance.hash(&mut h);
        self.slideshow.active.hash(&mut h);
        self.probe_cmyk.hash(&mut h);
        std::mem::discriminant(&self.proof_margin).hash(&mut h);
        self.catalog
            .active_entry()
            .map(|e| e.effective_color_tag())
            .hash(&mut h);
        (self.active_variant_count() > 1).hash(&mut h);
        self.smart.batch_running.hash(&mut h);
        self.smart
            .reference
            .as_ref()
            .map(|r| r.name.as_str())
            .hash(&mut h);
        self.smart.auto_settings.tools.hash(&mut h);
        self.shortcuts.overrides.hash(&mut h);
        self.recipe.is_neutral().hash(&mut h);
        h.finish()
    }

    fn persist_appearance_if_live(&self) {
        if !cfg!(test) && !self.ephemeral_scene {
            let _ = self.appearance.save();
        }
    }

    fn finish_appearance_change(&mut self, tx: &mut Tx) {
        tx.set_color_scheme(self.appearance.window_color_scheme());
        if !crate::app_icon::sync_dock_icon_if_needed(self.appearance.app_icon) {
            tx.wake_after(std::time::Duration::from_millis(40));
        }
        self.persist_appearance_if_live();
        self.bump_all_ui_revs();
        self.sync_window_state(tx);
    }

    pub fn set_app_icon_tx(&mut self, variant: crate::app_icon::AppIconVariant, tx: &mut Tx) {
        if self.appearance.app_icon == variant {
            return;
        }
        self.appearance.app_icon = variant;
        if self.appearance.haptics {
            tx.haptic(Haptic::Selection);
        }
        self.finish_appearance_change(tx);
    }

    pub fn set_theme_mode_tx(&mut self, mode: ThemeMode, tx: &mut Tx) {
        if self.appearance.theme_mode == mode {
            return;
        }
        self.appearance.theme_mode = mode;
        self.finish_appearance_change(tx);
    }

    /// Quick Light <-> Dark toggle for the toolbar Sun/Moon button and `⌘⇧L` shortcut.
    pub fn toggle_light_dark_tx(&mut self, current_dark: bool, tx: &mut Tx) {
        let next = if current_dark {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        };
        if self.appearance.haptics {
            tx.haptic(Haptic::Selection);
        }
        self.set_theme_mode_tx(next, tx);
    }

    pub fn set_accent_tx(&mut self, accent: AccentPreset, tx: &mut Tx) {
        if self.appearance.accent == accent {
            return;
        }
        self.appearance.accent = accent;
        self.finish_appearance_change(tx);
    }

    pub fn set_roundness_tx(&mut self, roundness: CornerRoundness, tx: &mut Tx) {
        if self.appearance.roundness == roundness {
            return;
        }
        self.appearance.roundness = roundness;
        self.finish_appearance_change(tx);
    }

    pub fn set_card_surface_tx(&mut self, surface: CardSurface, tx: &mut Tx) {
        if self.appearance.card_surface == surface {
            return;
        }
        self.appearance.card_surface = surface;
        self.finish_appearance_change(tx);
    }

    pub fn set_slider_style_tx(&mut self, style: SliderStyle, tx: &mut Tx) {
        if self.appearance.slider_style == style {
            return;
        }
        self.appearance.slider_style = style;
        self.finish_appearance_change(tx);
    }

    pub fn set_canvas_mat_tx(&mut self, mat: CanvasMat, tx: &mut Tx) {
        if self.appearance.canvas_mat == mat {
            return;
        }
        self.appearance.canvas_mat = mat;
        self.finish_appearance_change(tx);
    }

    pub fn set_inspector_nav_tx(&mut self, nav: InspectorNavStyle, tx: &mut Tx) {
        if self.appearance.inspector_nav == nav {
            return;
        }
        self.appearance.inspector_nav = nav;
        self.finish_appearance_change(tx);
    }

    pub fn set_ambient_lighting_tx(&mut self, mode: AmbientLightingMode, tx: &mut Tx) {
        if self.appearance.ambient_lighting == mode {
            return;
        }
        self.appearance.ambient_lighting = mode;
        self.finish_appearance_change(tx);
    }

    pub fn set_ambient_shadows_tx(&mut self, mode: AmbientShadowMode, tx: &mut Tx) {
        if self.appearance.ambient_shadows == mode {
            return;
        }
        self.appearance.ambient_shadows = mode;
        self.finish_appearance_change(tx);
    }

    pub fn open_appearance_settings_tx(&mut self, tx: &mut Tx) {
        self.settings_section = SettingsSection::Appearance;
        self.set_show_settings_tx(true, tx);
    }

    pub fn toggle_haptics_tx(&mut self, tx: &mut Tx) {
        self.appearance.haptics = !self.appearance.haptics;
        self.finish_appearance_change(tx);
    }

    pub fn reset_appearance_tx(&mut self, tx: &mut Tx) {
        self.appearance = UiAppearanceConfig::default();
        self.finish_appearance_change(tx);
    }

    pub fn toggle_mcp_server_tx(&mut self, tx: &mut Tx) {
        if self.mcp_server.is_some() {
            self.stop_mcp_server();
            self.mcp_settings.enabled = false;
        } else {
            self.mcp_settings.enabled = true;
            self.start_mcp_server();
            if self.mcp_server.is_none() {
                self.mcp_settings.enabled = false;
            }
        }
        self.save_app_settings();
        self.sync_window_state(tx);
    }

    pub fn toggle_mcp_live_edits_tx(&mut self, tx: &mut Tx) {
        self.mcp_settings.allow_live_canvas_edits = !self.mcp_settings.allow_live_canvas_edits;
        self.mcp_allow_live
            .store(self.mcp_settings.allow_live_canvas_edits, Ordering::SeqCst);
        self.save_app_settings();
        self.sync_window_state(tx);
    }

    pub fn set_mcp_port_tx(&mut self, port: u16, tx: &mut Tx) {
        if self.mcp_settings.port == port {
            return;
        }
        let was_running = self.mcp_server.is_some();
        if was_running {
            self.stop_mcp_server();
        }
        self.mcp_settings.port = port;
        if was_running {
            self.start_mcp_server();
            if self.mcp_server.is_none() {
                self.mcp_settings.enabled = false;
            }
        }
        self.save_app_settings();
        self.sync_window_state(tx);
    }
}
