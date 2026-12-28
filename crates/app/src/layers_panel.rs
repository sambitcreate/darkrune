//! Phase 4 Capture One Pro 16.9 Layers, Composable Masks (`Add | Sub | Int`),
//! Local Adjustments, AI Subject/Background & Spot Heal/Clone inspector panel.

use darkrune_core::{
    DevelopRecipe, HealMode, MAX_ADJUSTMENT_LAYERS, MAX_HEAL_SPOTS, MAX_MASKS_PER_LAYER,
    MaskCombineOp, MaskShape,
};
use rune::{Cursor, El, Tx, col, el, icon, row, text};
use rune_kit::Kit;
use rune_theme_opencode::icons;

use crate::state::{AppState, CanvasTool, InfoTip};
use crate::tokens::{self, border, color, radius, size, space, ty};
use crate::ui::lighting::{MARK_CONTROL, MARK_FLAT, MARK_PILL};
use crate::ui::{
    CardSurface, EyeOpacitySlider, HoverActionRow, ICON_ARROW_DOWN, ICON_ARROW_UP, StudioButton,
    StudioButtonVariant, StudioIconButton, StudioSlider, StudioTheme,
};
use crate::widgets::{
    active_card_inner_w, advanced_disclosure_row, collapsible_section_card, crop_pill_btn,
    develop_slider_inner, develop_slider_sized, info_badge, mini_reset_btn,
};

/// Compact local-state Studio slider for transient brush/heal tool parameters
/// (`brush_radius`, `heal_radius`, etc.) without pushing recipe undo snapshots.
#[allow(clippy::too_many_arguments)]
pub(crate) fn tool_param_capsule(
    _k: &Kit,
    key: &'static str,
    label: &'static str,
    value: f32,
    range: std::ops::RangeInclusive<f32>,
    value_fmt: String,
    reset_val: f32,
    setter: fn(&mut AppState, f32),
) -> El {
    let theme = tokens::active_theme();
    StudioSlider::new(key, label, value, range, value_fmt)
        .reset_val(reset_val)
        .width(active_card_inner_w())
        .on_change(move |s, v, _done, _tx| setter(s, v))
        .build(theme)
}

/// LAYERS Stack Card: quick layer creation, stack rows + Background base row,
/// Opacity, Invert/Clear Mask, and Mask Display (`Off | Red (M) | Gray (⌥M)`).
pub(crate) fn layers_stack_card(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let layer_count = s.recipe.layers.len();
    let at_cap = layer_count >= MAX_ADJUSTMENT_LAYERS;

    let mut add_layer_menu_btn = row()
        .key("layer-add-menu")
        .role("button")
        .label("Add adjustment layer")
        .help(if at_cap {
            "Maximum 8 adjustment layers reached — open menu for Interactive AI Select (W)"
        } else {
            "Add adjustment layer (Empty, Filled, Linear, Radial, Luma, AI)"
        })
        .focusable(true)
        .press_scale(0.97)
        .cursor(Cursor::Default)
        .grow(1.25)
        .min_w(0.0)
        .h(28.0)
        .px(space::MD)
        .center()
        .gap(space::XS)
        .radius(theme.pill_radius)
        .continuous_corners()
        .fill(theme.elevated_bg)
        .hover(theme.recessed_hover);
    add_layer_menu_btn = match theme.cfg.card_surface {
        CardSurface::Shadow => StudioTheme::apply_shadows(add_layer_menu_btn, &theme.pill_shadows),
        CardSurface::Filled => add_layer_menu_btn.border(border::HAIRLINE, theme.border),
        CardSurface::Outline => add_layer_menu_btn.border(border::REGULAR, theme.border_strong),
    };
    let add_layer_menu_btn = add_layer_menu_btn
        .mark(MARK_PILL)
        .child(
            text("+ Add Layer")
                .font(ty::button_compact(k))
                .color(theme.ink)
                .truncate_fade(),
        )
        .child(
            icon(&icons::CHEVRON_DOWN, size::ICON_XS)
                .color(theme.ink_muted)
                .a11y_hidden(),
        )
        .on_press(|s: &mut AppState, tx: &mut Tx| {
            crate::context_menu::show_add_layer_menu(s, "layer-add-menu", tx);
        });

    let ai_add_btn = |key: &'static str,
                      label: &'static str,
                      help: &'static str,
                      grow_weight: f32,
                      on_press: fn(&mut AppState, &mut Tx)| {
        row()
            .key(key)
            .role("button")
            .label(help)
            .help(if at_cap {
                "Maximum 8 adjustment layers reached"
            } else {
                help
            })
            .focusable(!at_cap)
            .press_scale(if at_cap { 1.0 } else { 0.97 })
            .cursor(if at_cap {
                Cursor::NotAllowed
            } else {
                Cursor::Default
            })
            .grow(grow_weight)
            .min_w(0.0)
            .h(28.0)
            .px(space::SM)
            .center()
            .radius(theme.pill_radius)
            .continuous_corners()
            .fill(theme.recessed_bg)
            .hover(if at_cap {
                theme.recessed_bg
            } else {
                theme.recessed_hover
            })
            .border(border::HAIRLINE, theme.border)
            .mark(MARK_CONTROL)
            .child(
                text(label)
                    .font(ty::button_compact_rest(k))
                    .color(if at_cap { theme.ink_faint } else { theme.ink })
                    .truncate_fade(),
            )
            .on_press(move |s: &mut AppState, tx: &mut Tx| {
                if s.recipe.layers.len() < MAX_ADJUSTMENT_LAYERS {
                    on_press(s, tx);
                }
            })
    };

    let create_row = row()
        .key("layer-create-row")
        .w_full()
        .gap(space::XS)
        .child(add_layer_menu_btn)
        .child(ai_add_btn(
            "layer-add-ai-subj",
            "+ AI Subject",
            "Auto-detect subject mask",
            1.05,
            |s, tx| s.add_ai_subject_layer_tx(false, tx),
        ))
        .child(ai_add_btn(
            "layer-add-ai-bg",
            "+ AI Bg",
            "Auto-detect background mask",
            0.8,
            |s, tx| s.add_ai_subject_layer_tx(true, tx),
        ));

    // Active canvas mask tools quick strip (`Hand`, `AI Select (W)`, `Brush (B)`, `Erase (E)`, `Linear (L)`, `Radial (T)`)
    let ai_select_tip = InfoTip {
        title: "Interactive AI Select (W)",
        shortcut: Some("W"),
        description: "Click photo to include an object, Option+Click (or − Exclude) to subtract regions, and Shift+Drag to draw a bounding box. Uses SAM 3, SAM 2.1, or Apple Vision ANE.",
        cli_key: "dr layer add --kind ai-select --point x,y,+  ·  MCP: darkrune_edit_layers",
        tier: "Tier 0 · Smart Selection",
    };

    let tool_strip_header = row()
        .w_full()
        .items_center()
        .justify_between()
        .child(
            row()
                .items_center()
                .gap(space::SM)
                .child(
                    text("Mask Tools")
                        .font(ty::group_label(k))
                        .color(theme.ink_faint),
                )
                .child(info_badge(
                    k,
                    ai_select_tip,
                    s.hovered_info
                        .is_some_and(|h| h.title == ai_select_tip.title),
                )),
        )
        .child(
            row()
                .key("layers-ai-models-link")
                .role("button")
                .label("Open AI Models Settings")
                .help("Configure Apple Vision, SAM 2.1, and SAM 3 models in Settings")
                .px(space::SM)
                .py(space::MICRO)
                .radius(theme.thumb_radius)
                .continuous_corners()
                .hover(theme.recessed_hover)
                .mark(MARK_CONTROL)
                .child(
                    text(s.ai_segmenting_label.as_deref().unwrap_or("AI Models…"))
                        .font(ty::caption(k))
                        .color(theme.accent),
                )
                .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.open_ai_models_settings_tx(tx)),
        );

    let tool_row1 = row()
        .w_full()
        .gap(space::XS)
        .child(crop_pill_btn(
            k,
            "tool-hand",
            "radio",
            "Hand cursor (Esc)",
            "Hand",
            size::PILL_COMPACT_H,
            s.active_tool == CanvasTool::Hand,
            k.c.text_muted,
            |s, tx| s.set_canvas_tool_tx(CanvasTool::Hand, tx),
        ))
        .child(crop_pill_btn(
            k,
            "tool-ai-select",
            "radio",
            "Interactive AI Select (W)",
            "AI Select (W)",
            size::PILL_COMPACT_H,
            s.active_tool == CanvasTool::AiSelect,
            k.c.text_muted,
            |s, tx| s.set_canvas_tool_tx(CanvasTool::AiSelect, tx),
        ))
        .child(crop_pill_btn(
            k,
            "tool-brush",
            "radio",
            "Brush mask (B)",
            "Brush (B)",
            size::PILL_COMPACT_H,
            s.active_tool == CanvasTool::Brush,
            k.c.text_muted,
            |s, tx| s.set_canvas_tool_tx(CanvasTool::Brush, tx),
        ));

    let tool_row2 = row()
        .w_full()
        .gap(space::XS)
        .child(crop_pill_btn(
            k,
            "tool-eraser",
            "radio",
            "Eraser mask (E)",
            "Erase (E)",
            size::PILL_COMPACT_H,
            s.active_tool == CanvasTool::Eraser,
            k.c.text_muted,
            |s, tx| s.set_canvas_tool_tx(CanvasTool::Eraser, tx),
        ))
        .child(crop_pill_btn(
            k,
            "tool-linear",
            "radio",
            "Linear gradient mask (L)",
            "Linear (L)",
            size::PILL_COMPACT_H,
            s.active_tool == CanvasTool::LinearGradient,
            k.c.text_muted,
            |s, tx| s.set_canvas_tool_tx(CanvasTool::LinearGradient, tx),
        ))
        .child(crop_pill_btn(
            k,
            "tool-radial",
            "radio",
            "Radial gradient mask (T)",
            "Radial (T)",
            size::PILL_COMPACT_H,
            s.active_tool == CanvasTool::RadialGradient,
            k.c.text_muted,
            |s, tx| s.set_canvas_tool_tx(CanvasTool::RadialGradient, tx),
        ));

    let tool_strip = col()
        .key("layer-canvas-tools")
        .role("radiogroup")
        .label("Mask drawing tool")
        .w_full()
        .gap(space::XS)
        .child(tool_strip_header)
        .child(tool_row1)
        .child(tool_row2)
        .child(crate::masks_ui::magic_tool_row(s, k));

    // Layer stack list (topmost adjustment layer at top, Background at bottom like Capture One).
    let mut stack_list = col().key("layer-stack-list").w_full().gap(space::XS);
    for idx in (0..layer_count).rev() {
        let layer = &s.recipe.layers[idx];
        let selected = s.active_layer_index == Some(idx);
        let badge_label = if layer.masks.len() > 1 {
            format!("Combined ({})", layer.masks.len())
        } else {
            layer.primary_mask_badge().to_owned()
        };

        let vis_btn = row()
            .key(format!("layer-vis-{idx}"))
            .role("checkbox")
            .label(format!("Toggle visibility for {}", layer.name))
            .checked(layer.enabled)
            .focusable(true)
            .press_scale(0.94)
            .size(24.0, 24.0)
            .center()
            .radius(theme.thumb_radius)
            .continuous_corners()
            .fill(if selected {
                theme.elevated_bg
            } else {
                theme.recessed_bg
            })
            .hover(theme.recessed_hover)
            .border(
                border::HAIRLINE,
                if selected {
                    theme.accent.alpha(0.32)
                } else {
                    theme.divider
                },
            )
            .mark(MARK_PILL)
            .child(
                icon(
                    if layer.enabled {
                        &icons::EYE
                    } else {
                        &icons::OUTLINE_EYE_SLASH
                    },
                    size::ICON_SM,
                )
                .color(if !layer.enabled {
                    theme.ink_faint.alpha(0.55)
                } else if selected {
                    theme.accent
                } else {
                    theme.ink_muted
                })
                .a11y_hidden(),
            )
            .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                s.toggle_layer_enabled_tx(idx, tx)
            });

        let name_btn = row()
            .role("button")
            .label(format!("Select layer {}", layer.name))
            .focusable(true)
            .grow(1.0)
            .min_w(0.0)
            .items_center()
            .gap(space::SM)
            .child(
                text(layer.name.as_str())
                    .font(if selected {
                        ty::control_label_medium(k)
                    } else {
                        ty::control_label(k)
                    })
                    .color(if !layer.enabled {
                        theme.ink_faint
                    } else if selected {
                        theme.ink
                    } else {
                        theme.ink_muted
                    })
                    .truncate_fade(),
            )
            .child(
                el().px(space::SM)
                    .py(space::MICRO)
                    .radius(theme.thumb_radius)
                    .continuous_corners()
                    .fill(theme.recessed_bg)
                    .border(border::HAIRLINE, theme.divider)
                    .mark(MARK_FLAT)
                    .child(
                        text(badge_label)
                            .font(ty::badge_label(k))
                            .color(theme.ink_muted),
                    ),
            )
            .on_press(move |s: &mut AppState, tx: &mut rune::Tx| s.select_layer_tx(Some(idx), tx));

        let can_up = idx + 1 < layer_count;
        let up_btn = StudioIconButton::new(&ICON_ARROW_UP, "Move layer up")
            .key(format!("layer-up-{idx}"))
            .variant(StudioButtonVariant::Ghost)
            .size_pt(22.0, 11.0)
            .disabled(!can_up)
            .on_press_tx(move |s: &mut AppState, tx| s.move_layer_tx(idx, 1, tx))
            .build(theme);

        let can_dn = idx > 0;
        let dn_btn = StudioIconButton::new(&ICON_ARROW_DOWN, "Move layer down")
            .key(format!("layer-dn-{idx}"))
            .variant(StudioButtonVariant::Ghost)
            .size_pt(22.0, 11.0)
            .disabled(!can_dn)
            .on_press_tx(move |s: &mut AppState, tx| s.move_layer_tx(idx, -1, tx))
            .build(theme);

        let dup_btn = StudioIconButton::new(&icons::COPY, "Duplicate layer")
            .variant(StudioButtonVariant::Ghost)
            .size_pt(22.0, 11.0)
            .disabled(at_cap)
            .on_press_tx(move |s: &mut AppState, tx| s.duplicate_layer_tx(idx, tx))
            .build(theme);

        let del_btn = StudioIconButton::new(&icons::CLOSE, "Delete layer")
            .variant(StudioButtonVariant::Ghost)
            .size_pt(22.0, 11.0)
            .on_press_tx(move |s: &mut AppState, tx| s.remove_layer_tx(idx, tx))
            .build(theme);

        let actions = row()
            .items_center()
            .gap(space::MICRO)
            .child(up_btn)
            .child(dn_btn)
            .child(dup_btn)
            .child(del_btn);

        let leading = row()
            .grow(1.0)
            .min_w(0.0)
            .items_center()
            .gap(space::SM)
            .child(vis_btn)
            .child(name_btn);

        stack_list = stack_list.child(
            HoverActionRow::new(format!("layer-row-{idx}"), leading, actions)
                .active(selected)
                .build(theme)
                .on_secondary_press(move |s: &mut AppState, at, tx| {
                    crate::context_menu::show_layer_row_menu(s, idx, at, tx);
                }),
        );
    }

    // Background (Base Image) fixed bottom row
    let bg_selected = s.active_layer_index.is_none();
    let bg_icon_chip = row()
        .size(24.0, 24.0)
        .center()
        .radius(theme.thumb_radius)
        .continuous_corners()
        .fill(if bg_selected {
            theme.elevated_bg
        } else {
            theme.card_bg
        })
        .border(
            border::HAIRLINE,
            if bg_selected {
                theme.accent.alpha(0.32)
            } else {
                theme.divider
            },
        )
        .mark(MARK_FLAT)
        .child(
            icon(&icons::PHOTO, size::ICON_SM)
                .color(if bg_selected {
                    theme.accent
                } else {
                    theme.ink_muted
                })
                .a11y_hidden(),
        );
    let mut bg_row = row()
        .key("layer-row-background")
        .role("button")
        .label("Select Background base image")
        .focusable(true)
        .press_scale(0.99)
        .w_full()
        .min_h(36.0)
        .px(space::LG)
        .py(space::XS)
        .items_center()
        .justify_between()
        .gap(space::SM)
        .radius(theme.control_radius)
        .continuous_corners()
        .fill(if bg_selected {
            theme.accent_soft
        } else {
            theme.recessed_bg
        })
        .hover(if bg_selected {
            theme.accent_soft
        } else {
            theme.recessed_hover
        });
    if bg_selected {
        bg_row = bg_row.border(border::HAIRLINE, theme.accent.alpha(0.32));
    } else {
        bg_row = match theme.cfg.card_surface {
            CardSurface::Shadow => bg_row,
            CardSurface::Filled => bg_row.border(border::HAIRLINE, theme.border),
            CardSurface::Outline => bg_row.border(border::REGULAR, theme.border_strong),
        };
    }
    stack_list = stack_list.child(
        bg_row
            .mark(if bg_selected { MARK_PILL } else { MARK_CONTROL })
            .child(
                row()
                    .grow(1.0)
                    .min_w(0.0)
                    .items_center()
                    .gap(space::SM)
                    .child(bg_icon_chip)
                    .child(
                        text("Background (Base Image)")
                            .font(if bg_selected {
                                ty::control_label_medium(k)
                            } else {
                                ty::control_label(k)
                            })
                            .color(if bg_selected {
                                theme.ink
                            } else {
                                theme.ink_muted
                            })
                            .truncate_fade(),
                    ),
            )
            .child(text("Base").font(ty::badge_label(k)).color(theme.ink_faint))
            .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.select_layer_tx(None, tx)),
    );

    let mut body = col()
        .w_full()
        .gap(space::ROW_GAP)
        .child(create_row)
        .child(tool_strip);
    if let Some(magic) = crate::masks_ui::magic_brush_panel(s, k) {
        body = body.child(magic);
    }

    // Compact interactive AI Select controls sub-panel when AI Select (W) is active
    if s.active_tool == CanvasTool::AiSelect {
        let mode_row = row()
            .key("ai-select-mode-row")
            .role("radiogroup")
            .label("AI Select point polarity")
            .w_full()
            .gap(space::PILL_GAP)
            .child(crop_pill_btn(
                k,
                "ai-sel-include",
                "radio",
                "Positive include points (Click)",
                "+ Include",
                size::PILL_COMPACT_H,
                s.ai_select_include_mode,
                color::ai_point_positive(),
                |s, _| s.ai_select_include_mode = true,
            ))
            .child(crop_pill_btn(
                k,
                "ai-sel-exclude",
                "radio",
                "Negative exclude points (⌥Click)",
                "− Exclude",
                size::PILL_COMPACT_H,
                !s.ai_select_include_mode,
                color::ai_point_negative(),
                |s, _| s.ai_select_include_mode = false,
            ));

        let actions_row = row()
            .key("ai-select-actions-row")
            .w_full()
            .gap(space::XS)
            .child(crop_pill_btn(
                k,
                "ai-sel-invert",
                "button",
                "Invert AI selection mask",
                if s.ai_select_invert {
                    "Inverted ✓"
                } else {
                    "Invert Selection"
                },
                size::PILL_COMPACT_H,
                s.ai_select_invert,
                k.c.text_muted,
                |s, tx| s.ai_select_toggle_invert_tx(tx),
            ))
            .child(crop_pill_btn(
                k,
                "ai-sel-clear",
                "button",
                "Clear AI prompt points and box",
                "Clear Points",
                size::PILL_COMPACT_H,
                false,
                k.c.text_muted,
                |s, tx| s.ai_select_clear_points_tx(tx),
            ))
            .child(crop_pill_btn(
                k,
                "ai-sel-done",
                "button",
                "Finish AI Select session (Esc)",
                "Done",
                size::PILL_COMPACT_H,
                false,
                k.c.text_base,
                |s, tx| s.ai_select_done_tx(tx),
            ));

        let engine_badge_text = s
            .last_ai_mask_status
            .as_ref()
            .map(|st| st.compact_badge())
            .unwrap_or_else(|| s.ai_effective_engine_readout());

        let prompt_count_label = format!(
            "{} pt{}{}",
            s.ai_select_points.len(),
            if s.ai_select_points.len() == 1 {
                ""
            } else {
                "s"
            },
            if s.ai_select_bbox.is_some() {
                " + box"
            } else {
                ""
            }
        );

        let mut ai_box = col()
            .key("ai-select-controls")
            .w_full()
            .gap(space::SM)
            .padding(space::MD)
            .radius(theme.control_radius)
            .continuous_corners()
            .fill(theme.recessed_bg)
            .border(border::HAIRLINE, theme.border)
            .mark(MARK_FLAT)
            .child(
                row()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(space::SM)
                    .child(
                        text(engine_badge_text)
                            .font(ty::badge_label(k))
                            .color(theme.accent)
                            .truncate_fade(),
                    )
                    .child(
                        text(prompt_count_label)
                            .font(ty::mono_micro(k))
                            .color(theme.ink_faint),
                    ),
            )
            .child(mode_row)
            .child(actions_row);

        if let Some(note) = s
            .last_ai_mask_status
            .as_ref()
            .and_then(|st| st.fallback_note.as_deref())
        {
            ai_box = ai_box.child(
                text(format!("Fallback: {note}"))
                    .font(ty::caption(k))
                    .color(color::ai_badge_warning())
                    .wrap(),
            );
        }

        body = body.child(ai_box);
    } else if let Some(ref ai_status) = s.last_ai_mask_status {
        let mut status_col = col()
            .key("ai-mask-status-strip")
            .w_full()
            .gap(space::XXS)
            .px(space::MD)
            .py(space::SM)
            .radius(theme.control_radius)
            .continuous_corners()
            .fill(theme.recessed_bg)
            .border(border::HAIRLINE, theme.divider)
            .mark(MARK_FLAT)
            .child(
                text(ai_status.compact_badge())
                    .font(ty::caption(k))
                    .color(theme.ink_muted)
                    .truncate_fade(),
            );
        if let Some(note) = ai_status.fallback_note.as_deref() {
            status_col = status_col.child(
                text(format!("Fallback: {note}"))
                    .font(ty::caption(k))
                    .color(color::ai_badge_warning())
                    .wrap(),
            );
        }
        body = body.child(status_col);
    }

    body = body.child(stack_list);

    // Active Layer Eye + Opacity row at Tier 0; Invert/Clear Mask + Mask Display tucked in Tier 1
    if let Some(layer_idx) = s.active_layer_index
        && let Some(layer) = s.recipe.layers.get(layer_idx)
    {
        let opacity_slider = EyeOpacitySlider::new(
            format!("sl-layer-opacity-{layer_idx}"),
            "Opacity",
            layer.enabled,
            layer.opacity,
        )
        .width(active_card_inner_w())
        .on_toggle(move |s, tx| s.toggle_layer_enabled_tx(layer_idx, tx))
        .on_change(move |s, v, done, tx| {
            s.update_slider_tx(done, tx, |rec: &mut DevelopRecipe| {
                if let Some(l) = rec.layers.get_mut(layer_idx) {
                    l.opacity = v.clamp(0.0, 1.0);
                }
            });
        })
        .build(theme);

        let mask_mod = usize::from(layer.inverted) + usize::from(s.camera.mask_overlay_mode != 0);
        body = body.child(opacity_slider).child(advanced_disclosure_row(
            k,
            "adv-layers-mask-actions",
            "Mask Display & Actions",
            s.layers_mask_actions_open,
            mask_mod,
            3,
            |s| s.layers_mask_actions_open = !s.layers_mask_actions_open,
        ));

        if s.layers_mask_actions_open {
            let mask_actions = row()
                .w_full()
                .gap(space::PILL_GAP)
                .child(crop_pill_btn(
                    k,
                    "layer-invert-mask",
                    "button",
                    "Invert active layer mask",
                    if layer.inverted {
                        "Inverted ✓"
                    } else {
                        "Invert Mask"
                    },
                    size::PILL_COMPACT_H,
                    layer.inverted,
                    k.c.text_muted,
                    |s, tx| s.toggle_active_layer_invert_tx(tx),
                ))
                .child(crop_pill_btn(
                    k,
                    "layer-clear-mask",
                    "button",
                    "Clear all masks on active layer",
                    "Clear Mask",
                    size::PILL_COMPACT_H,
                    false,
                    k.c.text_muted,
                    |s, tx| s.clear_active_layer_masks_tx(tx),
                ));

            let mask_display = col()
                .w_full()
                .gap(space::PILL_GAP)
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .items_center()
                        .child(
                            text("Mask Display")
                                .font(ty::control_label(k))
                                .color(k.c.text_muted),
                        )
                        .child(
                            text(match s.camera.mask_overlay_mode {
                                1 => "Red Rubylith",
                                2 => "Grayscale",
                                _ => "Off",
                            })
                            .font(ty::mono_micro(k))
                            .color(match s.camera.mask_overlay_mode {
                                1 => color::mask_overlay_red(),
                                2 => color::mask_overlay_gray(),
                                _ => k.c.text_faint,
                            }),
                        ),
                )
                .child(
                    row()
                        .key("layer-mask-display")
                        .role("radiogroup")
                        .label("Mask overlay display mode")
                        .w_full()
                        .gap(space::PILL_GAP)
                        .child(crop_pill_btn(
                            k,
                            "mask-disp-off",
                            "radio",
                            "Hide mask overlay",
                            "Off",
                            size::PILL_COMPACT_H,
                            s.camera.mask_overlay_mode == 0,
                            k.c.text_muted,
                            |s, tx| s.set_mask_overlay_mode_tx(0, tx),
                        ))
                        .child(crop_pill_btn(
                            k,
                            "mask-disp-red",
                            "radio",
                            "Red rubylith mask overlay (M)",
                            "Red (M)",
                            size::PILL_COMPACT_H,
                            s.camera.mask_overlay_mode == 1,
                            k.c.text_muted,
                            |s, tx| s.set_mask_overlay_mode_tx(1, tx),
                        ))
                        .child(crop_pill_btn(
                            k,
                            "mask-disp-gray",
                            "radio",
                            "Grayscale mask overlay (⌥M)",
                            "Gray (⌥M)",
                            size::PILL_COMPACT_H,
                            s.camera.mask_overlay_mode == 2,
                            k.c.text_muted,
                            |s, tx| s.set_mask_overlay_mode_tx(2, tx),
                        )),
                );

            body = body.child(mask_actions).child(mask_display);
        }
    }

    let count_badge = text(format!("{layer_count}/{MAX_ADJUSTMENT_LAYERS}"))
        .font(ty::mono_compact(k))
        .color(k.c.text_faint);

    collapsible_section_card(
        k,
        "sec-layers",
        "Layers",
        s.layers_open,
        layer_count > 0,
        |s| s.layers_open = !s.layers_open,
        s.hovered_info,
        InfoTip {
            title: "Adjustment Layers & Masks",
            shortcut: Some("W / B / L / T / M"),
            description: "Non-destructive masked adjustment layers supporting Interactive AI Select (W), Linear, Radial, Luma Range, Brush/Eraser, and AI Subject/Background masks.",
            cli_key: "layers[]  ·  MCP: darkrune_edit_layers",
            tier: "Tier 0 · Layers",
        },
        Some(count_badge),
        body,
    )
}

/// 2. COMBINE MASKS Card for the active layer (`Add | Sub | Int` ops + shape-specific sliders).
pub(crate) fn combine_masks_card(s: &AppState, k: &Kit, layer_idx: usize) -> El {
    let theme = tokens::active_theme();
    let layer = &s.recipe.layers[layer_idx];
    let can_add = layer.masks.len() < MAX_MASKS_PER_LAYER;

    let mut body = col().w_full().gap(space::ROW_GAP);

    if can_add {
        let add_mask_row = row()
            .w_full()
            .gap(space::PILL_GAP)
            .child(crop_pill_btn(
                k,
                "mask-add-linear",
                "button",
                "Add Linear Gradient mask",
                "+ Lin",
                size::PILL_COMPACT_H,
                false,
                k.c.text_muted,
                |s, tx| {
                    s.add_mask_to_active_layer_tx(
                        MaskShape::LinearGradient {
                            start: [0.5, 0.15],
                            end: [0.5, 0.65],
                            feather: 0.75,
                        },
                        tx,
                    );
                },
            ))
            .child(crop_pill_btn(
                k,
                "mask-add-radial",
                "button",
                "Add Radial Gradient mask",
                "+ Rad",
                size::PILL_COMPACT_H,
                false,
                k.c.text_muted,
                |s, tx| {
                    s.add_mask_to_active_layer_tx(
                        MaskShape::RadialGradient {
                            center: [0.5, 0.46],
                            radius: [0.26, 0.32],
                            angle_deg: 0.0,
                            feather: 0.45,
                        },
                        tx,
                    );
                },
            ))
            .child(crop_pill_btn(
                k,
                "mask-add-luma",
                "button",
                "Add Luma Range mask",
                "+ Luma",
                size::PILL_COMPACT_H,
                false,
                k.c.text_muted,
                |s, tx| {
                    s.add_mask_to_active_layer_tx(
                        MaskShape::LumaRange {
                            low: 0.45,
                            high: 1.0,
                            low_falloff: 0.15,
                            high_falloff: 0.05,
                        },
                        tx,
                    );
                },
            ))
            .child(crop_pill_btn(
                k,
                "mask-add-filled",
                "button",
                "Add Filled mask",
                "+ Fill",
                size::PILL_COMPACT_H,
                false,
                k.c.text_muted,
                |s, tx| s.add_mask_to_active_layer_tx(MaskShape::Filled, tx),
            ));
        body = body.child(add_mask_row);
    }

    if layer.masks.is_empty() {
        body = body.child(
            text("No masks on this layer yet.")
                .font(ty::caption(k))
                .color(k.c.text_faint),
        );
    }

    for (mask_idx, item) in layer.masks.iter().enumerate() {
        let mut op_row = row().items_center().gap(space::XXS);
        for op in MaskCombineOp::ALL {
            let active = item.op == op;
            op_row = op_row.child(
                row()
                    .key(format!("mask-op-{layer_idx}-{mask_idx}-{}", op.cli_slug()))
                    .role("radio")
                    .label(format!("Combine mode {}", op.label()))
                    .checked(active)
                    .focusable(true)
                    .press_scale(0.96)
                    .h(22.0)
                    .px(space::SM)
                    .center()
                    .radius(theme.thumb_radius)
                    .continuous_corners()
                    .fill(if active {
                        theme.accent_soft
                    } else {
                        theme.card_bg
                    })
                    .hover(theme.recessed_hover)
                    .border(
                        border::HAIRLINE,
                        if active {
                            theme.accent.alpha(0.42)
                        } else {
                            theme.border
                        },
                    )
                    .mark(if active { MARK_PILL } else { MARK_CONTROL })
                    .child(text(op.label()).font(ty::badge_label(k)).color(if active {
                        theme.accent
                    } else {
                        theme.ink_muted
                    }))
                    .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                        s.set_layer_mask_op_tx(layer_idx, mask_idx, op, tx);
                    }),
            );
        }

        let inv_pill = row()
            .key(format!("mask-inv-{layer_idx}-{mask_idx}"))
            .role("button")
            .label("Invert this mask item")
            .focusable(true)
            .press_scale(0.96)
            .h(22.0)
            .px(space::SM)
            .center()
            .radius(theme.thumb_radius)
            .continuous_corners()
            .fill(if item.inverted {
                theme.accent_soft
            } else {
                theme.card_bg
            })
            .hover(theme.recessed_hover)
            .border(
                border::HAIRLINE,
                if item.inverted {
                    theme.accent.alpha(0.42)
                } else {
                    theme.border
                },
            )
            .mark(if item.inverted {
                MARK_PILL
            } else {
                MARK_CONTROL
            })
            .child(
                text("Inv")
                    .font(ty::badge_label(k))
                    .color(if item.inverted {
                        theme.accent
                    } else {
                        theme.ink_muted
                    }),
            )
            .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                s.toggle_layer_mask_invert_tx(layer_idx, mask_idx, tx);
            });

        let rm_btn = StudioIconButton::new(&icons::CLOSE, "Remove mask")
            .variant(StudioButtonVariant::Ghost)
            .size_pt(22.0, 11.0)
            .on_press_tx(move |s: &mut AppState, tx| {
                s.remove_layer_mask_tx(layer_idx, mask_idx, tx);
            })
            .build(theme);

        let header = row()
            .w_full()
            .items_center()
            .justify_between()
            .gap(space::XS)
            .child(
                text(format!("{}. {}", mask_idx + 1, item.shape.kind_label()))
                    .font(ty::control_label_medium(k))
                    .color(theme.ink),
            )
            .child(
                row()
                    .items_center()
                    .gap(space::XS)
                    .child(op_row)
                    .child(inv_pill)
                    .child(rm_btn),
            );

        let mut item_box = col()
            .key(format!("mask-item-{layer_idx}-{mask_idx}"))
            .w_full()
            .gap(space::XS)
            .padding(space::SM)
            .radius(theme.control_radius)
            .continuous_corners()
            .fill(theme.recessed_bg)
            .border(border::HAIRLINE, theme.divider)
            .mark(MARK_FLAT)
            .child(header);

        let nested_w = size::CARD_INNER_W - space::SM * 2.0 - 2.0;
        match &item.shape {
            MaskShape::LinearGradient { feather, .. } => {
                item_box = item_box.child(develop_slider_sized(
                    k,
                    format!("sl-lin-feather-{layer_idx}-{mask_idx}"),
                    "Feather",
                    None,
                    nested_w,
                    *feather,
                    0.0..=1.0,
                    format!("{:.0}%", feather * 100.0),
                    0.75,
                    true,
                    move |rec: &mut DevelopRecipe, v: f32| {
                        if let Some(l) = rec.layers.get_mut(layer_idx)
                            && let Some(m) = l.masks.get_mut(mask_idx)
                            && let MaskShape::LinearGradient { feather, .. } = &mut m.shape
                        {
                            *feather = v.clamp(0.0, 1.0);
                        }
                    },
                ));
            }
            MaskShape::RadialGradient {
                feather, angle_deg, ..
            } => {
                item_box = item_box
                    .child(develop_slider_sized(
                        k,
                        format!("sl-rad-feather-{layer_idx}-{mask_idx}"),
                        "Feather",
                        None,
                        nested_w,
                        *feather,
                        0.0..=1.0,
                        format!("{:.0}%", feather * 100.0),
                        0.45,
                        true,
                        move |rec: &mut DevelopRecipe, v: f32| {
                            if let Some(l) = rec.layers.get_mut(layer_idx)
                                && let Some(m) = l.masks.get_mut(mask_idx)
                                && let MaskShape::RadialGradient { feather, .. } = &mut m.shape
                            {
                                *feather = v.clamp(0.0, 1.0);
                            }
                        },
                    ))
                    .child(develop_slider_sized(
                        k,
                        format!("sl-rad-angle-{layer_idx}-{mask_idx}"),
                        "Angle",
                        None,
                        nested_w,
                        *angle_deg,
                        -180.0..=180.0,
                        format!("{:+.0}°", angle_deg),
                        0.0,
                        true,
                        move |rec: &mut DevelopRecipe, v: f32| {
                            if let Some(l) = rec.layers.get_mut(layer_idx)
                                && let Some(m) = l.masks.get_mut(mask_idx)
                                && let MaskShape::RadialGradient { angle_deg, .. } = &mut m.shape
                            {
                                *angle_deg = v.clamp(-180.0, 180.0);
                            }
                        },
                    ));
            }
            MaskShape::LumaRange {
                low,
                high,
                low_falloff,
                high_falloff,
            } => {
                item_box = item_box
                    .child(develop_slider_sized(
                        k,
                        format!("sl-luma-low-{layer_idx}-{mask_idx}"),
                        "Luma Low",
                        None,
                        nested_w,
                        *low,
                        0.0..=1.0,
                        format!("{:.0}%", low * 100.0),
                        0.0,
                        true,
                        move |rec: &mut DevelopRecipe, v: f32| {
                            if let Some(l) = rec.layers.get_mut(layer_idx)
                                && let Some(m) = l.masks.get_mut(mask_idx)
                                && let MaskShape::LumaRange { low, high, .. } = &mut m.shape
                            {
                                *low = v.clamp(0.0, *high);
                            }
                        },
                    ))
                    .child(develop_slider_sized(
                        k,
                        format!("sl-luma-high-{layer_idx}-{mask_idx}"),
                        "Luma High",
                        None,
                        nested_w,
                        *high,
                        0.0..=1.0,
                        format!("{:.0}%", high * 100.0),
                        1.0,
                        true,
                        move |rec: &mut DevelopRecipe, v: f32| {
                            if let Some(l) = rec.layers.get_mut(layer_idx)
                                && let Some(m) = l.masks.get_mut(mask_idx)
                                && let MaskShape::LumaRange { low, high, .. } = &mut m.shape
                            {
                                *high = v.clamp(*low, 1.0);
                            }
                        },
                    ))
                    .child(develop_slider_sized(
                        k,
                        format!("sl-luma-lfall-{layer_idx}-{mask_idx}"),
                        "Low Falloff",
                        None,
                        nested_w,
                        *low_falloff,
                        0.0..=0.5,
                        format!("{:.0}%", low_falloff * 100.0),
                        0.15,
                        true,
                        move |rec: &mut DevelopRecipe, v: f32| {
                            if let Some(l) = rec.layers.get_mut(layer_idx)
                                && let Some(m) = l.masks.get_mut(mask_idx)
                                && let MaskShape::LumaRange { low_falloff, .. } = &mut m.shape
                            {
                                *low_falloff = v.clamp(0.0, 0.5);
                            }
                        },
                    ))
                    .child(develop_slider_sized(
                        k,
                        format!("sl-luma-hfall-{layer_idx}-{mask_idx}"),
                        "High Falloff",
                        None,
                        nested_w,
                        *high_falloff,
                        0.0..=0.5,
                        format!("{:.0}%", high_falloff * 100.0),
                        0.05,
                        true,
                        move |rec: &mut DevelopRecipe, v: f32| {
                            if let Some(l) = rec.layers.get_mut(layer_idx)
                                && let Some(m) = l.masks.get_mut(mask_idx)
                                && let MaskShape::LumaRange { high_falloff, .. } = &mut m.shape
                            {
                                *high_falloff = v.clamp(0.0, 0.5);
                            }
                        },
                    ));
            }
            MaskShape::BrushStrokes { strokes } => {
                item_box = item_box.child(
                    text(format!(
                        "{} brush dab(s) — use Brush (B) or Eraser (E) on canvas",
                        strokes.len()
                    ))
                    .font(ty::caption(k))
                    .color(k.c.text_muted),
                );
            }
            MaskShape::RasterMask { width, height, .. } => {
                let desc = if let Some(m) = item.source.as_ref().and_then(|p| p.magic) {
                    crate::masks_ui::magic_mask_caption(*width, *height, m, item)
                } else if let Some(ref st) = s.last_ai_mask_status {
                    format!("{width}×{height} AI Smart Mask · {}", st.compact_badge())
                } else {
                    format!("{width}×{height} AI Smart Mask")
                };
                item_box = item_box.child(text(desc).font(ty::caption(k)).color(k.c.text_muted));
            }
            MaskShape::Filled => {}
        }
        item_box = item_box.child(crate::masks_ui::mask_item_tools(
            s, k, layer_idx, mask_idx, item, nested_w,
        ));

        body = body.child(item_box);
    }

    if let Some(copy_row) = crate::masks_ui::copy_mask_row(s, k, layer_idx) {
        body = body.child(copy_row);
    }

    // Brush size / hardness / opacity controls when Brush or Eraser tool is active
    if matches!(s.active_tool, CanvasTool::Brush | CanvasTool::Eraser) {
        body = body
            .child(tool_param_capsule(
                k,
                "sl-brush-radius",
                "Brush Size",
                s.brush_radius,
                0.01..=0.25,
                format!("{:.0}%", s.brush_radius * 100.0),
                0.06,
                |s, v| s.brush_radius = v,
            ))
            .child(tool_param_capsule(
                k,
                "sl-brush-hardness",
                "Hardness",
                s.brush_hardness,
                0.0..=1.0,
                format!("{:.0}%", s.brush_hardness * 100.0),
                0.45,
                |s, v| s.brush_hardness = v,
            ))
            .child(tool_param_capsule(
                k,
                "sl-brush-opacity",
                "Flow / Opacity",
                s.brush_opacity,
                0.05..=1.0,
                format!("{:.0}%", s.brush_opacity * 100.0),
                0.85,
                |s, v| s.brush_opacity = v,
            ));
    }
    if let Some(auto) = crate::masks_ui::auto_mask_brush_controls(s, k) {
        body = body.child(auto);
    }

    let badge = text(format!("{}/{MAX_MASKS_PER_LAYER}", layer.masks.len()))
        .font(ty::mono_compact(k))
        .color(k.c.text_faint);

    collapsible_section_card(
        k,
        "sec-combine-masks",
        "Combine Masks",
        s.masks_open,
        !layer.masks.is_empty(),
        |s| s.masks_open = !s.masks_open,
        s.hovered_info,
        InfoTip {
            title: "Composable Boolean Masks",
            shortcut: Some("M / ⌥M"),
            description: "Combines up to 4 mask shapes per layer using Add, Subtract, and Intersect operators with per-mask inversion and feathering.",
            cli_key: "layers[].masks[]  ·  MCP: darkrune_edit_layers",
            tier: "Tier 1 · Masking",
        },
        Some(badge),
        body,
    )
}

/// 3. LOCAL ADJUSTMENTS Card for the active layer (Tier 0 primary 5 + Tier 1 Color & Detail 6).
pub(crate) fn local_adjustments_card(s: &AppState, k: &Kit, layer_idx: usize) -> El {
    let adj = s.recipe.layers[layer_idx].adjustments;
    let neutral = adj.is_neutral();
    let adv_mod = usize::from(adj.brightness.abs() > 0.005)
        + usize::from(adj.tint.abs() > 0.005)
        + usize::from(adj.saturation.abs() > 0.005)
        + usize::from(adj.clarity.abs() > 0.005)
        + usize::from(adj.dehaze.abs() > 0.005)
        + usize::from(adj.sharpen.abs() > 0.005);

    let mut controls = col()
        .w_full()
        .gap(space::ROW_GAP)
        .child(develop_slider_inner(
            k,
            format!("sl-loc-exp-{layer_idx}"),
            "Exposure",
            None,
            adj.exposure,
            -4.0..=4.0,
            format!("{:+.2} EV", adj.exposure),
            0.0,
            true,
            move |rec, v| {
                if let Some(l) = rec.layers.get_mut(layer_idx) {
                    l.adjustments.exposure = v.clamp(-4.0, 4.0);
                }
            },
        ))
        .child(develop_slider_inner(
            k,
            format!("sl-loc-con-{layer_idx}"),
            "Contrast",
            None,
            adj.contrast,
            -1.0..=1.0,
            format!("{:+.0}", adj.contrast * 100.0),
            0.0,
            true,
            move |rec, v| {
                if let Some(l) = rec.layers.get_mut(layer_idx) {
                    l.adjustments.contrast = v.clamp(-1.0, 1.0);
                }
            },
        ))
        .child(develop_slider_inner(
            k,
            format!("sl-loc-hi-{layer_idx}"),
            "Highlights",
            None,
            adj.highlights,
            -1.0..=1.0,
            format!("{:+.0}", adj.highlights * 100.0),
            0.0,
            true,
            move |rec, v| {
                if let Some(l) = rec.layers.get_mut(layer_idx) {
                    l.adjustments.highlights = v.clamp(-1.0, 1.0);
                }
            },
        ))
        .child(develop_slider_inner(
            k,
            format!("sl-loc-sh-{layer_idx}"),
            "Shadows",
            None,
            adj.shadows,
            -1.0..=1.0,
            format!("{:+.0}", adj.shadows * 100.0),
            0.0,
            true,
            move |rec, v| {
                if let Some(l) = rec.layers.get_mut(layer_idx) {
                    l.adjustments.shadows = v.clamp(-1.0, 1.0);
                }
            },
        ))
        .child(develop_slider_inner(
            k,
            format!("sl-loc-temp-{layer_idx}"),
            "Temp",
            None,
            adj.temperature,
            -1.0..=1.0,
            format!("{:+.0}", adj.temperature * 100.0),
            0.0,
            true,
            move |rec, v| {
                if let Some(l) = rec.layers.get_mut(layer_idx) {
                    l.adjustments.temperature = v.clamp(-1.0, 1.0);
                }
            },
        ))
        .child(advanced_disclosure_row(
            k,
            "adv-local-adj-more",
            "Color & Detail",
            s.local_adj_advanced_open,
            adv_mod,
            6,
            |s| s.local_adj_advanced_open = !s.local_adj_advanced_open,
        ));

    if s.local_adj_advanced_open {
        controls = controls
            .child(develop_slider_inner(
                k,
                format!("sl-loc-bri-{layer_idx}"),
                "Brightness",
                None,
                adj.brightness,
                -1.0..=1.0,
                format!("{:+.0}", adj.brightness * 100.0),
                0.0,
                true,
                move |rec, v| {
                    if let Some(l) = rec.layers.get_mut(layer_idx) {
                        l.adjustments.brightness = v.clamp(-1.0, 1.0);
                    }
                },
            ))
            .child(develop_slider_inner(
                k,
                format!("sl-loc-tint-{layer_idx}"),
                "Tint",
                None,
                adj.tint,
                -1.0..=1.0,
                format!("{:+.0}", adj.tint * 100.0),
                0.0,
                true,
                move |rec, v| {
                    if let Some(l) = rec.layers.get_mut(layer_idx) {
                        l.adjustments.tint = v.clamp(-1.0, 1.0);
                    }
                },
            ))
            .child(develop_slider_inner(
                k,
                format!("sl-loc-sat-{layer_idx}"),
                "Saturation",
                None,
                adj.saturation,
                -1.0..=1.0,
                format!("{:+.0}", adj.saturation * 100.0),
                0.0,
                true,
                move |rec, v| {
                    if let Some(l) = rec.layers.get_mut(layer_idx) {
                        l.adjustments.saturation = v.clamp(-1.0, 1.0);
                    }
                },
            ))
            .child(develop_slider_inner(
                k,
                format!("sl-loc-clr-{layer_idx}"),
                "Clarity",
                None,
                adj.clarity,
                -1.0..=1.0,
                format!("{:+.0}", adj.clarity * 100.0),
                0.0,
                true,
                move |rec, v| {
                    if let Some(l) = rec.layers.get_mut(layer_idx) {
                        l.adjustments.clarity = v.clamp(-1.0, 1.0);
                    }
                },
            ))
            .child(develop_slider_inner(
                k,
                format!("sl-loc-dhz-{layer_idx}"),
                "Dehaze",
                None,
                adj.dehaze,
                -1.0..=1.0,
                format!("{:+.0}", adj.dehaze * 100.0),
                0.0,
                true,
                move |rec, v| {
                    if let Some(l) = rec.layers.get_mut(layer_idx) {
                        l.adjustments.dehaze = v.clamp(-1.0, 1.0);
                    }
                },
            ))
            .child(develop_slider_inner(
                k,
                format!("sl-loc-shp-{layer_idx}"),
                "Sharpen",
                None,
                adj.sharpen,
                0.0..=1.0,
                format!("{:.0}", adj.sharpen * 100.0),
                0.0,
                true,
                move |rec, v| {
                    if let Some(l) = rec.layers.get_mut(layer_idx) {
                        l.adjustments.sharpen = v.clamp(0.0, 1.0);
                    }
                },
            ));
    }

    let reset = mini_reset_btn(k, "Reset Local Adjustments", neutral, |s, tx| {
        s.reset_active_layer_adjustments_tx(tx);
    });

    collapsible_section_card(
        k,
        "sec-local-adj",
        "Local Adjustments",
        s.local_adj_open,
        !neutral,
        |s| s.local_adj_open = !s.local_adj_open,
        s.hovered_info,
        InfoTip {
            title: "Per-Layer Local Adjustments",
            shortcut: None,
            description: "Blends Exposure, Contrast, Highlights, Shadows, Temperature, and Color/Detail selectively through the active layer's combined mask.",
            cli_key: "layers[].adjustments.*  ·  MCP: darkrune_edit_layers",
            tier: "Tier 0 · Local Grade",
        },
        Some(reset),
        controls,
    )
}

/// HEAL & CLONE Card: mode selector (`Heal (Q)` | `Clone (S)`), Radius/Feather at Tier 0,
/// Opacity + Clear Spots in Tier 1, and active spot list.
pub(crate) fn heal_clone_card(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let spot_count = s.recipe.heal_spots.len();
    let heal_active = s.active_tool == CanvasTool::Heal;
    let clone_active = s.active_tool == CanvasTool::Clone;

    let mode_row = row()
        .key("heal-mode-row")
        .role("radiogroup")
        .label("Heal and Clone tool mode")
        .w_full()
        .gap(space::PILL_GAP)
        .child(crop_pill_btn(
            k,
            "tool-heal-mode",
            "radio",
            "Spot Heal tool (Q)",
            "Heal (Q)",
            size::PILL_H,
            heal_active,
            k.c.text_muted,
            |s, tx| {
                let next = if s.active_tool == CanvasTool::Heal {
                    CanvasTool::Hand
                } else {
                    CanvasTool::Heal
                };
                s.set_canvas_tool_tx(next, tx);
            },
        ))
        .child(crop_pill_btn(
            k,
            "tool-clone-mode",
            "radio",
            "Clone Stamp tool (S)",
            "Clone (S)",
            size::PILL_H,
            clone_active,
            k.c.text_muted,
            |s, tx| {
                let next = if s.active_tool == CanvasTool::Clone {
                    CanvasTool::Hand
                } else {
                    CanvasTool::Clone
                };
                s.set_canvas_tool_tx(next, tx);
            },
        ));

    let heal_adv_mod = usize::from((s.heal_opacity - 1.0).abs() > 0.01);
    let mut body = col()
        .w_full()
        .gap(space::ROW_GAP)
        .child(mode_row)
        .child(tool_param_capsule(
            k,
            "sl-heal-radius",
            "Radius",
            s.heal_radius,
            0.005..=0.15,
            format!("{:.1}%", s.heal_radius * 100.0),
            0.032,
            |s, v| s.heal_radius = v,
        ))
        .child(tool_param_capsule(
            k,
            "sl-heal-feather",
            "Feather",
            s.heal_feather,
            0.0..=1.0,
            format!("{:.0}%", s.heal_feather * 100.0),
            0.42,
            |s, v| s.heal_feather = v,
        ))
        .child(crate::assist_ui::dust_row(s, k));

    if !s.recipe.heal_spots.is_empty() {
        let mut list = col().w_full().gap(space::XS);
        for (idx, spot) in s.recipe.heal_spots.iter().enumerate() {
            let dot_col = match spot.mode {
                HealMode::Heal => color::heal_target_ring(),
                HealMode::Clone => color::clone_target_ring(),
            };
            list = list.child(
                row()
                    .key(format!("heal-spot-row-{idx}"))
                    .w_full()
                    .min_h(32.0)
                    .px(space::MD)
                    .py(space::XS)
                    .items_center()
                    .justify_between()
                    .radius(theme.control_radius)
                    .continuous_corners()
                    .fill(theme.recessed_bg)
                    .border(border::HAIRLINE, theme.divider)
                    .mark(MARK_FLAT)
                    .child(
                        row()
                            .items_center()
                            .gap(space::SM)
                            .child(
                                el().size(size::CHANNEL_DOT, size::CHANNEL_DOT)
                                    .radius(radius::circle(size::CHANNEL_DOT))
                                    .fill(dot_col)
                                    .mark(MARK_FLAT)
                                    .a11y_hidden(),
                            )
                            .child(
                                text(format!(
                                    "#{} {} ({:.0}%, {:.0}%)",
                                    idx + 1,
                                    spot.mode.label(),
                                    spot.target[0] * 100.0,
                                    spot.target[1] * 100.0
                                ))
                                .font(ty::mono_micro(k))
                                .color(theme.ink_muted),
                            ),
                    )
                    .child(
                        StudioIconButton::new(&icons::CLOSE, format!("Remove spot #{}", idx + 1))
                            .variant(StudioButtonVariant::Ghost)
                            .size_pt(22.0, 11.0)
                            .on_press_tx(move |s: &mut AppState, tx| {
                                s.remove_heal_spot_tx(idx, tx);
                            })
                            .build(theme),
                    ),
            );
        }
        body = body.child(list);
    }

    body = body.child(advanced_disclosure_row(
        k,
        "adv-heal-edge",
        "Opacity & Actions",
        s.heal_advanced_open,
        heal_adv_mod,
        2,
        |s| s.heal_advanced_open = !s.heal_advanced_open,
    ));

    if s.heal_advanced_open {
        body = body
            .child(tool_param_capsule(
                k,
                "sl-heal-opacity",
                "Opacity",
                s.heal_opacity,
                0.05..=1.0,
                format!("{:.0}%", s.heal_opacity * 100.0),
                1.0,
                |s, v| s.heal_opacity = v,
            ))
            .child(
                row().w_full().justify_end().child(
                    StudioButton::new("Clear Spots")
                        .variant(StudioButtonVariant::Ghost)
                        .compact(true)
                        .disabled(spot_count == 0)
                        .on_press_tx(|s: &mut AppState, tx| s.clear_heal_spots_tx(tx))
                        .build(theme),
                ),
            );
    }

    let badge = text(format!("{spot_count}/{MAX_HEAL_SPOTS}"))
        .font(ty::mono_compact(k))
        .color(theme.ink_faint);

    collapsible_section_card(
        k,
        "sec-heal-clone",
        "Heal & Clone",
        s.heal_open,
        spot_count > 0,
        |s| s.heal_open = !s.heal_open,
        s.hovered_info,
        InfoTip {
            title: "Spot Heal & Clone Stamp",
            shortcut: Some("Q / S"),
            description: "Non-destructive blemish removal and patch cloning. Click photo to place a spot, drag to aim the source patch, press Esc for Hand.",
            cli_key: "heal_spots[]  ·  MCP: darkrune_edit_layers",
            tier: "Tier 1 · Retouch",
        },
        Some(badge),
        body,
    )
}
