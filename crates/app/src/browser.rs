//! Capture One-style Multi-Column Grid Browser (`G`) with faceted culling filters
//! (`All | Picks | ★3+`, 7 Color Tags, case-insensitive search), Auto-Advance toggle,
//! Variant badges (`V2`), Color Tag dots, interactive star ratings, `El::virtual_rows`
//! virtualization for 1,500+ photo shoots, and native macOS right-click context menus.

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use darkrune_core::{ColorTag, CullFilter, CullFlag};
use rune::{Color, El, GrowthSpec, SurfaceFit, Tx, col, el, icon, row, text, text_input};
use rune_kit::Kit;
use rune_theme_opencode::icons;

use crate::context_menu::{open_photo_context_menu_by_path, resolve_catalog_index};
use crate::menu::{trigger_open_folder, trigger_watch_hot_folder};
use crate::state::AppState;
use crate::tokens::{self, border, color, radius, size, space, ty};
use crate::ui::{
    StudioBadge, StudioBadgeTone, StudioButton, StudioButtonVariant, StudioSegment,
    StudioSegmented, StudioSwitch, studio_text_field_compact,
};

/// Estimated vertical height of one grid card row (padding + preview + 2 text lines + stars).
const GRID_ROW_ESTIMATE_H: f32 = 220.0;

thread_local! {
    static LAST_GRID_COLS: Cell<usize> = const { Cell::new(4) };
}

pub(crate) fn last_grid_cols() -> usize {
    LAST_GRID_COLS.with(Cell::get).clamp(1, 6)
}

/// Computes responsive grid columns (`1..=6`) from the scroll viewport's laid-out width,
/// defaulting cleanly to `4` on initial layout or headless snapshots.
fn grid_column_count(viewport_width: Option<f32>) -> usize {
    let Some(w) = viewport_width else {
        return 4;
    };
    if !w.is_finite() || w <= 1.0 {
        return 4;
    }
    let usable = (w - space::HUD_X * 2.0).max(size::GRID_CARD_W);
    let step = size::GRID_CARD_W + space::XXL;
    let cols = ((usable + space::XXL) / step).floor() as usize;
    cols.clamp(1, 6)
}

/// Stable path-hashed virtual-row key so switching folders never reuses stale row state.
fn grid_row_key(s: &AppState, cols: usize, row_idx: usize, row_indices: &[usize]) -> String {
    let mut hasher = DefaultHasher::new();
    for &idx in row_indices {
        idx.hash(&mut hasher);
        if let Some(entry) = s.catalog.entries.get(idx) {
            entry.path.hash(&mut hasher);
        }
    }
    let path_hash = hasher.finish();
    format!("gr-{cols}-{row_idx}-{path_hash:016x}")
}

/// Computes the exact `virtual_rows` key for the grid row containing `active_idx`.
pub(crate) fn grid_row_key_for_index(s: &AppState, active_idx: usize) -> Option<String> {
    let visible = crate::assist_ui::sort_visible(
        s,
        crate::similar::collapse_visible(s, s.catalog.filtered_indices()),
    );
    let pos = visible.iter().position(|&idx| idx == active_idx)?;
    let cols = last_grid_cols();
    let row_idx = pos / cols;
    let start = row_idx * cols;
    let end = (start + cols).min(visible.len());
    Some(grid_row_key(s, cols, row_idx, &visible[start..end]))
}

/// Reveals the currently active photo inside the visible Grid Browser, List View, or Filmstrip.
pub(crate) fn reveal_active_photo_tx(s: &AppState, tx: &mut Tx) {
    let Some(active_idx) = s.catalog.active_index else {
        return;
    };
    if s.show_grid_browser {
        if s.browser_list_view {
            tx.scroll_into_view_in(
                "grid-browser-scroll",
                crate::list_view::list_row_key(s, active_idx),
            );
        } else if let Some(row_key) = grid_row_key_for_index(s, active_idx) {
            tx.scroll_into_view_in("grid-browser-scroll", row_key);
        }
    } else if s.show_filmstrip {
        tx.scroll_into_view_in("filmstrip-scroll", format!("filmstrip-card-{active_idx}"));
    }
}

/// Steps vertically across rows in Grid View (`Up` / `Down`) and keeps the active row in view.
pub(crate) fn step_grid_browser_row_tx(s: &mut AppState, delta_rows: isize, tx: &mut Tx) {
    let visible = crate::assist_ui::sort_visible(
        s,
        crate::similar::collapse_visible(s, s.catalog.filtered_indices()),
    );
    if visible.is_empty() {
        return;
    }
    let step = last_grid_cols() as isize;
    let cur_pos = s
        .catalog
        .active_index
        .and_then(|active| visible.iter().position(|&idx| idx == active))
        .unwrap_or(0) as isize;
    let target_pos =
        (cur_pos + delta_rows * step).clamp(0, visible.len().saturating_sub(1) as isize) as usize;
    let target_idx = visible[target_pos];
    if s.catalog.active_index == Some(target_idx) {
        reveal_active_photo_tx(s, tx);
    } else {
        s.switch_catalog_index_tx(target_idx, tx);
    }
}

pub fn grid_browser_view(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let (total, picks, _rejects) = s.catalog.counts();
    let visible = crate::assist_ui::sort_visible(
        s,
        crate::similar::collapse_visible(s, s.catalog.filtered_indices()),
    );

    let title_str = s
        .catalog
        .folder
        .as_ref()
        .and_then(|f| f.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Session Browser".to_owned());

    let filter_sel: u8 = match s.catalog.filter {
        CullFilter::All => 0,
        CullFilter::PicksOnly => 1,
        CullFilter::MinRating(_) => 2,
    };
    let filter_ctrl = StudioSegmented::new(
        "grid-filter-seg",
        filter_sel,
        vec![
            StudioSegment::new(0u8, "All"),
            StudioSegment::new(1u8, "Picks"),
            StudioSegment::new(2u8, "★3+"),
        ],
    )
    .compact(true)
    .equal_width(false)
    .aria_label("Grid browser filter")
    .on_select(|s: &mut AppState, i, tx| {
        let next = match i {
            0 => CullFilter::All,
            1 => CullFilter::PicksOnly,
            _ => CullFilter::MinRating(3),
        };
        s.set_filter_tx(next, tx);
    })
    .build(theme);

    // 7 Capture One Color Tag filter dots (+ Clear dot)
    let mut tag_filter_row = row()
        .key("grid-tag-filters")
        .role("radiogroup")
        .label("Filter by color tag")
        .items_center()
        .gap(space::XS)
        .child(
            text("Filter")
                .font(ty::caption(k))
                .color(k.c.text_faint)
                .a11y_hidden(),
        );
    for &tag in &ColorTag::ALL {
        let active = match tag {
            ColorTag::None => s.catalog.color_tag_filter.is_none(),
            t => s.catalog.color_tag_filter == Some(t),
        };
        let fill_col = if tag == ColorTag::None {
            k.c.bg_base
        } else {
            color::color_tag_swatch(tag, k)
        };
        let help = if tag == ColorTag::None {
            "Show all color tags".to_owned()
        } else {
            format!("Filter by {} tag", tag.label())
        };
        let dot_btn = row()
            .key(format!("grid-filter-tag-{}", tag.cli_slug()))
            .role("radio")
            .label(help.clone())
            .help(help)
            .checked(active)
            .focusable(true)
            .size(size::COLOR_TAG_BTN, size::COLOR_TAG_BTN)
            .center()
            .radius(radius::circle(size::COLOR_TAG_BTN))
            .fill(if active {
                k.c.layer_03
            } else {
                Color::TRANSPARENT
            })
            .border(
                if active {
                    border::REGULAR
                } else {
                    border::NONE
                },
                if active {
                    theme.accent
                } else {
                    Color::TRANSPARENT
                },
            )
            .mark(crate::ui::lighting::MARK_CONTROL)
            .child(
                el().size(size::COLOR_TAG_DOT, size::COLOR_TAG_DOT)
                    .radius(radius::circle(size::COLOR_TAG_DOT))
                    .fill(fill_col)
                    .border(border::HAIRLINE, k.c.border_strong)
                    .mark(crate::ui::lighting::MARK_FLAT)
                    .a11y_hidden(),
            )
            .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                let next = if tag == ColorTag::None || s.catalog.color_tag_filter == Some(tag) {
                    None
                } else {
                    Some(tag)
                };
                s.set_color_tag_filter_tx(next, tx);
            });
        tag_filter_row = tag_filter_row.child(dot_btn);
    }

    let mut search_field = studio_text_field_compact(theme, "browser-search-field")
        .child(
            icon(&icons::MAGNIFYING_GLASS, size::ICON_SM)
                .color(theme.ink_faint)
                .a11y_hidden(),
        )
        .child(
            text_input(&s.browser_search_edit, ty::input_text(k))
                .key("browser-search-input")
                .role("searchbox")
                .label("Search file, camera, lens")
                .single_line()
                .truncate_fade()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .color(theme.ink)
                .placeholder("Search file, camera, lens…", theme.ink_faint)
                .caret(theme.ink, theme.accent_ring)
                .on_edit(|s: &mut AppState| &mut s.browser_search_edit)
                .on_input_change(|s: &mut AppState, tx| {
                    let q = s.browser_search_edit.text.clone();
                    s.set_browser_search_tx(q, tx);
                }),
        );
    if s.browser_search_edit.focused {
        search_field = search_field.border(border::HAIRLINE, theme.accent);
    }
    let search_input = el().w(220.0).child(search_field);

    let auto_adv_row = row()
        .items_center()
        .gap(space::SM)
        .child(
            text("Auto-Advance")
                .font(ty::caption(k))
                .color(if s.auto_advance {
                    theme.ink
                } else {
                    theme.ink_muted
                }),
        )
        .child(
            StudioSwitch::new(
                "grid-auto-advance",
                "Auto-Advance on rate, flag, or tag",
                s.auto_advance,
            )
            .on_toggle(|s: &mut AppState, tx| {
                s.auto_advance = !s.auto_advance;
                s.sync_window_state(tx);
            })
            .build(theme),
        );

    let hot_watching = s.hot_folder_watcher.is_some();
    let hot_btn = if hot_watching {
        row()
            .items_center()
            .gap(space::XS)
            .child(
                StudioButton::new("Hot Folder ●")
                    .variant(StudioButtonVariant::Secondary)
                    .compact(true)
                    .active(true)
                    .help("Stop watching hot folder for new arrivals")
                    .on_press_tx(|s: &mut AppState, tx| s.stop_hot_folder_watch_tx(tx))
                    .build(theme),
            )
            .child(
                StudioButton::new("Poll")
                    .variant(StudioButtonVariant::Ghost)
                    .compact(true)
                    .help("Check hot folder for newly arrived photos")
                    .on_press_tx(|s: &mut AppState, tx| s.poll_hot_folder_tx(tx))
                    .build(theme),
            )
    } else {
        row().child(
            StudioButton::new("Hot Folder")
                .variant(StudioButtonVariant::Ghost)
                .compact(true)
                .help("Watch active folder (or pick a folder) for newly arrived photos")
                .on_press_tx(|s: &mut AppState, tx| {
                    if let Some(dir) = s.catalog.folder.clone() {
                        s.start_hot_folder_watch_tx(dir, tx);
                    } else {
                        trigger_watch_hot_folder(tx);
                    }
                })
                .build(theme),
        )
    };

    let header = col()
        .key("grid-browser-header")
        .w_full()
        .gap(space::MD)
        .px(space::HUD_X)
        .py(space::LG)
        .fill(theme.chrome_bg)
        .border_sides(
            [border::NONE, border::NONE, border::REGULAR, border::NONE],
            theme.divider,
        )
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(space::LG)
                .child(
                    row()
                        .items_center()
                        .gap(space::MD)
                        .child(
                            icon(&icons::GRID_PLUS, size::ICON_MD)
                                .color(theme.ink)
                                .a11y_hidden(),
                        )
                        .child(text(title_str).font(ty::brand_title(k)).color(theme.ink))
                        .child(
                            StudioBadge::new(format!("{}/{}", visible.len(), total))
                                .tone(StudioBadgeTone::Neutral)
                                .mono(true)
                                .build(theme),
                        )
                        .child(
                            StudioBadge::new(format!("{picks} Picks"))
                                .tone(StudioBadgeTone::Accent)
                                .build(theme),
                        ),
                )
                .child(
                    row()
                        .items_center()
                        .gap(space::MD)
                        .child(crate::similar::group_similar_toggle(s, k))
                        .child(crate::assist_ui::assist_header(s, k))
                        .child(auto_adv_row)
                        .child(hot_btn)
                        .child(
                            StudioButton::new("Open Folder…")
                                .variant(StudioButtonVariant::Ghost)
                                .compact(true)
                                .icon(&icons::FOLDER_ADD_LEFT)
                                .on_press_tx(|_: &mut AppState, tx| trigger_open_folder(tx))
                                .build(theme),
                        )
                        .child(
                            StudioButton::new("Viewer")
                                .variant(StudioButtonVariant::PrimaryCta)
                                .compact(true)
                                .icon(&icons::PHOTO)
                                .help("Return to Darkroom Viewer (G)")
                                .on_press_tx(|s: &mut AppState, tx| s.toggle_grid_browser_tx(tx))
                                .build(theme),
                        ),
                ),
        )
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(space::LG)
                .child(
                    row()
                        .items_center()
                        .gap(space::LG)
                        .child(crate::list_view::layout_toggle(s, k))
                        .child(filter_ctrl)
                        .child(tag_filter_row)
                        .children(crate::assist_ui::assist_actions(s, k)),
                )
                .child(search_input),
        );

    let cols = rune::memo::layout_with("grid-browser-scroll", |r| grid_column_count(Some(r[2])))
        .unwrap_or(4);
    LAST_GRID_COLS.with(|c| c.set(cols));
    let list_layout = rune::memo::layout_with("grid-browser-scroll", |r| {
        crate::list_view::list_view_columns(Some(r[2]))
    })
    .unwrap_or_else(|| crate::list_view::list_view_columns(None));
    let show_list_header = s.browser_list_view && !visible.is_empty();

    let content = if visible.is_empty() {
        col()
            .key("grid-browser-cards")
            .w_full()
            .gap(space::XXL)
            .padding(space::HUD_X)
            .child(
                row().w_full().h(180.0).center().child(
                    text("No photographs match the current filter or search query")
                        .font(ty::dialog_body(k))
                        .color(k.c.text_muted),
                ),
            )
    } else if s.browser_list_view {
        crate::list_view::list_body(s, k, &visible, list_layout)
    } else {
        let visible_rc = Rc::new(visible);
        let row_count = visible_rc.len().div_ceil(cols);
        let vis_for_key = Rc::clone(&visible_rc);
        let vis_for_build = Rc::clone(&visible_rc);

        col()
            .key("grid-browser-cards")
            .w_full()
            .gap(space::XXL)
            .padding(space::HUD_X)
            .growth(GrowthSpec::default())
            .virtual_rows(
                row_count,
                GRID_ROW_ESTIMATE_H,
                move |s: &AppState, row_idx: usize| {
                    let start = row_idx * cols;
                    let end = (start + cols).min(vis_for_key.len());
                    Cow::Owned(grid_row_key(s, cols, row_idx, &vis_for_key[start..end]))
                },
                move |s: &AppState, row_idx: usize| {
                    let theme = crate::tokens::active_theme();
                    let k = &theme.kit;
                    let start = row_idx * cols;
                    let end = (start + cols).min(vis_for_build.len());
                    let mut r = row().w_full().gap(space::XXL);
                    for &idx in &vis_for_build[start..end] {
                        if idx < s.catalog.entries.len() {
                            r = r.child(grid_photo_card(s, k, idx));
                        }
                    }
                    r
                },
            )
            .virtual_overscan(1.0, 0.5)
    };

    let scroll_vp = crate::scroller::darkroom_vscroll("grid-browser-scroll", k, content)
        .scroll_margin(size::SCROLL_FADE);

    let mut root = col()
        .key("grid-browser-view")
        .role("region")
        .label("Grid browser")
        .grow(1.0)
        .w_full()
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .fill(k.c.page)
        .child(header);
    if show_list_header {
        root = root.child(crate::list_view::list_header(k, list_layout));
    }
    root.child(k.scroll_bar(scroll_vp))
}

fn grid_photo_card(s: &AppState, k: &Kit, idx: usize) -> El {
    let theme = tokens::active_theme();
    let entry = &s.catalog.entries[idx];
    let active = s.catalog.active_index == Some(idx);
    let rejected = entry.meta.flag == CullFlag::Reject;
    let picked = entry.meta.flag == CullFlag::Pick;
    let rating = entry.meta.rating;
    let color_tag = entry.effective_color_tag();
    let variant_count = entry.meta.variant_count();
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
        (None, None) => entry
            .meta
            .recipe
            .preset_name
            .clone()
            .unwrap_or_else(|| "16-bit Linear".to_owned()),
    };

    let mut preview = el()
        .w_full()
        .h(size::GRID_PREVIEW_H)
        .radius(theme.thumb_radius)
        .continuous_corners()
        .fill(theme.recessed_bg)
        .border(border::HAIRLINE, theme.border);
    if let Some(px) = s.thumbnails.get(&entry.path) {
        preview = preview.pixels_fit(px, SurfaceFit::Fill);
    }
    if color_tag != ColorTag::None {
        let dot = size::COLOR_TAG_DOT + 2.0;
        preview = preview.child(
            el().pin(Some(space::SM), Some(space::SM), None, None)
                .size(dot, dot)
                .radius(radius::circle(dot))
                .fill(color::color_tag_swatch(color_tag, k))
                .border(border::REGULAR, k.c.bg_deep)
                .a11y_hidden(),
        );
    }
    if variant_count > 1 {
        preview = preview.child(
            row()
                .pin(Some(space::SM), None, None, Some(space::SM))
                .px(space::TIGHT)
                .py(space::MICRO)
                .radius(theme.thumb_radius)
                .continuous_corners()
                .fill(color::hud_surface_strong(k))
                .border(border::HAIRLINE, k.c.border_strong)
                .child(
                    text(format!("V{variant_count}"))
                        .font(ty::mono_micro(k))
                        .color(k.c.text_base),
                ),
        );
    }
    if let Some(badge) = crate::similar::stack_badge(s, k, idx) {
        preview = preview.child(badge);
    }
    if let Some(badge) = crate::assist_ui::score_badge(s, k, idx) {
        preview = preview.child(badge);
    }
    if picked || rejected {
        let (bg, glyph, fg) = if picked {
            (theme.green, &icons::CHECK, Color::WHITE)
        } else {
            (theme.danger, &icons::CLOSE, Color::WHITE)
        };
        preview = preview.child(
            row()
                .pin(None, Some(space::SM), Some(space::SM), None)
                .size(size::FLAG_BADGE, size::FLAG_BADGE)
                .center()
                .radius(radius::circle(size::FLAG_BADGE))
                .fill(bg)
                .child(icon(glyph, size::ICON_XS).color(fg).a11y_hidden()),
        );
    }

    let mut stars = row().items_center().gap(space::MICRO);
    for star in 1..=5u8 {
        let filled = star <= rating;
        let star_path = entry_path.clone();
        stars = stars.child(
            el().key(format!("grid-{idx}-star-{star}"))
                .role("button")
                .label(format!("Rate {name} {star} stars"))
                .focusable(true)
                .px(space::MICRO)
                .child(
                    text(if filled { "★" } else { "☆" })
                        .font(ty::caption(k))
                        .color(if filled {
                            k.c.warning.fg
                        } else {
                            k.c.text_faint
                        }),
                )
                .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                    if let Some(target) = resolve_catalog_index(s, &star_path, idx) {
                        let cur = s.catalog.entries[target].meta.rating;
                        let next = if cur == star { 0 } else { star };
                        s.set_entry_rating_tx(target, next, tx);
                    }
                }),
        );
    }

    let mut footer_row = row().w_full().items_center().justify_between().child(stars);
    if color_tag != ColorTag::None {
        footer_row = footer_row.child(
            text(color_tag.label())
                .font(ty::mono_micro(k))
                .color(k.c.text_faint),
        );
    }

    let press_path = entry_path.clone();
    let menu_path = entry_path;

    let select_btn = col()
        .key(format!("grid-card-{idx}"))
        .role("button")
        .label(format!("Select photo {name}"))
        .focusable(true)
        .focus_ring(border::FOCUS_RING, -border::FOCUS_RING, k.c.border_focus)
        .press_scale(0.99)
        .w_full()
        .gap(space::SM)
        .child(preview.mark(crate::ui::lighting::MARK_FLAT))
        .child(
            text(&name)
                .w_full()
                .font(ty::control_label_medium(k))
                .color(if active { theme.ink } else { theme.ink_muted })
                .truncate_fade()
                .help_when_truncated(name.clone()),
        )
        .child(
            text(meta_line)
                .w_full()
                .font(ty::mono_micro(k))
                .color(theme.ink_faint)
                .truncate_fade(),
        )
        .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
            if let Some(target) = resolve_catalog_index(s, &press_path, idx) {
                s.switch_catalog_index_tx(target, tx);
            }
        });

    let mut card = theme
        .apply_card_surface(
            col()
                .role("group")
                .label(name)
                .w(size::GRID_CARD_W)
                .gap(space::SM)
                .padding(space::MD),
        )
        .hover(theme.recessed_hover);
    if active {
        card = card.border(border::ACTIVE, theme.accent);
    }
    let card = card
        .mark(crate::ui::lighting::MARK_THUMB)
        .child(select_btn)
        .child(footer_row)
        .on_secondary_press(move |s: &mut AppState, at, tx| {
            open_photo_context_menu_by_path(s, &menu_path, idx, at, tx);
        });

    if rejected && !active {
        card.layer_opacity(color::REJECT_CARD_OPACITY)
    } else {
        card
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn responsive_grid_columns_clamp_and_default_to_four() {
        assert_eq!(grid_column_count(None), 4);
        assert_eq!(grid_column_count(Some(0.0)), 4);
        assert_eq!(grid_column_count(Some(260.0)), 1);
        assert_eq!(grid_column_count(Some(484.0)), 2);
        assert_eq!(grid_column_count(Some(720.0)), 3);
        assert_eq!(grid_column_count(Some(972.0)), 4);
        assert_eq!(grid_column_count(Some(1280.0)), 5);
        assert_eq!(grid_column_count(Some(1640.0)), 6);
        assert_eq!(grid_column_count(Some(2400.0)), 6);
    }

    #[test]
    fn grid_row_keys_change_when_folder_paths_change() {
        let mut s = AppState::default();
        assert!(!s.catalog.entries.is_empty());
        let row_indices = vec![0usize];
        let k1 = grid_row_key(&s, 4, 0, &row_indices);
        assert!(k1.starts_with("gr-4-0-"));
        s.catalog.entries[0].path = std::path::PathBuf::from("/other_shoot/DSC0001.ARW");
        let k2 = grid_row_key(&s, 4, 0, &row_indices);
        assert_ne!(k1, k2, "switching folders must change virtual_rows key");
    }
}
