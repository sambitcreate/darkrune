//! Tactile Studio buttons, icon buttons, semantic badges, physical keycaps,
//! and custom vector studio icons (Sun, Moon, horizontal scrub grip).

use std::rc::Rc;

use rune::{Cursor, El, Haptic, Icon, Tx, icon, row, text};

use crate::state::AppState;
use crate::tokens::{border, radius, size, space, ty};
use crate::ui::appearance::CardSurface;
use crate::ui::lighting::{MARK_CONTROL, MARK_FLAT, MARK_PILL};
use crate::ui::theme::StudioTheme;

/// Sun icon for Light Mode quick toggle.
pub static ICON_SUN: Icon = Icon {
    name: "studio-sun",
    view: 16.0,
    body: r#"<circle cx="8" cy="8" r="3" stroke="currentColor" stroke-width="1.5" fill="none"/><path d="M8 1.5v1.6M8 12.9v1.6M1.5 8h1.6M12.9 8h1.6M3.4 3.4l1.1 1.1M11.5 11.5l1.1 1.1M12.6 3.4l-1.1 1.1M4.5 11.5l-1.1 1.1" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#,
};

/// Crescent Moon icon for Dark Mode quick toggle.
pub static ICON_MOON: Icon = Icon {
    name: "studio-moon",
    view: 16.0,
    body: r#"<path d="M13.2 10.1A5.6 5.6 0 0 1 5.9 2.8a5.6 5.6 0 1 0 7.3 7.3Z" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

/// Horizontal `<->` scrub arrows icon for Paddle & ScrubNumericPill controls.
pub static ICON_SCRUB_LR: Icon = Icon {
    name: "studio-scrub-lr",
    view: 16.0,
    body: r#"<path d="M5 5.5 2.5 8 5 10.5M11 5.5 13.5 8 11 10.5M3 8h10" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

/// Visual hierarchy of a [`StudioButton`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StudioButtonVariant {
    /// High-contrast solid CTA (`#181A1F` Light / `#F3F4F6` Dark) — e.g. `Export`.
    PrimaryCta,
    /// Elevated secondary card/pill button.
    #[default]
    Secondary,
    /// Quiet ghost button with subtle hover surface.
    Ghost,
    /// Destructive / danger pill button.
    Danger,
}

type PressCallback = Rc<dyn Fn(&mut AppState, &mut Tx)>;

/// Tactile Studio button with `.press_scale(0.97)`, `.continuous_corners()`, and dual-theme elevation.
pub struct StudioButton {
    key: Option<String>,
    label: String,
    variant: StudioButtonVariant,
    leading_icon: Option<&'static Icon>,
    compact: bool,
    active: bool,
    disabled: bool,
    full_width: bool,
    help: Option<String>,
    on_press: Option<PressCallback>,
}

impl StudioButton {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            key: None,
            label: label.into(),
            variant: StudioButtonVariant::Secondary,
            leading_icon: None,
            compact: false,
            active: false,
            disabled: false,
            full_width: false,
            help: None,
            on_press: None,
        }
    }

    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn variant(mut self, variant: StudioButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn icon(mut self, ic: &'static Icon) -> Self {
        self.leading_icon = Some(ic);
        self
    }

    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }

    #[allow(dead_code)]
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    #[allow(dead_code)]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn full_width(mut self, full: bool) -> Self {
        self.full_width = full;
        self
    }

    pub fn help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }

    pub fn on_press(mut self, f: impl Fn(&mut AppState) + 'static) -> Self {
        self.on_press = Some(Rc::new(move |s, _tx| f(s)));
        self
    }

    pub fn on_press_tx(mut self, f: impl Fn(&mut AppState, &mut Tx) + 'static) -> Self {
        self.on_press = Some(Rc::new(f));
        self
    }

    pub fn build(self, theme: &StudioTheme) -> El {
        let k = &theme.kit;
        let h = if self.compact { 28.0 } else { 32.0 };
        let px = if self.compact { 10.0 } else { 14.0 };
        let r = theme.pill_radius;

        let (bg, fg, hover_bg, border_spec, use_pill_shadow) = match self.variant {
            StudioButtonVariant::PrimaryCta => {
                (theme.cta_bg, theme.cta_fg, theme.cta_hover, None, true)
            }
            StudioButtonVariant::Secondary => {
                if self.active {
                    (
                        theme.accent_soft,
                        theme.accent,
                        theme.accent_soft,
                        Some((border::HAIRLINE, theme.accent.alpha(0.38))),
                        false,
                    )
                } else {
                    // In Shadow mode `pill_shadows` already supplies a crisp 0.5pt outer ring,
                    // avoiding double-outline border noise around secondary buttons.
                    let (b, sh) = match theme.cfg.card_surface {
                        CardSurface::Shadow => (None, true),
                        CardSurface::Filled => (Some((border::HAIRLINE, theme.border)), false),
                        CardSurface::Outline => {
                            (Some((border::REGULAR, theme.border_strong)), false)
                        }
                    };
                    (theme.elevated_bg, theme.ink, theme.recessed_hover, b, sh)
                }
            }
            StudioButtonVariant::Ghost => {
                if self.active {
                    (
                        theme.accent_soft,
                        theme.accent,
                        theme.accent_soft,
                        None,
                        false,
                    )
                } else {
                    (
                        rune::Color::TRANSPARENT,
                        theme.ink_muted,
                        theme.recessed_hover,
                        None,
                        false,
                    )
                }
            }
            StudioButtonVariant::Danger => (
                theme.danger_bg,
                theme.danger,
                theme.danger.alpha(0.20),
                Some((border::HAIRLINE, theme.danger.alpha(0.32))),
                false,
            ),
        };

        let font = if self.compact {
            ty::button_compact(k)
        } else {
            ty::control_label_medium(k)
        };

        let mut btn = row()
            .role("button")
            .label(self.label.clone())
            .focusable(!self.disabled)
            .h(h)
            .px(px)
            .center()
            .gap(space::SM)
            .radius(r)
            .continuous_corners()
            .fill(bg);

        if let Some(key) = self.key {
            btn = btn.key(key);
        }
        if self.full_width {
            btn = btn.w_full();
        }
        if let Some((bw, bc)) = border_spec {
            btn = btn.border(bw, bc);
        }
        if use_pill_shadow {
            btn = StudioTheme::apply_shadows(btn, theme.active_pill_shadows());
        }
        btn = btn.mark(MARK_PILL);
        if let Some(help) = self.help {
            btn = btn.help(help);
        }

        let ic_size = if self.compact {
            size::ICON_SM
        } else {
            size::ICON_MD
        };
        if let Some(ic) = self.leading_icon {
            btn = btn.child(icon(ic, ic_size).color(fg).a11y_hidden());
        }
        if !self.label.is_empty() {
            btn = btn.child(text(self.label).font(font).color(fg));
        }

        if self.disabled {
            btn = btn
                .disabled(true)
                .hit()
                .cursor(Cursor::NotAllowed)
                .opacity(0.42);
        } else {
            btn = btn.press_scale(0.97).hover(hover_bg);
            if let Some(cb) = self.on_press {
                btn = btn.on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                    if s.appearance.haptics {
                        tx.haptic(Haptic::Selection);
                    }
                    cb(s, tx);
                });
            }
        }

        btn
    }
}

/// Square tactile icon button for toolbars, card header actions, and inline tools.
pub struct StudioIconButton {
    key: Option<String>,
    ic: &'static Icon,
    label: String,
    variant: StudioButtonVariant,
    size_pt: f32,
    icon_pt: f32,
    active: bool,
    disabled: bool,
    help: Option<String>,
    on_press: Option<PressCallback>,
}

impl StudioIconButton {
    pub fn new(ic: &'static Icon, label: impl Into<String>) -> Self {
        Self {
            key: None,
            ic,
            label: label.into(),
            variant: StudioButtonVariant::Ghost,
            size_pt: 30.0,
            icon_pt: size::ICON_MD,
            active: false,
            disabled: false,
            help: None,
            on_press: None,
        }
    }

    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn variant(mut self, variant: StudioButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    #[allow(dead_code)]
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    #[allow(dead_code)]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn compact(mut self) -> Self {
        self.size_pt = 24.0;
        self.icon_pt = size::ICON_SM;
        self
    }

    pub fn size_pt(mut self, size_pt: f32, icon_pt: f32) -> Self {
        self.size_pt = size_pt;
        self.icon_pt = icon_pt;
        self
    }

    pub fn help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }

    pub fn on_press(mut self, f: impl Fn(&mut AppState) + 'static) -> Self {
        self.on_press = Some(Rc::new(move |s, _tx| f(s)));
        self
    }

    pub fn on_press_tx(mut self, f: impl Fn(&mut AppState, &mut Tx) + 'static) -> Self {
        self.on_press = Some(Rc::new(f));
        self
    }

    pub fn build(self, theme: &StudioTheme) -> El {
        let (bg, fg, hover_bg, border_spec, shadow) = match self.variant {
            StudioButtonVariant::PrimaryCta => {
                (theme.cta_bg, theme.cta_fg, theme.cta_hover, None, true)
            }
            StudioButtonVariant::Secondary => {
                if self.active {
                    (
                        theme.accent_soft,
                        theme.accent,
                        theme.accent_soft,
                        Some((border::HAIRLINE, theme.accent.alpha(0.38))),
                        false,
                    )
                } else {
                    let (b, sh) = match theme.cfg.card_surface {
                        CardSurface::Shadow => (None, true),
                        CardSurface::Filled => (Some((border::HAIRLINE, theme.border)), false),
                        CardSurface::Outline => {
                            (Some((border::REGULAR, theme.border_strong)), false)
                        }
                    };
                    (theme.elevated_bg, theme.ink, theme.recessed_hover, b, sh)
                }
            }
            StudioButtonVariant::Ghost => {
                if self.active {
                    (
                        theme.accent_soft,
                        theme.accent,
                        theme.accent_soft,
                        None,
                        false,
                    )
                } else {
                    (
                        rune::Color::TRANSPARENT,
                        theme.ink_muted,
                        theme.recessed_hover,
                        None,
                        false,
                    )
                }
            }
            StudioButtonVariant::Danger => (
                theme.danger_bg,
                theme.danger,
                theme.danger.alpha(0.20),
                Some((border::HAIRLINE, theme.danger.alpha(0.32))),
                false,
            ),
        };

        let mut btn = row()
            .role("button")
            .label(self.label)
            .focusable(!self.disabled)
            .size(self.size_pt, self.size_pt)
            .center()
            .radius(theme.pill_radius)
            .continuous_corners()
            .fill(bg)
            .child(icon(self.ic, self.icon_pt).color(fg).a11y_hidden());

        if let Some(key) = self.key {
            btn = btn.key(key);
        }
        if let Some((bw, bc)) = border_spec {
            btn = btn.border(bw, bc);
        }
        if shadow {
            btn = StudioTheme::apply_shadows(btn, theme.active_pill_shadows());
        }
        btn = btn.mark(MARK_PILL);
        if let Some(h) = self.help {
            btn = btn.help(h);
        }
        if self.disabled {
            btn = btn
                .disabled(true)
                .hit()
                .cursor(Cursor::NotAllowed)
                .opacity(0.42);
        } else {
            btn = btn.press_scale(0.95).hover(hover_bg);
            if let Some(cb) = self.on_press {
                btn = btn.on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                    if s.appearance.haptics {
                        tx.haptic(Haptic::Selection);
                    }
                    cb(s, tx);
                });
            }
        }
        btn
    }
}

/// Semantic tone for [`StudioBadge`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StudioBadgeTone {
    #[default]
    Neutral,
    Accent,
    Success,
    Warning,
    Danger,
}

/// Compact dual-theme semantic status/count badge pill.
pub struct StudioBadge {
    label: String,
    tone: StudioBadgeTone,
    mono: bool,
    dot: bool,
}

impl StudioBadge {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            tone: StudioBadgeTone::Neutral,
            mono: false,
            dot: false,
        }
    }

    pub fn tone(mut self, tone: StudioBadgeTone) -> Self {
        self.tone = tone;
        self
    }

    pub fn mono(mut self, mono: bool) -> Self {
        self.mono = mono;
        self
    }

    pub fn dot(mut self, dot: bool) -> Self {
        self.dot = dot;
        self
    }

    pub fn build(self, theme: &StudioTheme) -> El {
        let k = &theme.kit;
        let (bg, fg, border_c) = match self.tone {
            StudioBadgeTone::Neutral => (theme.recessed_bg, theme.ink_muted, theme.border),
            StudioBadgeTone::Accent => (theme.accent_soft, theme.accent, theme.accent.alpha(0.32)),
            StudioBadgeTone::Success => (theme.green_bg, theme.green, theme.green.alpha(0.32)),
            StudioBadgeTone::Warning => (theme.amber_bg, theme.amber, theme.amber.alpha(0.32)),
            StudioBadgeTone::Danger => (theme.danger_bg, theme.danger, theme.danger.alpha(0.32)),
        };

        let font = if self.mono {
            ty::mono_micro(k)
        } else {
            ty::badge_label(k)
        };

        let mut badge = row()
            .h(20.0)
            .px(8.0)
            .items_center()
            .gap(space::XS)
            .radius(radius::circle(20.0))
            .fill(bg)
            .border(border::HAIRLINE, border_c)
            .mark(MARK_CONTROL);

        if self.dot {
            badge = badge.child(
                rune::el()
                    .size(5.5, 5.5)
                    .radius(radius::circle(5.5))
                    .fill(fg)
                    .mark(MARK_FLAT)
                    .a11y_hidden(),
            );
        }

        badge.child(text(self.label).font(font).color(fg))
    }
}

/// Physical studio keyboard keycap pill (`Esc`, `⌘⇧M`, `W`, etc.).
pub struct StudioKeycap {
    label: String,
    accent: bool,
    danger: bool,
    compact: bool,
}

impl StudioKeycap {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            accent: false,
            danger: false,
            compact: false,
        }
    }

    pub fn accent(mut self, accent: bool) -> Self {
        self.accent = accent;
        self
    }

    pub fn danger(mut self, danger: bool) -> Self {
        self.danger = danger;
        self
    }

    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }

    pub fn build(self, theme: &StudioTheme) -> El {
        let k = &theme.kit;
        let h = if self.compact { 19.0 } else { 22.0 };
        let px = if self.compact { 6.0 } else { 8.0 };
        let r = theme.thumb_radius.clamp(5.0, 7.0);

        let (bg, fg, border_col) = if self.danger {
            (
                theme.danger_bg,
                theme.danger,
                Some(theme.danger.alpha(0.45)),
            )
        } else if self.accent {
            (
                theme.accent_soft,
                theme.accent,
                Some(theme.accent.alpha(0.45)),
            )
        } else {
            let b = match theme.cfg.card_surface {
                CardSurface::Shadow => None,
                CardSurface::Filled => Some(theme.border),
                CardSurface::Outline => Some(theme.border_strong),
            };
            (theme.elevated_bg, theme.ink, b)
        };

        let mut base = row()
            .h(h)
            .min_w(if self.compact { 20.0 } else { 24.0 })
            .px(px)
            .center()
            .radius(r)
            .continuous_corners()
            .fill(bg)
            .child(text(self.label).font(ty::badge_label(k)).color(fg));

        if let Some(bc) = border_col {
            base = base.border(border::HAIRLINE, bc);
        }
        if theme.cfg.card_surface != CardSurface::Outline {
            base = StudioTheme::apply_shadows(base, theme.active_pill_shadows());
        }

        base.mark(MARK_PILL)
    }
}
