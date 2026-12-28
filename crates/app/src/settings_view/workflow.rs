//! Settings Section 2 (`Workflow & Capture`).

use darkrune_core::auto_adjust::AutoTool;
use rune::{Color, El, Haptic, col, el, row, text};
use rune_theme_opencode::icons;

use crate::menu::trigger_watch_hot_folder;
use crate::state::{AppState, InfoTip, ProofMargin};
use crate::tokens::{border, radius, space, srgb, ty};
use crate::ui::lighting::{MARK_CONTROL, MARK_FLAT, MARK_PILL};
use crate::ui::{
    CardSurface, StudioBadge, StudioBadgeTone, StudioButton, StudioButtonVariant, StudioKeycap,
    StudioSegment, StudioSegmented, StudioTheme, studio_hairline,
};
use crate::widgets::info_badge;

use super::{active_option_border, section_header, settings_card};

#[inline]
fn srgb_u8(r: u8, g: u8, b: u8) -> Color {
    srgb(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0)
}

pub(super) fn workflow_section(s: &AppState, theme: &StudioTheme) -> El {
    let k = &theme.kit;

    let header = section_header(
        theme,
        "Workflow & Capture",
        "Gallery proof margins, tethered hot-folder ingest, and Auto Adjust behavior.",
        None,
    );

    // ── Card 1: Visual Viewport Proof Margin ────────────────────────────────
    let margin_tip = InfoTip {
        title: "Viewport Proof Margin",
        shortcut: Some("⌘⇧M"),
        description: "Surrounds the photograph with a color-neutral Studio (48 pt) or Exhibition (84 pt) gallery mat to evaluate framing and tonal balance objectively.",
        cli_key: "settings.json → proof_margin (compact | studio | exhibition)",
        tier: "Settings · Proofing",
    };

    let mut margin_cards = row()
        .key("settings-proof-margin-group")
        .role("radiogroup")
        .label("Viewport proof margin")
        .w_full()
        .gap(space::CARD_GAP);
    for margin in ProofMargin::ALL {
        margin_cards = margin_cards.child(proof_margin_card(s, theme, margin));
    }

    let proof_margin_card = settings_card(theme, "settings-proof-margin-card")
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
                        .child(
                            text("Viewport Proof Margin")
                                .font(ty::section_header(k))
                                .color(theme.ink),
                        )
                        .child(info_badge(
                            k,
                            margin_tip,
                            s.hovered_info.is_some_and(|h| h.title == margin_tip.title),
                        )),
                )
                .child(
                    row()
                        .items_center()
                        .gap(space::SM)
                        .child(
                            text(s.proof_margin.label())
                                .font(ty::mono_compact(k))
                                .color(theme.ink_muted),
                        )
                        .child(StudioKeycap::new("⌘⇧M").compact(true).build(theme)),
                ),
        )
        .child(margin_cards);

    // ── Card 2: Hot Folder Auto-Ingest ──────────────────────────────────────
    let watching = s.hot_folder_watcher.is_some();
    let watch_label = s
        .hot_folder_dir
        .as_ref()
        .map(|d| d.display().to_string())
        .unwrap_or_else(|| {
            "Watch a tethered folder to auto-import new RAW/JPEG arrivals".to_owned()
        });

    let hot_tip = InfoTip {
        title: "Hot Folder Auto-Ingest",
        shortcut: None,
        description: "Watches a tethered capture folder for newly arriving RAW/JPEG frames, automatically ingesting them into the active session with an optional style.",
        cli_key: "settings.json → hot_folder_style  ·  File → Session → Watch Hot Folder",
        tier: "Settings · Studio",
    };

    let hot_status_badge = if watching {
        StudioBadge::new("Watching")
            .tone(StudioBadgeTone::Success)
            .dot(true)
            .build(theme)
    } else {
        StudioBadge::new("Idle")
            .tone(StudioBadgeTone::Neutral)
            .build(theme)
    };

    let hot_actions = if watching {
        row()
            .items_center()
            .gap(space::SM)
            .child(
                StudioButton::new("Poll Now")
                    .key("settings-hot-poll")
                    .variant(StudioButtonVariant::Secondary)
                    .compact(true)
                    .on_press_tx(|s: &mut AppState, tx| s.poll_hot_folder_tx(tx))
                    .build(theme),
            )
            .child(
                StudioButton::new("Stop")
                    .key("settings-hot-stop")
                    .variant(StudioButtonVariant::Ghost)
                    .compact(true)
                    .on_press_tx(|s: &mut AppState, tx| s.stop_hot_folder_watch_tx(tx))
                    .build(theme),
            )
    } else {
        row().child(
            StudioButton::new("Watch Folder…")
                .key("settings-hot-watch")
                .variant(StudioButtonVariant::PrimaryCta)
                .compact(true)
                .icon(&icons::FOLDER)
                .on_press_tx(|_: &mut AppState, tx| trigger_watch_hot_folder(tx))
                .build(theme),
        )
    };

    // Build sliding segmented control for Auto-Apply Style (0 = None, 1..=4 = top 4 presets)
    let mut style_segments: Vec<StudioSegment<usize>> = vec![StudioSegment::new(0, "None")];
    let mut active_style_idx: usize = 0;
    for (idx, preset) in s.presets.iter().take(4).enumerate() {
        let seg_idx = idx + 1;
        if s.hot_folder_style.as_deref() == Some(preset.id) {
            active_style_idx = seg_idx;
        }
        style_segments.push(StudioSegment::new(seg_idx, preset.name));
    }

    let style_seg =
        StudioSegmented::new("settings-hot-style-seg", active_style_idx, style_segments)
            .compact(true)
            .full_width(true)
            .aria_label("Auto-apply style on arrival")
            .on_select(|s, idx, tx| {
                let pid = if idx == 0 {
                    None
                } else {
                    s.presets.get(idx - 1).map(|p| p.id.to_owned())
                };
                s.set_hot_folder_style_tx(pid, tx);
            })
            .build(theme);

    let hot_folder_card = settings_card(theme, "settings-hot-folder-card")
        .child(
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
                            row()
                                .items_center()
                                .gap(space::SM)
                                .child(
                                    text("Hot Folder Auto-Ingest")
                                        .font(ty::section_header(k))
                                        .color(theme.ink),
                                )
                                .child(info_badge(
                                    k,
                                    hot_tip,
                                    s.hovered_info.is_some_and(|h| h.title == hot_tip.title),
                                ))
                                .child(hot_status_badge),
                        )
                        .child(
                            text(watch_label)
                                .font(if s.hot_folder_dir.is_some() {
                                    ty::code_inline(k)
                                } else {
                                    ty::caption(k)
                                })
                                .color(theme.ink_muted)
                                .truncate_fade(),
                        ),
                )
                .child(hot_actions),
        )
        .child(studio_hairline(theme))
        .child(
            col()
                .w_full()
                .gap(space::ROW_GAP)
                .child(
                    text("Auto-Apply Style on Arrival")
                        .font(ty::control_label_medium(k))
                        .color(theme.ink),
                )
                .child(style_seg),
        );

    // ── Card 3: Auto Adjust Scope Checklist ─────────────────────────────────
    let auto_tip = InfoTip {
        title: "Auto Adjust Scope",
        shortcut: Some("⌘L"),
        description: "Controls which tone, color, and geometry tools execute when running Auto Adjust (⌘L), `dr edit --auto`, or MCP auto-tone. Persisted atomically to settings.json.",
        cli_key: "settings.json → auto_adjust.tools",
        tier: "Settings · Auto",
    };

    let enabled_count = AutoTool::ALL
        .into_iter()
        .filter(|&t| s.smart.auto_settings.contains(t))
        .count();

    let chip_for = |tool: AutoTool| {
        let on = s.smart.auto_settings.contains(tool);
        let short_name = match tool {
            AutoTool::Wb => "White Balance",
            AutoTool::Exposure => "Exposure",
            AutoTool::Hdr => "HDR Recovery",
            AutoTool::Contrast => "Contrast",
            AutoTool::Levels => "Levels",
            AutoTool::Rotate => "Straighten",
            AutoTool::Keystone => "Keystone",
            AutoTool::Dehaze => "Dehaze",
            AutoTool::Ca => "Chromatic Aberration",
        };
        let mut chip = row()
            .key(format!("settings-auto-chip-{}", tool.slug()))
            .role("checkbox")
            .label(format!("Auto Adjust {}", tool.label()))
            .checked(on)
            .focusable(true)
            .press_scale(0.97)
            .h(28.0)
            .px(10.0)
            .gap(space::SM)
            .items_center()
            .radius(theme.pill_radius)
            .continuous_corners()
            .fill(if on {
                theme.accent_soft
            } else {
                theme.recessed_bg
            })
            .hover(if on {
                theme.accent_soft
            } else {
                theme.recessed_hover
            })
            .mark(if on { MARK_PILL } else { MARK_CONTROL })
            .child(
                el().size(6.0, 6.0)
                    .radius(radius::circle(6.0))
                    .continuous_corners()
                    .fill(if on { theme.accent } else { theme.ink_faint })
                    .mark(MARK_FLAT)
                    .a11y_hidden(),
            )
            .child(
                text(short_name)
                    .font(if on {
                        ty::control_label_medium(k)
                    } else {
                        ty::control_label(k)
                    })
                    .color(if on { theme.ink } else { theme.ink_muted }),
            )
            .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                if s.appearance.haptics {
                    tx.haptic(Haptic::Selection);
                }
                s.toggle_auto_tool_tx(tool, tx);
            });
        if on {
            chip = StudioTheme::apply_shadows(
                chip.border(border::HAIRLINE, theme.accent.alpha(0.32)),
                &theme.pill_shadows,
            );
        } else if theme.cfg.card_surface != CardSurface::Shadow {
            chip = chip.border(border::HAIRLINE, theme.border);
        }
        chip
    };

    // Two clean rows so chips never clip or wrap awkwardly on any viewport width
    let tone_chips = row()
        .w_full()
        .gap(space::SM)
        .child(chip_for(AutoTool::Wb))
        .child(chip_for(AutoTool::Exposure))
        .child(chip_for(AutoTool::Hdr))
        .child(chip_for(AutoTool::Contrast))
        .child(chip_for(AutoTool::Levels));

    let geom_chips = row()
        .w_full()
        .gap(space::SM)
        .child(chip_for(AutoTool::Dehaze))
        .child(chip_for(AutoTool::Rotate))
        .child(chip_for(AutoTool::Keystone))
        .child(chip_for(AutoTool::Ca));

    let auto_adjust_card = settings_card(theme, "settings-auto-adjust-card")
        .child(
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
                            row()
                                .items_center()
                                .gap(space::SM)
                                .child(
                                    text("Auto Adjust Scope")
                                        .font(ty::section_header(k))
                                        .color(theme.ink),
                                )
                                .child(info_badge(
                                    k,
                                    auto_tip,
                                    s.hovered_info.is_some_and(|h| h.title == auto_tip.title),
                                )),
                        )
                        .child(
                            text(
                                "Tools included when pressing Auto (⌘L) or invoking MCP auto-tone.",
                            )
                            .font(ty::caption(k))
                            .color(theme.ink_muted),
                        ),
                )
                .child(
                    StudioBadge::new(format!("{enabled_count}/{} active", AutoTool::ALL.len()))
                        .tone(if enabled_count > 0 {
                            StudioBadgeTone::Accent
                        } else {
                            StudioBadgeTone::Neutral
                        })
                        .mono(true)
                        .build(theme),
                ),
        )
        .child(
            col()
                .w_full()
                .gap(space::SM)
                .child(tone_chips)
                .child(geom_chips),
        );

    col()
        .w_full()
        .gap(space::SETTINGS_CARD_GAP)
        .child(header)
        .child(proof_margin_card)
        .child(hot_folder_card)
        .child(auto_adjust_card)
}

/// Miniature framed-photo card for `Compact | Studio | Exhibition` proof margins.
fn proof_margin_card(s: &AppState, theme: &StudioTheme, margin: ProofMargin) -> El {
    let k = &theme.kit;
    let active = s.proof_margin == margin;
    let (mat_pad, mat_bg) = match margin {
        ProofMargin::Compact => (4.0, srgb_u8(0x16, 0x18, 0x1C)),
        ProofMargin::Studio => (10.0, srgb_u8(0x16, 0x18, 0x1C)),
        ProofMargin::Exhibition => (16.0, srgb_u8(0x1E, 0x20, 0x25)),
    };

    let photo_mini = el()
        .w_full()
        .h_full()
        .radius((theme.thumb_radius * 0.45).max(2.0))
        .continuous_corners()
        .linear_gradient(
            135.0,
            vec![
                (0.0, srgb_u8(0x47, 0x6C, 0x9B)),
                (0.55, srgb_u8(0x9E, 0xB5, 0xCB)),
                (1.0, srgb_u8(0xDF, 0xB3, 0x8D)),
            ],
        )
        .mark(MARK_FLAT);

    let frame_preview = el()
        .w_full()
        .h(58.0)
        .padding(mat_pad)
        .radius(theme.pill_radius)
        .continuous_corners()
        .fill(mat_bg)
        .border(border::HAIRLINE, Color::WHITE.alpha(0.08))
        .mark(MARK_FLAT)
        .child(photo_mini);

    let (stroke_w, stroke_col) = if active {
        active_option_border(theme)
    } else if theme.cfg.card_surface == CardSurface::Outline {
        (border::HAIRLINE, theme.border_strong)
    } else {
        (border::HAIRLINE, theme.divider)
    };

    let mut card = col()
        .key(format!("settings-margin-{}", margin.slug()))
        .role("radio")
        .label(format!(
            "{} proof margin ({})",
            margin.label(),
            margin.effective_pt_label()
        ))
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
        .child(frame_preview)
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(
                    text(margin.label())
                        .font(if active {
                            ty::control_label_medium(k)
                        } else {
                            ty::control_label(k)
                        })
                        .color(if active { theme.ink } else { theme.ink_muted }),
                )
                .child(
                    text(margin.effective_pt_label())
                        .font(ty::mono_micro(k))
                        .color(if active {
                            theme.accent
                        } else {
                            theme.ink_muted
                        }),
                ),
        )
        .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
            if s.appearance.haptics {
                tx.haptic(Haptic::Selection);
            }
            s.set_proof_margin_tx(margin, tx);
        });

    if active {
        card = StudioTheme::apply_shadows(card, &theme.pill_shadows);
    }
    card
}
