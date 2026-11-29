//! Capture One-style Multi-Column Grid Browser (`G`) with faceted culling filters
//! (`All | Picks | ★3+`, 7 Color Tags, case-insensitive search), Auto-Advance toggle,
//! Variant badges (`V2`), Color Tag dots, interactive star ratings, `El::virtual_rows`
//! virtualization for 1,500+ photo shoots, and native macOS right-click context menus.

use std::borrow::Cow;
use std::fmt::Write as _;
use std::rc::Rc;

use rune::{Color, El, GrowthSpec, ScrollSpec, SurfaceFit, col, el, icon, row, text};
use rune_editor_core::{ColorTag, CullFilter, CullFlag};
use rune_kit::{Kit, TextInput};
use rune_theme_opencode::icons;

use crate::list_view::{open_photo_context_menu_by_path, resolve_catalog_index};
use crate::menu::{trigger_open_folder, trigger_watch_hot_folder};
use crate::state::AppState;
use crate::tokens::{self, border, color, radius, size, space, ty};
use crate::ui::{
    StudioBadge, StudioBadgeTone, StudioButton, StudioButtonVariant, StudioSegment,
    StudioSegmented, StudioSwitch,
};

/// Estimated vertical height of one grid card row (padding + preview + 2 text lines + stars).
const GRID_ROW_ESTIMATE_H: f32 = 220.0;

/// Computes responsive grid columns (`3..=6`) from the scroll viewport's laid-out width,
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
    cols.clamp(3, 6)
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
        .gap(space::XS);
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
                    k.c.border_focus
                } else {
                    Color::TRANSPARENT
                },
            )
            .child(
                el().size(size::COLOR_TAG_DOT, size::COLOR_TAG_DOT)
                    .radius(radius::circle(size::COLOR_TAG_DOT))
                    .fill(fill_col)
                    .border(border::HAIRLINE, k.c.border_strong)
                    .a11y_hidden(),
            )
            .on_press_tx(move |s: &mut AppState, tx| {
                let next = if tag == ColorTag::None || s.catalog.color_tag_filter == Some(tag) {
                    None
                } else {
                    Some(tag)
                };
                s.set_color_tag_filter_tx(next, tx);
            });
        tag_filter_row = tag_filter_row.child(dot_btn);
    }

    let search_input = TextInput::new(&s.browser_search_edit)
        .placeholder("Search file, camera, lens…")
        .width(Some(220.0))
        .on_edit(|s: &mut AppState| &mut s.browser_search_edit)
        .on_change(|s: &mut AppState, tx| {
            let q = s.browser_search_edit.text.clone();
            s.set_browser_search_tx(q, tx);
        })
        .build(k);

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
        crate::list_view::list_body(s, k, &visible)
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
                move |_s: &AppState, row_idx: usize| {
                    let start = row_idx * cols;
                    let end = (start + cols).min(vis_for_key.len());
                    let mut key = format!("gr-{cols}");
                    for &idx in &vis_for_key[start..end] {
                        let _ = write!(key, "-{idx}");
                    }
                    Cow::Owned(key)
                },
                move |s: &AppState, row_idx: usize| {
                    let theme = crate::tokens::studio_theme(s.appearance, s.resolved_dark);
                    crate::tokens::set_active_theme(theme);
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

    let scroll_vp = col()
        .key("grid-browser-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .scroll_edge_fade(size::SCROLL_FADE)
        .scroll_margin(size::SCROLL_FADE)
        .child(content);

    col()
        .key("grid-browser-view")
        .role("region")
        .label("Grid browser")
        .grow(1.0)
        .w_full()
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .fill(k.c.page)
        .child(header)
        .child(k.scroll_bar(scroll_vp))
}

fn grid_photo_card(s: &AppState, k: &Kit, idx: usize) -> El {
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
        .radius(k.radius.sm)
        .fill(k.c.layer_01)
        .border(border::HAIRLINE, k.c.border_muted);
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
                .radius(k.radius.xs)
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
        let theme = tokens::active_theme();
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
                .on_press_tx(move |s: &mut AppState, tx| {
                    if let Some(target) = resolve_catalog_index(s, &star_path, idx) {
                        let cur = s.catalog.entries[target].meta.rating;
                        let next = if cur == star { 0 } else { star };
                        s.set_entry_rating_tx(target, next, tx);
                    }
                }),
        );
    }

    let tag_badge = if color_tag != ColorTag::None {
        text(color_tag.label())
            .font(ty::mono_micro(k))
            .color(k.c.text_faint)
    } else {
        text("").font(ty::mono_micro(k)).color(k.c.text_faint)
    };

    let press_path = entry_path.clone();
    let menu_path = entry_path;

    let theme = tokens::active_theme();
    let card = theme
        .apply_card_surface(
            col()
                .key(format!("grid-card-{idx}"))
                .role("button")
                .label(format!("Select photo {name}"))
                .focusable(true)
                .press_scale(0.99)
                .w(size::GRID_CARD_W)
                .gap(space::SM)
                .padding(space::MD),
        )
        .hover(theme.recessed_hover)
        .border(
            if active {
                border::ACTIVE
            } else {
                border::HAIRLINE
            },
            if active { theme.accent } else { theme.border },
        )
        .child(preview)
        .child(
            text(&name)
                .w_full()
                .font(ty::control_label_medium(k))
                .color(if active { theme.ink } else { theme.ink_muted })
                .truncate_fade(),
        )
        .child(
            text(meta_line)
                .w_full()
                .font(ty::mono_micro(k))
                .color(theme.ink_faint)
                .truncate_fade(),
        )
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(stars)
                .child(tag_badge),
        )
        .on_press_tx(move |s: &mut AppState, tx| {
            if let Some(target) = resolve_catalog_index(s, &press_path, idx) {
                s.switch_catalog_index_tx(target, tx);
            }
        })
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
        assert_eq!(grid_column_count(Some(720.0)), 3);
        assert_eq!(grid_column_count(Some(972.0)), 4);
        assert_eq!(grid_column_count(Some(1280.0)), 5);
        assert_eq!(grid_column_count(Some(1640.0)), 6);
        assert_eq!(grid_column_count(Some(2400.0)), 6);
    }
}
