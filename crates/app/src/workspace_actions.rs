//! Curated 16-icon studio vector registry, custom action button catalog/executor,
//! and Command Palette (`⌘K`) workspace command integration.

use std::sync::OnceLock;

use rune::{Icon, Tx};
use rune_editor_core::{
    CustomButtonAction, InspectorSide, MaskShape, StylePreset, WorkspaceIconId, builtin_presets,
};
use rune_theme_opencode::icons;

use crate::state::{AppState, CanvasTool, InspectorTab};
use crate::ui::ICON_SUN;

static BUILTIN_PRESETS_CACHE: OnceLock<Vec<StylePreset>> = OnceLock::new();

fn cached_builtin_presets() -> &'static [StylePreset] {
    BUILTIN_PRESETS_CACHE.get_or_init(builtin_presets)
}

static ICON_WS_SPARKLES: Icon = Icon {
    name: "ws-sparkles",
    view: 16.0,
    body: r#"<path d="M8 1.6 9.6 6.4 14.4 8 9.6 9.6 8 14.4 6.4 9.6 1.6 8 6.4 6.4 8 1.6Z" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" fill="none"/>"#,
};
static ICON_WS_SLIDERS: Icon = Icon {
    name: "ws-sliders",
    view: 16.0,
    body: r#"<path d="M2.2 4h11.6M2.2 8h11.6M2.2 12h11.6" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/><circle cx="5.5" cy="4" r="1.5" fill="currentColor"/><circle cx="10.8" cy="8" r="1.5" fill="currentColor"/><circle cx="6.8" cy="12" r="1.5" fill="currentColor"/>"#,
};
static ICON_WS_PALETTE: Icon = Icon {
    name: "ws-palette",
    view: 16.0,
    body: r#"<path d="M8 2a6 6 0 1 0 0 12h1.1a1.5 1.5 0 0 0 1.1-2.5 1.4 1.4 0 0 1 1-2.4H12A2 2 0 0 0 14 7.1 5.5 5.5 0 0 0 8 2Z" stroke="currentColor" stroke-width="1.35" fill="none"/><circle cx="5.5" cy="6.2" r="0.9" fill="currentColor"/><circle cx="8.2" cy="4.8" r="0.9" fill="currentColor"/><circle cx="10.8" cy="6.4" r="0.9" fill="currentColor"/><circle cx="5.2" cy="9.2" r="0.9" fill="currentColor"/>"#,
};
static ICON_WS_WAND: Icon = Icon {
    name: "ws-wand",
    view: 16.0,
    body: r#"<path d="M2.5 13.5 10.2 5.8M9 3.5l1.2 1.2M12.5 7l-1.2-1.2M11.6 2.4v1.5M13.6 4.4h-1.5" stroke="currentColor" stroke-width="1.45" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
static ICON_WS_CROP: Icon = Icon {
    name: "ws-crop",
    view: 16.0,
    body: r#"<path d="M4.5 1.8v9.7h9.7M1.8 4.5h9.7v9.7" stroke="currentColor" stroke-width="1.45" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
static ICON_WS_LAYERS: Icon = Icon {
    name: "ws-layers",
    view: 16.0,
    body: r#"<path d="M8 2.2 14 5.5 8 8.8 2 5.5 8 2.2ZM2 8.5 8 11.8 14 8.5M2 11.2 8 14.2 14 11.2" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
static ICON_WS_APERTURE: Icon = Icon {
    name: "ws-aperture",
    view: 16.0,
    body: r#"<circle cx="8" cy="8" r="5.8" stroke="currentColor" stroke-width="1.35" fill="none"/><path d="M9.6 2.5 6.8 7.5M13.3 5.5H7.6M12.4 11.2 9.2 6.6M6.4 13.5 9.2 8.5M2.7 10.5h5.7M3.6 4.8l3.2 4.6" stroke="currentColor" stroke-width="1.15" stroke-linecap="round"/>"#,
};
static ICON_WS_BOOKMARK: Icon = Icon {
    name: "ws-bookmark",
    view: 16.0,
    body: r#"<path d="M4.2 2.4h7.6a.8.8 0 0 1 .8.8v10.6L8 10.8l-4.6 3V3.2a.8.8 0 0 1 .8-.8Z" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" fill="none"/>"#,
};
static ICON_WS_BOLT: Icon = Icon {
    name: "ws-bolt",
    view: 16.0,
    body: r#"<path d="M9.2 1.8 3.6 8.8h4l-.8 5.4 5.6-7h-4l.8-5.4Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" fill="none"/>"#,
};
static ICON_WS_HEART: Icon = Icon {
    name: "ws-heart",
    view: 16.0,
    body: r#"<path d="M8 13.4s-5.2-3.2-5.2-6.8a3.1 3.1 0 0 1 5.2-2.2 3.1 3.1 0 0 1 5.2 2.2c0 3.6-5.2 6.8-5.2 6.8Z" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" fill="none"/>"#,
};
static ICON_WS_TAG: Icon = Icon {
    name: "ws-tag",
    view: 16.0,
    body: r#"<path d="M2.5 8.6V3.5a1 1 0 0 1 1-1h5.1l5.2 5.2a1 1 0 0 1 0 1.4l-4.7 4.7a1 1 0 0 1-1.4 0L2.5 8.6Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" fill="none"/><circle cx="5.7" cy="5.7" r="1" fill="currentColor"/>"#,
};

/// Resolves any of the 16 curated [`WorkspaceIconId`]s to a static studio [`Icon`].
pub fn workspace_icon(id: WorkspaceIconId) -> &'static Icon {
    match id {
        WorkspaceIconId::Sparkles => &ICON_WS_SPARKLES,
        WorkspaceIconId::Sun => &ICON_SUN,
        WorkspaceIconId::Sliders => &ICON_WS_SLIDERS,
        WorkspaceIconId::Palette => &ICON_WS_PALETTE,
        WorkspaceIconId::Wand => &ICON_WS_WAND,
        WorkspaceIconId::Crop => &ICON_WS_CROP,
        WorkspaceIconId::Layers => &ICON_WS_LAYERS,
        WorkspaceIconId::Camera => &icons::PHOTO,
        WorkspaceIconId::Eye => &icons::EYE,
        WorkspaceIconId::Aperture => &ICON_WS_APERTURE,
        WorkspaceIconId::Bookmark => &ICON_WS_BOOKMARK,
        WorkspaceIconId::Bolt => &ICON_WS_BOLT,
        WorkspaceIconId::Heart => &ICON_WS_HEART,
        WorkspaceIconId::Grid => &icons::GRID_PLUS,
        WorkspaceIconId::Tag => &ICON_WS_TAG,
        WorkspaceIconId::Download => &icons::DOWNLOAD,
    }
}

fn action_meta(action: &CustomButtonAction) -> (Option<&'static str>, WorkspaceIconId) {
    use CustomButtonAction as A;
    use WorkspaceIconId as I;
    match action {
        A::AutoTone => (Some("Auto Tone"), I::Sun),
        A::AutoWb => (Some("Auto WB"), I::Palette),
        A::AutoLevels => (Some("Auto Levels"), I::Sliders),
        A::AutoAdjust => (Some("Auto Adjust"), I::Wand),
        A::CompareSplit => (Some("Split Compare"), I::Eye),
        A::CompareVariant => (Some("Compare Variant"), I::Eye),
        A::CropMode => (Some("Crop Mode"), I::Crop),
        A::Loupe => (Some("Loupe"), I::Eye),
        A::ClippingWarning => (Some("Clipping"), I::Eye),
        A::FocusMask => (Some("Focus Mask"), I::Eye),
        A::SoftProof => (Some("Soft Proof"), I::Palette),
        A::CycleProofMargin => (Some("Proof Margin"), I::Aperture),
        A::AiSubject => (Some("AI Subject"), I::Wand),
        A::AiBackground => (Some("AI Background"), I::Wand),
        A::AiSky => (Some("Sky Gradient"), I::Wand),
        A::AiSelectTool => (Some("AI Select"), I::Wand),
        A::ToggleFilmstrip => (Some("Filmstrip"), I::Layers),
        A::ToggleGridBrowser => (Some("Grid Browser"), I::Grid),
        A::ResetAll => (Some("Reset All"), I::Bolt),
        A::Export => (Some("Export"), I::Download),
        A::SaveSidecar => (Some("Save Sidecar"), I::Bookmark),
        A::ToggleLightDark => (Some("Light / Dark"), I::Sun),
        A::ApplyPreset { .. } => (None, I::Sparkles),
    }
}

/// Human-readable default label for any [`CustomButtonAction`].
pub fn custom_action_label(action: &CustomButtonAction) -> String {
    if let Some(label) = action_meta(action).0 {
        return label.to_owned();
    }
    if let CustomButtonAction::ApplyPreset { preset_id } = action {
        return cached_builtin_presets()
            .iter()
            .find(|p| p.id == preset_id)
            .map(|p| p.name.to_owned())
            .unwrap_or_else(|| format!("Preset: {preset_id}"));
    }
    String::new()
}

/// Default icon paired with each [`CustomButtonAction`].
pub fn custom_action_default_icon(action: &CustomButtonAction) -> WorkspaceIconId {
    action_meta(action).1
}

/// Live active highlight state for toggleable / preset custom buttons.
pub fn is_custom_action_active(s: &AppState, action: &CustomButtonAction) -> bool {
    match action {
        CustomButtonAction::CompareSplit => s.camera.split_compare,
        CustomButtonAction::CompareVariant => s.compare_reference.is_some(),
        CustomButtonAction::CropMode => s.camera.crop_mode,
        CustomButtonAction::Loupe => s.camera.loupe_enabled,
        CustomButtonAction::ClippingWarning => s.camera.exposure_warning,
        CustomButtonAction::FocusMask => s.camera.focus_mask,
        CustomButtonAction::SoftProof => s.camera.soft_proof.is_active(),
        CustomButtonAction::AiSelectTool => s.active_tool == CanvasTool::AiSelect,
        CustomButtonAction::ToggleFilmstrip => s.show_filmstrip,
        CustomButtonAction::ToggleGridBrowser => s.show_grid_browser,
        CustomButtonAction::Export => s.show_export,
        CustomButtonAction::ApplyPreset { preset_id } => {
            s.recipe.preset_name.as_deref().is_some_and(|active_name| {
                active_name.eq_ignore_ascii_case(preset_id)
                    || cached_builtin_presets()
                        .iter()
                        .find(|p| p.id == preset_id)
                        .is_some_and(|p| p.name.eq_ignore_ascii_case(active_name))
            })
        }
        _ => false,
    }
}

/// Executes a [`CustomButtonAction`] directly against [`AppState`] with live window sync.
pub fn execute_custom_action_tx(s: &mut AppState, action: &CustomButtonAction, tx: &mut Tx) {
    // Darkroom-only actions dismiss Settings/Export/Grid so their result is immediately visible.
    if !matches!(
        action,
        CustomButtonAction::Export
            | CustomButtonAction::ToggleGridBrowser
            | CustomButtonAction::ToggleLightDark
            | CustomButtonAction::SaveSidecar
    ) {
        s.show_settings = false;
        s.show_export = false;
        s.show_grid_browser = false;
    }

    match action {
        CustomButtonAction::AutoTone => s.auto_tone_tx(tx),
        CustomButtonAction::AutoWb => s.auto_white_balance_tx(tx),
        CustomButtonAction::AutoLevels => s.auto_levels_tx(tx),
        CustomButtonAction::AutoAdjust => s.run_auto_adjust_tx(tx),
        CustomButtonAction::CompareSplit => {
            s.camera.split_compare = !s.camera.split_compare;
            s.bump_chrome_rev();
            s.sync_window_state(tx);
        }
        CustomButtonAction::CompareVariant => s.toggle_compare_variant_tx(tx),
        CustomButtonAction::CropMode => s.toggle_crop_mode_tx(tx),
        CustomButtonAction::Loupe => s.toggle_loupe_tx(tx),
        CustomButtonAction::ClippingWarning => s.toggle_exposure_warning_tx(tx),
        CustomButtonAction::FocusMask => s.toggle_focus_mask_tx(tx),
        CustomButtonAction::SoftProof => s.toggle_soft_proof_tx(tx),
        CustomButtonAction::CycleProofMargin => s.cycle_proof_margin_tx(tx),
        CustomButtonAction::AiSubject => {
            s.set_active_tab(InspectorTab::Layers);
            s.add_ai_subject_layer_tx(false, tx);
        }
        CustomButtonAction::AiBackground => {
            s.set_active_tab(InspectorTab::Layers);
            s.add_ai_subject_layer_tx(true, tx);
        }
        CustomButtonAction::AiSky => {
            s.set_active_tab(InspectorTab::Layers);
            let shape = MaskShape::LinearGradient {
                start: [0.5, 0.08],
                end: [0.5, 0.52],
                feather: 0.72,
            };
            if s.add_layer_with_shape("Sky Gradient".to_owned(), Some(shape))
                .is_some()
            {
                s.set_canvas_tool(CanvasTool::LinearGradient);
                s.status_message = Some("Added Sky Gradient layer".to_owned());
            }
            s.sync_window_state(tx);
        }
        CustomButtonAction::AiSelectTool => s.set_canvas_tool_tx(CanvasTool::AiSelect, tx),
        CustomButtonAction::ToggleFilmstrip => {
            s.show_filmstrip = !s.show_filmstrip;
            s.bump_all_ui_revs();
            s.sync_window_state(tx);
        }
        CustomButtonAction::ToggleGridBrowser => s.toggle_grid_browser_tx(tx),
        CustomButtonAction::ResetAll => s.reset_recipe_tx(tx),
        CustomButtonAction::Export => {
            let next = !s.show_export;
            s.set_show_export_tx(next, tx);
        }
        CustomButtonAction::SaveSidecar => s.save_sidecar_tx(tx),
        CustomButtonAction::ToggleLightDark => {
            s.toggle_light_dark_tx(crate::tokens::last_resolved_dark(), tx);
        }
        CustomButtonAction::ApplyPreset { preset_id } => s.apply_preset_tx(preset_id, tx),
    }
}

/// Complete catalog of built-in quick actions plus all built-in Darkroom Style Presets.
pub fn all_catalog_actions() -> Vec<CustomButtonAction> {
    use CustomButtonAction as A;
    let mut actions = vec![
        A::AutoAdjust,
        A::AutoTone,
        A::AutoWb,
        A::AutoLevels,
        A::CompareSplit,
        A::CompareVariant,
        A::CropMode,
        A::Loupe,
        A::ClippingWarning,
        A::FocusMask,
        A::SoftProof,
        A::CycleProofMargin,
        A::AiSubject,
        A::AiBackground,
        A::AiSky,
        A::AiSelectTool,
        A::ToggleFilmstrip,
        A::ToggleGridBrowser,
        A::ResetAll,
        A::Export,
        A::SaveSidecar,
        A::ToggleLightDark,
    ];
    for preset in cached_builtin_presets() {
        actions.push(A::ApplyPreset {
            preset_id: preset.id.to_owned(),
        });
    }
    actions
}

/// Workspace entries exposed to the `⌘K` Command Palette (`(id, title, subtitle, shortcut)`).
pub fn workspace_palette_entries(
    s: &AppState,
) -> Vec<(&'static str, &'static str, &'static str, &'static str)> {
    let edit_sub = if s.workspace.edit_mode {
        "Exit Workspace Edit Mode"
    } else {
        "Rearrange cards, custom panels & toolbar"
    };
    let left_sub = if s.workspace.config.inspector_side == InspectorSide::Left {
        "Inspector currently docked on Left"
    } else {
        "Move develop controls to the left edge"
    };
    let right_sub = if s.workspace.config.inspector_side == InspectorSide::Right {
        "Inspector currently docked on Right"
    } else {
        "Move develop controls to the right edge"
    };
    vec![
        ("ws:edit_mode", "Toggle Edit Workspace", edit_sub, ""),
        ("ws:dock_left", "Dock Inspector Left", left_sub, ""),
        ("ws:dock_right", "Dock Inspector Right", right_sub, ""),
        (
            "ws:new_panel",
            "New Custom Tool Panel",
            "Create a custom panel with tools & quick actions",
            "",
        ),
        (
            "ws:reset_layout",
            "Reset Workspace Layout",
            "Restore Left dock, default cards, rail sizes & toolbar",
            "",
        ),
    ]
}

/// Unified `ws:*` Command Palette executor supporting both live (`Some(tx)`) and headless (`None`) callers.
pub fn execute_workspace_palette_action_opt(
    s: &mut AppState,
    id: &str,
    tx: Option<&mut Tx>,
) -> bool {
    match id {
        "ws:edit_mode" => {
            if let Some(t) = tx {
                s.toggle_workspace_edit_mode_tx(t);
            } else if s.workspace.edit_mode {
                s.exit_workspace_edit_mode_silent();
            } else {
                s.reveal_develop_inspector();
                s.workspace.edit_mode = true;
                s.bump_workspace_ui(true, true);
            }
            true
        }
        "ws:dock_left" => {
            if let Some(t) = tx {
                s.set_inspector_side_tx(InspectorSide::Left, t);
            } else {
                s.workspace.config.inspector_side = InspectorSide::Left;
                s.bump_workspace_ui(true, true);
            }
            true
        }
        "ws:dock_right" => {
            if let Some(t) = tx {
                s.set_inspector_side_tx(InspectorSide::Right, t);
            } else {
                s.workspace.config.inspector_side = InspectorSide::Right;
                s.bump_workspace_ui(true, true);
            }
            true
        }
        "ws:new_panel" => {
            if let Some(t) = tx {
                s.set_workspace_edit_mode_tx(true, t);
                s.open_new_panel_editor_tx(t);
            } else {
                s.reveal_develop_inspector();
                s.workspace.edit_mode = true;
                s.open_new_panel_editor();
            }
            true
        }
        "ws:reset_layout" => {
            if let Some(t) = tx {
                s.reset_workspace_layout_tx(t);
            } else {
                s.reset_workspace_layout();
            }
            true
        }
        _ => false,
    }
}
