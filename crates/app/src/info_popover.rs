//! Tier 2 `ⓘ` hover info badges and anchored frosted darkroom info popover.
//!
//! Hovering an `info_badge` begins a 180ms hover-intent delay (`HOVER_INTENT_DELAY_MS`)
//! on transient `AppState.hovered_info` without dirtying the recipe or undo history.
//! Once ready (driven by `AppSpec::poll`), `floating_info_popover` anchors directly to
//! `info-badge-{title}` via `.anchored_fit(...)` inside the active workspace boundary.

use std::time::{Duration, Instant};

use rune::{Align, Cursor, Curve, Easing, El, Side, Transition, col, el, row, text};
use rune_kit::Kit;

use crate::state::{AppState, HOVER_INTENT_DELAY_MS, InfoTip};
use crate::tokens::{self, border, color, radius, size, space, ty};

/// Deterministic anchor key for a Tier 2 `ⓘ` hover info badge.
pub(crate) fn info_badge_anchor_key(title: &str) -> String {
    format!("info-badge-{title}")
}

/// Reusable `15pt` circular Tier 2 `ⓘ` hover info badge.
/// Hovering begins a 180ms hover-intent delay on transient `AppState.hovered_info`
/// (never dirties recipe or undo history).
pub(crate) fn info_badge(k: &Kit, tip: InfoTip, hovered: bool) -> El {
    let sz = size::INFO_BADGE_SIZE;
    row()
        .key(info_badge_anchor_key(tip.title))
        .role("button")
        .label(format!("Info: {}", tip.title))
        .help(tip.description)
        .cursor(Cursor::Default)
        .size(sz, sz)
        .center()
        .radius(radius::circle(sz))
        .fill(if hovered {
            k.c.text_accent.alpha(0.18)
        } else {
            color::info_badge_bg()
        })
        .hover(k.c.text_accent.alpha(0.18))
        .border(
            border::REGULAR,
            if hovered {
                k.c.text_accent
            } else {
                color::info_badge_border()
            },
        )
        .child(text("i").font(ty::mono_probe(k)).color(if hovered {
            k.c.text_accent
        } else {
            k.c.text_muted
        }))
        .on_hover_change(move |s: &mut AppState, inside, tx| {
            if inside {
                s.begin_hover_intent(tip, Instant::now());
                tx.wake_after(Duration::from_millis(HOVER_INTENT_DELAY_MS));
            } else {
                s.clear_hovered_info(tip.title);
            }
        })
        .on_press(move |s: &mut AppState| {
            if s.hovered_info.is_some_and(|t| t.title == tip.title)
                && s.hover_intent.hover_info_ready
            {
                s.clear_hovered_info(tip.title);
            } else {
                s.set_hovered_info(tip);
            }
        })
}

/// Floating frosted darkroom info card rendered once hover-intent is ready for `state.hovered_info`.
/// Anchors directly to the hovered `info-badge-{id}` via `anchored_fit` (auto-flipping inside
/// viewport bounds with zero hardcoded pixel pin).
pub fn floating_info_popover(s: &AppState, k: &Kit) -> Option<El> {
    let tip = s.hovered_info?;
    let intent_ready = s.hover_intent.hover_info_ready
        || s.hover_intent
            .hovered_info_since
            .is_some_and(|since| since.elapsed() >= Duration::from_millis(HOVER_INTENT_DELAY_MS));
    if !intent_ready {
        return None;
    }

    let mut header = row()
        .w_full()
        .items_center()
        .justify_between()
        .gap(space::SM)
        .child(
            text(tip.title)
                .font(ty::brand_title(k))
                .color(k.c.text_base)
                .truncate_fade(),
        );

    let mut badges = row().items_center().gap(space::XS);
    if let Some(sc) = tip.shortcut {
        badges = badges.child(
            el().px(space::SM)
                .py(space::MICRO)
                .radius(k.radius.xs)
                .fill(k.c.bg_deep)
                .border(border::HAIRLINE, k.c.border_strong)
                .child(text(sc).font(ty::mono_probe(k)).color(k.c.text_base)),
        );
    }
    badges = badges.child(
        el().px(space::SM)
            .py(space::MICRO)
            .radius(k.radius.xs)
            .fill(k.c.layer_02)
            .border(border::HAIRLINE, k.c.border_muted)
            .child(text(tip.tier).font(ty::mono_probe(k)).color(k.c.text_muted)),
    );
    header = header.child(badges);

    let card = col()
        .key("floating-info-popover")
        .role("tooltip")
        .label(tip.title)
        .w(size::INFO_POPOVER_W)
        .padding(space::CARD_PAD)
        .gap(space::ROW_GAP)
        .radius(k.radius.lg)
        .continuous_corners()
        .backdrop_blur(size::HUD_BLUR_STRONG)
        .fill(color::popover_bg())
        .border(border::HAIRLINE, k.c.border_strong)
        .child(header)
        .child(
            text(tip.description)
                .font(ty::caption(k))
                .color(k.c.text_muted)
                .wrap(),
        )
        .child(
            el().w_full()
                .px(space::MD)
                .py(space::XS)
                .radius(k.radius.sm)
                .fill(k.c.bg_deep)
                .border(border::HAIRLINE, k.c.border_muted)
                .child(
                    text(tip.cli_key)
                        .font(ty::mono_probe(k))
                        .color(k.c.text_accent)
                        .wrap(),
                ),
        );

    let anchor_key = info_badge_anchor_key(tip.title);
    let boundary_key = if s.show_settings {
        "settings-scroll"
    } else if s.show_export {
        "export-scroll"
    } else {
        "workspace-body"
    };
    let anchored = card
        .anchored_fit(anchor_key, Side::Left, Align::Center, 10.0)
        .anchored_round()
        .anchored_in(boundary_key)
        .transition(Transition::scale(0.96).combined(Transition::opacity()))
        .transition_motion(
            Curve::tween(tokens::POPOVER_OPEN_SECS, Easing::EASE_OUT),
            Curve::tween(tokens::POPOVER_OPEN_SECS * 0.75, Easing::EASE_IN),
        );

    Some(k.elevate(anchored, &k.elevation.floating))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn info_popover_hover_intent_gating_and_poll_transition() {
        let k = tokens::kit();
        let tip = InfoTip {
            title: "Exposure & Tone",
            shortcut: Some("Q / W / A / S"),
            description: "Scene-referred EV exposure and tonal recovery.",
            cli_key: "exposure",
            tier: "Tier 0 · Tone",
        };
        assert_eq!(
            info_badge_anchor_key(tip.title),
            "info-badge-Exposure & Tone"
        );

        // Fresh hover intent (< 180ms) does not flash popover immediately
        let mut s = AppState::default();
        let t0 = Instant::now();
        s.begin_hover_intent(tip, t0);
        assert!(floating_info_popover(&s, k).is_none());
        assert!(!s.poll_hover_intent(t0 + Duration::from_millis(HOVER_INTENT_DELAY_MS - 1)));
        assert!(!s.hover_intent.hover_info_ready);

        // Once 180ms elapses, poll_hover_intent transitions pending -> ready and returns true once
        let t_ready = t0 + Duration::from_millis(HOVER_INTENT_DELAY_MS);
        assert!(s.poll_hover_intent(t_ready));
        assert!(s.hover_intent.hover_info_ready);
        assert!(floating_info_popover(&s, k).is_some());
        assert!(!s.poll_hover_intent(t_ready + Duration::from_millis(50)));

        // Clearing matching title clears both hovered_info and hover_intent
        s.clear_hovered_info(tip.title);
        assert!(floating_info_popover(&s, k).is_none());
        assert!(!s.poll_hover_intent(t_ready + Duration::from_millis(100)));
    }
}
