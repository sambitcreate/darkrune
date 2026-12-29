//! Capture One-style **List View** for the session browser: one compact row per photo with
//! thumbnail, file name, responsive camera · lens, interactive star rating, flag, color tag,
//! edited tool groups and variant count. Virtualized via `El::virtual_rows` with a crisp fixed
//! column header above the scroll viewport and native macOS right-click context menus. Same
//! filters / search / Group Similar stacks as the grid; CLI / MCP equivalent is `dr session scan`.

use std::borrow::Cow;
use std::rc::Rc;

use darkrune_core::registry::modified_recipe_group_count;
use darkrune_core::{ColorTag, CullFlag};
use rune::{El, GrowthSpec, SurfaceFit, col, el, row, text};
use rune_kit::Kit;

use crate::context_menu::{open_photo_context_menu_by_path, resolve_catalog_index};
use crate::state::AppState;
use crate::tokens::{self, border, color, radius, size, space, ty};
use crate::ui::{StudioSegment, StudioSegmented};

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

/// `Grid | List` sliding layout switch for the browser header.
pub fn layout_toggle(s: &AppState, _k: &Kit) -> El {
    let theme = tokens::active_theme();
    StudioSegmented::new(
        "browser-layout-seg",
        s.browser_list_view,
        vec![
            StudioSegment::new(false, "Grid"),
            StudioSegment::new(true, "List"),
        ],
    )
    .compact(true)
    .equal_width(false)
    .aria_label("Browser layout")
    .on_select(|s: &mut AppState, is_list, tx| {
        s.browser_list_view = is_list;
        s.sync_window_state(tx);
        crate::browser::reveal_active_photo_tx(s, tx);
    })
    .build(theme)
}

fn header_cell(k: &Kit, label: &str, w: Option<f32>) -> El {
    let theme = tokens::active_theme();
    let t = text(label.to_owned())
        .font(ty::group_label(k))
        .color(theme.ink_faint);
    match w {
        Some(w) => row().w(w).child(t),
        None => row().grow(1.0).min_w(0.0).child(t),
    }
}

/// Fixed column header rendered directly above the List View scroll viewport (outside `.scroll_edge_fade`).
pub fn list_header(k: &Kit, layout: ListViewColumns) -> El {
    let theme = tokens::active_theme();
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
            theme.divider,
        )
        .child(el().w(THUMB_W).a11y_hidden())
        .child(header_cell(k, "Name", None));
    if layout.show_camera {
        header = header.child(header_cell(k, "Camera · Lens", None));
    }
    header = header
        .child(header_cell(k, "Rating", Some(layout.rating_w)))
        .child(header_cell(k, "Flag", Some(layout.flag_w)));
    if layout.show_tag {
        header = header.child(header_cell(k, "Tag", Some(layout.tag_w)));
    }
    if layout.show_edits {
        header = header.child(header_cell(k, "Edits", Some(layout.edits_w)));
    }
    col()
        .key("list-view-header-wrap")
        .w_full()
        .px(space::HUD_X)
        .fill(theme.canvas_bg)
        .child(header)
}

fn list_row(s: &AppState, k: &Kit, idx: usize, layout: ListViewColumns) -> El {
    let theme = tokens::active_theme();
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
    let edits = modified_recipe_group_count(recipe);
    let variants = entry.meta.variant_count();

    let mut thumb = el()
        .w(THUMB_W)
        .h(THUMB_H)
        .radius(theme.thumb_radius)
        .continuous_corners()
        .fill(theme.recessed_bg)
        .border(border::HAIRLINE, theme.border);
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
                .focusable(true)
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

    let (flag_label, flag_color) = match entry.meta.flag {
        CullFlag::Pick => ("Pick", k.c.success.fg),
        CullFlag::Reject => ("Reject", k.c.danger.fg),
        _ => ("—", k.c.text_faint),
    };
    let press_path = entry_path.clone();
    let menu_path = entry_path;

    let mut select_btn = row()
        .key(format!("list-row-{idx}"))
        .role("button")
        .label(format!("Select photo {name}"))
        .focusable(true)
        .focus_ring(border::FOCUS_RING, -border::FOCUS_RING, k.c.border_focus)
        .grow(1.0)
        .min_w(0.0)
        .items_center()
        .gap(layout.col_gap)
        .child(thumb.mark(crate::ui::lighting::MARK_FLAT))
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
                    .truncate_fade()
                    .help_when_truncated(name.clone()),
            ),
        );
    if layout.show_camera {
        select_btn = select_btn.child(
            row().grow(1.0).min_w(0.0).child(
                text(meta_line)
                    .w_full()
                    .font(ty::mono_micro(k))
                    .color(k.c.text_faint)
                    .truncate_fade(),
            ),
        );
    }
    let select_btn = select_btn.on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
        if let Some(target) = resolve_catalog_index(s, &press_path, idx) {
            s.switch_catalog_index_tx(target, tx);
        }
    });

    let mut r = row()
        .role("group")
        .label(name)
        .w_full()
        .items_center()
        .gap(layout.col_gap)
        .px(space::MD)
        .py(space::XS)
        .radius(theme.pill_radius)
        .continuous_corners()
        .fill(if active {
            theme.accent_soft
        } else {
            theme.card_bg
        })
        .hover(theme.recessed_hover)
        .border(
            border::HAIRLINE,
            if active {
                theme.accent.alpha(0.45)
            } else {
                theme.divider
            },
        )
        .mark(crate::ui::lighting::MARK_CONTROL)
        .child(select_btn)
        .child(stars)
        .child(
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
    let r = r.on_secondary_press(move |s: &mut AppState, at, tx| {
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
                let theme = crate::tokens::active_theme();
                let k = &theme.kit;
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
