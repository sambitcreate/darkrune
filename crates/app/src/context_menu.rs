//! Native macOS context & pop-up menus built on `Tx::popup_menu`.
//!
//! Provides ready-to-use native `NSMenu` builders and dispatchers for:
//! - Canvas right-click (Zoom, Split Compare, Auto Tone/WB, Pin Color Readout, Reset)
//! - Photo card right-click (Ratings, Flags, Color Tags, Copy/Paste, Variants, Selects, Reveal)
//! - Layer row right-click (Visibility, Duplicate, Invert/Fill/Clear Mask, Reset, Delete)
//! - `+ Add Layer ▾` dropdown (Empty, Filled, Linear/Radial/Luma, AI Subject/Background/Select)

use rune::{PopupAnchor, PopupItem, PopupMenu, Shortcut, Tx};
use rune_editor_core::{ColorTag, CullFlag, MaskShape};

use crate::state::{AppState, CanvasTool};

fn item_with_key(id: &str, title: &str, shortcut: &str) -> PopupItem {
    let item = PopupItem::new(id, title);
    match shortcut.parse::<Shortcut>() {
        Ok(sc) => item.key_equivalent(sc),
        Err(_) => item,
    }
}

/// Builds the native right-click menu for the central photo canvas.
pub fn build_canvas_menu(s: &AppState) -> PopupMenu {
    let is_fit = (s.camera.zoom - 1.0).abs() < 0.03;
    let is_150 = (s.camera.zoom - 1.5).abs() < 0.12;
    let is_200 = (s.camera.zoom - 2.0).abs() < 0.12;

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
                s.camera.reset();
                s.bump_all_ui_revs();
            }
            "zoom_150" => {
                s.camera.zoom = 1.5;
                s.bump_all_ui_revs();
            }
            "zoom_200" => {
                s.camera.zoom = 2.0;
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

/// Builds the native right-click context menu for a filmstrip or grid browser photo card.
pub fn build_photo_card_menu(s: &AppState, idx: usize) -> PopupMenu {
    let entry = s.catalog.entries.get(idx);
    let rating = entry.map_or(0, |e| e.meta.rating);
    let flag = entry.map_or(CullFlag::None, |e| e.meta.flag);
    let color_tag = entry.map_or(ColorTag::None, |e| e.effective_color_tag());
    let has_clipboard = s.catalog.clipboard.is_some();
    let is_disk_photo = !s.demo_mode && entry.is_some_and(|e| e.path.exists());

    let mut rating_menu = PopupMenu::new();
    for stars in 0..=5u8 {
        let title = if stars == 0 {
            "No Rating".to_owned()
        } else {
            format!("{stars} ★")
        };
        rating_menu = rating_menu
            .item(PopupItem::new(format!("rate:{stars}"), title).checked(rating == stars));
    }

    let mut tag_menu = PopupMenu::new();
    for &tag in &ColorTag::ALL {
        tag_menu = tag_menu.item(
            PopupItem::new(format!("tag:{}", tag.cli_slug()), tag.label())
                .checked(color_tag == tag),
        );
    }

    PopupMenu::new()
        .submenu("Set Rating", rating_menu)
        .item(PopupItem::new("flag:pick", "Flag as Pick").checked(flag == CullFlag::Pick))
        .item(PopupItem::new("flag:reject", "Flag as Reject").checked(flag == CullFlag::Reject))
        .item(PopupItem::new("flag:none", "Clear Flag").checked(flag == CullFlag::None))
        .submenu("Color Tag", tag_menu)
        .separator()
        .item(item_with_key("copy_adj", "Copy Adjustments", "mod+shift+c"))
        .item(item_with_key("paste_adj", "Paste Adjustments", "mod+shift+v").enabled(has_clipboard))
        .separator()
        .item(PopupItem::new("new_variant", "New Virtual Variant"))
        .item(PopupItem::new("clone_variant", "Clone Variant"))
        .item(item_with_key(
            "compare_variant",
            "Compare Variant",
            "mod+enter",
        ))
        .separator()
        .item(item_with_key("move_selects", "Move to Selects/", "mod+j").enabled(is_disk_photo))
        .item(PopupItem::new("reveal_finder", "Reveal in Finder").enabled(is_disk_photo))
}

/// Opens the native photo card context menu for catalog entry `idx`.
#[allow(dead_code)]
pub fn show_photo_card_menu(s: &AppState, idx: usize, anchor: impl Into<PopupAnchor>, tx: &mut Tx) {
    let menu = build_photo_card_menu(s, idx);
    tx.popup_menu(menu, anchor, move |s: &mut AppState, picked, tx| {
        let Some(id) = picked else {
            return;
        };
        if let Some(stars_str) = id.strip_prefix("rate:")
            && let Ok(stars) = stars_str.parse::<u8>()
        {
            s.set_entry_rating_tx(idx, stars, tx);
            return;
        }
        if let Some(slug) = id.strip_prefix("tag:")
            && let Some(tag) = ColorTag::ALL.into_iter().find(|t| t.cli_slug() == slug)
        {
            s.set_entry_color_tag_tx(idx, tag, tx);
            return;
        }
        match id {
            "flag:pick" | "flag:reject" | "flag:none" => {
                let target_flag = match id {
                    "flag:pick" => CullFlag::Pick,
                    "flag:reject" => CullFlag::Reject,
                    _ => CullFlag::None,
                };
                if s.catalog.set_flag(idx, target_flag) {
                    if !s.demo_mode {
                        let _ = s.catalog.save_entry_sidecar_mut(idx);
                    }
                    s.bump_all_ui_revs();
                    s.sync_window_state(tx);
                }
            }
            "copy_adj" => {
                if s.catalog.active_index != Some(idx) {
                    s.switch_catalog_index_tx(idx, tx);
                }
                s.copy_adjustments_tx(tx);
            }
            "paste_adj" => {
                if s.catalog.active_index != Some(idx) {
                    s.switch_catalog_index_tx(idx, tx);
                }
                s.paste_selected_adjustments_tx(tx);
            }
            "new_variant" => {
                if s.catalog.active_index != Some(idx) {
                    s.switch_catalog_index_tx(idx, tx);
                }
                s.new_variant_tx(None, tx);
            }
            "clone_variant" => {
                if s.catalog.active_index != Some(idx) {
                    s.switch_catalog_index_tx(idx, tx);
                }
                s.clone_variant_tx(None, tx);
            }
            "compare_variant" => {
                if s.catalog.active_index != Some(idx) {
                    s.switch_catalog_index_tx(idx, tx);
                }
                s.toggle_compare_variant_tx(tx);
            }
            "move_selects" => {
                if s.catalog.active_index != Some(idx) {
                    s.switch_catalog_index_tx(idx, tx);
                }
                s.move_active_to_selects_tx(tx);
            }
            "reveal_finder" => {
                if let Some(entry) = s.catalog.entries.get(idx) {
                    AppState::reveal_path_in_file_manager(&entry.path);
                }
            }
            _ => {}
        }
    });
}

/// Builds the native right-click context menu for an adjustment layer row.
pub fn build_layer_row_menu(s: &AppState, idx: usize) -> PopupMenu {
    let layer = s.recipe.layers.get(idx);
    let enabled = layer.is_some_and(|l| l.enabled);
    let inverted = layer.is_some_and(|l| l.inverted);
    let has_masks = layer.is_some_and(|l| !l.masks.is_empty());

    PopupMenu::new()
        .item(
            PopupItem::new(
                "toggle_visible",
                if enabled { "Hide Layer" } else { "Show Layer" },
            )
            .checked(enabled),
        )
        .item(PopupItem::new("duplicate", "Duplicate Layer"))
        .separator()
        .item(PopupItem::new("invert_mask", "Invert Mask").checked(inverted))
        .item(PopupItem::new("fill_mask", "Fill Mask"))
        .item(PopupItem::new("clear_mask", "Clear Mask").enabled(has_masks))
        .separator()
        .item(PopupItem::new("reset_local", "Reset Local Adjustments"))
        .item(PopupItem::new("delete", "Delete Layer"))
}

/// Opens the native layer row context menu for layer `idx`.
#[allow(dead_code)]
pub fn show_layer_row_menu(s: &AppState, idx: usize, anchor: impl Into<PopupAnchor>, tx: &mut Tx) {
    let menu = build_layer_row_menu(s, idx);
    tx.popup_menu(menu, anchor, move |s: &mut AppState, picked, tx| {
        let Some(id) = picked else {
            return;
        };
        match id {
            "toggle_visible" => s.toggle_layer_enabled_tx(idx, tx),
            "duplicate" => s.duplicate_layer_tx(idx, tx),
            "invert_mask" => {
                s.select_layer(Some(idx));
                s.toggle_active_layer_invert_tx(tx);
            }
            "fill_mask" => {
                s.select_layer(Some(idx));
                s.add_mask_to_active_layer_tx(MaskShape::Filled, tx);
            }
            "clear_mask" => {
                s.select_layer(Some(idx));
                s.clear_active_layer_masks_tx(tx);
            }
            "reset_local" => {
                s.select_layer(Some(idx));
                s.reset_active_layer_adjustments_tx(tx);
            }
            "delete" => s.remove_layer_tx(idx, tx),
            _ => {}
        }
    });
}

/// Builds the native `+ Add Layer ▾` dropdown menu for the Layers inspector card.
pub fn build_add_layer_menu(s: &AppState) -> PopupMenu {
    let can_add = s.recipe.layers.len() < rune_editor_core::MAX_ADJUSTMENT_LAYERS;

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
#[allow(dead_code)]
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
