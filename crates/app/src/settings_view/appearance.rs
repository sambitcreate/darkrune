//! Settings Section 1 — `Appearance & UI` (`SettingsSection::Appearance`).
//!
//! Includes:
//! 1. Visual Theme Mode picker (3 miniature studio-window cards: System / Light / Dark)
//! 2. Style Lab (Accent swatches + Corners, Cards, Sliders sliding segmented controls)
//! 3. Live Control Preview (mini photo on live Canvas Mat + interactive scrubbable
//!    Exposure `StudioSlider` + `StudioSwitch` + Secondary/Export buttons)
//! 4. Workspace & Ergonomics (Photo Canvas Mat, Inspector Navigation, Trackpad Haptics)

use rune::{Color, El, Haptic, col, el, icon, row, text};
use rune_theme_opencode::icons;

use crate::state::{AppState, InfoTip};
use crate::tokens::{border, space, srgb, ty};
use crate::ui::{
    AccentSwatchPicker, AmbientLightingMode, CanvasMat, CardSurface, CornerRoundness,
    InspectorNavStyle, SliderStyle, StudioBadge, StudioBadgeTone, StudioButton,
    StudioButtonVariant, StudioSegment, StudioSegmented, StudioSlider, StudioSwitch, StudioTheme,
    ThemeMode, studio_card, studio_card_padded, studio_hairline,
};
use crate::widgets::info_badge;

use super::section_header;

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

    let theme_card = studio_card(theme, "settings-appearance-theme")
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
                            text("THEME MODE")
                                .font(ty::section_header(k))
                                .color(theme.ink_muted),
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
            .child(
                text(label)
                    .font(ty::control_label_medium(k))
                    .color(theme.ink_muted),
            )
            .child(el().w(284.0).child(control))
    };

    let style_lab_card = studio_card_padded(theme, "settings-appearance-style-lab", 18.0)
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
                            text("STYLE LAB")
                                .font(ty::section_header(k))
                                .color(theme.ink_muted),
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

    // ── Card 3: Live Interactive Control Preview ────────────────────────────
    let preview_card = live_control_preview_card(s, theme);

    // ── Card 4: Workspace & Tactile Ergonomics ──────────────────────────────
    let mat_seg = StudioSegmented::new(
        "settings-seg-canvas-mat",
        s.appearance.canvas_mat,
        vec![
            StudioSegment::new(CanvasMat::Dark, CanvasMat::Dark.short_label()),
            StudioSegment::new(CanvasMat::Neutral18, CanvasMat::Neutral18.short_label()),
            StudioSegment::new(CanvasMat::MatchUi, CanvasMat::MatchUi.short_label()),
        ],
    )
    .compact(true)
    .aria_label("Photo canvas mat")
    .full_width(true)
    .on_select(|s, v, tx| s.set_canvas_mat_tx(v, tx))
    .build(theme);

    let ambient_seg = StudioSegmented::new(
        "settings-seg-ambient-lighting",
        s.appearance.ambient_lighting,
        vec![
            StudioSegment::new(AmbientLightingMode::Off, AmbientLightingMode::Off.label()),
            StudioSegment::new(
                AmbientLightingMode::Subtle,
                AmbientLightingMode::Subtle.label(),
            ),
            StudioSegment::new(
                AmbientLightingMode::Balanced,
                AmbientLightingMode::Balanced.label(),
            ),
            StudioSegment::new(
                AmbientLightingMode::Studio,
                AmbientLightingMode::Studio.label(),
            ),
        ],
    )
    .compact(true)
    .aria_label("Ambient image lighting")
    .full_width(true)
    .on_select(|s, v, tx| s.set_ambient_lighting_tx(v, tx))
    .build(theme);

    let nav_seg = StudioSegmented::new(
        "settings-seg-inspector-nav",
        s.appearance.inspector_nav,
        vec![
            StudioSegment::new(InspectorNavStyle::Rail, InspectorNavStyle::Rail.label()),
            StudioSegment::new(InspectorNavStyle::Tabs, InspectorNavStyle::Tabs.label()),
        ],
    )
    .compact(true)
    .aria_label("Inspector navigation style")
    .full_width(true)
    .on_select(|s, v, tx| s.set_inspector_nav_tx(v, tx))
    .build(theme);

    let haptics_sw = StudioSwitch::new(
        "settings-switch-haptics",
        "Trackpad haptic detents",
        s.appearance.haptics,
    )
    .help("Subtle Force Touch click when scrubbing past 0 or snapping tabs")
    .on_toggle(|s, tx| s.toggle_haptics_tx(tx))
    .build(theme);

    let ergonomics_row = |title: &'static str, subtitle: &'static str, control: El| {
        row()
            .w_full()
            .items_center()
            .justify_between()
            .gap(space::CARD_GAP)
            .child(
                col()
                    .gap(space::XXS)
                    .min_w(0.0)
                    .shrink()
                    .child(
                        text(title)
                            .font(ty::control_label_medium(k))
                            .color(theme.ink),
                    )
                    .child(
                        text(subtitle)
                            .font(ty::caption(k))
                            .color(theme.ink_muted)
                            .wrap(),
                    ),
            )
            .child(control)
    };

    let ergonomics_card = studio_card(theme, "settings-appearance-ergonomics")
        .child(ergonomics_row(
            "Photo Canvas Mat",
            "Keep the photo surround color-neutral even while browsing in Light Mode.",
            el().w(248.0).child(mat_seg),
        ))
        .child(studio_hairline(theme))
        .child(ergonomics_row(
            "Ambient Image Lighting",
            "Let the live graded photo emit real-time 2D GI bounce, bevel rims, and soft shadows onto UI cards as you flip or edit.",
            el().w(284.0).child(ambient_seg),
        ))
        .child(studio_hairline(theme))
        .child(ergonomics_row(
            "Inspector Navigation",
            "Choose between a compact vertical icon rail or top sliding tabs.",
            el().w(198.0).child(nav_seg),
        ))
        .child(studio_hairline(theme))
        .child(ergonomics_row(
            "Trackpad Haptic Detents",
            "Subtle Force Touch click when scrubbing past 0 or snapping tabs.",
            haptics_sw,
        ));

    col()
        .w_full()
        .gap(space::CARD_GAP)
        .child(header)
        .child(theme_card)
        .child(style_lab_card)
        .child(preview_card)
        .child(ergonomics_card)
}

/// Miniature visual macOS studio-window card for `System | Light | Dark`.
fn theme_mode_card(s: &AppState, theme: &StudioTheme, mode: ThemeMode) -> El {
    let k = &theme.kit;
    let active = s.appearance.theme_mode == mode;

    let dot = |c: Color| el().size(5.0, 5.0).radius(2.5).fill(c).a11y_hidden();
    let traffic_dots = row()
        .gap(2.5)
        .child(dot(srgb_u8(0xFF, 0x5F, 0x57)))
        .child(dot(srgb_u8(0xFE, 0xBC, 0x2E)))
        .child(dot(srgb_u8(0x28, 0xC8, 0x40)));

    let preview_window = match mode {
        ThemeMode::System => row()
            .w_full()
            .h(62.0)
            .radius(7.0)
            .continuous_corners()
            .border(border::HAIRLINE, Color::BLACK.alpha(0.14))
            .clip_rounded(7.0)
            .child(
                col()
                    .grow(1.0)
                    .h_full()
                    .padding(6.0)
                    .gap(5.0)
                    .fill(srgb_u8(0xEC, 0xEF, 0xF4))
                    .child(
                        row()
                            .gap(2.5)
                            .child(dot(srgb_u8(0xFF, 0x5F, 0x57)))
                            .child(dot(srgb_u8(0xFE, 0xBC, 0x2E))),
                    )
                    .child(
                        el().w_full()
                            .grow(1.0)
                            .radius(4.0)
                            .fill(Color::WHITE)
                            .border(0.5, Color::BLACK.alpha(0.08)),
                    ),
            )
            .child(
                col()
                    .grow(1.0)
                    .h_full()
                    .padding(6.0)
                    .gap(5.0)
                    .fill(srgb_u8(0x12, 0x14, 0x18))
                    .child(
                        el().w(28.0)
                            .h(5.0)
                            .radius(2.5)
                            .fill(Color::WHITE.alpha(0.16)),
                    )
                    .child(
                        el().w_full()
                            .grow(1.0)
                            .radius(4.0)
                            .fill(srgb_u8(0x1E, 0x22, 0x29))
                            .border(0.5, Color::WHITE.alpha(0.10)),
                    ),
            ),
        ThemeMode::Light => row()
            .w_full()
            .h(62.0)
            .padding(6.0)
            .gap(5.0)
            .radius(7.0)
            .continuous_corners()
            .fill(srgb_u8(0xEC, 0xEF, 0xF4))
            .border(border::HAIRLINE, Color::BLACK.alpha(0.12))
            .clip_rounded(7.0)
            .child(
                col()
                    .w(44.0)
                    .h_full()
                    .padding(4.0)
                    .gap(4.0)
                    .radius(4.0)
                    .fill(srgb_u8(0xF6, 0xF7, 0xFA))
                    .child(traffic_dots)
                    .child(el().w_full().h(7.0).radius(2.5).fill(Color::WHITE))
                    .child(
                        el().w(26.0)
                            .h(5.0)
                            .radius(2.0)
                            .fill(Color::BLACK.alpha(0.12)),
                    ),
            )
            .child(
                col()
                    .grow(1.0)
                    .h_full()
                    .padding(6.0)
                    .gap(5.0)
                    .radius(4.0)
                    .fill(Color::WHITE)
                    .border(0.5, Color::BLACK.alpha(0.06))
                    .child(
                        el().w(44.0)
                            .h(6.0)
                            .radius(2.5)
                            .fill(Color::BLACK.alpha(0.16)),
                    )
                    .child(
                        el().w_full()
                            .h(10.0)
                            .radius(3.0)
                            .fill(srgb_u8(0xEF, 0xF1, 0xF5)),
                    ),
            ),
        ThemeMode::Dark => row()
            .w_full()
            .h(62.0)
            .padding(6.0)
            .gap(5.0)
            .radius(7.0)
            .continuous_corners()
            .fill(srgb_u8(0x0E, 0x10, 0x13))
            .border(border::HAIRLINE, Color::WHITE.alpha(0.12))
            .clip_rounded(7.0)
            .child(
                col()
                    .w(44.0)
                    .h_full()
                    .padding(4.0)
                    .gap(4.0)
                    .radius(4.0)
                    .fill(srgb_u8(0x15, 0x18, 0x1E))
                    .child(traffic_dots)
                    .child(
                        el().w_full()
                            .h(7.0)
                            .radius(2.5)
                            .fill(srgb_u8(0x27, 0x2B, 0x34)),
                    )
                    .child(
                        el().w(26.0)
                            .h(5.0)
                            .radius(2.0)
                            .fill(Color::WHITE.alpha(0.16)),
                    ),
            )
            .child(
                col()
                    .grow(1.0)
                    .h_full()
                    .padding(6.0)
                    .gap(5.0)
                    .radius(4.0)
                    .fill(srgb_u8(0x1B, 0x1F, 0x26))
                    .border(0.5, Color::WHITE.alpha(0.10))
                    .child(
                        el().w(44.0)
                            .h(6.0)
                            .radius(2.5)
                            .fill(Color::WHITE.alpha(0.24)),
                    )
                    .child(
                        el().w_full()
                            .h(10.0)
                            .radius(3.0)
                            .fill(srgb_u8(0x12, 0x14, 0x18)),
                    ),
            ),
    };

    let check_badge = el()
        .size(16.0, 16.0)
        .center()
        .radius(8.0)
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
        .child(
            icon(&icons::CHECK, 10.0)
                .color(if active {
                    theme.accent_fg
                } else {
                    Color::TRANSPARENT
                })
                .a11y_hidden(),
        );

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
        .fill(theme.recessed_bg)
        .hover(theme.recessed_hover)
        .border(
            if active { 1.5 } else { border::HAIRLINE },
            if active { theme.accent } else { theme.border },
        )
        .child(preview_window)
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
        .on_press_tx(move |s: &mut AppState, tx| s.set_theme_mode_tx(mode, tx));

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
        CanvasMat::MatchUi => ("Matches UI Chrome", theme.ink_muted),
    };

    let ev_scale = (1.0 + s.preview_exposure * 0.24).clamp(0.45, 1.55);
    let adj = |r: u8, g: u8, b: u8| {
        srgb(
            ((r as f32 / 255.0) * ev_scale).clamp(0.0, 1.0),
            ((g as f32 / 255.0) * ev_scale).clamp(0.0, 1.0),
            ((b as f32 / 255.0) * ev_scale).clamp(0.0, 1.0),
        )
    };
    let top_col = adj(0x35, 0x5C, 0x8C);
    let mid_col = adj(0x9E, 0xB5, 0xCB);
    let warm_col = adj(0xE2, 0xB8, 0x92);
    let dark_col = adj(0x2C, 0x27, 0x29);

    let mini_photo = el()
        .w_full()
        .h(78.0)
        .radius(4.0)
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
        .border(0.5, Color::BLACK.alpha(0.22));

    let mini_mat_box = col()
        .w(170.0)
        .padding(10.0)
        .gap(6.0)
        .items_center()
        .justify_center()
        .radius(theme.control_radius)
        .continuous_corners()
        .fill(mat_bg)
        .border(border::HAIRLINE, theme.border)
        .child(mini_photo)
        .child(text(mat_label).font(ty::mono_micro(k)).color(mat_label_col));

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
    .capsule_height(30.0)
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

    let secondary_btn = StudioButton::new("Secondary")
        .key("settings-preview-secondary")
        .variant(StudioButtonVariant::Secondary)
        .compact(true)
        .on_press_tx(|s: &mut AppState, tx| {
            s.preview_exposure = 0.0;
            if s.appearance.haptics {
                tx.haptic(Haptic::Selection);
            }
        })
        .build(theme);

    let export_btn = StudioButton::new("Export")
        .key("settings-preview-export")
        .variant(StudioButtonVariant::PrimaryCta)
        .compact(true)
        .on_press_tx(|s: &mut AppState, tx| {
            s.status_message = Some(format!(
                "Active Style Lab preset: {}",
                s.appearance.preset_summary()
            ));
            if s.appearance.haptics {
                tx.haptic(Haptic::Selection);
            }
        })
        .build(theme);

    let controls_sandbox = col()
        .grow(1.0)
        .min_w(0.0)
        .padding(12.0)
        .gap(12.0)
        .justify_between()
        .radius(theme.control_radius)
        .continuous_corners()
        .fill(theme.chrome_bg)
        .border(border::HAIRLINE, theme.divider)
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
                        .child(secondary_btn)
                        .child(export_btn),
                ),
        );

    studio_card(theme, "settings-appearance-preview")
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(space::ROW_GAP)
                .child(
                    text("LIVE CONTROL PREVIEW")
                        .font(ty::section_header(k))
                        .color(theme.ink_muted),
                )
                .child(
                    text(s.appearance.preset_summary())
                        .font(ty::mono_micro(k))
                        .color(theme.ink_muted),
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
