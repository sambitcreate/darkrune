//! Settings Section 3 (`Keyboard Shortcuts`).

use rune::{El, Haptic, Shadow, TextEdit, col, icon, row, text, text_input};
use rune_editor_mcp::McpSettings;
use rune_theme_opencode::icons;

use crate::state::{AppState, InfoTip, ShortcutAction, ShortcutCategory};
use crate::tokens::{border, radius, size, space, ty};
use crate::ui::{
    StudioBadge, StudioBadgeTone, StudioButton, StudioButtonVariant, StudioIconButton,
    StudioKeycap, StudioSegment, StudioSegmented, StudioTheme, studio_card, studio_hairline,
};
use crate::widgets::info_badge;

use super::{section_header, with_disabled_cursor};

const WORKFLOW_FIXED_SHORTCUTS: [(&str, &str); 8] = [
    ("Command Palette", "⌘K"),
    ("Settings & Style Lab", "⌘,"),
    ("Toggle Light / Dark Mode", "⌘⇧L"),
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
        .child(crate::shortcuts_export::export_shortcuts_button())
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

    let recording_err = s.recording_shortcut_error.as_deref();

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
            s.recording_shortcut_error = None;
        } else {
            s.recording_shortcut = Some(action);
            s.recording_shortcut_error = None;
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
