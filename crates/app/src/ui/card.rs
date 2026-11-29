//! Studio card containers, spring-rotating collapsible cards, recessed boxes,
//! hairlines, and Tier 1 progressive disclosure rows.

use std::f32::consts::FRAC_PI_2;

use rune::{El, Haptic, Spring, col, el, icon, row, text};
use rune_theme_opencode::icons;

use crate::state::AppState;
use crate::tokens::{border, radius, size, space, ty};
use crate::ui::lighting::{MARK_CARD, MARK_FLAT};
use crate::ui::theme::StudioTheme;

/// Primary floating/outlined/filled studio card container styled with `theme.cfg.card_surface`
/// and `theme.card_radius` + `.continuous_corners()`.
pub fn studio_card(theme: &StudioTheme, key: impl Into<String>) -> El {
    studio_card_padded(theme, key, space::CARD_PAD)
}

/// Studio card container with custom inner padding.
pub fn studio_card_padded(theme: &StudioTheme, key: impl Into<String>, pad: f32) -> El {
    theme
        .apply_card_surface(
            col()
                .key(key)
                .w_full()
                .gap(space::CARD_HEADER_GAP)
                .padding(pad),
        )
        .mark(MARK_CARD)
}

/// Recessed surface well for histogram plots, code snippets, inputs, and grouped pills.
pub fn studio_recessed_box(theme: &StudioTheme) -> El {
    theme.apply_recessed_field(col().w_full()).mark(MARK_FLAT)
}

/// Subtle 0.5pt horizontal hairline divider adapting cleanly to Light and Dark mode.
pub fn studio_hairline(theme: &StudioTheme) -> El {
    el().w_full()
        .h(border::HAIRLINE)
        .fill(theme.divider)
        .mark(MARK_FLAT)
        .a11y_hidden()
}

/// Subtle 0.5pt vertical hairline divider for toolbar and status-bar clusters.
pub fn studio_v_divider(theme: &StudioTheme, height: f32) -> El {
    el().w(border::HAIRLINE)
        .h(height)
        .fill(theme.divider)
        .mark(MARK_FLAT)
        .a11y_hidden()
}

/// Collapsible Studio card with spring-rotating disclosure chevron (`.icon_rotation`),
/// uppercase section title, subtle accent modified indicator dot, optional `ⓘ` info badge,
/// and optional right-aligned header actions.
#[allow(clippy::too_many_arguments)]
pub fn collapsible_studio_card(
    theme: &StudioTheme,
    key: impl Into<String>,
    title: &'static str,
    open: bool,
    modified: bool,
    on_toggle: impl Fn(&mut AppState) + 'static,
    info_badge_el: Option<El>,
    header_actions: Option<El>,
    content: El,
) -> El {
    let k = &theme.kit;
    let chev = icon(&icons::CHEVRON_RIGHT, size::ICON_SM)
        .color(theme.ink_muted)
        .icon_rotation(if open { FRAC_PI_2 } else { 0.0 })
        .motion(Spring::new(0.20, 0.06))
        .a11y_hidden();

    let mut toggle = row()
        .role("button")
        .label(format!("Toggle {title}"))
        .expanded(open)
        .focusable(true)
        .press_scale(0.98)
        .radius(theme.thumb_radius)
        .continuous_corners()
        .items_center()
        .gap(space::SM)
        .child(chev)
        .child(text(title).font(ty::section_header(k)).color(if modified {
            theme.ink
        } else {
            theme.ink_muted
        }));

    if modified {
        toggle = toggle.child(
            el().size(size::MODIFIED_DOT, size::MODIFIED_DOT)
                .radius(radius::circle(size::MODIFIED_DOT))
                .fill(theme.accent)
                .a11y_hidden(),
        );
    }

    let toggle = toggle.on_press_tx(move |s: &mut AppState, tx| {
        if s.appearance.haptics {
            tx.haptic(Haptic::Selection);
        }
        on_toggle(s);
    });

    let mut title_cluster = row().items_center().gap(space::SM).child(toggle);
    if let Some(badge) = info_badge_el {
        title_cluster = title_cluster.child(badge);
    }

    let mut header = row()
        .w_full()
        .justify_between()
        .items_center()
        .child(title_cluster);
    if let Some(actions) = header_actions {
        header = header.child(actions);
    }

    let mut card = studio_card(theme, key).child(header);
    if open {
        card = card.child(studio_hairline(theme)).child(content);
    }
    card
}

/// Reusable Tier 1 inline disclosure row (`Advanced ▸`, `Exposed MCP Tools ▸`, etc.)
/// with spring-rotating chevron, recessed surface, and active-count accent pill.
#[allow(clippy::too_many_arguments)]
pub fn studio_disclosure_row(
    theme: &StudioTheme,
    key: impl Into<String>,
    label: &'static str,
    is_open: bool,
    modified_count: usize,
    total_count: usize,
    on_toggle: impl Fn(&mut AppState) + 'static,
) -> El {
    let k = &theme.kit;

    let mut right_el = row().items_center().gap(space::XS);
    if modified_count > 0 {
        right_el = right_el.child(
            row()
                .items_center()
                .gap(space::XS)
                .px(space::SM)
                .h(18.0)
                .radius(radius::circle(18.0))
                .fill(theme.accent_soft)
                .border(border::HAIRLINE, theme.accent.alpha(0.35))
                .child(
                    el().size(size::MODIFIED_DOT, size::MODIFIED_DOT)
                        .radius(radius::circle(size::MODIFIED_DOT))
                        .fill(theme.accent)
                        .a11y_hidden(),
                )
                .child(
                    text(format!("{modified_count} active"))
                        .font(ty::mono_probe(k))
                        .color(theme.accent),
                ),
        );
    } else if total_count > 0 {
        right_el = right_el.child(
            text(format!("{total_count}"))
                .font(ty::mono_probe(k))
                .color(theme.ink_faint),
        );
    }

    let chev = icon(&icons::CHEVRON_RIGHT, size::ICON_XS)
        .color(theme.ink_muted)
        .icon_rotation(if is_open { FRAC_PI_2 } else { 0.0 })
        .motion(Spring::new(0.20, 0.06))
        .a11y_hidden();

    let base = row()
        .key(key)
        .role("button")
        .label(format!("Toggle {label}"))
        .expanded(is_open)
        .focusable(true)
        .press_scale(0.99)
        .w_full()
        .h(size::PILL_H)
        .px(space::MD)
        .items_center()
        .justify_between()
        .hover(theme.recessed_hover)
        .child(
            row().items_center().gap(space::SM).child(chev).child(
                text(label)
                    .font(ty::control_label(k))
                    .color(if is_open || modified_count > 0 {
                        theme.ink
                    } else {
                        theme.ink_muted
                    }),
            ),
        )
        .child(right_el)
        .on_press_tx(move |s: &mut AppState, tx| {
            if s.appearance.haptics {
                tx.haptic(Haptic::Selection);
            }
            on_toggle(s);
        });

    theme.apply_recessed_field(base).mark(MARK_FLAT)
}
