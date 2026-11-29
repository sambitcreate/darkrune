//! Persistent settings, dual Light/Dark `UiAppearanceConfig`, and Local MCP toggle methods
//! on `AppState`.

use std::sync::atomic::Ordering;

use rune::{Haptic, Tx};

use crate::state::{AppState, PersistedAppSettings};
use crate::ui::{
    AccentPreset, AmbientLightingMode, CanvasMat, CardSurface, CornerRoundness, InspectorNavStyle,
    SliderStyle, ThemeMode, UiAppearanceConfig,
};

impl AppState {
    pub fn save_app_settings(&self) {
        let persisted = PersistedAppSettings {
            mcp: self.mcp_settings.clone(),
            proof_margin: self.proof_margin,
            hot_folder_style: self.hot_folder_style.clone(),
            shortcuts: self.shortcuts.clone(),
            auto_adjust: self.smart.auto_settings.clone(),
            appearance: self.appearance,
        };
        let _ = persisted.save();
    }

    fn persist_appearance_if_live(&self) {
        if !cfg!(test) {
            let _ = self.appearance.save();
        }
    }

    fn finish_appearance_change(&mut self, tx: &mut Tx) {
        tx.set_color_scheme(self.appearance.window_color_scheme());
        if self.appearance.haptics {
            tx.haptic(Haptic::Selection);
        }
        self.persist_appearance_if_live();
        self.bump_all_ui_revs();
        self.sync_window_state(tx);
    }

    pub fn set_theme_mode_tx(&mut self, mode: ThemeMode, tx: &mut Tx) {
        if self.appearance.theme_mode == mode {
            return;
        }
        self.appearance.theme_mode = mode;
        self.resolved_dark = mode.resolve_dark(crate::tokens::last_resolved_dark());
        self.finish_appearance_change(tx);
    }

    /// Quick Light <-> Dark toggle for the toolbar Sun/Moon button and `⌘⇧L` shortcut.
    pub fn toggle_light_dark_tx(&mut self, current_dark: bool, tx: &mut Tx) {
        let next = if current_dark {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        };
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

    pub fn toggle_haptics_tx(&mut self, tx: &mut Tx) {
        self.appearance.haptics = !self.appearance.haptics;
        self.finish_appearance_change(tx);
    }

    pub fn reset_appearance_tx(&mut self, tx: &mut Tx) {
        self.appearance = UiAppearanceConfig::default();
        self.resolved_dark = self
            .appearance
            .resolve_dark(crate::tokens::last_resolved_dark());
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
