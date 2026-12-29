//! Collapsible bottom Filmstrip & Folder Culling bar (`F` or toolbar toggle).
//!
//! Renders high-speed `rune::Pixels` thumbnail cards with star ratings (`1`–`5`),
//! Pick (`P`) / Reject (`X`) badges, filter pills (`All | Picks | ★3+`), instant
//! keyboard (`←`/`→`) or click switching, horizontal edge fades, native macOS
//! right-click context menus, and exact-width horizontal windowing for large shoots.

use std::cell::RefCell;
use std::ops::Range;

use darkrune_core::{ColorTag, CullFilter, CullFlag};
use rune::{Color, El, ScrollPos, ScrollSource, SurfaceFit, col, el, icon, row, text};
use rune_kit::Kit;
use rune_theme_opencode::icons;

use crate::context_menu::{open_photo_context_menu_by_path, resolve_catalog_index};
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
/// Filmstrip height threshold above which thumbnail cards render the star-rating row.
const FILMSTRIP_STARS_MIN_H: f32 = 136.0;

#[derive(Clone, Copy, Debug, PartialEq)]
struct FilmstripLayoutMetrics {
    body_h: f32,
    strip_py: f32,
    show_stars: bool,
    preview_h: f32,
    empty_h: f32,
    card_chrome_h: f32,
}

/// Derives responsive vertical metrics from the current filmstrip height (`116pt..=240pt`)
/// so cards never clip at `FILMSTRIP_MIN_H`, stay sharp at `160pt`, and scale up to `240pt`.
fn filmstrip_layout_metrics(bar_h: f32) -> FilmstripLayoutMetrics {
    let clamped_h = bar_h.clamp(size::FILMSTRIP_MIN_H, size::FILMSTRIP_MAX_H);
    let body_h = (clamped_h - size::FILMSTRIP_HEADER_H).max(40.0);
    let show_stars = clamped_h >= FILMSTRIP_STARS_MIN_H;
    let strip_py = if show_stars { space::SM } else { space::XS };
    // Card vertical chrome: padding (2*TIGHT=10) + active border (2*ACTIVE=3) + gap (XS=4) +
    // filename line (caption 16.5) + optional (XXS=2 + stars line mono_micro 14.5) + 1pt bar border.
    let card_chrome_h = if show_stars { 52.0 } else { 35.0 };
    let preview_h = (body_h - strip_py * 2.0 - card_chrome_h).clamp(36.0, 140.0);
    let empty_h = size::THUMB_EMPTY_H.min((body_h - 16.0).max(40.0));
    FilmstripLayoutMetrics {
        body_h,
        strip_py,
        show_stars,
        preview_h,
        empty_h,
        card_chrome_h,
    }
}

#[derive(Debug, Default)]
struct FilmstripWindowTracker {
    scroll_x: f32,
    viewport_w: f32,
    mounted: Range<usize>,
    last_active_pos: Option<usize>,
    follow_scroll: bool,
    rewindow_pending: bool,
    scroll_to_active_pending: bool,
}

thread_local! {
    static FILMSTRIP_WINDOW: RefCell<FilmstripWindowTracker> =
        RefCell::new(FilmstripWindowTracker::default());
}

fn expected_scroll_x_for_pos(total: usize, pos: usize, viewport_w: f32) -> f32 {
    let pitch = size::THUMB_CARD_W + space::LG;
    let vw = viewport_w.max(pitch * 6.0);
    let total_w = space::XL * 2.0 + (total as f32) * pitch - space::LG;
    let max_x = (total_w - vw).max(0.0);
    let card_center = space::XL + (pos as f32) * pitch + size::THUMB_CARD_W * 0.5;
    (card_center - vw * 0.5).clamp(0.0, max_x)
}

fn viewport_near_window_edge(
    total: usize,
    mounted: &Range<usize>,
    scroll_x: f32,
    viewport_w: f32,
) -> bool {
    let pitch = size::THUMB_CARD_W + space::LG;
    let x = (scroll_x - space::XL).max(0.0);
    let vw = viewport_w.max(pitch * 6.0);
    let vis_first = (x / pitch).floor() as usize;
    let vis_last = ((x + vw) / pitch).ceil().min(total as f32) as usize;
    let near_left = mounted.start > 0 && vis_first < mounted.start + FILMSTRIP_REWINDOW_EDGE;
    let near_right = mounted.end < total && vis_last + FILMSTRIP_REWINDOW_EDGE > mounted.end;
    near_left || near_right
}

impl FilmstripWindowTracker {
    fn prepare_window(
        &mut self,
        visible_len: usize,
        active_pos: Option<usize>,
    ) -> (Range<usize>, f32, f32) {
        self.rewindow_pending = false;
        if visible_len <= FILMSTRIP_WINDOW_THRESHOLD {
            self.scroll_x = 0.0;
            self.follow_scroll = false;
            self.mounted = 0..visible_len;
            self.scroll_to_active_pending = false;
            self.last_active_pos = active_pos;
            return (0..visible_len, 0.0, 0.0);
        }

        let active_changed = self.last_active_pos != active_pos;
        if active_changed {
            self.last_active_pos = active_pos;
            self.follow_scroll = false;
        }
        let pitch = size::THUMB_CARD_W + space::LG;
        let (anchor_start, anchor_end) = if self.follow_scroll {
            let x = (self.scroll_x - space::XL).max(0.0);
            let vw = self.viewport_w.max(pitch * 6.0);
            let first = (x / pitch).floor() as usize;
            let last = ((x + vw) / pitch).ceil() as usize;
            (first, last.max(first + 1))
        } else {
            let pos = active_pos.unwrap_or(0);
            (pos, pos + 1)
        };
        let res = compute_filmstrip_window(visible_len, anchor_start, anchor_end);
        self.mounted = res.0.clone();

        if active_changed {
            if viewport_near_window_edge(visible_len, &res.0, self.scroll_x, self.viewport_w) {
                let pos = active_pos.unwrap_or(0);
                self.scroll_x = expected_scroll_x_for_pos(visible_len, pos, self.viewport_w);
                self.scroll_to_active_pending = true;
            } else {
                self.scroll_to_active_pending = false;
            }
        }
        res
    }

    fn on_scroll(
        &mut self,
        visible_len: usize,
        scroll_x: f32,
        viewport_w: f32,
        source: ScrollSource,
        has_handle: bool,
    ) -> bool {
        let near_edge = viewport_near_window_edge(visible_len, &self.mounted, scroll_x, viewport_w);

        if self.scroll_to_active_pending {
            if matches!(source, ScrollSource::Direct | ScrollSource::Momentum) {
                self.scroll_to_active_pending = false;
            } else if !near_edge {
                self.scroll_to_active_pending = false;
                self.scroll_x = scroll_x;
                self.viewport_w = viewport_w;
                return false;
            } else {
                // Suppress snap-back while programmatic scroll-to-active settles.
                self.viewport_w = viewport_w;
                return false;
            }
        }

        self.scroll_x = scroll_x;
        self.viewport_w = viewport_w;
        if near_edge && !self.rewindow_pending && has_handle {
            self.follow_scroll = true;
            self.rewindow_pending = true;
            true
        } else {
            false
        }
    }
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
        .gap(space::XXS)
        .child(
            text("Tag")
                .font(ty::caption(k))
                .color(k.c.text_faint)
                .a11y_hidden(),
        );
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
                .focusable(true)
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
                .mark(crate::ui::lighting::MARK_CONTROL)
                .child(
                    el().size(size::COLOR_TAG_DOT, size::COLOR_TAG_DOT)
                        .radius(radius::circle(size::COLOR_TAG_DOT))
                        .fill(fill_col)
                        .border(border::HAIRLINE, k.c.border_strong)
                        .mark(MARK_FLAT)
                        .a11y_hidden(),
                )
                .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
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

    let bar_h = s
        .filmstrip_h
        .clamp(size::FILMSTRIP_MIN_H, size::FILMSTRIP_MAX_H);
    let layout = filmstrip_layout_metrics(bar_h);

    let mut strip = row()
        .key("filmstrip-items")
        .items_center()
        .gap(space::LG)
        .px(space::XL)
        .py(layout.strip_py);

    let visible_len = visible.len();
    let active_pos = s
        .catalog
        .active_index
        .and_then(|active| visible.iter().position(|&idx| idx == active));
    let (window, left_w, right_w) =
        FILMSTRIP_WINDOW.with_borrow_mut(|tr| tr.prepare_window(visible_len, active_pos));

    if visible.is_empty() {
        strip = strip.child(
            row()
                .h(layout.empty_h)
                .px(space::HUD_Y)
                .items_center()
                .child(
                    text("No photos match this filter — press All to show every frame")
                        .font(ty::control_label(k))
                        .color(k.c.text_muted),
                ),
        );
    } else {
        if left_w > 0.0 {
            strip = strip.child(
                el().key("filmstrip-spacer-left")
                    .w(left_w)
                    .h(1.0)
                    .a11y_hidden(),
            );
        }
        for &idx in &visible[window] {
            strip = strip.child(thumbnail_card(
                s,
                k,
                idx,
                layout.preview_h,
                layout.show_stars,
            ));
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
            let needs_rewindow = FILMSTRIP_WINDOW.with_borrow_mut(|tr| {
                tr.on_scroll(
                    visible_len,
                    pos.offset[0],
                    pos.viewport[0],
                    pos.source,
                    handle.is_some(),
                )
            });
            if needs_rewindow && let Some(h) = &handle {
                h.update(|s, tx| {
                    s.bump_filmstrip_rev();
                    tx.instant();
                });
            }
        });
    }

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

fn thumbnail_card(s: &AppState, k: &Kit, idx: usize, preview_h: f32, show_stars: bool) -> El {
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

    let mut preview = el()
        .w(size::THUMB_PREVIEW_W)
        .h(preview_h)
        .radius(theme.thumb_radius)
        .continuous_corners()
        .fill(theme.recessed_bg)
        .border(border::HAIRLINE, theme.border);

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
                .radius(theme.thumb_radius)
                .continuous_corners()
                .fill(color::hud_surface_strong(k))
                .child(
                    text(format!("V{variant_count}"))
                        .font(ty::mono_micro(k))
                        .color(k.c.text_base),
                ),
        );
    }

    if picked || rejected {
        let (bg, glyph, fg) = if picked {
            (theme.green, &icons::CHECK, Color::WHITE)
        } else {
            (theme.danger, &icons::CLOSE, Color::WHITE)
        };
        preview = preview.child(
            row()
                .pin(None, Some(space::XS), Some(space::XS), None)
                .size(size::FLAG_BADGE, size::FLAG_BADGE)
                .center()
                .radius(radius::circle(size::FLAG_BADGE))
                .fill(bg)
                .child(icon(glyph, size::ICON_XS).color(fg).a11y_hidden()),
        );
    }

    let name_label = text(&name)
        .w_full()
        .font(ty::caption(k))
        .color(if active { theme.ink } else { theme.ink_muted })
        .truncate_fade()
        .help_when_truncated(name.clone());

    let press_path = entry_path.clone();
    let menu_path = entry_path.clone();

    let select_btn = col()
        .key(format!("filmstrip-card-{idx}"))
        .role("button")
        .label(format!("Select photo {name}"))
        .focusable(true)
        .focus_ring(border::FOCUS_RING, -border::FOCUS_RING, k.c.border_focus)
        .press_scale(0.98)
        .w_full()
        .gap(space::XS)
        .child(preview.mark(MARK_FLAT))
        .child(name_label.mark(MARK_FLAT))
        .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
            if let Some(target) = resolve_catalog_index(s, &press_path, idx) {
                s.switch_catalog_index_tx(target, tx);
            }
        });

    let mut card = col()
        .role("group")
        .label(name.clone())
        .w(size::THUMB_CARD_W)
        .gap(space::XXS)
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
        .child(select_btn)
        .on_secondary_press(move |s: &mut AppState, at, tx| {
            open_photo_context_menu_by_path(s, &menu_path, idx, at, tx);
        });

    if show_stars {
        let mut stars = row().items_center().gap(space::MICRO);
        for star in 1..=5u8 {
            let filled = star <= rating;
            let star_path = entry_path.clone();
            stars = stars.child(
                el().key(format!("thumb-{idx}-star-{star}"))
                    .role("button")
                    .label(format!("Rate {name} {star} stars"))
                    .focusable(true)
                    .px(space::MICRO)
                    .child(
                        text(if filled { "★" } else { "☆" })
                            .font(ty::mono_micro(k))
                            .color(if filled { theme.amber } else { theme.ink_faint }),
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
        card = card.child(stars.mark(MARK_FLAT));
    }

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
            assert!(win.len() <= FILMSTRIP_OVERSCAN_CARDS * 2 + 1);
            let mut sum = (win.len() as f32) * pitch - space::LG;
            if left_w > 0.0 {
                sum += left_w + space::LG;
            }
            if right_w > 0.0 {
                sum += right_w + space::LG;
            }
            assert!((sum - exact_total_w).abs() < 1e-3);
        }
    }

    #[test]
    fn filmstrip_layout_never_clips_across_height_range() {
        for bar_h in [
            size::FILMSTRIP_MIN_H,
            135.0,
            136.0,
            size::FILMSTRIP_H,
            200.0,
            size::FILMSTRIP_MAX_H,
        ] {
            let m = filmstrip_layout_metrics(bar_h);
            assert_eq!(m.show_stars, bar_h >= FILMSTRIP_STARS_MIN_H);
            let total_h = m.strip_py * 2.0 + m.card_chrome_h + m.preview_h;
            assert!(
                total_h <= m.body_h + 1e-3,
                "bar_h={bar_h}: total {total_h} exceeds body_h {}",
                m.body_h
            );
            assert!(m.empty_h + m.strip_py * 2.0 <= m.body_h);
        }
        let min_m = filmstrip_layout_metrics(size::FILMSTRIP_MIN_H);
        let def_m = filmstrip_layout_metrics(size::FILMSTRIP_H);
        let max_m = filmstrip_layout_metrics(size::FILMSTRIP_MAX_H);
        assert!(min_m.preview_h < def_m.preview_h && def_m.preview_h < max_m.preview_h);
    }

    #[test]
    fn filmstrip_window_resets_on_filter_drop_and_handles_active_jump() {
        let mut tr = FilmstripWindowTracker::default();
        let (win0, _, _) = tr.prepare_window(1500, Some(0));
        assert_eq!(win0, 0..41);

        // Scrolling near right edge triggers one debounced rewindow until prepare_window clears it.
        let pitch = size::THUMB_CARD_W + space::LG;
        let edge_x = space::XL + 30.0 * pitch;
        assert!(tr.on_scroll(1500, edge_x, 960.0, ScrollSource::Direct, true));
        assert!(tr.rewindow_pending);
        assert!(!tr.on_scroll(1500, edge_x + 40.0, 960.0, ScrollSource::Direct, true));
        let (win1, _, _) = tr.prepare_window(1500, Some(0));
        assert!(!tr.rewindow_pending);
        assert!(win1.start == 0 && win1.end > 41);

        // Filter shrinkage (90+ -> 10 -> 0) resets stale scroll state cleanly.
        assert_eq!(tr.prepare_window(10, Some(2)).0, 0..10);
        assert_eq!(tr.scroll_x, 0.0);
        assert!(!tr.follow_scroll && !tr.rewindow_pending && !tr.scroll_to_active_pending);
        assert_eq!(tr.prepare_window(0, None).0, 0..0);
        assert_eq!(tr.mounted, 0..0);

        // Clearing filter and jumping 0 -> 1400 mounts 1400 and suppresses stale scroll=0 snap-back.
        let (win_start, _, _) = tr.prepare_window(1500, Some(0));
        assert!(win_start.contains(&0));
        let (win_jump, _, _) = tr.prepare_window(1500, Some(1400));
        assert!(win_jump.contains(&1400));
        assert!(tr.scroll_to_active_pending);
        assert!(!tr.on_scroll(1500, 0.0, 960.0, ScrollSource::None, true));
        assert!(!tr.follow_scroll && tr.scroll_to_active_pending);

        // Once programmatic scroll lands near 1400, pending clears and direct scrolling works again.
        let landed_x = expected_scroll_x_for_pos(1500, 1400, 960.0);
        assert!(!tr.on_scroll(1500, landed_x, 960.0, ScrollSource::Programmatic, true));
        assert!(!tr.scroll_to_active_pending);
    }
}
