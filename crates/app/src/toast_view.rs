//! Floating bottom-right Studio Airy toast notification stack.
//!
//! Renders non-blocking confirmations and errors (exports, sidecar saves, AI mask warnings)
//! cleanly above the status bar with semantic tone dots, optional action pills (`Reveal in Finder`
//! / `Undo`), dismiss buttons, and critically-damped spring motion.

use rune::{Color, Cursor, El, Transition, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};
use rune_theme_opencode::icons;

use crate::state::{AppState, ToastItem, ToastTone};
use crate::tokens::{self, border, color, radius, size, space, ty};

const TOAST_W: f32 = 340.0;

fn tone_dot_color(tone: ToastTone, k: &Kit) -> Color {
    match tone {
        ToastTone::Info => k.c.text_accent,
        ToastTone::Success => k.c.success.fg,
        ToastTone::Warning => color::ai_badge_warning(),
        ToastTone::Error => k.c.danger.fg,
    }
}

fn toast_card(toast: &ToastItem, k: &Kit) -> El {
    let id = toast.id;
    let dot_col = tone_dot_color(toast.tone, k);

    let mut body = col().grow(1.0).shrink().min_w(0.0).gap(space::XXS).child(
        text(toast.title.clone())
            .key(format!("toast-title-{id}"))
            .font(ty::control_label_medium(k))
            .color(k.c.text_base)
            .truncate_fade(),
    );

    if let Some(detail) = toast.detail.as_deref()
        && !detail.is_empty()
    {
        body = body.child(
            text(detail.to_owned())
                .key(format!("toast-detail-{id}"))
                .font(ty::caption(k))
                .color(k.c.text_muted)
                .wrap()
                .w_full(),
        );
    }

    if let Some((action_label, _)) = toast.action.as_ref() {
        body = body.child(
            row().pt(space::XS).child(
                Button::new(action_label.clone())
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press_tx(move |s: &mut AppState, tx| {
                        s.run_toast_action_tx(id, tx);
                    })
                    .build(k),
            ),
        );
    }

    let dismiss_btn = row()
        .key(format!("toast-dismiss-{id}"))
        .role("button")
        .label("Dismiss notification")
        .help("Dismiss")
        .cursor(Cursor::Default)
        .size(20.0, 20.0)
        .center()
        .radius(k.radius.sm)
        .hover(k.c.hover)
        .press(k.c.pressed)
        .child(
            icon(&icons::CLOSE_SMALL, size::ICON_SM)
                .color(k.c.icon_muted)
                .a11y_hidden(),
        )
        .on_press(move |s: &mut AppState| {
            s.dismiss_toast(id);
        });

    let lead_dot = row().h(18.0).items_center().child(
        el().size(size::STATUS_DOT, size::STATUS_DOT)
            .radius(radius::circle(size::STATUS_DOT))
            .fill(dot_col)
            .a11y_hidden(),
    );

    let card = row()
        .key(format!("toast-card-{id}"))
        .role("status")
        .label(toast.title.clone())
        .w(TOAST_W)
        .gap(space::MD)
        .padding(space::XL)
        .radius(k.radius.lg)
        .continuous_corners()
        .fill(k.c.layer_01)
        .border(border::HAIRLINE, k.c.border_strong)
        .transition(Transition::scale(0.96))
        .motion(tokens::PANEL_SPRING)
        .on_press(|_: &mut AppState| {})
        .child(lead_dot)
        .child(body)
        .child(dismiss_btn);

    k.elevate(card, &k.elevation.floating)
}

/// Renders the bottom-right floating toast stack above the status bar, or `None` when empty.
pub fn overlay(s: &AppState, k: &Kit) -> Option<El> {
    if s.toasts.is_empty() {
        return None;
    }

    let mut stack = col()
        .key("toast-stack")
        .role("region")
        .label("Notifications")
        .w(TOAST_W)
        .gap(space::MD)
        .pin(
            None,
            None,
            Some(space::HUD_X),
            Some(size::STATUS_BAR_H + space::XL),
        )
        .raise();

    for toast in &s.toasts {
        stack = stack.child(toast_card(toast, k));
    }

    Some(stack)
}
