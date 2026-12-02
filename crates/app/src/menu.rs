//! Native macOS Menu Bar (`rune::MenuItem`) following Apple macOS HIG 5-menu ordering
//! (`File`, `Edit`, `Image`, `View`, `Window`) with ≤8 scannable top-level items per menu,
//! clean submenus, and live enabled/checked synchronization.

use darkrune_core::{ALLOWED_PROFILE_EXTENSIONS, ColorTag, InspectorSide};
use darkrune_decode::SUPPORTED_EXTENSIONS;
use rune::file_dialog::FileDialogOptions;
use rune::{MenuItem, Shortcut, Tx};

use crate::state::{AppState, ProofMargin, ShortcutAction, WorkspaceMode};

fn sc(s: &str) -> Shortcut {
    s.parse().expect("valid menu shortcut")
}

/// Resolves a user-customizable single-key `ShortcutAction` (with optional modifier prefix like
/// `"alt+"`) into a native macOS `MenuItem` key equivalent, falling back to its default key if the
/// character isn't directly representable as a menu key equivalent.
fn sc_action(s: &AppState, action: ShortcutAction, prefix: &str) -> Shortcut {
    let raw = s.shortcuts.key_for(action);
    let token = match raw {
        "\\" => "backslash",
        other => other,
    };
    let spec = if prefix.is_empty() {
        token.to_owned()
    } else {
        format!("{prefix}{token}")
    };
    spec.parse::<Shortcut>().unwrap_or_else(|_| {
        let def = match action.default_key() {
            "\\" => "backslash",
            other => other,
        };
        let fallback = if prefix.is_empty() {
            def.to_owned()
        } else {
            format!("{prefix}{def}")
        };
        sc(&fallback)
    })
}

/// Bare-key (and `alt+key`) menu equivalents are `keys_first`, so they reach the menu only when
/// no field took the press; while a text field is focused they must not toggle UI under the
/// user's typing (same gate as the single-key shortcuts in `on_key`).
fn typing(s: &AppState) -> bool {
    s.any_text_input_focused() || s.workspace.edit_mode || s.workspace.any_modal_or_picker_open()
}

pub fn trigger_open_dialog(tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Open Photo or RAW".into(),
        ..Default::default()
    }
    .filter("Camera RAW & Photos", SUPPORTED_EXTENSIONS);

    tx.open_file(options, |s: &mut AppState, result, tx| match result {
        Ok(Some(path)) => s.open_image_path_tx(path, tx),
        Ok(None) => {}
        Err(err) => s.status_message = Some(format!("Open dialog error: {err}")),
    });
}

pub fn trigger_import_profile_dialog(tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Import Camera Profile (.dcp, .icc, .cube)".into(),
        ..Default::default()
    }
    .filter(
        "Camera Profiles (.dcp, .icc, .cube)",
        ALLOWED_PROFILE_EXTENSIONS,
    );

    tx.open_file(options, |s: &mut AppState, result, tx| match result {
        Ok(Some(path)) => s.import_camera_profile_path_tx(path, tx),
        Ok(None) => {}
        Err(err) => s.status_message = Some(format!("Profile import dialog error: {err}")),
    });
}

pub fn trigger_open_folder(tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Open Photo Folder".into(),
        ..Default::default()
    };

    tx.open_folder(options, |s: &mut AppState, result, tx| match result {
        Ok(Some(dir)) => s.open_folder_tx(dir, tx),
        Ok(None) => {}
        Err(err) => s.status_message = Some(format!("Folder dialog error: {err}")),
    });
}

pub fn trigger_new_session(tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Select Root Folder for New Capture One Session".into(),
        ..Default::default()
    };

    tx.open_folder(options, |s: &mut AppState, result, tx| match result {
        Ok(Some(dir)) => s.create_capture_one_session_tx(dir, tx),
        Ok(None) => {}
        Err(err) => s.status_message = Some(format!("Session dialog error: {err}")),
    });
}

pub fn trigger_watch_hot_folder(tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Select Hot Folder to Watch for New Shots".into(),
        ..Default::default()
    };

    tx.open_folder(options, |s: &mut AppState, result, tx| match result {
        Ok(Some(dir)) => s.start_hot_folder_watch_tx(dir, tx),
        Ok(None) => {}
        Err(err) => s.status_message = Some(format!("Hot Folder dialog error: {err}")),
    });
}

pub fn trigger_export_dialog(s: &AppState, tx: &mut Tx) {
    let stem = s
        .image
        .source_path
        .as_deref()
        .and_then(|p| p.file_stem())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Editorial_Portrait".to_owned());

    let options = FileDialogOptions {
        title: "Export Developed Photo".into(),
        file_name: Some(format!("{stem}_developed.jpg")),
        ..Default::default()
    }
    .filter("JPEG Image", &["jpg", "jpeg"])
    .filter("WebP Image", &["webp"])
    .filter("16-bit PNG", &["png"])
    .filter("16-bit TIFF", &["tiff", "tif"])
    .filter("16-bit Photoshop PSD", &["psd"]);

    tx.save_file(options, |s: &mut AppState, result, tx| match result {
        Ok(Some(dest)) => s.export_to_path_tx(dest, tx),
        Ok(None) => {}
        Err(err) => s.status_message = Some(format!("Export dialog error: {err}")),
    });
}

/// Builds the full native macOS 5-menu snapshot (`App`, `File`, `Edit`, `Image`, `View`, `Window`).
/// Standard Window items (`Close ⌘W`, Minimize, Zoom) are installed by `App::standard_menus()`.
pub fn build_menu_items(s: &AppState) -> Vec<MenuItem<AppState>> {
    let can_undo = s.history.can_undo();
    let can_redo = s.history.can_redo();
    let has_clipboard = s.catalog.has_clipboard();
    let is_split = s.camera.split_compare;
    let exposure_warning = s.camera.exposure_warning;
    let focus_mask = s.camera.focus_mask;
    let crop_mode = s.camera.crop_mode;
    let mask_red = s.camera.mask_overlay_mode == 1;
    let mask_gray = s.camera.mask_overlay_mode == 2;
    let loupe_on = s.camera.loupe_enabled;
    let grid_on = s.show_grid_browser;
    let auto_adv = s.auto_advance;
    let has_compare = s.compare_reference.is_some();
    let can_del_variant = s.active_variant_count() > 1;
    let show_filmstrip = s.show_filmstrip;
    let show_inspector = s.show_inspector;
    let inspector_side = s.workspace.config.inspector_side;
    let solo_mode = s.workspace.config.solo_mode;
    let edit_workspace = s.workspace.edit_mode;
    let has_disk_photo = !s.demo_mode && s.image.source_path.is_some();
    let active_tag = s
        .catalog
        .active_entry()
        .map_or(ColorTag::None, |e| e.effective_color_tag());
    let proof_margin = s.proof_margin;

    // Color Tag submenu items (⌥0..⌥7)
    let color_tag_items: Vec<MenuItem<AppState>> = ColorTag::ALL
        .into_iter()
        .enumerate()
        .map(|(i, tag)| {
            let chord = format!("alt+{i}");
            MenuItem::with_action(tag.label(), move |s: &mut AppState, tx| {
                s.set_active_color_tag_tx(tag, tx);
            })
            .id(format!("image-tag-{}", tag.cli_slug()))
            .key_equivalent(sc(&chord))
            .keys_first()
            .checked(active_tag == tag)
        })
        .collect();

    vec![
        // App menu
        MenuItem::about("About Darkrune", |s: &mut AppState, _| {
            s.show_about = true;
        })
        .id("app-about"),
        MenuItem::new("Check for Updates…", |_: &mut AppState, _| {
            crate::updater::check_for_updates();
        })
        .id("app-check-updates")
        .enabled(s.updater_available),
        MenuItem::new("Settings & Local MCP…", |s: &mut AppState, tx| {
            let next = !s.show_settings;
            s.set_show_settings_tx(next, tx);
        })
        .id("app-settings")
        .key_equivalent(sc("cmd+,")),
        // 1. File menu (≤8 top-level items)
        MenuItem::new("Open Photo…", |_: &mut AppState, tx| {
            trigger_open_dialog(tx)
        })
        .id("file-open")
        .menu("File")
        .key_equivalent(sc("cmd+o")),
        MenuItem::new("Open Folder…", |_: &mut AppState, tx| {
            trigger_open_folder(tx)
        })
        .id("file-open-folder")
        .menu("File")
        .key_equivalent(sc("cmd+shift+o")),
        MenuItem::submenu(
            "Session",
            [
                MenuItem::new("New 4-Folder Session…", |_: &mut AppState, tx| {
                    trigger_new_session(tx)
                })
                .id("file-new-session"),
            ]
            .into_iter()
            .chain(crate::session_templates_ui::session_template_menu_items(
                s.catalog.folder.is_some(),
            ))
            .chain([
                MenuItem::new("Watch Hot Folder…", |_: &mut AppState, tx| {
                    trigger_watch_hot_folder(tx)
                })
                .id("file-watch-hot-folder"),
                MenuItem::separator(),
                MenuItem::new("Move to Selects", |s: &mut AppState, tx| {
                    s.move_active_to_selects_tx(tx)
                })
                .id("file-move-selects")
                .key_equivalent(sc("cmd+j"))
                .enabled(has_disk_photo),
            ]),
        )
        .id("file-session-submenu")
        .menu("File"),
        MenuItem::separator().menu("File"),
        MenuItem::new("Save Sidecar", |s: &mut AppState, tx| s.save_sidecar_tx(tx))
            .id("file-save")
            .menu("File")
            .key_equivalent(sc("cmd+s")),
        MenuItem::new("Export Recipes…", |s: &mut AppState, tx| {
            let next = !s.show_export;
            s.set_show_export_tx(next, tx);
        })
        .id("file-export")
        .menu("File")
        .key_equivalent(sc("cmd+shift+e")),
        MenuItem::new("Quick Single Export…", |s: &mut AppState, tx| {
            trigger_export_dialog(s, tx)
        })
        .id("file-export-single")
        .menu("File")
        .key_equivalent(sc("cmd+alt+e")),
        MenuItem::separator().menu("File"),
        MenuItem::new("Edit With External Editor…", |s: &mut AppState, tx| {
            s.edit_with_external_editor_tx(tx)
        })
        .id("file-edit-external")
        .menu("File")
        .key_equivalent(sc("cmd+shift+w"))
        .enabled(has_disk_photo),
        // 2. Edit menu (5 items)
        MenuItem::new("Undo", |s: &mut AppState, tx| s.undo_tx(tx))
            .id("edit-undo")
            .menu("Edit")
            .key_equivalent(sc("cmd+z"))
            .keys_first()
            .enabled(can_undo),
        MenuItem::new("Redo", |s: &mut AppState, tx| s.redo_tx(tx))
            .id("edit-redo")
            .menu("Edit")
            .key_equivalent(sc("cmd+shift+z"))
            .keys_first()
            .enabled(can_redo),
        MenuItem::separator().menu("Edit").after("selectAll:"),
        MenuItem::new("Copy Adjustments", |s: &mut AppState, tx| {
            s.copy_adjustments_tx(tx)
        })
        .id("edit-copy-adj")
        .menu("Edit")
        .after("selectAll:")
        .key_equivalent(sc("cmd+shift+c")),
        MenuItem::new("Apply Adjustments", |s: &mut AppState, tx| {
            s.paste_selected_adjustments_tx(tx)
        })
        .id("edit-paste-adj")
        .menu("Edit")
        .after("edit-copy-adj")
        .key_equivalent(sc("cmd+shift+v"))
        .enabled(has_clipboard),
        MenuItem::separator().menu("Edit"),
        MenuItem::new("Reset All", |s: &mut AppState, tx| s.reset_recipe_tx(tx))
            .id("edit-reset")
            .menu("Edit")
            .key_equivalent(sc("cmd+r")),
        // 3. Image menu (NEW — 4 scannable top-level items with 3 submenus)
        MenuItem::submenu(
            "Variants",
            [
                MenuItem::new("New Variant", |s: &mut AppState, tx| {
                    s.new_variant_tx(None, tx)
                })
                .id("image-new-variant"),
                MenuItem::new("Clone Variant", |s: &mut AppState, tx| {
                    s.clone_variant_tx(None, tx)
                })
                .id("image-clone-variant"),
                MenuItem::new("Next Variant", |s: &mut AppState, tx| s.next_variant_tx(tx))
                    .id("image-next-variant")
                    .enabled(can_del_variant),
                MenuItem::new("Compare Variant", |s: &mut AppState, tx| {
                    s.toggle_compare_variant_tx(tx)
                })
                .id("image-compare-variant")
                .key_equivalent(sc("cmd+enter"))
                .checked(has_compare),
                MenuItem::separator(),
                MenuItem::new("Delete Active Variant", |s: &mut AppState, tx| {
                    s.delete_active_variant_tx(tx)
                })
                .id("image-delete-variant")
                .enabled(can_del_variant),
            ],
        )
        .id("image-variants-submenu")
        .menu("Image"),
        crate::smart_ui::auto_adjust_menu(s),
        crate::smart_ui::smart_adjustments_menu(s),
        MenuItem::submenu("Color Tag", color_tag_items)
            .id("image-color-tag-submenu")
            .menu("Image"),
        MenuItem::separator().menu("Image"),
        MenuItem::new("Auto-Advance on Cull", |s: &mut AppState, tx| {
            s.auto_advance = !s.auto_advance;
            s.sync_window_state(tx);
        })
        .id("image-auto-advance")
        .menu("Image")
        .checked(auto_adv),
        // 4. View menu (Studio/Develop mode + Zoom, Overlays, Proof Margin, panels)
        MenuItem::new("Studio Mode", |s: &mut AppState, tx| {
            s.set_workspace_mode_tx(WorkspaceMode::Studio, tx)
        })
        .id("view-mode-studio")
        .menu("View")
        .key_equivalent(sc("cmd+1"))
        .checked(s.is_studio_mode()),
        MenuItem::new("Develop Mode", |s: &mut AppState, tx| {
            s.set_workspace_mode_tx(WorkspaceMode::Develop, tx)
        })
        .id("view-mode-develop")
        .menu("View")
        .key_equivalent(sc("cmd+2"))
        .checked(!s.is_studio_mode()),
        MenuItem::separator().menu("View"),
        MenuItem::submenu(
            "Zoom",
            [
                MenuItem::new("Zoom In", |s: &mut AppState, tx| {
                    s.zoom_step_tx(true, tx);
                })
                .id("view-zoom-in")
                .key_equivalent(sc("cmd+plus")),
                MenuItem::new("Zoom Out", |s: &mut AppState, tx| {
                    s.zoom_step_tx(false, tx);
                })
                .id("view-zoom-out")
                .key_equivalent(sc("cmd+minus")),
                MenuItem::separator(),
                MenuItem::new("Zoom to Fit", |s: &mut AppState, _| s.reset_zoom_to_fit())
                    .id("view-zoom-fit")
                    .key_equivalent(sc("cmd+0")),
                MenuItem::new("Zoom 150%", |s: &mut AppState, _| {
                    let anchor = s.toolbar_zoom_anchor_uv();
                    s.zoom_to_preset_at(1.5, anchor);
                })
                .id("view-zoom-150")
                .key_equivalent(sc("cmd+alt+1")),
                MenuItem::new("Zoom 200%", |s: &mut AppState, _| {
                    let anchor = s.toolbar_zoom_anchor_uv();
                    s.zoom_to_preset_at(2.0, anchor);
                })
                .id("view-zoom-200")
                .key_equivalent(sc("cmd+alt+2")),
            ],
        )
        .id("view-zoom-submenu")
        .menu("View"),
        MenuItem::submenu(
            "Overlays & Diagnostics",
            [
                MenuItem::new("Exposure Clipping Warning", |s: &mut AppState, tx| {
                    s.toggle_exposure_warning_tx(tx)
                })
                .id("view-exposure-warning")
                .key_equivalent(sc("cmd+e"))
                .keys_first()
                .checked(exposure_warning),
                MenuItem::new("Focus Mask", |s: &mut AppState, tx| {
                    s.toggle_focus_mask_tx(tx)
                })
                .id("view-focus-mask")
                .key_equivalent(sc("cmd+m"))
                .keys_first()
                .checked(focus_mask),
                MenuItem::separator(),
                MenuItem::new("Red Mask Overlay", |s: &mut AppState, tx| {
                    if !typing(s) {
                        s.toggle_red_mask_overlay_tx(tx)
                    }
                })
                .id("view-mask-red")
                .key_equivalent(sc_action(s, ShortcutAction::RedMaskOverlay, ""))
                .keys_first()
                .checked(mask_red),
                MenuItem::new("Grayscale Mask Overlay", |s: &mut AppState, tx| {
                    if !typing(s) {
                        s.toggle_gray_mask_overlay_tx(tx)
                    }
                })
                .id("view-mask-gray")
                .key_equivalent(sc_action(s, ShortcutAction::RedMaskOverlay, "alt+"))
                .keys_first()
                .checked(mask_gray),
                MenuItem::separator(),
                MenuItem::new("GPU Loupe Magnifier", |s: &mut AppState, tx| {
                    if !typing(s) {
                        s.toggle_loupe_tx(tx)
                    }
                })
                .id("view-loupe")
                .key_equivalent(sc_action(s, ShortcutAction::Loupe, ""))
                .keys_first()
                .checked(loupe_on),
                MenuItem::new("Crop & Geometry Mode", |s: &mut AppState, tx| {
                    if !typing(s) {
                        s.toggle_crop_mode_tx(tx)
                    }
                })
                .id("view-crop-mode")
                .key_equivalent(sc_action(s, ShortcutAction::Crop, ""))
                .keys_first()
                .checked(crop_mode),
            ],
        )
        .id("view-overlays-submenu")
        .menu("View"),
        crate::proof_ui::proof_profile_menu(s),
        MenuItem::submenu(
            "Proof Margin",
            [
                MenuItem::new("Compact (16 pt)", |s: &mut AppState, tx| {
                    s.set_proof_margin_tx(ProofMargin::Compact, tx)
                })
                .id("view-margin-compact")
                .checked(proof_margin == ProofMargin::Compact),
                MenuItem::new("Studio (48 pt)", |s: &mut AppState, tx| {
                    s.set_proof_margin_tx(ProofMargin::Studio, tx)
                })
                .id("view-margin-studio")
                .checked(proof_margin == ProofMargin::Studio),
                MenuItem::new("Exhibition (84 pt)", |s: &mut AppState, tx| {
                    s.set_proof_margin_tx(ProofMargin::Exhibition, tx)
                })
                .id("view-margin-exhibition")
                .checked(proof_margin == ProofMargin::Exhibition),
                MenuItem::separator(),
                MenuItem::new("Cycle Proof Margin", |s: &mut AppState, tx| {
                    s.cycle_proof_margin_tx(tx)
                })
                .id("view-proof-margin")
                .key_equivalent(sc("cmd+shift+m")),
            ],
        )
        .id("view-proof-margin-submenu")
        .menu("View"),
        MenuItem::separator().menu("View"),
        MenuItem::new("Before / After Split", |s: &mut AppState, tx| {
            if typing(s) {
                return;
            }
            s.camera.split_compare = !s.camera.split_compare;
            s.sync_window_state(tx);
        })
        .id("view-compare")
        .menu("View")
        .key_equivalent(sc_action(s, ShortcutAction::CompareSplit, ""))
        .keys_first()
        .checked(is_split),
        MenuItem::new("Grid Browser", |s: &mut AppState, tx| {
            if !typing(s) {
                s.toggle_grid_browser_tx(tx)
            }
        })
        .id("view-grid-browser")
        .menu("View")
        .key_equivalent(sc_action(s, ShortcutAction::GridBrowser, ""))
        .keys_first()
        .checked(grid_on),
        MenuItem::new("Slideshow", |s: &mut AppState, tx| {
            if s.slideshow.active {
                s.stop_slideshow_tx(tx);
            } else {
                let interval = s.slideshow.interval_secs;
                s.start_slideshow_tx(interval, tx);
            }
        })
        .id("view-slideshow")
        .menu("View")
        .checked(s.slideshow.active),
        MenuItem::new("Probe Readout: CMYK", |s: &mut AppState, tx| {
            s.probe_cmyk = !s.probe_cmyk;
            s.sync_window_state(tx);
        })
        .id("view-probe-cmyk")
        .menu("View")
        .checked(s.probe_cmyk),
        MenuItem::separator().menu("View"),
        MenuItem::new("Show Filmstrip", |s: &mut AppState, tx| {
            if typing(s) {
                return;
            }
            s.show_filmstrip = !s.show_filmstrip;
            s.sync_window_state(tx);
        })
        .id("view-filmstrip")
        .menu("View")
        .key_equivalent(sc_action(s, ShortcutAction::Filmstrip, ""))
        .keys_first()
        .checked(show_filmstrip),
        MenuItem::new("Show Inspector", |s: &mut AppState, tx| {
            if typing(s) {
                return;
            }
            s.toggle_inspector();
            s.sync_window_state(tx);
        })
        .id("view-inspector")
        .menu("View")
        .key_equivalent(sc_action(s, ShortcutAction::Inspector, ""))
        .keys_first()
        .checked(show_inspector),
        MenuItem::submenu(
            "Inspector Position",
            [
                MenuItem::new("Dock Left", |s: &mut AppState, tx| {
                    s.set_inspector_side_tx(InspectorSide::Left, tx)
                })
                .id("view-inspector-left")
                .checked(inspector_side == InspectorSide::Left),
                MenuItem::new("Dock Right", |s: &mut AppState, tx| {
                    s.set_inspector_side_tx(InspectorSide::Right, tx)
                })
                .id("view-inspector-right")
                .checked(inspector_side == InspectorSide::Right),
            ],
        )
        .id("view-inspector-position-submenu")
        .menu("View"),
        MenuItem::new(
            "Solo Mode (Auto-Collapse Sibling Panels)",
            |s: &mut AppState, tx| {
                s.set_solo_mode_tx(!s.workspace.config.solo_mode, tx);
            },
        )
        .id("view-solo-mode")
        .menu("View")
        .checked(solo_mode),
        MenuItem::new("Edit Workspace", |s: &mut AppState, tx| {
            s.toggle_workspace_edit_mode_tx(tx);
        })
        .id("view-edit-workspace")
        .menu("View")
        .checked(edit_workspace),
        MenuItem::separator().menu("View"),
        MenuItem::new("Command Palette…", |s: &mut AppState, tx| {
            if s.show_about || s.confirm_close || s.recording_shortcut.is_some() {
                return;
            }
            if s.command_palette.open {
                s.close_command_palette();
            } else {
                s.open_command_palette_tx(tx);
            }
        })
        .id("view-command-palette")
        .menu("View")
        .key_equivalent(sc("cmd+k"))
        .keys_first(),
        // 5. Window menu (augments standard macOS Window menu with layout reset)
        MenuItem::separator().menu("Window"),
        MenuItem::new("Reset Workspace Layout", |s: &mut AppState, tx| {
            s.reset_workspace_layout_tx(tx);
        })
        .id("window-reset-layout")
        .menu("Window"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_key_menu_items_are_gated_while_typing() {
        let mut s = AppState::default();
        assert!(!typing(&s));
        s.browser_search_edit.focused = true;
        assert!(typing(&s));
        s.browser_search_edit.focused = false;
        s.albums.name_edit.focused = true;
        assert!(typing(&s));
    }

    #[test]
    fn updater_availability_changes_menu_hash() {
        let mut s = AppState::default();
        assert!(!s.updater_available);
        let before = s.menu_state_hash();
        s.updater_available = true;
        assert_ne!(before, s.menu_state_hash());
    }
}
