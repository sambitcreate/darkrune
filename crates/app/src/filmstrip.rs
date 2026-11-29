//! Collapsible bottom Filmstrip & Folder Culling bar (`F` or toolbar toggle).
//!
//! Renders high-speed `rune::Pixels` thumbnail cards with star ratings (`1`–`5`),
//! Pick (`P`) / Reject (`X`) badges, filter pills (`All | Picks | ★3+`), instant
//! keyboard (`←`/`→`) or click switching, horizontal edge fades, native macOS
//! right-click context menus, and exact-width horizontal windowing for large shoots.

use std::cell::RefCell;
use std::ops::Range;

use rune::{Color, El, ScrollPos, SurfaceFit, col, el, icon, row, text};
use rune_editor_core::{ColorTag, CullFilter, CullFlag};
use rune_kit::Kit;
use rune_theme_opencode::icons;

use crate::list_view::{open_photo_context_menu_by_path, resolve_catalog_index};
use crate::menu::trigger_open_folder;
use crate::state::AppState;
use crate::tokens::{self, border, color, radius, size, space, ty};
use crate::ui::lighting::{MARK_FLAT, MARK_THUMB};
use crate::ui::{
    StudioBadge, StudioBadgeTone, StudioButton, StudioButtonVariant, StudioIconButton,
    StudioSegment, StudioSegmented,
};

/// Catalog size threshold above which offscreen filmstrip cards are window-culled
/// with exact-width left/right spacers. Small/medium shoots mount every card seamlessly.
const FILMSTRIP_WINDOW_THRESHOLD: usize = 80;
/// Overscan cards kept mounted on each side of the active/scrolled anchor window.
const FILMSTRIP_OVERSCAN_CARDS: usize = 40;
/// Minimum buffer before horizontal scrolling triggers a window slide re-mount.
const FILMSTRIP_REWINDOW_EDGE: usize = 16;

#[derive(Default)]
struct FilmstripWindowTracker {
    scroll_x: f32,
    viewport_w: f32,
    mounted: Range<usize>,
    last_active_pos: Option<usize>,
    follow_scroll: bool,
}

thread_local! {
    static FILMSTRIP_WINDOW: RefCell<FilmstripWindowTracker> =
        RefCell::new(FilmstripWindowTracker::default());
}

/// Computes `(mounted_range, left_spacer_w, right_spacer_w)` for `total` cards with card width
/// `size::THUMB_CARD_W` and inter-card gap `space::LG`, preserving exact horizontal scroll width.
fn compute_filmstrip_window(
    total: usize,
    anchor_start: usize,
    anchor_end: usize,
) -> (Range<usize>, f32, f32) {
    if total <= FILMSTRIP_WINDOW_THRESHOLD {
        return (0..total, 0.0, 0.0);
    }
    let pitch = size::THUMB_CARD_W + space::LG;
    let clamped_start = anchor_start.min(total.saturating_sub(1));
    let clamped_end = anchor_end.clamp(clamped_start + 1, total);
    let win_start = clamped_start.saturating_sub(FILMSTRIP_OVERSCAN_CARDS);
    let win_end = (clamped_end + FILMSTRIP_OVERSCAN_CARDS).min(total);

    // Because `filmstrip-items` applies `gap(space::LG)` between spacer and adjacent card,
    // subtracting one gap yields the exact horizontal offset for the first/last mounted cards.
    let left_w = if win_start > 0 {
        (win_start as f32) * pitch - space::LG
    } else {
        0.0
    };
    let right_rem = total - win_end;
    let right_w = if right_rem > 0 {
        (right_rem as f32) * pitch - space::LG
    } else {
        0.0
    };
    (win_start..win_end, left_w, right_w)
}

pub fn filmstrip_bar(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let (total, picks, _rejects) = s.catalog.counts();
    let visible = crate::assist_ui::sort_visible(
        s,
        crate::similar::collapse_visible(s, s.catalog.filtered_indices()),
    );

    let title_str = if let Some(folder) = &s.catalog.folder {
        folder
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Folder".to_owned())
    } else {
        "Demo Session".to_owned()
    };

    let filter_sel: u8 = match s.catalog.filter {
        CullFilter::All => 0,
        CullFilter::PicksOnly => 1,
        CullFilter::MinRating(_) => 2,
    };

    let filter_ctrl = StudioSegmented::new(
        "filmstrip-filter-seg",
        filter_sel,
        vec![
            StudioSegment::new(0u8, "All"),
            StudioSegment::new(1u8, "Picks"),
            StudioSegment::new(2u8, "★3+"),
        ],
    )
    .compact(true)
    .equal_width(false)
    .aria_label("Filmstrip filter")
    .on_select(|s: &mut AppState, i, tx| {
        let next = match i {
            0 => CullFilter::All,
            1 => CullFilter::PicksOnly,
            _ => CullFilter::MinRating(3),
        };
        s.set_filter_tx(next, tx);
    })
    .build(theme);

    let active_tag = s
        .catalog
        .active_entry()
        .map_or(ColorTag::None, |e| e.effective_color_tag());
    let mut tag_picker = row()
        .key("filmstrip-color-tags")
        .role("radiogroup")
        .label("Assign color tag")
        .items_center()
        .gap(space::XXS);
    for &tag in &ColorTag::ALL {
        let selected = active_tag == tag;
        let fill_col = if tag == ColorTag::None {
            k.c.bg_base
        } else {
            color::color_tag_swatch(tag, k)
        };
        tag_picker = tag_picker.child(
            row()
                .key(format!("fs-tag-{}", tag.cli_slug()))
                .role("radio")
                .label(format!("Color tag {}", tag.label()))
                .help(format!("Tag active photo: {}", tag.label()))
                .checked(selected)
                .size(size::COLOR_TAG_BTN, size::COLOR_TAG_BTN)
                .center()
                .radius(radius::circle(size::COLOR_TAG_BTN))
                .fill(if selected {
                    k.c.layer_03
                } else {
                    Color::TRANSPARENT
                })
                .border(
                    if selected {
                        border::REGULAR
                    } else {
                        border::NONE
                    },
                    if selected {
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
                    s.set_active_color_tag_tx(tag, tx);
                }),
        );
    }

    let auto_adv_btn = StudioButton::new("Auto-Adv")
        .variant(StudioButtonVariant::Secondary)
        .compact(true)
        .active(s.auto_advance)
        .help("Advance to next frame automatically after rating, flagging, or tagging")
        .on_press_tx(|s: &mut AppState, tx| {
            s.auto_advance = !s.auto_advance;
            s.sync_window_state(tx);
        })
        .build(theme);

    let header = row()
        .key("filmstrip-header")
        .w_full()
        .h(size::FILMSTRIP_HEADER_H)
        .px(space::XL)
        .items_center()
        .justify_between()
        .border_sides(
            [border::NONE, border::NONE, border::REGULAR, border::NONE],
            theme.divider,
        )
        .child(
            row()
                .items_center()
                .gap(space::MD)
                .child(
                    icon(&icons::FOLDER, size::ICON_MD)
                        .color(theme.ink_muted)
                        .a11y_hidden(),
                )
                .child(
                    text(title_str)
                        .font(ty::control_label_medium(k))
                        .color(theme.ink),
                )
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
                .child(filter_ctrl)
                .child(tag_picker),
        )
        .child(
            row()
                .items_center()
                .gap(space::SM)
                .child(auto_adv_btn)
                .child(
                    StudioButton::new("Open Folder…")
                        .variant(StudioButtonVariant::Ghost)
                        .compact(true)
                        .icon(&icons::FOLDER_ADD_LEFT)
                        .help("Open Folder (⌘⇧O)")
                        .on_press_tx(|_: &mut AppState, tx| trigger_open_folder(tx))
                        .build(theme),
                )
                .child(
                    StudioIconButton::new(&icons::CLOSE, "Hide Filmstrip")
                        .variant(StudioButtonVariant::Ghost)
                        .compact()
                        .help("Close filmstrip (F)")
                        .on_press_tx(|s: &mut AppState, tx| {
                            s.show_filmstrip = false;
                            s.sync_window_state(tx);
                        })
                        .build(theme),
                ),
        );

    let mut strip = row()
        .key("filmstrip-items")
        .items_center()
        .gap(space::LG)
        .px(space::XL)
        .py(space::MD);

    let visible_len = visible.len();
    let active_pos = s
        .catalog
        .active_index
        .and_then(|active| visible.iter().position(|&idx| idx == active));

    if visible.is_empty() {
        strip = strip.child(
            row()
                .h(size::THUMB_EMPTY_H)
                .px(space::HUD_Y)
                .items_center()
                .child(
                    text("No photos match this filter — press All to show every frame")
                        .font(ty::control_label(k))
                        .color(k.c.text_muted),
                ),
        );
    } else {
        let (window, left_w, right_w) = FILMSTRIP_WINDOW.with_borrow_mut(|tr| {
            if tr.last_active_pos != active_pos {
                tr.last_active_pos = active_pos;
                tr.follow_scroll = false;
            }
            let pitch = size::THUMB_CARD_W + space::LG;
            let (anchor_start, anchor_end) =
                if visible_len > FILMSTRIP_WINDOW_THRESHOLD && tr.follow_scroll {
                    let x = (tr.scroll_x - space::XL).max(0.0);
                    let vw = tr.viewport_w.max(pitch * 6.0);
                    let first = (x / pitch).floor() as usize;
                    let last = ((x + vw) / pitch).ceil() as usize;
                    (first, last.max(first + 1))
                } else {
                    let pos = active_pos.unwrap_or(0);
                    (pos, pos + 1)
                };
            let res = compute_filmstrip_window(visible_len, anchor_start, anchor_end);
            tr.mounted = res.0.clone();
            res
        });

        if left_w > 0.0 {
            strip = strip.child(
                el().key("filmstrip-spacer-left")
                    .w(left_w)
                    .h(1.0)
                    .a11y_hidden(),
            );
        }
        for &idx in &visible[window] {
            strip = strip.child(thumbnail_card(s, k, idx));
        }
        if right_w > 0.0 {
            strip = strip.child(
                el().key("filmstrip-spacer-right")
                    .w(right_w)
                    .h(1.0)
                    .a11y_hidden(),
            );
        }
    }

    let mut scroll_strip = row()
        .key("filmstrip-scroll")
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .scroll_x()
        .scroll_edge_fade(size::SCROLL_FADE)
        .scroll_margin(size::SCROLL_FADE)
        .child(strip);

    if visible_len > FILMSTRIP_WINDOW_THRESHOLD {
        let handle = s.app_handle.clone();
        scroll_strip = scroll_strip.on_scroll_offset(move |pos: ScrollPos| {
            let pitch = size::THUMB_CARD_W + space::LG;
            let x = (pos.offset[0] - space::XL).max(0.0);
            let vw = pos.viewport[0].max(pitch * 6.0);
            let vis_first = (x / pitch).floor() as usize;
            let vis_last = ((x + vw) / pitch).ceil().min(visible_len as f32) as usize;

            let needs_rewindow = FILMSTRIP_WINDOW.with_borrow_mut(|tr| {
                tr.scroll_x = pos.offset[0];
                tr.viewport_w = pos.viewport[0];
                let m = &tr.mounted;
                let near_left = m.start > 0 && vis_first < m.start + FILMSTRIP_REWINDOW_EDGE;
                let near_right = m.end < visible_len && vis_last + FILMSTRIP_REWINDOW_EDGE > m.end;
                if near_left || near_right {
                    tr.follow_scroll = true;
                    true
                } else {
                    false
                }
            });

            if needs_rewindow && let Some(h) = &handle {
                h.update(|_, tx| tx.instant());
            }
        });
    }

    let bar_h = s
        .filmstrip_h
        .clamp(size::FILMSTRIP_MIN_H, size::FILMSTRIP_MAX_H);

    col()
        .key("filmstrip-bar")
        .role("region")
        .label("Photo filmstrip")
        .w_full()
        .h(bar_h)
        .fill(theme.chrome_bg)
        .border_sides(
            [border::REGULAR, border::NONE, border::NONE, border::NONE],
            theme.divider,
        )
        .child(header)
        .child(scroll_strip)
}

fn thumbnail_card(s: &AppState, k: &Kit, idx: usize) -> El {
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

    let mut preview = el()
        .w(size::THUMB_PREVIEW_W)
        .h(size::THUMB_PREVIEW_H)
        .radius(k.radius.sm)
        .fill(k.c.layer_01)
        .border(border::HAIRLINE, k.c.border_muted);

    if let Some(px) = s.thumbnails.get(&entry.path) {
        preview = preview.pixels_fit(px, SurfaceFit::Fill);
    }
    if let Some(badge) = crate::similar::stack_badge(s, k, idx) {
        preview = preview.child(badge);
    }
    if let Some(badge) = crate::assist_ui::score_badge(s, k, idx) {
        preview = preview.child(badge);
    }

    if color_tag != ColorTag::None {
        preview = preview.child(
            el().pin(Some(space::XS), Some(space::XS), None, None)
                .size(size::COLOR_TAG_DOT, size::COLOR_TAG_DOT)
                .radius(radius::circle(size::COLOR_TAG_DOT))
                .fill(color::color_tag_swatch(color_tag, k))
                .border(border::REGULAR, k.c.bg_deep)
                .a11y_hidden(),
        );
    }

    if variant_count > 1 {
        preview = preview.child(
            row()
                .pin(Some(space::XS), None, None, Some(space::XS))
                .px(space::XS)
                .py(space::MICRO)
                .radius(k.radius.xs)
                .fill(color::hud_surface_strong(k))
                .child(
                    text(format!("V{variant_count}"))
                        .font(ty::mono_micro(k))
                        .color(k.c.text_base),
                ),
        );
    }

    let theme = tokens::active_theme();
    if picked {
        preview = preview.child(
            row()
                .pin(None, Some(space::XS), Some(space::XS), None)
                .size(size::FLAG_BADGE, size::FLAG_BADGE)
                .center()
                .radius(radius::circle(size::FLAG_BADGE))
                .fill(theme.green)
                .child(
                    icon(&icons::CHECK, size::ICON_XS)
                        .color(Color::WHITE)
                        .a11y_hidden(),
                ),
        );
    } else if rejected {
        preview = preview.child(
            row()
                .pin(None, Some(space::XS), Some(space::XS), None)
                .size(size::FLAG_BADGE, size::FLAG_BADGE)
                .center()
                .radius(radius::circle(size::FLAG_BADGE))
                .fill(theme.danger)
                .child(
                    icon(&icons::CLOSE, size::ICON_XS)
                        .color(Color::WHITE)
                        .a11y_hidden(),
                ),
        );
    }

    let mut stars = row().items_center().gap(space::MICRO);
    for star in 1..=5u8 {
        let filled = star <= rating;
        let star_path = entry_path.clone();
        stars = stars.child(
            el().key(format!("thumb-{idx}-star-{star}"))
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

    let footer = col()
        .w_full()
        .gap(space::XXS)
        .child(
            text(&name)
                .w_full()
                .font(ty::caption(k))
                .color(if active {
                    k.c.text_base
                } else {
                    k.c.text_muted
                })
                .truncate_fade(),
        )
        .child(stars);

    let press_path = entry_path.clone();
    let menu_path = entry_path;

    let card = col()
        .key(format!("filmstrip-card-{idx}"))
        .role("button")
        .label(format!("Select photo {name}"))
        .focusable(true)
        .focus_ring(border::FOCUS_RING, -border::FOCUS_RING, k.c.border_focus)
        .press_scale(0.98)
        .w(size::THUMB_CARD_W)
        .gap(space::XS)
        .padding(space::TIGHT)
        .radius(theme.pill_radius)
        .continuous_corners()
        .fill(if active {
            theme.accent_soft
        } else {
            theme.card_bg
        })
        .hover(theme.recessed_hover)
        .border(
            if active {
                border::ACTIVE
            } else {
                border::HAIRLINE
            },
            if active { theme.accent } else { theme.border },
        )
        .child(preview.mark(MARK_FLAT))
        .child(footer.mark(MARK_FLAT))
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
        card.mark(MARK_THUMB)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_and_medium_folders_mount_without_spacers() {
        let (win, left, right) = compute_filmstrip_window(42, 10, 11);
        assert_eq!(win, 0..42);
        assert_eq!(left, 0.0);
        assert_eq!(right, 0.0);

        let (win_edge, left_e, right_e) = compute_filmstrip_window(80, 79, 80);
        assert_eq!(win_edge, 0..80);
        assert_eq!(left_e, 0.0);
        assert_eq!(right_e, 0.0);
    }

    #[test]
    fn large_shoot_window_preserves_exact_total_scroll_width() {
        let total = 1500usize;
        let pitch = size::THUMB_CARD_W + space::LG;
        let exact_total_w = (total as f32) * pitch - space::LG;

        for pos in [0, 20, 40, 500, 1470, 1499] {
            let (win, left_w, right_w) = compute_filmstrip_window(total, pos, pos + 1);
            assert!(win.contains(&pos), "active photo {pos} must be mounted");
            assert!(
                win.len() <= FILMSTRIP_OVERSCAN_CARDS * 2 + 1,
                "window must bound mounted cards, got {}",
                win.len()
            );

            let mounted_w = (win.len() as f32) * pitch - space::LG;
            let mut sum = mounted_w;
            if left_w > 0.0 {
                sum += left_w + space::LG;
            }
            if right_w > 0.0 {
                sum += right_w + space::LG;
            }
            assert!(
                (sum - exact_total_w).abs() < 1e-3,
                "pos={pos}: windowed width {sum} != exact {exact_total_w}"
            );
        }
    }
}
