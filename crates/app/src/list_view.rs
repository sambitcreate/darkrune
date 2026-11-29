//! Capture One-style **List View** for the session browser: one compact row per photo with
//! thumbnail, file name, responsive camera · lens, interactive star rating, flag, color tag,
//! edited tool groups and variant count. Virtualized via `El::virtual_rows` with a crisp fixed
//! column header above the scroll viewport and native macOS right-click context menus. Same
//! filters / search / Group Similar stacks as the grid; CLI / MCP equivalent is `rd session scan`.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use rune::{
    El, GrowthSpec, LiveRegion, PointerPress, PopupItem, PopupMenu, Shortcut, SurfaceFit, Tx, col,
    el, row, text,
};
use rune_editor_core::registry::modified_recipe_groups;
use rune_editor_core::{ColorTag, CullFlag};
use rune_kit::{Kit, SegmentedControl};

use crate::state::AppState;
use crate::tokens::{border, color, radius, size, space, ty};

const THUMB_W: f32 = 56.0;
const THUMB_H: f32 = 38.0;
const LIST_ROW_ESTIMATE_H: f32 = 48.0;
const COL_RATING_W: f32 = 92.0;
const COL_FLAG_W: f32 = 64.0;
const COL_TAG_W: f32 = 84.0;
const COL_EDITS_W: f32 = 72.0;
const LIST_NARROW_W: f32 = 680.0;
const LIST_COMPACT_W: f32 = 520.0;

/// Responsive column layout for List View so `NAME` never collapses on narrow stage widths.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ListViewColumns {
    pub show_camera: bool,
    pub show_tag: bool,
    pub show_edits: bool,
    pub col_gap: f32,
    pub rating_w: f32,
    pub flag_w: f32,
    pub tag_w: f32,
    pub edits_w: f32,
}

impl ListViewColumns {
    #[cfg(test)]
    fn fixed_chrome_width(self) -> f32 {
        let mut col_count = 4usize; // thumb, name, rating, flag
        let mut fixed =
            space::HUD_X * 2.0 + space::MD * 2.0 + THUMB_W + self.rating_w + self.flag_w;
        if self.show_camera {
            col_count += 1;
        }
        if self.show_tag {
            col_count += 1;
            fixed += self.tag_w;
        }
        if self.show_edits {
            col_count += 1;
            fixed += self.edits_w;
        }
        fixed + (col_count.saturating_sub(1) as f32) * self.col_gap
    }
}

/// Computes responsive List View column visibility and widths from the laid-out scroll viewport.
pub(crate) fn list_view_columns(viewport_width: Option<f32>) -> ListViewColumns {
    let Some(w) = viewport_width else {
        return ListViewColumns {
            show_camera: true,
            show_tag: true,
            show_edits: true,
            col_gap: space::LG,
            rating_w: COL_RATING_W,
            flag_w: COL_FLAG_W,
            tag_w: COL_TAG_W,
            edits_w: COL_EDITS_W,
        };
    };
    if !w.is_finite() || w <= 1.0 || w >= LIST_NARROW_W {
        ListViewColumns {
            show_camera: true,
            show_tag: true,
            show_edits: true,
            col_gap: space::LG,
            rating_w: COL_RATING_W,
            flag_w: COL_FLAG_W,
            tag_w: COL_TAG_W,
            edits_w: COL_EDITS_W,
        }
    } else if w >= LIST_COMPACT_W {
        ListViewColumns {
            show_camera: false,
            show_tag: true,
            show_edits: true,
            col_gap: space::MD,
            rating_w: 82.0,
            flag_w: 50.0,
            tag_w: 68.0,
            edits_w: 54.0,
        }
    } else {
        ListViewColumns {
            show_camera: false,
            show_tag: false,
            show_edits: false,
            col_gap: space::MD,
            rating_w: 82.0,
            flag_w: 50.0,
            tag_w: 0.0,
            edits_w: 0.0,
        }
    }
}

/// Stable virtual-row key for catalog index `idx` in List View (shared by `virtual_rows` and `scroll_into_view`).
pub(crate) fn list_row_key(s: &AppState, idx: usize) -> String {
    if let Some(entry) = s.catalog.entries.get(idx) {
        format!("lr-{idx}-{}", entry.path.display())
    } else {
        format!("lr-{idx}")
    }
}

/// `Grid | List` layout switch for the browser header.
pub fn layout_toggle(s: &AppState, k: &Kit) -> El {
    SegmentedControl::new(&["Grid", "List"], Some(usize::from(s.browser_list_view)))
        .label("Browser layout")
        .fit()
        .on_pick(|s: &mut AppState, i, tx| {
            s.browser_list_view = i == 1;
            s.sync_window_state(tx);
            crate::browser::reveal_active_photo_tx(s, tx);
        })
        .build(k)
}

fn header_cell(k: &Kit, label: &str, w: Option<f32>) -> El {
    let t = text(label.to_owned())
        .font(ty::mono_micro(k))
        .color(k.c.text_faint);
    match w {
        Some(w) => row().w(w).child(t),
        None => row().grow(1.0).min_w(0.0).child(t),
    }
}

/// Fixed column header rendered directly above the List View scroll viewport (outside `.scroll_edge_fade`).
pub fn list_header(k: &Kit, layout: ListViewColumns) -> El {
    let mut header = row()
        .key("list-view-header")
        .w_full()
        .items_center()
        .gap(layout.col_gap)
        .px(space::MD)
        .pt(space::MD)
        .pb(space::SM)
        .border_sides(
            [border::NONE, border::NONE, border::HAIRLINE, border::NONE],
            k.c.border_muted,
        )
        .child(el().w(THUMB_W).a11y_hidden())
        .child(header_cell(k, "NAME", None));
    if layout.show_camera {
        header = header.child(header_cell(k, "CAMERA · LENS", None));
    }
    header = header
        .child(header_cell(k, "RATING", Some(layout.rating_w)))
        .child(header_cell(k, "FLAG", Some(layout.flag_w)));
    if layout.show_tag {
        header = header.child(header_cell(k, "TAG", Some(layout.tag_w)));
    }
    if layout.show_edits {
        header = header.child(header_cell(k, "EDITS", Some(layout.edits_w)));
    }
    col()
        .key("list-view-header-wrap")
        .w_full()
        .px(space::HUD_X)
        .fill(k.c.page)
        .child(header)
}

fn list_row(s: &AppState, k: &Kit, idx: usize, layout: ListViewColumns) -> El {
    let entry = &s.catalog.entries[idx];
    let active = s.catalog.active_index == Some(idx);
    let rating = entry.meta.rating;
    let tag = entry.effective_color_tag();
    let entry_path = entry.path.clone();
    let name = entry
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| format!("Photo {}", idx + 1));
    let meta_line = match (entry.camera_label.as_deref(), entry.lens_label.as_deref()) {
        (Some(c), Some(l)) => format!("{c} · {l}"),
        (Some(c), None) => c.to_owned(),
        (None, Some(l)) => l.to_owned(),
        (None, None) => "—".to_owned(),
    };
    // The open photo's live recipe is authoritative until it is flushed to the catalog entry.
    let recipe = if active {
        &s.recipe
    } else {
        &entry.meta.recipe
    };
    let edits = modified_recipe_groups(recipe).len();
    let variants = entry.meta.variant_count();

    let mut thumb = el()
        .w(THUMB_W)
        .h(THUMB_H)
        .radius(k.radius.xs)
        .fill(k.c.layer_01)
        .border(border::HAIRLINE, k.c.border_muted);
    if let Some(px) = s.thumbnails.get(&entry.path) {
        thumb = thumb.pixels_fit(px, SurfaceFit::Fill);
    }
    if let Some(badge) = crate::similar::stack_badge(s, k, idx) {
        thumb = thumb.child(badge);
    }

    let mut stars = row().w(layout.rating_w).items_center().gap(space::MICRO);
    for star in 1..=5u8 {
        let filled = star <= rating;
        let star_path = entry_path.clone();
        stars = stars.child(
            el().key(format!("list-{idx}-star-{star}"))
                .role("button")
                .label(format!("Rate {name} {star} stars"))
                .child(
                    text(if filled { "★" } else { "☆" })
                        .font(ty::caption(k))
                        .color(if filled {
                            k.c.warning.fg
                        } else {
                            k.c.text_faint
                        }),
                )
                .on_press_tx(move |s: &mut AppState, tx| {
                    if let Some(target) = resolve_catalog_index(s, &star_path, idx) {
                        let cur = s.catalog.entries[target].meta.rating;
                        let next = if cur == star { 0 } else { star };
                        s.set_entry_rating_tx(target, next, tx);
                    }
                }),
        );
    }

    let (flag_label, flag_color) = match entry.meta.flag {
        CullFlag::Pick => ("Pick", k.c.success.fg),
        CullFlag::Reject => ("Reject", k.c.danger.fg),
        _ => ("—", k.c.text_faint),
    };
    let press_path = entry_path.clone();
    let menu_path = entry_path;

    let mut r = row()
        .key(format!("list-row-{idx}"))
        .role("button")
        .label(format!("Select photo {name}"))
        .focusable(true)
        .focus_ring(border::FOCUS_RING, -border::FOCUS_RING, k.c.border_focus)
        .w_full()
        .items_center()
        .gap(layout.col_gap)
        .px(space::MD)
        .py(space::XS)
        .radius(k.radius.sm)
        .fill(if active { k.c.layer_02 } else { k.c.bg_base })
        .hover(k.c.hover)
        .border(
            border::HAIRLINE,
            if active {
                k.c.border_focus
            } else {
                k.c.border_muted
            },
        )
        .child(thumb)
        .child(
            row().grow(1.0).min_w(0.0).child(
                text(&name)
                    .w_full()
                    .font(ty::control_label_medium(k))
                    .color(if active {
                        k.c.text_base
                    } else {
                        k.c.text_muted
                    })
                    .truncate_fade(),
            ),
        );
    if layout.show_camera {
        r = r.child(
            row().grow(1.0).min_w(0.0).child(
                text(meta_line)
                    .w_full()
                    .font(ty::mono_micro(k))
                    .color(k.c.text_faint)
                    .truncate_fade(),
            ),
        );
    }
    r = r.child(stars).child(
        row()
            .w(layout.flag_w)
            .child(text(flag_label).font(ty::mono_micro(k)).color(flag_color)),
    );
    if layout.show_tag {
        let mut tag_cell = row().w(layout.tag_w).items_center().gap(space::XS);
        if tag != ColorTag::None {
            tag_cell = tag_cell
                .child(
                    el().size(size::COLOR_TAG_DOT, size::COLOR_TAG_DOT)
                        .radius(radius::circle(size::COLOR_TAG_DOT))
                        .fill(color::color_tag_swatch(tag, k))
                        .a11y_hidden(),
                )
                .child(
                    text(tag.label())
                        .grow(1.0)
                        .min_w(0.0)
                        .font(ty::mono_micro(k))
                        .color(k.c.text_muted)
                        .truncate_fade(),
                );
        } else {
            tag_cell = tag_cell.child(text("—").font(ty::mono_micro(k)).color(k.c.text_faint));
        }
        r = r.child(tag_cell);
    }
    if layout.show_edits {
        let edits_text = edits_label(edits, variants);
        r = r.child(
            row().w(layout.edits_w).child(
                text(edits_text)
                    .font(ty::mono_micro(k))
                    .color(k.c.text_muted),
            ),
        );
    }
    let r = r
        .on_press_tx(move |s: &mut AppState, tx| {
            if let Some(target) = resolve_catalog_index(s, &press_path, idx) {
                s.switch_catalog_index_tx(target, tx);
            }
        })
        .on_secondary_press(move |s: &mut AppState, at, tx| {
            open_photo_context_menu_by_path(s, &menu_path, idx, at, tx);
        });
    if entry.meta.flag == CullFlag::Reject && !active {
        r.layer_opacity(color::REJECT_CARD_OPACITY)
    } else {
        r
    }
}

/// `EDITS` column text: number of modified tool groups plus `V<n>` when variants exist.
fn edits_label(edits: usize, variants: usize) -> String {
    match (edits, variants) {
        (0, v) if v > 1 => format!("V{v}"),
        (0, _) => "—".to_owned(),
        (e, v) if v > 1 => format!("{e} · V{v}"),
        (e, _) => e.to_string(),
    }
}

/// Virtualized list body for the browser scroll viewport (`visible` = filtered, stack-collapsed indices).
pub fn list_body(_s: &AppState, _k: &Kit, visible: &[usize], layout: ListViewColumns) -> El {
    let visible_rc = Rc::new(visible.to_vec());
    let vis_for_key = Rc::clone(&visible_rc);
    let vis_for_build = Rc::clone(&visible_rc);

    let virtual_list = col()
        .key("list-view-rows")
        .w_full()
        .gap(space::XS)
        .pt(space::XS)
        .pb(space::HUD_X)
        .growth(GrowthSpec::default())
        .virtual_rows(
            visible_rc.len(),
            LIST_ROW_ESTIMATE_H,
            move |s: &AppState, i: usize| Cow::Owned(list_row_key(s, vis_for_key[i])),
            move |s: &AppState, i: usize| {
                let k = crate::tokens::kit();
                let idx = vis_for_build[i];
                if idx < s.catalog.entries.len() {
                    list_row(s, k, idx, layout)
                } else {
                    el().h(LIST_ROW_ESTIMATE_H)
                }
            },
        )
        .virtual_overscan(1.0, 0.5);

    col()
        .key("list-view-container")
        .w_full()
        .px(space::HUD_X)
        .child(virtual_list)
}

/// Resolves a catalog entry stably by path (fast-pathing `fallback_idx` when unchanged)
/// so virtualized row handlers never act on the wrong photo after reordering or filtering.
pub(crate) fn resolve_catalog_index(
    s: &AppState,
    path: &Path,
    fallback_idx: usize,
) -> Option<usize> {
    if s.catalog
        .entries
        .get(fallback_idx)
        .is_some_and(|e| e.path == path)
    {
        return Some(fallback_idx);
    }
    s.catalog
        .entries
        .iter()
        .position(|e| e.path == path)
        .or_else(|| (fallback_idx < s.catalog.entries.len()).then_some(fallback_idx))
}

fn shortcut(spec: &str) -> Shortcut {
    spec.parse().expect("valid photo context menu shortcut")
}

fn menu_item(id: &str, title: &str, key: Option<&str>, symbol: &str) -> PopupItem {
    let item = PopupItem::new(id, title).symbol(symbol);
    match key {
        Some(sc) => item.key_equivalent(shortcut(sc)),
        None => item,
    }
}

/// Builds the native macOS right-click context menu shared across Grid Browser cards,
/// List View rows, and Filmstrip cards.
pub(crate) fn build_photo_context_menu(s: &AppState, idx: usize) -> PopupMenu {
    let entry = &s.catalog.entries[idx];
    let (rating, flag, color_tag) = (
        entry.meta.rating,
        entry.meta.flag,
        entry.effective_color_tag(),
    );
    let has_clipboard = s.catalog.has_clipboard();
    let on_disk = !s.demo_mode && entry.path.exists();
    let compare_label = if s.compare_reference.is_some() {
        "Clear Compare Variant"
    } else {
        "Compare Variant"
    };

    let mut rating_menu = PopupMenu::new().item(
        PopupItem::new("rate-0", "No Rating")
            .checked(rating == 0)
            .key_equivalent(shortcut("0")),
    );
    for r in 1..=5u8 {
        rating_menu = rating_menu.item(
            PopupItem::new(format!("rate-{r}"), "★".repeat(usize::from(r)))
                .checked(rating == r)
                .key_equivalent(shortcut(&r.to_string())),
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
            menu_item("flag-pick", "Pick", Some("p"), "checkmark.circle")
                .checked(flag == CullFlag::Pick),
        )
        .item(
            menu_item("flag-reject", "Reject", Some("x"), "xmark.circle")
                .checked(flag == CullFlag::Reject),
        )
        .item(
            menu_item("flag-none", "Clear Flag", Some("u"), "circle.slash")
                .enabled(flag != CullFlag::None),
        )
        .separator()
        .submenu("Color Tag", tag_menu)
        .separator()
        .item(menu_item(
            "copy-adj",
            "Copy Adjustments",
            Some("cmd+shift+c"),
            "doc.on.doc",
        ))
        .item(
            menu_item(
                "paste-adj",
                "Paste Adjustments",
                Some("cmd+shift+v"),
                "doc.on.clipboard",
            )
            .enabled(has_clipboard),
        )
        .separator()
        .item(menu_item(
            "new-variant",
            "New Virtual Variant",
            None,
            "plus.square.on.square",
        ))
        .item(menu_item(
            "compare-variant",
            compare_label,
            Some("cmd+enter"),
            "rectangle.split.2x1",
        ))
        .separator()
        .item(
            menu_item(
                "move-selects",
                "Move to Selects",
                Some("cmd+j"),
                "folder.badge.plus",
            )
            .enabled(on_disk),
        )
        .item(menu_item("reveal-finder", "Reveal in Finder", None, "folder").enabled(on_disk))
}

/// Opens the native macOS right-click context menu for the photo identified by `path`
/// (with `fallback_idx`) at pointer position `at`.
pub(crate) fn open_photo_context_menu_by_path(
    s: &AppState,
    path: &Path,
    fallback_idx: usize,
    at: PointerPress,
    tx: &mut Tx,
) {
    let Some(idx) = resolve_catalog_index(s, path, fallback_idx) else {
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

fn reveal_in_finder(s: &mut AppState, path: &Path) {
    if s.demo_mode || !path.exists() {
        s.status_message = Some("Open a photo from disk to reveal it in Finder".to_owned());
        return;
    }
    #[cfg(target_os = "macos")]
    let res = std::process::Command::new("open")
        .arg("-R")
        .arg(path)
        .spawn();
    #[cfg(target_os = "windows")]
    let res = std::process::Command::new("explorer")
        .arg(format!("/select,{}", path.display()))
        .spawn();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let res = std::process::Command::new("xdg-open")
        .arg(path.parent().unwrap_or(path))
        .spawn();
    s.status_message = Some(match res {
        Ok(_) => format!(
            "Revealed {} in Finder",
            path.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string())
        ),
        Err(err) => format!("Reveal in Finder failed: {err}"),
    });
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
                reveal_in_finder(s, &path);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_column_and_layout_default() {
        assert_eq!(edits_label(0, 1), "—");
        assert_eq!(edits_label(0, 2), "V2");
        assert_eq!(edits_label(3, 1), "3");
        assert_eq!(edits_label(3, 2), "3 · V2");
        assert!(
            !AppState::default().browser_list_view,
            "grid stays the default layout"
        );
    }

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
    fn responsive_list_columns_preserve_name_width_on_narrow_viewports() {
        let wide = list_view_columns(None);
        assert!(wide.show_camera && wide.show_tag && wide.show_edits);

        let mid = list_view_columns(Some(620.0));
        assert!(!mid.show_camera && mid.show_tag && mid.show_edits);
        assert!(620.0 - mid.fixed_chrome_width() >= 200.0);

        // Narrow stage (1024px window - 540pt inspector = 484pt) keeps generous NAME width.
        let narrow = list_view_columns(Some(484.0));
        assert!(!narrow.show_camera && !narrow.show_tag && !narrow.show_edits);
        let name_w = 484.0 - narrow.fixed_chrome_width();
        assert!(
            name_w >= 180.0,
            "narrow list NAME column should stay generous, got {name_w}"
        );
    }
}
