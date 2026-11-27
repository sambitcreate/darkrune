//! Capture One-style **List View** for the session browser: one compact row per photo with
//! thumbnail, file name, camera · lens, interactive star rating, flag, color tag, edited tool
//! groups and variant count. Same filters / search / Group Similar stacks as the grid; the
//! CLI / MCP equivalent of this table is `rd session scan` (per-photo JSON rows).

use rune::{Cursor, El, SurfaceFit, col, el, row, text};
use rune_editor_core::registry::modified_recipe_groups;
use rune_editor_core::{ColorTag, CullFlag};
use rune_kit::{Kit, SegmentedControl};

use crate::state::AppState;
use crate::tokens::{border, color, radius, size, space, ty};

const THUMB_W: f32 = 56.0;
const THUMB_H: f32 = 38.0;
const COL_RATING_W: f32 = 92.0;
const COL_FLAG_W: f32 = 64.0;
const COL_TAG_W: f32 = 84.0;
const COL_EDITS_W: f32 = 72.0;

/// `Grid | List` layout switch for the browser header.
pub fn layout_toggle(s: &AppState, k: &Kit) -> El {
    SegmentedControl::new(&["Grid", "List"], Some(usize::from(s.browser_list_view)))
        .label("Browser layout")
        .fit()
        .on_pick(|s: &mut AppState, i, tx| {
            s.browser_list_view = i == 1;
            s.sync_window_state(tx);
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

fn list_header(k: &Kit) -> El {
    row()
        .key("list-view-header")
        .w_full()
        .items_center()
        .gap(space::LG)
        .px(space::MD)
        .child(el().w(THUMB_W).a11y_hidden())
        .child(header_cell(k, "NAME", None))
        .child(header_cell(k, "CAMERA · LENS", None))
        .child(header_cell(k, "RATING", Some(COL_RATING_W)))
        .child(header_cell(k, "FLAG", Some(COL_FLAG_W)))
        .child(header_cell(k, "TAG", Some(COL_TAG_W)))
        .child(header_cell(k, "EDITS", Some(COL_EDITS_W)))
}

fn list_row(s: &AppState, k: &Kit, idx: usize) -> El {
    let entry = &s.catalog.entries[idx];
    let active = s.catalog.active_index == Some(idx);
    let rating = entry.meta.rating;
    let tag = entry.effective_color_tag();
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

    let mut stars = row().w(COL_RATING_W).items_center().gap(space::MICRO);
    for star in 1..=5u8 {
        let filled = star <= rating;
        stars = stars.child(
            el().key(format!("list-{idx}-star-{star}"))
                .role("button")
                .label(format!("Rate {name} {star} stars"))
                .cursor(Cursor::Pointer)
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
                    let next = if rating == star { 0 } else { star };
                    s.set_entry_rating_tx(idx, next, tx);
                }),
        );
    }

    let (flag_label, flag_color) = match entry.meta.flag {
        CullFlag::Pick => ("Pick", k.c.success.fg),
        CullFlag::Reject => ("Reject", k.c.danger.fg),
        _ => ("—", k.c.text_faint),
    };
    let mut tag_cell = row().w(COL_TAG_W).items_center().gap(space::XS);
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
                    .font(ty::mono_micro(k))
                    .color(k.c.text_muted)
                    .truncate(),
            );
    } else {
        tag_cell = tag_cell.child(text("—").font(ty::mono_micro(k)).color(k.c.text_faint));
    }
    let edits_label = edits_label(edits, variants);

    let r = row()
        .key(format!("list-row-{idx}"))
        .role("button")
        .label(format!("Select photo {name}"))
        .focusable(true)
        .focus_ring(
            border::FOCUS_RING,
            border::FOCUS_OFFSET_TIGHT,
            k.c.border_focus,
        )
        .cursor(Cursor::Pointer)
        .w_full()
        .items_center()
        .gap(space::LG)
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
                    .font(ty::control_label_medium(k))
                    .color(if active {
                        k.c.text_base
                    } else {
                        k.c.text_muted
                    })
                    .truncate(),
            ),
        )
        .child(
            row().grow(1.0).min_w(0.0).child(
                text(meta_line)
                    .font(ty::mono_micro(k))
                    .color(k.c.text_faint)
                    .truncate(),
            ),
        )
        .child(stars)
        .child(
            row()
                .w(COL_FLAG_W)
                .child(text(flag_label).font(ty::mono_micro(k)).color(flag_color)),
        )
        .child(tag_cell)
        .child(
            row().w(COL_EDITS_W).child(
                text(edits_label)
                    .font(ty::mono_micro(k))
                    .color(k.c.text_muted),
            ),
        )
        .on_press_tx(move |s: &mut AppState, tx| s.switch_catalog_index_tx(idx, tx));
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

/// List body for the browser scroll viewport (`visible` = filtered, stack-collapsed indices).
pub fn list_body(s: &AppState, k: &Kit, visible: &[usize]) -> El {
    let mut body = col()
        .key("list-view-rows")
        .w_full()
        .gap(space::XS)
        .padding(space::HUD_X)
        .child(list_header(k));
    for &idx in visible {
        if idx < s.catalog.entries.len() {
            body = body.child(list_row(s, k, idx));
        }
    }
    body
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
}
