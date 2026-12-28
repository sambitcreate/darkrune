//! Settings Section 1 — `Appearance & UI` (`SettingsSection::Appearance`).
//!
//! Includes:
//! 1. Visual Theme Mode picker (3 miniature studio-window cards: System / Light / Dark)
//! 2. Style Lab (Accent swatches + Corners, Cards, Sliders sliding segmented controls)
//! 3. Live Control Preview (mini photo on live Canvas Mat + interactive scrubbable
//!    Exposure `StudioSlider` + `StudioSwitch` + Secondary/Export buttons)
//! 4. Workspace & Ergonomics (Photo Canvas Mat, Inspector Navigation, Trackpad Haptics)

use rune::{Color, El, col, el, icon, row, text};
use rune_theme_opencode::icons;

use crate::state::{AppState, InfoTip};
use crate::tokens::{border, radius, space, srgb, ty};
use crate::ui::lighting::{MARK_CONTROL, MARK_FLAT, MARK_PILL};
use crate::ui::{
    AccentSwatchPicker, CanvasMat, CardSurface, CornerRoundness, SliderStyle, StudioBadge,
    StudioBadgeTone, StudioButton, StudioButtonVariant, StudioSegment, StudioSegmented,
    StudioSlider, StudioSwitch, StudioTheme, ThemeMode,
};
use crate::widgets::info_badge;

use super::{
    active_option_border, section_header, settings_card, soft_recessed_surface,
    workspace_ergonomics,
};

#[inline]
fn srgb_u8(r: u8, g: u8, b: u8) -> Color {
    srgb(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0)
}

pub(super) fn appearance_section(s: &AppState, theme: &StudioTheme) -> El {
    let k = &theme.kit;
    let is_default = s.appearance == crate::ui::UiAppearanceConfig::default();

    let reset_btn = StudioButton::new("Reset Defaults")
        .key("settings-appearance-reset")
        .variant(StudioButtonVariant::Secondary)
        .compact(true)
        .disabled(is_default)
        .help("Restore Graphite · Round · Shadow · Capsule defaults")
        .on_press_tx(|s: &mut AppState, tx| s.reset_appearance_tx(tx))
        .build(theme);

    let header = section_header(
        theme,
        "Appearance & UI",
        "Customize theme, surfaces, slider ergonomics, and neutral photo proofing mat.",
        Some(reset_btn),
    );

    // ── Card 1: Visual Theme Mode Picker ────────────────────────────────────
    let theme_tip = InfoTip {
        title: "Theme Mode",
        shortcut: Some("⌘⇧L"),
        description: "Switch between macOS System appearance, Studio Light, or Studio Dark. Updates the native window chrome and all surfaces immediately.",
        cli_key: "settings.json → appearance.theme_mode (system | light | dark)",
        tier: "Settings · Appearance",
    };

    let theme_cards = row()
        .key("settings-theme-mode-group")
        .role("radiogroup")
        .label("Theme mode")
        .w_full()
        .gap(space::CARD_GAP)
        .child(theme_mode_card(s, theme, ThemeMode::System))
        .child(theme_mode_card(s, theme, ThemeMode::Light))
        .child(theme_mode_card(s, theme, ThemeMode::Dark));

    let theme_card = settings_card(theme, "settings-appearance-theme")
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(
                    row()
                        .items_center()
                        .gap(space::SM)
                        .child(
                            text("Theme Mode")
                                .font(ty::section_header(k))
                                .color(theme.ink),
                        )
                        .child(info_badge(
                            k,
                            theme_tip,
                            s.hovered_info.is_some_and(|h| h.title == theme_tip.title),
                        )),
                )
                .child(
                    StudioBadge::new(if theme.dark {
                        "Active: Dark"
                    } else {
                        "Active: Light"
                    })
                    .tone(StudioBadgeTone::Neutral)
                    .mono(true)
                    .build(theme),
                ),
        )
        .child(theme_cards);

    // ── Card 2: Style Lab ───────────────────────────────────────────────────
    let style_lab_tip = InfoTip {
        title: "Style Lab",
        shortcut: None,
        description: "Tune interactive accent color, continuous corner radius, card elevation treatment, and photographic slider archetype across the entire app.",
        cli_key: "settings.json → appearance.{accent, roundness, card_surface, slider_style}",
        tier: "Settings · Style Lab",
    };

    let accent_picker = AccentSwatchPicker::new("settings-accent-picker", s.appearance.accent)
        .dot_size(20.0)
        .on_select(|s, preset, tx| s.set_accent_tx(preset, tx))
        .build(theme);

    let corners_seg = StudioSegmented::new(
        "settings-seg-roundness",
        s.appearance.roundness,
        vec![
            StudioSegment::new(CornerRoundness::Sharp, "Sharp"),
            StudioSegment::new(CornerRoundness::Slight, "Slight"),
            StudioSegment::new(CornerRoundness::Round, "Round"),
        ],
    )
    .aria_label("Corner roundness")
    .full_width(true)
    .on_select(|s, v, tx| s.set_roundness_tx(v, tx))
    .build(theme);

    let cards_seg = StudioSegmented::new(
        "settings-seg-card-surface",
        s.appearance.card_surface,
        vec![
            StudioSegment::new(CardSurface::Filled, "Filled"),
            StudioSegment::new(CardSurface::Outline, "Outline"),
            StudioSegment::new(CardSurface::Shadow, "Shadow"),
        ],
    )
    .aria_label("Card surface")
    .full_width(true)
    .on_select(|s, v, tx| s.set_card_surface_tx(v, tx))
    .build(theme);

    let sliders_seg = StudioSegmented::new(
        "settings-seg-slider-style",
        s.appearance.slider_style,
        vec![
            StudioSegment::new(SliderStyle::Paddle, "Paddle"),
            StudioSegment::new(SliderStyle::ThinRing, "Thin Ring"),
            StudioSegment::new(SliderStyle::Capsule, "Capsule"),
        ],
    )
    .aria_label("Slider style")
    .full_width(true)
    .on_select(|s, v, tx| s.set_slider_style_tx(v, tx))
    .build(theme);

    let style_row = |label: &'static str, control: El| {
        row()
            .w_full()
            .items_center()
            .justify_between()
            .gap(space::CARD_GAP)
            .child(text(label).font(ty::control_label(k)).color(theme.ink))
            .child(el().w(284.0).child(control))
    };

    let style_lab_card = settings_card(theme, "settings-appearance-style-lab")
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(space::CARD_GAP)
                .child(
                    row()
                        .items_center()
                        .gap(space::SM)
                        .child(
                            text("Style Lab")
                                .font(ty::section_header(k))
                                .color(theme.ink),
                        )
                        .child(info_badge(
                            k,
                            style_lab_tip,
                            s.hovered_info
                                .is_some_and(|h| h.title == style_lab_tip.title),
                        )),
                )
                .child(
                    row()
                        .items_center()
                        .gap(space::MD)
                        .child(
                            text("Accent")
                                .font(ty::control_label(k))
                                .color(theme.ink_muted),
                        )
                        .child(accent_picker),
                ),
        )
        .child(
            col()
                .w_full()
                .gap(space::LG)
                .child(style_row("Corners", corners_seg))
                .child(style_row("Cards", cards_seg))
                .child(style_row("Sliders", sliders_seg)),
        );

    // ── Card 1b: App Icon Picker (7 V11 Studio Palettes) ────────────────────
    let app_icon_card = crate::app_icon::app_icon_card(s, theme);

    // ── Card 3: Live Interactive Control Preview ────────────────────────────
    let preview_card = live_control_preview_card(s, theme);

    // ── Card 4: Workspace & Tactile Ergonomics ──────────────────────────────
    let ergonomics_card = workspace_ergonomics::ergonomics_card(s, theme);

    col()
        .w_full()
        .gap(space::SETTINGS_CARD_GAP)
        .child(header)
        .child(theme_card)
        .child(app_icon_card)
        .child(style_lab_card)
        .child(preview_card)
        .child(ergonomics_card)
}

/// Miniature visual macOS studio-window card for `System | Light | Dark`.
fn theme_mode_card(s: &AppState, theme: &StudioTheme, mode: ThemeMode) -> El {
    let k = &theme.kit;
    let active = s.appearance.theme_mode == mode;
    let preview_r = theme.pill_radius;
    let pane_r = theme.thumb_radius.min(5.0);
    let bar_r = (theme.thumb_radius * 0.45).max(2.0);
    const DOT_D: f32 = 5.0;
    const CHECK_D: f32 = 16.0;

    let dot = |c: Color| {
        el().size(DOT_D, DOT_D)
            .radius(radius::circle(DOT_D))
            .continuous_corners()
            .fill(c)
            .mark(MARK_FLAT)
            .a11y_hidden()
    };
    let traffic_dots = row()
        .gap(2.5)
        .child(dot(srgb_u8(0xFF, 0x5F, 0x57)))
        .child(dot(srgb_u8(0xFE, 0xBC, 0x2E)))
        .child(dot(srgb_u8(0x28, 0xC8, 0x40)));

    let preview_window = match mode {
        ThemeMode::System => row()
            .w_full()
            .h(62.0)
            .radius(preview_r)
            .continuous_corners()
            .border(border::HAIRLINE, Color::BLACK.alpha(0.10))
            .clip_rounded(preview_r)
            .child(
                col()
                    .grow(1.0)
                    .h_full()
                    .padding(6.0)
                    .gap(5.0)
                    .fill(srgb_u8(0xF0, 0xF1, 0xF3))
                    .child(
                        row()
                            .gap(2.5)
                            .child(dot(srgb_u8(0xFF, 0x5F, 0x57)))
                            .child(dot(srgb_u8(0xFE, 0xBC, 0x2E))),
                    )
                    .child(
                        el().w_full()
                            .grow(1.0)
                            .radius(pane_r)
                            .continuous_corners()
                            .fill(Color::WHITE)
                            .border(border::HAIRLINE, Color::BLACK.alpha(0.06)),
                    ),
            )
            .child(
                col()
                    .grow(1.0)
                    .h_full()
                    .padding(6.0)
                    .gap(5.0)
                    .fill(srgb_u8(0x0D, 0x0E, 0x10))
                    .child(
                        el().w(28.0)
                            .h(5.0)
                            .radius(radius::circle(5.0))
                            .continuous_corners()
                            .fill(Color::WHITE.alpha(0.16)),
                    )
                    .child(
                        el().w_full()
                            .grow(1.0)
                            .radius(pane_r)
                            .continuous_corners()
                            .fill(srgb_u8(0x19, 0x1B, 0x1F))
                            .border(border::HAIRLINE, Color::WHITE.alpha(0.08)),
                    ),
            ),
        ThemeMode::Light => row()
            .w_full()
            .h(62.0)
            .padding(6.0)
            .gap(5.0)
            .radius(preview_r)
            .continuous_corners()
            .fill(srgb_u8(0xF0, 0xF1, 0xF3))
            .border(border::HAIRLINE, Color::BLACK.alpha(0.09))
            .clip_rounded(preview_r)
            .child(
                col()
                    .w(44.0)
                    .h_full()
                    .padding(4.0)
                    .gap(4.0)
                    .radius(pane_r)
                    .continuous_corners()
                    .fill(srgb_u8(0xF7, 0xF7, 0xF8))
                    .child(traffic_dots)
                    .child(
                        el().w_full()
                            .h(7.0)
                            .radius(bar_r)
                            .continuous_corners()
                            .fill(Color::WHITE),
                    )
                    .child(
                        el().w(26.0)
                            .h(5.0)
                            .radius(radius::circle(5.0))
                            .continuous_corners()
                            .fill(Color::BLACK.alpha(0.11)),
                    ),
            )
            .child(
                col()
                    .grow(1.0)
                    .h_full()
                    .padding(6.0)
                    .gap(5.0)
                    .radius(pane_r)
                    .continuous_corners()
                    .fill(Color::WHITE)
                    .border(border::HAIRLINE, Color::BLACK.alpha(0.05))
                    .child(
                        el().w(44.0)
                            .h(6.0)
                            .radius(radius::circle(6.0))
                            .continuous_corners()
                            .fill(Color::BLACK.alpha(0.14)),
                    )
                    .child(
                        el().w_full()
                            .h(10.0)
                            .radius(bar_r)
                            .continuous_corners()
                            .fill(srgb_u8(0xF3, 0xF3, 0xF5)),
                    ),
            ),
        ThemeMode::Dark => row()
            .w_full()
            .h(62.0)
            .padding(6.0)
            .gap(5.0)
            .radius(preview_r)
            .continuous_corners()
            .fill(srgb_u8(0x0D, 0x0E, 0x10))
            .border(border::HAIRLINE, Color::WHITE.alpha(0.10))
            .clip_rounded(preview_r)
            .child(
                col()
                    .w(44.0)
                    .h_full()
                    .padding(4.0)
                    .gap(4.0)
                    .radius(pane_r)
                    .continuous_corners()
                    .fill(srgb_u8(0x13, 0x14, 0x17))
                    .child(traffic_dots)
                    .child(
                        el().w_full()
                            .h(7.0)
                            .radius(bar_r)
                            .continuous_corners()
                            .fill(srgb_u8(0x28, 0x2B, 0x32)),
                    )
                    .child(
                        el().w(26.0)
                            .h(5.0)
                            .radius(radius::circle(5.0))
                            .continuous_corners()
                            .fill(Color::WHITE.alpha(0.16)),
                    ),
            )
            .child(
                col()
                    .grow(1.0)
                    .h_full()
                    .padding(6.0)
                    .gap(5.0)
                    .radius(pane_r)
                    .continuous_corners()
                    .fill(srgb_u8(0x19, 0x1B, 0x1F))
                    .border(border::HAIRLINE, Color::WHITE.alpha(0.08))
                    .child(
                        el().w(44.0)
                            .h(6.0)
                            .radius(radius::circle(6.0))
                            .continuous_corners()
                            .fill(Color::WHITE.alpha(0.22)),
                    )
                    .child(
                        el().w_full()
                            .h(10.0)
                            .radius(bar_r)
                            .continuous_corners()
                            .fill(srgb_u8(0x12, 0x13, 0x16)),
                    ),
            ),
    };

    let check_badge = el()
        .size(CHECK_D, CHECK_D)
        .center()
        .radius(radius::circle(CHECK_D))
        .continuous_corners()
        .fill(if active {
            theme.accent
        } else {
            Color::TRANSPARENT
        })
        .border(
            border::HAIRLINE,
            if active {
                theme.accent
            } else {
                theme.border_strong
            },
        )
        .mark(MARK_FLAT)
        .child(
            icon(&icons::CHECK, 10.0)
                .color(if active {
                    theme.accent_fg
                } else {
                    Color::TRANSPARENT
                })
                .a11y_hidden(),
        );

    let (stroke_w, stroke_col) = if active {
        active_option_border(theme)
    } else if theme.cfg.card_surface == CardSurface::Outline {
        (border::HAIRLINE, theme.border_strong)
    } else {
        (border::HAIRLINE, theme.divider)
    };

    let mut card = col()
        .key(format!("settings-theme-card-{}", mode.slug()))
        .role("radio")
        .label(format!("{} theme", mode.label()))
        .checked(active)
        .focusable(true)
        .press_scale(0.98)
        .grow(1.0)
        .min_w(0.0)
        .padding(10.0)
        .gap(8.0)
        .radius(theme.control_radius)
        .continuous_corners()
        .fill(if active {
            theme.elevated_bg
        } else {
            theme.recessed_bg
        })
        .hover(if active {
            theme.elevated_bg
        } else {
            theme.recessed_hover
        })
        .border(stroke_w, stroke_col)
        .mark(if active { MARK_PILL } else { MARK_CONTROL })
        .child(preview_window.mark(MARK_FLAT))
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .px(2.0)
                .child(
                    text(mode.label())
                        .font(if active {
                            ty::control_label_medium(k)
                        } else {
                            ty::control_label(k)
                        })
                        .color(if active { theme.ink } else { theme.ink_muted }),
                )
                .child(check_badge),
        )
        .on_press(move |s: &mut AppState, tx: &mut rune::Tx| s.set_theme_mode_tx(mode, tx));

    if active {
        card = StudioTheme::apply_shadows(card, &theme.pill_shadows);
    }
    card
}

/// Interactive sandbox inside Settings so every Style Lab tweak is felt live.
fn live_control_preview_card(s: &AppState, theme: &StudioTheme) -> El {
    let k = &theme.kit;

    // Miniature framed photo with live Canvas Mat + brightness shift from `s.preview_exposure`
    let mat_bg = theme.viewport_mat_for(s.appearance.canvas_mat);
    let (mat_label, mat_label_col) = match s.appearance.canvas_mat {
        CanvasMat::Dark => ("Dark Mat #141619", Color::WHITE.alpha(0.70)),
        CanvasMat::Neutral18 => ("Neutral 18% Gray", Color::WHITE.alpha(0.92)),
        CanvasMat::MatchUi => ("Matches Theme", theme.ink_muted),
    };

    let ev_scale = (1.0 + s.preview_exposure * 0.24).clamp(0.45, 1.55);
    let hl_recovery = if s.preview_recovery { 0.84 } else { 1.0 };
    let adj = |r: u8, g: u8, b: u8, is_highlight: bool| {
        let scale = if is_highlight {
            (ev_scale * hl_recovery).min(1.0 + (ev_scale - 1.0).max(0.0) * 0.45)
        } else {
            ev_scale
        };
        srgb(
            ((r as f32 / 255.0) * scale).clamp(0.0, 1.0),
            ((g as f32 / 255.0) * scale).clamp(0.0, 1.0),
            ((b as f32 / 255.0) * scale).clamp(0.0, 1.0),
        )
    };
    let top_col = adj(0x35, 0x5C, 0x8C, false);
    let mid_col = adj(0x9E, 0xB5, 0xCB, true);
    let warm_col = adj(0xE2, 0xB8, 0x92, true);
    let dark_col = adj(0x2C, 0x27, 0x29, false);

    let mini_photo = el()
        .w_full()
        .h(78.0)
        .radius(theme.thumb_radius)
        .continuous_corners()
        .linear_gradient(
            145.0,
            vec![
                (0.0, top_col),
                (0.48, mid_col),
                (0.76, warm_col),
                (1.0, dark_col),
            ],
        )
        .border(border::HAIRLINE, Color::BLACK.alpha(0.18))
        .mark(MARK_FLAT);

    let mut mini_mat_box = col()
        .w(170.0)
        .padding(10.0)
        .gap(6.0)
        .items_center()
        .justify_center()
        .radius(theme.control_radius)
        .continuous_corners()
        .fill(mat_bg)
        .mark(MARK_FLAT)
        .child(mini_photo)
        .child(text(mat_label).font(ty::mono_micro(k)).color(mat_label_col));
    if s.appearance.canvas_mat == CanvasMat::MatchUi
        || theme.cfg.card_surface == CardSurface::Outline
    {
        mini_mat_box = mini_mat_box.border(border::HAIRLINE, theme.divider);
    }

    // Live interactive Exposure slider morphing across Capsule / Paddle / Thin Ring
    let exp_val = s.preview_exposure;
    let exp_slider = StudioSlider::new(
        "settings-preview-exposure",
        "Exposure",
        exp_val,
        -2.0..=2.0,
        format!("{exp_val:+.2} EV"),
    )
    .reset_val(0.0)
    .width(300.0)
    .capsule_height(32.0)
    .on_change(|s, v, _done, _tx| {
        s.preview_exposure = (v * 20.0).round() / 20.0;
    })
    .build(theme);

    let recovery_sw = StudioSwitch::new(
        "settings-preview-recovery",
        "Highlight Recovery preview",
        s.preview_recovery,
    )
    .on_toggle(|s, _tx| {
        s.preview_recovery = !s.preview_recovery;
    })
    .build(theme);

    let reset_preview_btn = StudioButton::new("Reset")
        .key("settings-preview-secondary")
        .variant(StudioButtonVariant::Secondary)
        .compact(true)
        .help("Reset live preview Exposure and Highlight Recovery")
        .on_press_tx(|s: &mut AppState, _tx| {
            s.preview_exposure = 0.0;
            s.preview_recovery = false;
        })
        .build(theme);

    let copy_preset_btn = StudioButton::new("Copy Preset")
        .key("settings-preview-export")
        .variant(StudioButtonVariant::PrimaryCta)
        .compact(true)
        .help("Copy current Style Lab JSON preset to clipboard")
        .on_press_tx(|s: &mut AppState, tx| {
            tx.copy(s.appearance.to_json_object());
            s.status_message = Some(format!(
                "Copied Style Lab preset: {}",
                s.appearance.preset_summary()
            ));
        })
        .build(theme);

    let controls_sandbox = soft_recessed_surface(
        theme,
        col()
            .grow(1.0)
            .min_w(0.0)
            .padding(14.0)
            .gap(12.0)
            .justify_between()
            .child(exp_slider)
            .child(
                row()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(space::ROW_GAP)
                    .child(
                        row()
                            .items_center()
                            .gap(space::SM)
                            .child(recovery_sw)
                            .child(text("Highlight Recovery").font(ty::control_label(k)).color(
                                if s.preview_recovery {
                                    theme.ink
                                } else {
                                    theme.ink_muted
                                },
                            )),
                    )
                    .child(
                        row()
                            .items_center()
                            .gap(space::SM)
                            .child(reset_preview_btn)
                            .child(copy_preset_btn),
                    ),
            ),
    );

    settings_card(theme, "settings-appearance-preview")
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(space::ROW_GAP)
                .child(
                    text("Live Control Preview")
                        .font(ty::section_header(k))
                        .color(theme.ink),
                )
                .child(
                    text(s.appearance.preset_summary())
                        .font(ty::mono_micro(k))
                        .color(theme.ink_faint),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(space::CARD_GAP)
                .items_stretch()
                .child(mini_mat_box)
                .child(controls_sandbox),
        )
}
