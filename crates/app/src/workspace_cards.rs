//! 33-card inspector dispatcher, custom action button cards, and active panel
//! stack renderer for built-in tabs and user Custom Tool Panels.

use rune::{Cursor, El, Haptic, col, icon, row, text};
use rune_editor_core::{
    CustomButtonAction, CustomButtonSpec, CustomPanelItem, ProcessingMode, ToolCardId,
};
use rune_kit::Kit;

use crate::state::AppState;
use crate::tokens::{self, border, size, space, ty};
use crate::ui::{
    ICON_EDIT_PENCIL, ICON_MINUS, ICON_PLUS, StudioBadge, StudioBadgeTone, StudioButton,
    StudioButtonVariant, editable_tool_card, studio_card, studio_card_padded,
};
use crate::workspace_actions::{
    custom_action_default_icon, custom_action_label, execute_custom_action_tx,
    is_custom_action_active, workspace_icon,
};
use crate::workspace_state::{ActiveInspectorPanel, tab_to_builtin};

fn layer_placeholder_card(
    k: &Kit,
    key: &'static str,
    title: &'static str,
    hint: &'static str,
) -> El {
    let theme = tokens::active_theme();
    studio_card(theme, key)
        .child(
            text(title)
                .font(ty::section_header(k))
                .color(theme.ink_muted),
        )
        .child(
            text(hint)
                .font(ty::caption(k))
                .color(theme.ink_faint)
                .wrap(),
        )
}

/// Renders any of the 37 [`ToolCardId`] inspector cards unconditionally.
pub fn render_tool_card(s: &AppState, k: &Kit, card: ToolCardId) -> El {
    let theme = tokens::active_theme();
    match card {
        ToolCardId::LookDna => crate::studio_panel::look_dna_card(s, k),
        ToolCardId::CreativeStack => crate::creative_stack_ui::creative_stack_card(s, k),
        ToolCardId::LookGallery => crate::look_gallery_ui::look_gallery_card(s, k),
        ToolCardId::QuickTune => crate::studio_panel::quick_tune_card(s, k),
        ToolCardId::Histogram => crate::widgets::histogram_panel(s, k),
        ToolCardId::BaseCharacteristics => crate::widgets::base_characteristics_section(s, k),
        ToolCardId::FilmNegative => crate::widgets::film_negative_section(s, k),
        ToolCardId::WhiteBalance => crate::widgets::white_balance_card(s, k),
        ToolCardId::ExposureTone => crate::widgets::exposure_tone_card(s, k),
        ToolCardId::Levels => crate::widgets::levels_section(s, k),
        ToolCardId::ToneCurve => crate::widgets::tone_curve_editor(s, k),
        ToolCardId::ColorBalance => crate::widgets::color_wheels_section(s, k),
        ToolCardId::Normalize => crate::normalize_ui::normalize_section(s, k),
        ToolCardId::Presence => crate::widgets::presence_card(s, k),
        ToolCardId::BlackAndWhite => crate::widgets::bw_section(s, k),
        ToolCardId::ColorEditor => crate::widgets::hsl_editor_section(s, k),
        ToolCardId::Clarity => crate::widgets::clarity_card(s, k),
        ToolCardId::Sharpening => crate::widgets::sharpening_card(s, k),
        ToolCardId::NoiseReduction => crate::widgets::noise_reduction_card(s, k),
        ToolCardId::FilmGrain => crate::widgets::film_grain_card(s, k),
        ToolCardId::Vignetting => crate::widgets::vignetting_card(s, k),
        ToolCardId::Crop => crate::widgets::crop_card(s, k),
        ToolCardId::Rotate => crate::widgets::rotate_card(s, k),
        ToolCardId::Keystone => crate::widgets::keystone_card(s, k),
        ToolCardId::LensCorrection => crate::widgets::lens_correction_card(s, k),
        ToolCardId::CompositionGrid => crate::widgets::composition_grid_card(s, k),
        ToolCardId::LayersStack => crate::layers_panel::layers_stack_card(s, k),
        ToolCardId::CombineMasks => {
            if let Some(layer_idx) = s.active_layer_index
                && layer_idx < s.recipe.layers.len()
            {
                crate::layers_panel::combine_masks_card(s, k, layer_idx)
            } else {
                layer_placeholder_card(
                    k,
                    "sec-combine-masks-empty",
                    "COMBINE MASKS",
                    "Select or add an adjustment layer to combine boolean masks.",
                )
            }
        }
        ToolCardId::LocalAdjustments => {
            if let Some(layer_idx) = s.active_layer_index
                && layer_idx < s.recipe.layers.len()
            {
                crate::layers_panel::local_adjustments_card(s, k, layer_idx)
            } else {
                layer_placeholder_card(
                    k,
                    "sec-local-adj-empty",
                    "LOCAL ADJUSTMENTS",
                    "Select or add an adjustment layer to edit local adjustments.",
                )
            }
        }
        ToolCardId::HealClone => crate::layers_panel::heal_clone_card(s, k),
        ToolCardId::BuiltInStyles => crate::widgets::builtin_styles_card(s, k),
        ToolCardId::VirtualVariants => crate::widgets::virtual_variants_card(s, k),
        ToolCardId::UserStyles => crate::widgets::user_styles_card(s, k),
        ToolCardId::AdjustmentsClipboard => crate::widgets::adjustments_clipboard_card(s, k),
        ToolCardId::IptcMetadata => studio_card(theme, "card-iptc-metadata")
            .child(crate::metadata_view::iptc_metadata_card(s, k)),
        ToolCardId::BatchRename => {
            studio_card(theme, "card-batch-rename").child(crate::metadata_view::rename_card(s, k))
        }
        ToolCardId::SmartAlbums => {
            studio_card(theme, "card-smart-albums").child(crate::albums_view::albums_card(s, k))
        }
    }
}

/// Renders a tool card while preserving contextual visibility rules outside Edit Mode
/// (`FilmNegative` only in Film Negative mode; `CombineMasks`/`LocalAdjustments` only with an active layer).
fn render_tool_card_contextual(s: &AppState, k: &Kit, card: ToolCardId) -> Option<El> {
    if !s.workspace.edit_mode {
        match card {
            ToolCardId::FilmNegative
                if s.recipe.processing_mode != ProcessingMode::FilmNegative =>
            {
                return None;
            }
            ToolCardId::CombineMasks | ToolCardId::LocalAdjustments
                if s.active_layer_index
                    .is_none_or(|idx| idx >= s.recipe.layers.len()) =>
            {
                return None;
            }
            _ => {}
        }
    }
    Some(render_tool_card(s, k, card))
}

/// Tactile studio button card rendered inside a user Custom Panel for a [`CustomButtonSpec`].
pub fn render_custom_action_card(
    s: &AppState,
    k: &Kit,
    spec: &CustomButtonSpec,
    edit_mode: bool,
) -> El {
    let theme = tokens::active_theme();
    let active = is_custom_action_active(s, &spec.action);
    let label = spec
        .label
        .clone()
        .filter(|l| !l.trim().is_empty())
        .unwrap_or_else(|| custom_action_label(&spec.action));
    let ic = workspace_icon(
        spec.icon
            .unwrap_or_else(|| custom_action_default_icon(&spec.action)),
    );
    let subtitle = if active {
        "Active"
    } else if matches!(spec.action, CustomButtonAction::ApplyPreset { .. }) {
        "Style Preset"
    } else {
        "Quick Action"
    };

    let icon_badge = row()
        .size(28.0, 28.0)
        .center()
        .radius(theme.pill_radius)
        .continuous_corners()
        .fill(if active {
            theme.accent_soft
        } else {
            theme.recessed_bg
        })
        .border(
            border::HAIRLINE,
            if active {
                theme.accent.alpha(0.45)
            } else {
                theme.border
            },
        )
        .child(
            icon(ic, size::ICON_LG)
                .color(if active {
                    theme.accent
                } else {
                    theme.ink_muted
                })
                .a11y_hidden(),
        );

    let text_col = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(1.0)
        .child(
            text(label.clone())
                .font(ty::control_label_medium(k))
                .color(if active { theme.accent } else { theme.ink })
                .truncate_fade(),
        )
        .child(text(subtitle).font(ty::mono_micro(k)).color(if active {
            theme.accent.alpha(0.85)
        } else {
            theme.ink_faint
        }));

    let mut card_row = row()
        .w_full()
        .items_center()
        .justify_between()
        .gap(space::MD)
        .child(icon_badge)
        .child(text_col);

    if active {
        card_row = card_row.child(
            StudioBadge::new("ON")
                .tone(StudioBadgeTone::Accent)
                .mono(true)
                .dot(true)
                .build(theme),
        );
    }

    let mut card = studio_card_padded(theme, format!("ws-act-card-{}", spec.id), space::LG)
        .role("button")
        .label(label)
        .cursor(Cursor::Default)
        .focusable(!edit_mode)
        .child(card_row);

    if active {
        card = card.border(border::REGULAR, theme.accent.alpha(0.48));
    }

    if !edit_mode {
        let action = spec.action.clone();
        card = card
            .press_scale(0.985)
            .hover(theme.recessed_hover)
            .on_press_tx(move |s: &mut AppState, tx| {
                if s.appearance.haptics {
                    tx.haptic(Haptic::Selection);
                }
                execute_custom_action_tx(s, &action, tx);
            });
    }

    card
}

/// Renders the active inspector panel's ordered stack of tool cards (and custom action buttons
/// for custom panels), wrapping items with [`editable_tool_card`] in Edit Mode and appending
/// Edit Mode management controls.
pub fn active_panel_body(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let edit_mode = s.workspace.edit_mode;
    let active_panel = s.resolved_active_panel();
    let mut stack = col().w_full().gap(space::CARD_GAP);

    match active_panel.clone() {
        ActiveInspectorPanel::BuiltIn(tab) => {
            let tab_id = tab_to_builtin(tab);
            let cards = s.workspace.config.cards_for_tab(tab_id);
            let total = cards.len();

            if cards.is_empty() {
                stack = stack.child(
                    studio_card(theme, "ws-empty-tab")
                        .child(
                            text(format!("No tools in {}", tab_id.label()))
                                .font(ty::control_label_medium(k))
                                .color(theme.ink),
                        )
                        .child(
                            text(
                                "Add any of the 33 darkroom tools or restore this tab's defaults.",
                            )
                            .font(ty::caption(k))
                            .color(theme.ink_muted)
                            .wrap(),
                        )
                        .child(
                            row()
                                .w_full()
                                .gap(space::SM)
                                .child(
                                    StudioButton::new("Add Tool")
                                        .key("btn-ws-empty-add-tool")
                                        .icon(&ICON_PLUS)
                                        .variant(StudioButtonVariant::Secondary)
                                        .compact(true)
                                        .on_press(|s: &mut AppState| {
                                            s.set_add_tool_picker_open(true);
                                        })
                                        .build(theme),
                                )
                                .child(
                                    StudioButton::new("Restore Defaults")
                                        .key("btn-ws-empty-restore")
                                        .variant(StudioButtonVariant::Ghost)
                                        .compact(true)
                                        .on_press_tx(|s: &mut AppState, tx| {
                                            s.restore_active_tab_defaults_tx(tx);
                                        })
                                        .build(theme),
                                ),
                        ),
                );
            } else {
                let pin_look_dna = !edit_mode
                    && tab_id == rune_editor_core::BuiltInTabId::Studio
                    && cards.contains(&ToolCardId::LookDna);
                for (idx, card) in cards.into_iter().enumerate() {
                    if pin_look_dna && card == ToolCardId::LookDna {
                        continue;
                    }
                    if let Some(el) = render_tool_card_contextual(s, k, card) {
                        let item_id = format!("tool:{}", card.slug());
                        stack = stack.child(editable_tool_card(
                            s,
                            theme,
                            active_panel.clone(),
                            idx,
                            total,
                            item_id,
                            card.label().to_owned(),
                            el,
                        ));
                    }
                }
            }

            if edit_mode {
                let mut footer = row().key("ws-edit-footer").w_full().gap(space::SM).child(
                    StudioButton::new("Add Tool")
                        .key("btn-ws-add-tool")
                        .icon(&ICON_PLUS)
                        .variant(StudioButtonVariant::Secondary)
                        .compact(true)
                        .full_width(false)
                        .on_press(|s: &mut AppState| {
                            s.set_add_tool_picker_open(true);
                        })
                        .build(theme),
                );
                if s.workspace.config.is_tab_customized(tab_id) {
                    footer = footer.child(
                        StudioButton::new("Restore Tab Defaults")
                            .key("btn-ws-restore-tab")
                            .variant(StudioButtonVariant::Ghost)
                            .compact(true)
                            .on_press_tx(|s: &mut AppState, tx| {
                                s.restore_active_tab_defaults_tx(tx);
                            })
                            .build(theme),
                    );
                }
                stack = stack.child(footer);
            }
        }
        ActiveInspectorPanel::Custom(_) => {
            let Some(panel) = s.workspace.active_custom_panel().cloned() else {
                return stack.child(
                    studio_card(theme, "ws-missing-panel").child(
                        text("Custom panel not found.")
                            .font(ty::caption(k))
                            .color(theme.ink_muted),
                    ),
                );
            };

            if edit_mode {
                let rename_id = panel.id.clone();
                let delete_id = panel.id.clone();
                let header = studio_card_padded(theme, "ws-custom-panel-header", space::LG).child(
                    row()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap(space::SM)
                        .child(
                            row()
                                .min_w(0.0)
                                .shrink()
                                .items_center()
                                .gap(space::SM)
                                .child(
                                    icon(workspace_icon(panel.icon), size::ICON_LG)
                                        .color(theme.accent)
                                        .a11y_hidden(),
                                )
                                .child(
                                    text(panel.name.clone())
                                        .font(ty::control_label_medium(k))
                                        .color(theme.ink)
                                        .truncate_fade(),
                                ),
                        )
                        .child(
                            row()
                                .items_center()
                                .gap(space::XS)
                                .child(
                                    StudioButton::new("Rename")
                                        .key("btn-ws-rename-panel")
                                        .icon(&ICON_EDIT_PENCIL)
                                        .variant(StudioButtonVariant::Secondary)
                                        .compact(true)
                                        .on_press_tx(move |s: &mut AppState, tx| {
                                            s.open_edit_panel_editor_tx(&rename_id, tx);
                                        })
                                        .build(theme),
                                )
                                .child(
                                    StudioButton::new("Delete")
                                        .key("btn-ws-delete-panel")
                                        .icon(&ICON_MINUS)
                                        .variant(StudioButtonVariant::Danger)
                                        .compact(true)
                                        .on_press_tx(move |s: &mut AppState, tx| {
                                            s.delete_custom_panel_tx(&delete_id, tx);
                                        })
                                        .build(theme),
                                ),
                        ),
                );
                stack = stack.child(header);
            }

            let total = panel.items.len();
            if panel.items.is_empty() {
                stack = stack.child(
                    studio_card(theme, "ws-custom-panel-empty")
                        .child(
                            text(format!("{} is empty", panel.name))
                                .font(ty::control_label_medium(k))
                                .color(theme.ink),
                        )
                        .child(
                            text("Mix any of the 33 develop tools with 1-click quick action buttons and style presets.")
                                .font(ty::caption(k))
                                .color(theme.ink_muted)
                                .wrap(),
                        )
                        .child(
                            StudioButton::new("Add Tool or Action")
                                .key("btn-ws-custom-empty-add")
                                .icon(&ICON_PLUS)
                                .variant(StudioButtonVariant::Secondary)
                                .compact(true)
                                .on_press(|s: &mut AppState| {
                                    s.set_add_tool_picker_open(true);
                                })
                                .build(theme),
                        ),
                );
            } else {
                for (idx, item) in panel.items.iter().enumerate() {
                    let item_key = item.item_key();
                    match item {
                        CustomPanelItem::Tool { card } => {
                            if let Some(el) = render_tool_card_contextual(s, k, *card) {
                                stack = stack.child(editable_tool_card(
                                    s,
                                    theme,
                                    active_panel.clone(),
                                    idx,
                                    total,
                                    item_key,
                                    card.label().to_owned(),
                                    el,
                                ));
                            }
                        }
                        CustomPanelItem::Action { button } => {
                            let label = button
                                .label
                                .clone()
                                .filter(|l| !l.trim().is_empty())
                                .unwrap_or_else(|| custom_action_label(&button.action));
                            let el = render_custom_action_card(s, k, button, edit_mode);
                            stack = stack.child(editable_tool_card(
                                s,
                                theme,
                                active_panel.clone(),
                                idx,
                                total,
                                item_key,
                                label,
                                el,
                            ));
                        }
                    }
                }
            }

            if edit_mode {
                let footer = row().key("ws-edit-footer").w_full().gap(space::SM).child(
                    StudioButton::new("Add Tool or Action")
                        .key("btn-ws-add-tool")
                        .icon(&ICON_PLUS)
                        .variant(StudioButtonVariant::Secondary)
                        .compact(true)
                        .on_press(|s: &mut AppState| {
                            s.set_add_tool_picker_open(true);
                        })
                        .build(theme),
                );
                stack = stack.child(footer);
            }
        }
    }

    stack
}
