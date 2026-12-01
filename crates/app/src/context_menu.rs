//! Native macOS context & pop-up menus built on `Tx::popup_menu`.
//!
//! Provides ready-to-use native `NSMenu` builders and dispatchers for:
//! - Canvas right-click (Zoom, Split Compare, Auto Tone/WB, Pin Color Readout, Reset)
//! - Photo card right-click (Ratings, Flags, Color Tags, Copy/Paste, Variants, Selects, Reveal)
//! - Layer row right-click (Visibility, Duplicate, Invert/Fill/Clear Mask, Reset, Delete)
//! - `+ Add Layer ▾` dropdown (Empty, Filled, Linear/Radial/Luma, AI Subject/Background/Select)

use std::path::{Path, PathBuf};

use darkrune_core::{ColorTag, CullFlag, MaskShape};
use rune::{LiveRegion, PointerPress, PopupAnchor, PopupItem, PopupMenu, Shortcut, Tx};

use crate::state::{AppState, CanvasTool};

fn item_with_key(id: &str, title: &str, shortcut: &str) -> PopupItem {
    let item = PopupItem::new(id, title);
    match shortcut.parse::<Shortcut>() {
        Ok(sc) => item.key_equivalent(sc),
        Err(_) => item,
    }
}

fn menu_shortcut(spec: &str) -> Shortcut {
    spec.parse().expect("valid photo context menu shortcut")
}

fn photo_menu_item(id: &str, title: &str, key: Option<&str>, symbol: &str) -> PopupItem {
    let item = PopupItem::new(id, title).symbol(symbol);
    match key {
        Some(sc) => item.key_equivalent(menu_shortcut(sc)),
        None => item,
    }
}

/// Builds the native right-click menu for the central photo canvas.
pub fn build_canvas_menu(s: &AppState) -> PopupMenu {
    let active_detent = s.camera.active_zoom_detent();
    let is_fit = active_detent == Some(0);
    let is_150 = active_detent == Some(1);
    let is_200 = active_detent == Some(2);

    PopupMenu::new()
        .item(item_with_key("zoom_fit", "Zoom to Fit", "mod+0").checked(is_fit))
        .item(item_with_key("zoom_150", "Zoom 150%", "mod+1").checked(is_150))
        .item(item_with_key("zoom_200", "Zoom 200%", "mod+2").checked(is_200))
        .separator()
        .item(
            PopupItem::new("toggle_split", "Before / After Split").checked(s.camera.split_compare),
        )
        .item(PopupItem::new("toggle_loupe", "GPU Loupe").checked(s.camera.loupe_enabled))
        .item(
            item_with_key("toggle_clipping", "Exposure Clipping Warning", "mod+e")
                .checked(s.camera.exposure_warning),
        )
        .separator()
        .item(PopupItem::new("auto_tone", "Auto Tone"))
        .item(PopupItem::new("auto_wb", "Auto White Balance"))
        .item(PopupItem::new("pin_readout", "Pin Color Readout"))
        .separator()
        .item(item_with_key(
            "reset_adjustments",
            "Reset Adjustments",
            "mod+r",
        ))
}

/// Opens the native canvas right-click menu at `anchor`, optionally pinning readout at `local_xy`.
pub fn show_canvas_menu(
    s: &AppState,
    anchor: impl Into<PopupAnchor>,
    local_xy: Option<(f32, f32)>,
    tx: &mut Tx,
) {
    let menu = build_canvas_menu(s);
    tx.popup_menu(menu, anchor, move |s: &mut AppState, picked, tx| {
        let Some(id) = picked else {
            return;
        };
        match id {
            "zoom_fit" => {
                s.reset_zoom_to_fit();
                s.bump_all_ui_revs();
            }
            "zoom_150" => {
                let anchor = match local_xy {
                    Some((lx, ly)) => s.viewport_local_to_uv(lx, ly),
                    None => s.toolbar_zoom_anchor_uv(),
                };
                s.zoom_to_preset_at(1.5, anchor);
                s.bump_all_ui_revs();
            }
            "zoom_200" => {
                let anchor = match local_xy {
                    Some((lx, ly)) => s.viewport_local_to_uv(lx, ly),
                    None => s.toolbar_zoom_anchor_uv(),
                };
                s.zoom_to_preset_at(2.0, anchor);
                s.bump_all_ui_revs();
            }
            "toggle_split" => {
                s.camera.split_compare = !s.camera.split_compare;
                s.bump_all_ui_revs();
                s.sync_window_state(tx);
            }
            "toggle_loupe" => s.toggle_loupe_tx(tx),
            "toggle_clipping" => s.toggle_exposure_warning_tx(tx),
            "auto_tone" => s.auto_tone_tx(tx),
            "auto_wb" => s.auto_white_balance_tx(tx),
            "pin_readout" => {
                if let Some((lx, ly)) = local_xy {
                    s.pin_color_readout_at_viewport_tx(lx, ly, tx);
                } else {
                    s.toggle_readout_picker_tx(tx);
                }
            }
            "reset_adjustments" => s.reset_recipe_tx(tx),
            _ => {}
        }
    });
}

/// Resolves a catalog entry stably by path (fast-pathing `hint_idx` when unchanged)
/// so virtualized row/card handlers never act on the wrong photo after reordering,
/// filtering, moving, or removing entries. Returns `None` if `path` is no longer present.
pub(crate) fn resolve_catalog_index(s: &AppState, path: &Path, hint_idx: usize) -> Option<usize> {
    if s.catalog
        .entries
        .get(hint_idx)
        .is_some_and(|e| e.path == path)
    {
        return Some(hint_idx);
    }
    s.catalog.entries.iter().position(|e| e.path == path)
}

/// Builds the native macOS right-click context menu shared across Grid Browser cards,
/// List View rows, and Filmstrip cards.
pub fn build_photo_context_menu(s: &AppState, idx: usize) -> PopupMenu {
    let entry = s.catalog.entries.get(idx);
    let rating = entry.map_or(0, |e| e.meta.rating);
    let flag = entry.map_or(CullFlag::None, |e| e.meta.flag);
    let color_tag = entry.map_or(ColorTag::None, |e| e.effective_color_tag());
    let has_clipboard = s.catalog.has_clipboard();
    let on_disk = !s.demo_mode && entry.is_some_and(|e| e.path.exists());
    let compare_label = if s.compare_reference.is_some() {
        "Clear Compare Variant"
    } else {
        "Compare Variant"
    };

    let mut rating_menu = PopupMenu::new().item(
        PopupItem::new("rate-0", "No Rating")
            .checked(rating == 0)
            .key_equivalent(menu_shortcut("0")),
    );
    for r in 1..=5u8 {
        rating_menu = rating_menu.item(
            PopupItem::new(format!("rate-{r}"), "★".repeat(usize::from(r)))
                .checked(rating == r)
                .key_equivalent(menu_shortcut(&r.to_string())),
        );
    }

    let mut tag_menu = PopupMenu::new();
    for &tag in &ColorTag::ALL {
        tag_menu = tag_menu.item(
            PopupItem::new(format!("tag-{}", tag.cli_slug()), tag.label())
                .checked(color_tag == tag),
        );
    }

    PopupMenu::new()
        .submenu("Rating", rating_menu)
        .separator()
        .item(
            photo_menu_item("flag-pick", "Pick", Some("p"), "checkmark.circle")
                .checked(flag == CullFlag::Pick),
        )
        .item(
            photo_menu_item("flag-reject", "Reject", Some("x"), "xmark.circle")
                .checked(flag == CullFlag::Reject),
        )
        .item(
            photo_menu_item("flag-none", "Clear Flag", Some("u"), "circle.slash")
                .enabled(flag != CullFlag::None),
        )
        .separator()
        .submenu("Color Tag", tag_menu)
        .separator()
        .item(photo_menu_item(
            "copy-adj",
            "Copy Adjustments",
            Some("cmd+shift+c"),
            "doc.on.doc",
        ))
        .item(
            photo_menu_item(
                "paste-adj",
                "Paste Adjustments",
                Some("cmd+shift+v"),
                "doc.on.clipboard",
            )
            .enabled(has_clipboard),
        )
        .separator()
        .item(photo_menu_item(
            "new-variant",
            "New Virtual Variant",
            None,
            "plus.square.on.square",
        ))
        .item(photo_menu_item(
            "compare-variant",
            compare_label,
            Some("cmd+enter"),
            "rectangle.split.2x1",
        ))
        .separator()
        .item(
            photo_menu_item(
                "move-selects",
                "Move to Selects",
                Some("cmd+j"),
                "folder.badge.plus",
            )
            .enabled(on_disk),
        )
        .item(photo_menu_item("reveal-finder", "Reveal in Finder", None, "folder").enabled(on_disk))
}

/// Opens the native macOS right-click context menu for the photo identified by `path`
/// (with `hint_idx`) at pointer position `at`.
pub(crate) fn open_photo_context_menu_by_path(
    s: &AppState,
    path: &Path,
    hint_idx: usize,
    at: PointerPress,
    tx: &mut Tx,
) {
    let Some(idx) = resolve_catalog_index(s, path, hint_idx) else {
        return;
    };
    let menu = build_photo_context_menu(s, idx);
    let owned_path: PathBuf = s.catalog.entries[idx].path.clone();
    tx.popup_menu(menu, at, move |s: &mut AppState, picked, tx| {
        if let Some(action) = picked
            && let Some(target) = resolve_catalog_index(s, &owned_path, idx)
        {
            apply_photo_context_action(s, target, action, tx);
        }
    });
}

fn ensure_active_catalog_index(s: &mut AppState, idx: usize, tx: &mut Tx) {
    if s.catalog.active_index != Some(idx) {
        s.switch_catalog_index_tx(idx, tx);
    }
}

fn set_entry_flag_tx(s: &mut AppState, index: usize, flag: CullFlag, tx: &mut Tx) {
    if s.catalog.active_index == Some(index) {
        let cur = s
            .catalog
            .entries
            .get(index)
            .map_or(CullFlag::None, |e| e.meta.flag);
        if flag == CullFlag::None {
            if cur != CullFlag::None {
                s.toggle_active_flag_tx(cur, tx);
            }
        } else if cur != flag {
            s.toggle_active_flag_tx(flag, tx);
        }
        return;
    }
    if s.catalog.set_flag(index, flag) {
        if !s.demo_mode {
            let _ = s.catalog.save_entry_sidecar_mut(index);
        }
        let msg = match flag {
            CullFlag::Pick => "Flagged as Pick",
            CullFlag::Reject => "Flagged as Reject",
            CullFlag::None => "Cleared culling flag",
        };
        s.status_message = Some(msg.to_owned());
        s.sync_window_state(tx);
        tx.announce(msg, LiveRegion::Polite);
    }
}

fn apply_photo_context_action(s: &mut AppState, idx: usize, action: &str, tx: &mut Tx) {
    if let Some(rest) = action.strip_prefix("rate-") {
        if let Ok(r) = rest.parse::<u8>() {
            s.set_entry_rating_tx(idx, r.min(5), tx);
        }
        return;
    }
    if let Some(slug) = action.strip_prefix("tag-") {
        if let Some(&tag) = ColorTag::ALL.iter().find(|t| t.cli_slug() == slug) {
            s.set_entry_color_tag_tx(idx, tag, tx);
        }
        return;
    }
    match action {
        "flag-pick" => set_entry_flag_tx(s, idx, CullFlag::Pick, tx),
        "flag-reject" => set_entry_flag_tx(s, idx, CullFlag::Reject, tx),
        "flag-none" => set_entry_flag_tx(s, idx, CullFlag::None, tx),
        "copy-adj" => {
            if s.catalog.active_index == Some(idx) {
                s.copy_adjustments_tx(tx);
            } else if let Some(recipe) = s.catalog.entries.get(idx).map(|e| e.meta.recipe.clone()) {
                s.catalog.copy_adjustments(&recipe);
                s.status_message = Some("Copied develop adjustments to clipboard".to_owned());
                s.sync_window_state(tx);
                tx.announce("Copied adjustments", LiveRegion::Polite);
            }
        }
        "paste-adj" => {
            ensure_active_catalog_index(s, idx, tx);
            s.paste_selected_adjustments_tx(tx);
        }
        "new-variant" => {
            ensure_active_catalog_index(s, idx, tx);
            s.new_variant_tx(None, tx);
        }
        "compare-variant" => {
            ensure_active_catalog_index(s, idx, tx);
            s.toggle_compare_variant_tx(tx);
        }
        "move-selects" => {
            ensure_active_catalog_index(s, idx, tx);
            s.move_active_to_selects_tx(tx);
        }
        "reveal-finder" => {
            if let Some(path) = s.catalog.entries.get(idx).map(|e| e.path.clone()) {
                if s.demo_mode || !path.exists() {
                    s.status_message =
                        Some("Open a photo from disk to reveal it in Finder".to_owned());
                } else {
                    AppState::reveal_path_in_file_manager(&path);
                    s.status_message = Some(format!(
                        "Revealed {} in Finder",
                        path.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.display().to_string())
                    ));
                }
            }
        }
        _ => {}
    }
}

/// Resolves an adjustment layer stably by `layer_id` (fast-pathing `hint_idx` when unchanged)
/// so async menu callbacks never mutate the wrong layer after reordering, deletion, or photo switch.
fn resolve_layer_index(s: &AppState, layer_id: &str, hint_idx: usize) -> Option<usize> {
    if s.recipe
        .layers
        .get(hint_idx)
        .is_some_and(|l| l.id == layer_id)
    {
        return Some(hint_idx);
    }
    s.recipe.layers.iter().position(|l| l.id == layer_id)
}

/// Builds the native right-click context menu for an adjustment layer row.
pub fn build_layer_row_menu(s: &AppState, idx: usize) -> PopupMenu {
    let layer = s.recipe.layers.get(idx);
    let enabled = layer.is_some_and(|l| l.enabled);
    let inverted = layer.is_some_and(|l| l.inverted);
    let has_masks = layer.is_some_and(|l| !l.masks.is_empty());
    let can_duplicate =
        layer.is_some() && s.recipe.layers.len() < darkrune_core::MAX_ADJUSTMENT_LAYERS;

    PopupMenu::new()
        .item(
            PopupItem::new(
                "toggle_visible",
                if enabled { "Hide Layer" } else { "Show Layer" },
            )
            .checked(enabled),
        )
        .item(PopupItem::new("duplicate", "Duplicate Layer").enabled(can_duplicate))
        .separator()
        .item(PopupItem::new("invert_mask", "Invert Mask").checked(inverted))
        .item(PopupItem::new("fill_mask", "Fill Mask"))
        .item(PopupItem::new("clear_mask", "Clear Mask").enabled(has_masks))
        .separator()
        .item(PopupItem::new("reset_local", "Reset Local Adjustments"))
        .item(PopupItem::new("delete", "Delete Layer"))
}

/// Opens the native layer row context menu for layer `idx`.
pub fn show_layer_row_menu(s: &AppState, idx: usize, anchor: impl Into<PopupAnchor>, tx: &mut Tx) {
    let Some(layer_id) = s.recipe.layers.get(idx).map(|l| l.id.clone()) else {
        return;
    };
    let menu = build_layer_row_menu(s, idx);
    tx.popup_menu(menu, anchor, move |s: &mut AppState, picked, tx| {
        let Some(id) = picked else {
            return;
        };
        let Some(target) = resolve_layer_index(s, &layer_id, idx) else {
            return;
        };
        match id {
            "toggle_visible" => s.toggle_layer_enabled_tx(target, tx),
            "duplicate" => s.duplicate_layer_tx(target, tx),
            "invert_mask" => {
                s.select_layer(Some(target));
                s.toggle_active_layer_invert_tx(tx);
            }
            "fill_mask" => {
                s.select_layer(Some(target));
                s.add_mask_to_active_layer_tx(MaskShape::Filled, tx);
            }
            "clear_mask" => {
                s.select_layer(Some(target));
                s.clear_active_layer_masks_tx(tx);
            }
            "reset_local" => {
                s.select_layer(Some(target));
                s.reset_active_layer_adjustments_tx(tx);
            }
            "delete" => s.remove_layer_tx(target, tx),
            _ => {}
        }
    });
}

/// Builds the native `+ Add Layer ▾` dropdown menu for the Layers inspector card.
pub fn build_add_layer_menu(s: &AppState) -> PopupMenu {
    let can_add = s.recipe.layers.len() < darkrune_core::MAX_ADJUSTMENT_LAYERS;

    PopupMenu::new()
        .item(PopupItem::new("add_empty", "New Empty Adjustment Layer").enabled(can_add))
        .item(PopupItem::new("add_filled", "New Filled Adjustment Layer").enabled(can_add))
        .separator()
        .item(PopupItem::new("add_linear", "Linear Gradient Mask").enabled(can_add))
        .item(PopupItem::new("add_radial", "Radial Gradient Mask").enabled(can_add))
        .item(PopupItem::new("add_luma", "Luma Range Mask").enabled(can_add))
        .separator()
        .item(PopupItem::new("add_ai_subject", "AI Subject Mask").enabled(can_add))
        .item(PopupItem::new("add_ai_background", "AI Background Mask").enabled(can_add))
        .item(PopupItem::new(
            "tool_ai_select",
            "Interactive AI Select (W)",
        ))
}

/// Opens the native `+ Add Layer ▾` dropdown menu anchored to `anchor`.
pub fn show_add_layer_menu(s: &AppState, anchor: impl Into<PopupAnchor>, tx: &mut Tx) {
    let menu = build_add_layer_menu(s);
    tx.popup_menu(menu, anchor, |s: &mut AppState, picked, tx| {
        let Some(id) = picked else {
            return;
        };
        match id {
            "add_empty" => s.add_empty_layer_tx(tx),
            "add_filled" => s.add_filled_layer_tx(tx),
            "add_linear" => s.add_linear_layer_tx(tx),
            "add_radial" => s.add_radial_layer_tx(tx),
            "add_luma" => s.add_luma_layer_tx(tx),
            "add_ai_subject" => s.add_ai_subject_layer_tx(false, tx),
            "add_ai_background" => s.add_ai_subject_layer_tx(true, tx),
            "tool_ai_select" => s.set_canvas_tool_tx(CanvasTool::AiSelect, tx),
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn photo_context_menu_builds_all_actions_cleanly() {
        let state = AppState::default();
        assert!(!state.catalog.entries.is_empty());
        let menu = build_photo_context_menu(&state, 0);
        for id in [
            "rate-0",
            "rate-5",
            "flag-pick",
            "flag-reject",
            "flag-none",
            "tag-red",
            "copy-adj",
            "paste-adj",
            "new-variant",
            "compare-variant",
            "move-selects",
            "reveal-finder",
        ] {
            assert!(menu.find(id).is_some(), "missing context menu item `{id}`");
        }
    }

    #[test]
    fn resolve_catalog_index_returns_none_for_missing_path_and_tracks_moves() {
        let mut state = AppState::default();
        assert!(state.catalog.entries.len() >= 2);
        let p0 = state.catalog.entries[0].path.clone();
        let p1 = state.catalog.entries[1].path.clone();

        // Fast-path hit when hint_idx matches
        assert_eq!(resolve_catalog_index(&state, &p0, 0), Some(0));
        // Tracks entry even after reorder
        state.catalog.entries.swap(0, 1);
        assert_eq!(resolve_catalog_index(&state, &p0, 0), Some(1));
        assert_eq!(resolve_catalog_index(&state, &p1, 1), Some(0));

        // Missing/moved path MUST return None even when hint_idx is in bounds
        let missing = PathBuf::from("/nonexistent/moved_away.dng");
        assert_eq!(resolve_catalog_index(&state, &missing, 0), None);
        assert_eq!(resolve_catalog_index(&state, &missing, 1), None);
    }

    #[test]
    fn layer_row_menu_disables_duplicate_at_cap_and_resolves_by_id() {
        let mut state = AppState::default();
        state.add_layer_with_shape("Sky".to_owned(), Some(MaskShape::Filled));
        let sky_id = state.recipe.layers[0].id.clone();

        let menu_below_cap = build_layer_row_menu(&state, 0);
        assert!(
            menu_below_cap
                .find("duplicate")
                .expect("duplicate item")
                .is_enabled(),
            "duplicate must be enabled below MAX_ADJUSTMENT_LAYERS"
        );

        while state.recipe.layers.len() < darkrune_core::MAX_ADJUSTMENT_LAYERS {
            let n = state.recipe.layers.len() + 1;
            state.add_layer_with_shape(format!("Layer {n}"), None);
        }
        assert_eq!(
            state.recipe.layers.len(),
            darkrune_core::MAX_ADJUSTMENT_LAYERS
        );

        let menu_at_cap = build_layer_row_menu(&state, 0);
        assert!(
            !menu_at_cap
                .find("duplicate")
                .expect("duplicate item")
                .is_enabled(),
            "duplicate must be disabled at MAX_ADJUSTMENT_LAYERS"
        );

        // Add-layer menu keeps Interactive AI Select enabled at cap while disabling creations
        let add_menu = build_add_layer_menu(&state);
        assert!(
            !add_menu
                .find("add_empty")
                .expect("add_empty item")
                .is_enabled()
        );
        assert!(
            add_menu
                .find("tool_ai_select")
                .expect("tool_ai_select item")
                .is_enabled()
        );

        // Layer ID resolution tracks swaps and returns None when deleted
        state.recipe.layers.swap(0, 2);
        assert_eq!(resolve_layer_index(&state, &sky_id, 0), Some(2));
        state.recipe.layers.remove(2);
        assert_eq!(resolve_layer_index(&state, &sky_id, 0), None);
    }
}
