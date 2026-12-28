//! Tier 2 `ⓘ` hover info badges and anchored frosted dual-theme studio info popover.
//!
//! Hovering an `info_badge` begins a 180ms hover-intent delay (`HOVER_INTENT_DELAY_MS`)
//! on transient `AppState.hovered_info` without dirtying the recipe or undo history.
//! Once ready (driven by `AppSpec::poll`), `floating_info_popover` anchors directly to
//! `info-badge-{title}` via `.anchored_fit(...)` inside the active workspace boundary.

use std::time::{Duration, Instant};

use rune::{Align, Cursor, Curve, Easing, El, Side, Transition, col, row, text};
use rune_kit::Kit;

use crate::state::{AppState, HOVER_INTENT_DELAY_MS, InfoTip};
use crate::tokens::{self, border, radius, size, space, ty};
use crate::ui::{StudioBadge, StudioBadgeTone, StudioKeycap, StudioTheme};

/// Formats compact CLI/schema keys (e.g. `levels.{in_black,in_mid,...}`) with clean spaces
/// after commas so long brace-lists wrap naturally inside the popover code pill.
pub(crate) fn format_cli_key_for_display(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 8);
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        out.push(ch);
        if ch == ',' && chars.peek().is_some_and(|&next| !next.is_whitespace()) {
            out.push(' ');
        }
    }
    out
}

/// Returns `true` when the custom frosted `floating_info_popover` is actively displayed
/// so built-in `.help(...)` tooltips never overlap or duplicate it on screen.
pub(crate) fn is_info_popover_visible(s: &AppState) -> bool {
    s.hovered_info.is_some()
        && (s.hover_intent.hover_info_ready
            || s.hover_intent.hovered_info_since.is_some_and(|since| {
                since.elapsed() >= Duration::from_millis(HOVER_INTENT_DELAY_MS)
            }))
}

/// Deterministic anchor key for a Tier 2 `ⓘ` hover info badge.
pub(crate) fn info_badge_anchor_key(title: &str) -> String {
    format!("info-badge-{title}")
}

/// Reusable `15pt` circular Tier 2 `ⓘ` hover info badge.
/// Hovering begins a 180ms hover-intent delay on transient `AppState.hovered_info`
/// (never dirties recipe or undo history).
pub(crate) fn info_badge(k: &Kit, tip: InfoTip, hovered: bool) -> El {
    let theme = tokens::active_theme();
    let sz = size::INFO_BADGE_SIZE;
    row()
        .key(info_badge_anchor_key(tip.title))
        .role("button")
        .label(format!("Info: {}", tip.title))
        .cursor(Cursor::Default)
        .size(sz, sz)
        .center()
        .radius(radius::circle(sz))
        .fill(if hovered {
            theme.accent_soft
        } else {
            theme.info_badge_bg
        })
        .hover(theme.accent_soft)
        .border(
            border::REGULAR,
            if hovered {
                theme.accent
            } else {
                theme.info_badge_border
            },
        )
        .mark(crate::ui::lighting::MARK_CONTROL)
        .child(text("i").font(ty::badge_label(k)).color(if hovered {
            theme.accent
        } else {
            theme.ink_muted
        }))
        .on_hover_change(move |s: &mut AppState, inside, tx| {
            if inside {
                s.begin_hover_intent(tip, Instant::now());
                tx.wake_after_key(
                    crate::power::WAKE_HOVER_INTENT,
                    Duration::from_millis(HOVER_INTENT_DELAY_MS),
                );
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

/// Floating frosted studio info card rendered once hover-intent is ready for `state.hovered_info`.
/// Anchors directly to the hovered `info-badge-{id}` via `anchored_fit` (auto-flipping inside
/// viewport bounds with zero hardcoded pixel pin).
pub fn floating_info_popover(s: &AppState, k: &Kit) -> Option<El> {
    let tip = s.hovered_info?;
    if !is_info_popover_visible(s) {
        return None;
    }

    let theme = tokens::active_theme();

    let mut header = row()
        .w_full()
        .min_w(0.0)
        .items_center()
        .justify_between()
        .gap(space::SM)
        .child(
            text(tip.title)
                .font(ty::brand_title(k))
                .color(theme.ink)
                .min_w(0.0)
                .shrink()
                .truncate_fade(),
        );

    let mut badges = row().items_center().gap(space::XS);
    if let Some(sc) = tip.shortcut {
        badges = badges.child(StudioKeycap::new(sc).compact(true).build(theme));
    }
    badges = badges.child(
        StudioBadge::new(tip.tier)
            .tone(StudioBadgeTone::Neutral)
            .build(theme),
    );
    header = header.child(badges);

    let display_cli_key = format_cli_key_for_display(tip.cli_key);

    let card = col()
        .key("floating-info-popover")
        .role("tooltip")
        .label(tip.title)
        .w(size::INFO_POPOVER_W)
        .padding(space::CARD_PAD)
        .gap(space::ROW_GAP)
        .radius(theme.card_radius)
        .continuous_corners()
        .backdrop_blur(size::HUD_BLUR_STRONG)
        .fill(theme.popover_bg)
        .border(border::HAIRLINE, theme.border_strong)
        // Register an interactive hit so Rune's tooltip occluder suppresses any `.help(...)`
        // control underneath the popover and clicking the popover cleanly dismisses it.
        .on_press(|s: &mut AppState| s.dismiss_hovered_info())
        .child(header)
        .child(
            text(tip.description)
                .w_full()
                .min_w(0.0)
                .font(ty::caption(k))
                .color(theme.ink_muted)
                .wrap_anywhere(),
        )
        .child(
            col()
                .key("floating-info-cli-pill")
                .w_full()
                .min_w(0.0)
                .px(space::MD)
                .py(space::XS)
                .radius(theme.pill_radius)
                .continuous_corners()
                .fill(theme.code_bg)
                .border(border::HAIRLINE, theme.divider)
                .child(
                    text(display_cli_key)
                        .key("floating-info-cli-text")
                        .w_full()
                        .min_w(0.0)
                        .font(ty::code_inline(k))
                        .color(theme.accent)
                        .wrap_anywhere(),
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
    let anchor_side = if s.show_settings
        || s.show_export
        || s.workspace.config.inspector_side == darkrune_core::InspectorSide::Left
    {
        Side::Right
    } else {
        Side::Left
    };
    let anchored = card
        .anchored_fit(anchor_key, anchor_side, Align::Center, 10.0)
        .anchored_round()
        .anchored_in(boundary_key)
        .transition(Transition::scale(0.96).combined(Transition::opacity()))
        .transition_motion(
            Curve::tween(tokens::POPOVER_OPEN_SECS, Easing::EASE_OUT),
            Curve::tween(tokens::POPOVER_OPEN_SECS * 0.75, Easing::EASE_IN),
        );

    Some(StudioTheme::apply_shadows(anchored, &theme.card_shadows))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::UiAppearanceConfig;

    #[test]
    fn info_popover_hover_intent_gating_and_poll_transition() {
        let theme = tokens::studio_theme(UiAppearanceConfig::default(), true);
        tokens::set_active_theme(theme);
        let k = &theme.kit;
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

    #[test]
    fn long_cli_key_formats_and_wraps_inside_info_popover_bounds() {
        let formatted =
            format_cli_key_for_display("levels.{in_black,in_mid,in_white,out_black,out_white}");
        assert_eq!(
            formatted,
            "levels.{in_black, in_mid, in_white, out_black, out_white}"
        );

        const LEVELS_TIP: InfoTip = InfoTip {
            title: "Per-Channel Levels",
            shortcut: None,
            description: "Remaps black, midtone gamma, and white points across RGB or individual R/G/B channels. Click A for 0.1% Auto Levels.",
            cli_key: "levels.{in_black,in_mid,in_white,out_black,out_white}",
            tier: "Tier 1 · Levels",
        };
        let mut s = AppState::default();
        s.set_hovered_info(LEVELS_TIP);
        assert!(is_info_popover_visible(&s));

        let mut rt = rune::Runtime::new(
            s,
            |s: &AppState, cx: &mut rune::Cx<AppState>| {
                let theme = tokens::studio_theme(s.appearance, cx.system_dark());
                tokens::set_active_theme(theme);
                let k = &theme.kit;
                let base = col()
                    .key("workspace-body")
                    .w_full()
                    .h_full()
                    .padding(24.0)
                    .child(info_badge(k, LEVELS_TIP, true));
                let overlays: Vec<_> = floating_info_popover(s, k).into_iter().collect();
                rune_kit::root(base, overlays)
            },
            (640.0, 480.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        let els = rt.elements();
        let card = els
            .iter()
            .find(|e| e.key.as_deref() == Some("floating-info-popover"))
            .expect("floating-info-popover rendered");
        let pill = els
            .iter()
            .find(|e| e.key.as_deref() == Some("floating-info-cli-pill"))
            .expect("floating-info-cli-pill rendered");
        let txt = els
            .iter()
            .find(|e| e.key.as_deref() == Some("floating-info-cli-text"))
            .expect("floating-info-cli-text rendered");
        assert!(
            card.rect[2] <= size::INFO_POPOVER_W + 0.5,
            "popover card overflowed: {:?}",
            card.rect
        );
        assert!(
            txt.rect[0] + txt.rect[2] <= pill.rect[0] + pill.rect[2] + 0.5
                && pill.rect[0] + pill.rect[2] <= card.rect[0] + card.rect[2] + 0.5,
            "cli_key text overflowed pill/card: txt={:?} pill={:?} card={:?}",
            txt.rect,
            pill.rect,
            card.rect
        );
        assert!(
            txt.rect[3] >= 20.0,
            "long cli_key should wrap across multiple lines: {:?}",
            txt.rect
        );
    }
}
