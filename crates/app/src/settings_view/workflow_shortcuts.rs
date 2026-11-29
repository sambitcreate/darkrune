//! Settings Section 2 (`Workflow & Capture`) & Section 3 (`Keyboard Shortcuts`).

use rune::{Color, El, Haptic, Shadow, TextEdit, col, el, icon, row, text, text_input};
use rune_editor_core::auto_adjust::AutoTool;
use rune_editor_mcp::McpSettings;
use rune_theme_opencode::icons;

use crate::menu::trigger_watch_hot_folder;
use crate::state::{AppState, InfoTip, ProofMargin, ShortcutAction, ShortcutCategory};
use crate::tokens::{border, radius, size, space, srgb, ty};
use crate::ui::{
    StudioBadge, StudioBadgeTone, StudioButton, StudioButtonVariant, StudioIconButton,
    StudioKeycap, StudioSegment, StudioSegmented, StudioTheme, studio_card, studio_hairline,
};
use crate::widgets::info_badge;

use super::{section_header, with_disabled_cursor};

#[inline]
fn srgb_u8(r: u8, g: u8, b: u8) -> Color {
    srgb(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0)
}

const WORKFLOW_FIXED_SHORTCUTS: [(&str, &str); 5] = [
    ("Cycle Proof Margin", "⌘⇧M"),
    ("Move Photo + Sidecar to Selects", "⌘J"),
    ("Compare Variant Reference", "⌘⏎"),
    ("Multi-Recipe Export", "⌘⇧E"),
    ("Edit With External Editor (16-bit TIFF)", "⌘⇧W"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum ShortcutCatFilter {
    All,
    Develop,
    View,
    Cull,
    Workflow,
}

impl ShortcutCatFilter {
    fn from_opt(opt: Option<ShortcutCategory>) -> Self {
        match opt {
            None => Self::All,
            Some(ShortcutCategory::ToolsAndMasks) => Self::Develop,
            Some(ShortcutCategory::ViewAndOverlays) => Self::View,
            Some(ShortcutCategory::CullingAndNav) => Self::Cull,
            Some(ShortcutCategory::Workflow) => Self::Workflow,
        }
    }

    fn to_opt(self) -> Option<ShortcutCategory> {
        match self {
            Self::All => None,
            Self::Develop => Some(ShortcutCategory::ToolsAndMasks),
            Self::View => Some(ShortcutCategory::ViewAndOverlays),
            Self::Cull => Some(ShortcutCategory::CullingAndNav),
            Self::Workflow => Some(ShortcutCategory::Workflow),
        }
    }
}

/// Section 2 — `Workflow & Capture` (`SettingsSection::Workflow`).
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

    let proof_margin_card = studio_card(theme, "settings-proof-margin-card")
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
                                .font(ty::control_label_medium(k))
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

    let hot_folder_card = studio_card(theme, "settings-hot-folder-card")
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
                                        .font(ty::control_label_medium(k))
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
                                .font(ty::mono_micro(k))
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
                        .font(ty::control_label(k))
                        .color(theme.ink_muted),
                )
                .child(style_seg),
        );

    // ── Card 3: Auto Adjust Scope Checklist ─────────────────────────────────
    let auto_tip = InfoTip {
        title: "Auto Adjust Scope",
        shortcut: Some("⌘L"),
        description: "Controls which tone, color, and geometry tools execute when running Auto Adjust (⌘L), `rd edit --auto`, or MCP auto-tone. Persisted atomically to settings.json.",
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
            .border(
                border::HAIRLINE,
                if on {
                    theme.accent.alpha(0.42)
                } else {
                    theme.border
                },
            )
            .child(
                el().size(6.0, 6.0)
                    .radius(3.0)
                    .fill(if on { theme.accent } else { theme.ink_faint })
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
            .on_press_tx(move |s: &mut AppState, tx| {
                if s.appearance.haptics {
                    tx.haptic(Haptic::Selection);
                }
                s.toggle_auto_tool_tx(tool, tx);
            });
        if on {
            chip = StudioTheme::apply_shadows(chip, &theme.pill_shadows);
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

    let auto_adjust_card = studio_card(theme, "settings-auto-adjust-card")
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
                                        .font(ty::control_label_medium(k))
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
        .gap(space::CARD_GAP)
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

    let photo_mini = el().w_full().h_full().radius(2.5).linear_gradient(
        135.0,
        vec![
            (0.0, srgb_u8(0x47, 0x6C, 0x9B)),
            (0.55, srgb_u8(0x9E, 0xB5, 0xCB)),
            (1.0, srgb_u8(0xDF, 0xB3, 0x8D)),
        ],
    );

    let frame_preview = el()
        .w_full()
        .h(58.0)
        .padding(mat_pad)
        .radius(6.0)
        .continuous_corners()
        .fill(mat_bg)
        .border(border::HAIRLINE, Color::WHITE.alpha(0.08))
        .child(photo_mini);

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
        .fill(theme.recessed_bg)
        .hover(theme.recessed_hover)
        .border(
            if active { 1.5 } else { border::HAIRLINE },
            if active { theme.accent } else { theme.border },
        )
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
        .on_press_tx(move |s: &mut AppState, tx| {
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

/// Section 3 — `Keyboard Shortcuts` (`SettingsSection::Shortcuts`).
pub(super) fn shortcuts_section(s: &AppState, theme: &StudioTheme) -> El {
    let k = &theme.kit;
    let settings_path_str = McpSettings::config_path()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "~/.config/rune-darkroom/settings.json".to_owned());

    let reset_disabled = !s.shortcuts.is_any_customized();
    let reset_btn = StudioButton::new("Reset Defaults")
        .key("settings-shortcuts-reset-all")
        .variant(StudioButtonVariant::Secondary)
        .compact(true)
        .disabled(reset_disabled)
        .help("Restore all Capture One default keyboard shortcuts")
        .on_press_tx(|s: &mut AppState, tx| s.reset_shortcut_defaults_tx(tx))
        .build(theme);

    let header_actions = row()
        .items_center()
        .gap(space::SM)
        .child(crate::shortcuts_export::export_shortcuts_button(k))
        .child(with_disabled_cursor(reset_btn, reset_disabled));

    let header = section_header(
        theme,
        "Keyboard Shortcuts",
        "Click any keycap and press a key to rebind. Digits 0–5 stay reserved for star ratings.",
        Some(header_actions),
    );

    let shortcuts_tip = InfoTip {
        title: "Custom Keyboard Shortcuts",
        shortcut: None,
        description: "Click any keycap to rebind single-key darkroom shortcuts. Digits 0–5 stay reserved for star ratings. Changes persist atomically to settings.json.",
        cli_key: "~/.config/rune-darkroom/settings.json → shortcuts",
        tier: "Settings · Shortcuts",
    };

    // Filter search input + Category StudioSegmented
    let filter_query = s.settings_shortcut_filter.text.trim().to_ascii_lowercase();
    let has_filter_text = !s.settings_shortcut_filter.text.is_empty();

    let mut filter_box = theme.apply_recessed_field(
        row()
            .key("settings-shortcut-filter")
            .grow(1.0)
            .min_w(160.0)
            .h(30.0)
            .px(space::MD)
            .gap(space::SM)
            .items_center()
            .child(
                icon(&icons::MAGNIFYING_GLASS, size::ICON_SM)
                    .color(theme.ink_faint)
                    .a11y_hidden(),
            )
            .child(
                text_input(&s.settings_shortcut_filter, ty::control_label(k))
                    .key("settings-shortcut-filter-input")
                    .role("searchbox")
                    .label("Filter keyboard shortcuts")
                    .single_line()
                    .truncate_fade()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .color(theme.ink)
                    .placeholder(
                        "Filter shortcuts (e.g. Loupe, Crop, Mask)…",
                        theme.ink_faint,
                    )
                    .caret(theme.ink, theme.accent_ring)
                    .on_edit(|s: &mut AppState| &mut s.settings_shortcut_filter),
            ),
    );
    if has_filter_text {
        filter_box = filter_box.child(
            StudioIconButton::new(&icons::CLOSE, "Clear shortcut filter")
                .key("settings-sc-filter-clear")
                .size_pt(20.0, size::ICON_XS)
                .on_press(|s| {
                    s.settings_shortcut_filter = TextEdit::new("");
                })
                .build(theme),
        );
    }

    let cat_filter = ShortcutCatFilter::from_opt(s.settings_shortcut_cat);
    let cat_seg = StudioSegmented::new(
        "settings-sc-cat-seg",
        cat_filter,
        vec![
            StudioSegment::new(ShortcutCatFilter::All, "All"),
            StudioSegment::new(ShortcutCatFilter::Develop, "Develop"),
            StudioSegment::new(ShortcutCatFilter::View, "View"),
            StudioSegment::new(ShortcutCatFilter::Cull, "Cull"),
            StudioSegment::new(ShortcutCatFilter::Workflow, "Workflow"),
        ],
    )
    .compact(true)
    .equal_width(false)
    .aria_label("Filter shortcuts by category")
    .on_select(|s, cat, _tx| {
        s.settings_shortcut_cat = cat.to_opt();
    })
    .build(theme);

    let recording_err = s.status_message.as_deref().filter(|msg| {
        msg.starts_with("Digits 0–5")
            || msg.starts_with("Unsupported shortcut")
            || msg.starts_with("Shortcut must")
    });

    // Build filtered groups
    let mut shortcut_groups = col().w_full().gap(space::GROUP_GAP);
    let mut total_visible = 0usize;

    for cat in ShortcutCategory::ALL {
        if let Some(selected_cat) = s.settings_shortcut_cat
            && selected_cat != cat
        {
            continue;
        }

        if cat == ShortcutCategory::Workflow {
            let matching_items: Vec<(&str, &str)> = WORKFLOW_FIXED_SHORTCUTS
                .into_iter()
                .filter(|(label, keys)| {
                    filter_query.is_empty()
                        || label.to_ascii_lowercase().contains(&filter_query)
                        || keys.to_ascii_lowercase().contains(&filter_query)
                })
                .collect();
            if matching_items.is_empty() {
                continue;
            }
            total_visible += matching_items.len();

            let mut rows_box = col()
                .w_full()
                .radius(theme.control_radius)
                .continuous_corners()
                .fill(theme.chrome_bg)
                .border(border::HAIRLINE, theme.divider);

            for (idx, (label, keys)) in matching_items.into_iter().enumerate() {
                if idx > 0 {
                    rows_box = rows_box.child(studio_hairline(theme));
                }
                rows_box = rows_box.child(
                    row()
                        .w_full()
                        .min_h(36.0)
                        .px(space::XL)
                        .py(space::SM)
                        .items_center()
                        .justify_between()
                        .gap(space::ROW_GAP)
                        .child(
                            text(label)
                                .font(ty::control_label(k))
                                .color(theme.ink)
                                .truncate_fade(),
                        )
                        .child(StudioKeycap::new(keys).build(theme)),
                );
            }

            shortcut_groups = shortcut_groups.child(
                col()
                    .w_full()
                    .gap(space::SM)
                    .child(
                        text(cat.label())
                            .font(ty::section_header(k))
                            .color(theme.ink_faint),
                    )
                    .child(rows_box),
            );
        } else {
            let actions: Vec<ShortcutAction> = ShortcutAction::ALL
                .into_iter()
                .filter(|a| a.category() == cat)
                .filter(|a| {
                    if filter_query.is_empty() {
                        return true;
                    }
                    let key_str = s.shortcuts.display_key(*a).to_ascii_lowercase();
                    a.label().to_ascii_lowercase().contains(&filter_query)
                        || a.id().contains(&filter_query)
                        || key_str.contains(&filter_query)
                })
                .collect();
            if actions.is_empty() {
                continue;
            }
            total_visible += actions.len();

            let mut rows_box = col()
                .w_full()
                .radius(theme.control_radius)
                .continuous_corners()
                .fill(theme.chrome_bg)
                .border(border::HAIRLINE, theme.divider);

            for (idx, action) in actions.into_iter().enumerate() {
                if idx > 0 {
                    rows_box = rows_box.child(studio_hairline(theme));
                }
                rows_box = rows_box.child(shortcut_action_row(s, theme, action, recording_err));
            }

            shortcut_groups = shortcut_groups.child(
                col()
                    .w_full()
                    .gap(space::SM)
                    .child(
                        text(cat.label())
                            .font(ty::section_header(k))
                            .color(theme.ink_faint),
                    )
                    .child(rows_box),
            );
        }
    }

    if total_visible == 0 {
        shortcut_groups = shortcut_groups.child(
            col()
                .w_full()
                .padding(24.0)
                .items_center()
                .gap(space::SM)
                .radius(theme.control_radius)
                .fill(theme.recessed_bg)
                .child(
                    text("No shortcuts match your filter.")
                        .font(ty::control_label(k))
                        .color(theme.ink_muted),
                )
                .child(
                    StudioButton::new("Clear Filter")
                        .variant(StudioButtonVariant::Secondary)
                        .compact(true)
                        .on_press(|s| {
                            s.settings_shortcut_filter = TextEdit::new("");
                            s.settings_shortcut_cat = None;
                        })
                        .build(theme),
                ),
        );
    }

    let mut card = studio_card(theme, "settings-shortcuts-card")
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
                            text("Shortcut Bindings")
                                .font(ty::control_label_medium(k))
                                .color(theme.ink),
                        )
                        .child(info_badge(
                            k,
                            shortcuts_tip,
                            s.hovered_info
                                .is_some_and(|h| h.title == shortcuts_tip.title),
                        )),
                )
                .child(
                    text(format!("Persisted to {settings_path_str}"))
                        .font(ty::mono_micro(k))
                        .color(theme.ink_faint)
                        .truncate_fade(),
                ),
        )
        .child(
            row()
                .w_full()
                .items_center()
                .gap(space::ROW_GAP)
                .child(filter_box)
                .child(cat_seg),
        );

    if let Some(err) = recording_err {
        card = card.child(
            row()
                .w_full()
                .px(space::MD)
                .py(space::SM)
                .radius(theme.pill_radius)
                .continuous_corners()
                .fill(theme.danger_bg)
                .border(border::HAIRLINE, theme.danger.alpha(0.4))
                .child(
                    text(err)
                        .role("alert")
                        .font(ty::mono_compact(k))
                        .color(theme.danger),
                ),
        );
    }

    card = card.child(shortcut_groups);

    col()
        .w_full()
        .gap(space::CARD_GAP)
        .child(header)
        .child(card)
}

/// Interactive single-key shortcut row with hover-revealed per-row `↺` reset
/// (`.hover_group()` + `.group_opacity(0.0, 1.0)`), conflict detection, and click-to-rebind keycap.
fn shortcut_action_row(
    s: &AppState,
    theme: &StudioTheme,
    action: ShortcutAction,
    recording_err: Option<&str>,
) -> El {
    let k = &theme.kit;
    let recording = s.recording_shortcut == Some(action);
    let customized = s.shortcuts.is_customized(action);
    let key_str = s.shortcuts.display_key(action);
    let conflict = ShortcutAction::ALL.into_iter().find(|&other| {
        other != action
            && s.shortcuts
                .key_for(other)
                .eq_ignore_ascii_case(s.shortcuts.key_for(action))
    });
    let row_err = if recording { recording_err } else { None };
    let has_error = row_err.is_some() || conflict.is_some();

    let mut left_row = row()
        .items_center()
        .gap(space::SM)
        .min_w(0.0)
        .shrink()
        .child(
            text(action.label())
                .font(ty::control_label(k))
                .color(theme.ink)
                .truncate_fade(),
        );

    if let Some(other) = conflict {
        left_row = left_row.child(
            row()
                .px(6.0)
                .h(18.0)
                .items_center()
                .radius(radius::circle(18.0))
                .fill(theme.danger_bg)
                .child(
                    text(format!("Conflicts with {}", other.label()))
                        .role("alert")
                        .font(ty::mono_micro(k))
                        .color(theme.danger)
                        .truncate_fade(),
                ),
        );
    } else if customized {
        left_row = left_row.child(
            StudioBadge::new("Custom")
                .tone(StudioBadgeTone::Warning)
                .mono(true)
                .build(theme),
        );
    }

    // Tactile click-to-rebind keycap recorder (preserves key `shortcut-btn-{id}`)
    let mut recorder = row()
        .key(format!("shortcut-btn-{}", action.id()))
        .role("button")
        .label(format!("Remap {}", action.label()))
        .a11y_value(if recording {
            "Press key or Esc…".to_owned()
        } else {
            key_str.clone()
        })
        .help(if recording {
            "Press a key to rebind, or Esc to cancel"
        } else {
            "Click then press a key to customize binding"
        })
        .focusable(true)
        .press_scale(0.96)
        .center();

    if recording {
        let ring_col = if has_error {
            theme.danger
        } else {
            k.c.border_focus
        };
        recorder = recorder
            .description("Press a key to rebind. Escape cancels.")
            .h(24.0)
            .px(10.0)
            .radius(theme.thumb_radius.clamp(4.0, 7.0))
            .continuous_corners()
            .fill(theme.accent_soft)
            .border(1.5, ring_col)
            .box_shadow(Shadow {
                spread: border::FOCUS_RING,
                color: ring_col.alpha(0.32),
                ..Shadow::default()
            })
            .child(
                text("Press key or Esc…")
                    .font(ty::mono_micro(k))
                    .color(if has_error {
                        theme.danger
                    } else {
                        theme.accent
                    })
                    .a11y_hidden(),
            );
    } else {
        recorder = recorder.child(
            StudioKeycap::new(key_str)
                .accent(customized && !has_error)
                .danger(has_error)
                .build(theme)
                .a11y_hidden(),
        );
    }

    recorder = recorder.on_press_tx(move |s: &mut AppState, tx| {
        if s.appearance.haptics {
            tx.haptic(Haptic::Selection);
        }
        if s.recording_shortcut == Some(action) {
            s.recording_shortcut = None;
        } else {
            s.recording_shortcut = Some(action);
            s.status_message = Some(format!(
                "Press any key to rebind '{}' (Esc to cancel)",
                action.label()
            ));
        }
    });

    let mut right_actions = row().items_center().gap(space::SM);
    if customized {
        let default_key = action.default_key().to_ascii_uppercase();
        let reset_one =
            StudioIconButton::new(&icons::OUTLINE_RESET, format!("Reset {}", action.label()))
                .key(format!("shortcut-reset-{}", action.id()))
                .size_pt(22.0, size::ICON_XS)
                .help(format!("Reset to default ({default_key})"))
                .on_press_tx(move |s: &mut AppState, tx| {
                    let _ = s.set_shortcut_binding_tx(action, action.default_key(), tx);
                })
                .build(theme);
        right_actions = right_actions.child(
            row()
                .items_center()
                .group_opacity(0.0, 1.0)
                .child(reset_one),
        );
    }
    right_actions = right_actions.child(recorder);

    let mut entry = col()
        .key(format!("shortcut-row-{}", action.id()))
        .w_full()
        .child(
            row()
                .w_full()
                .min_h(36.0)
                .px(space::XL)
                .py(space::SM)
                .items_center()
                .justify_between()
                .gap(space::ROW_GAP)
                .hover_group()
                .hover(theme.recessed_hover.alpha(0.55))
                .child(left_row)
                .child(right_actions),
        );

    if let Some(err) = row_err {
        entry = entry.child(
            row().w_full().px(space::XL).pb(space::SM).child(
                text(err)
                    .role("alert")
                    .font(ty::mono_micro(k))
                    .color(theme.danger),
            ),
        );
    }

    entry
}
