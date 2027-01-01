//! Darkrune — Anomaly OpenCode-styled, Apple macOS HIG-compliant GPU-accelerated
//! Capture One / Lightroom darkroom built on Rune.
//!
//! Run interactively:
//!   cargo run -p darkrune --release
//!
//! Render headless verification snapshots:
//!   ./target/release/darkrune --chrome --snap darkroom.png --scene editorial
//!   ./target/release/darkrune --chrome --snap crop.png --scene crop
//!   ./target/release/darkrune --chrome --snap levels.png --scene levels
//!   ./target/release/darkrune --chrome --snap bw.png --scene bw
//!   ./target/release/darkrune --chrome --snap warnings.png --scene warnings

mod albums_view;
mod app_icon;
mod assist_ui;
mod backdrop_cache;
mod browser;
mod capsule_slider;
mod color_probe;
mod color_wheel_tex;
mod command_palette;
mod composition_ui;
mod compositor;
mod context_menu;
mod creative_stack_ui;
mod drop_off_ui;
mod export_output_view;
mod export_view;
mod filmstrip;
mod frame_stats;
mod info_popover;
mod layers_panel;
mod lifecycle;
mod list_view;
mod look_gallery_ui;
mod masks_ui;
mod mcp_bridge;
mod menu;
mod metadata_view;
mod normalize_ui;
mod photo_light;
mod pickers_ui;
mod power;
mod proof_ui;
mod scroller;
mod session_templates_ui;
mod settings_view;
mod shortcuts_export;
mod similar;
mod slideshow;
mod smart_ui;
mod state;
mod state_settings;
mod studio_panel;
mod styles_interop;
mod toast_view;
mod tokens;
mod tool_presets_ui;
mod toolbar;
mod ui;
mod updater;
mod widgets;
mod window_placement;
mod workspace_actions;
mod workspace_cards;
mod workspace_edit_ui;
mod workspace_state;
mod workspace_toolbar_ui;

#[cfg(test)]
mod a11y_tests;

use darkrune_core::{
    AdjustmentLayer, ClarityMethod, ColorTag, ColorWheel, CompositionGrid, CropAspect, CullFlag,
    CustomButtonAction, CustomButtonSpec, CustomPanelItem, CustomPanelSpec, FilmCurve,
    FilmNegativeParams, GrainType, HealMode, HealSpot, HslBand, InspectorSide, LayerMaskItem,
    LocalAdjustments, MaskCombineOp, MaskShape, ProcessingMode, PromptBox, PromptPoint, ToneCurves,
    ToolCardId, UserStyle, VignetteMethod, WbPreset, WorkspaceIconId, auto_levels,
};
use darkrune_decode::{ExportColorSpace, WatermarkPosition};
use rune::{
    Anim, App, AppSpec, CloseResponse, Color, Cursor, Cx, Drag, El, Key, KeyEvent, LineCap,
    MacColorSpace, MacWindowOptions, MagnifyEvent, Mods, Phase, PointerEvent, PrewarmEffects,
    RotateEvent, Shape, Spring, SurfaceFit, Titlebar, Transition, Tx, WheelEvent, col, effect, el,
    row, text,
};
use rune_kit::{Kit, TooltipAppearance, TooltipStyle};

use crate::browser::grid_browser_view;
use crate::compositor::DarkroomCompositor;
use crate::export_view::export_view;
use crate::filmstrip::filmstrip_bar;
use crate::menu::{
    build_menu_items, trigger_export_dialog, trigger_open_dialog, trigger_open_folder,
};
use crate::settings_view::settings_view;
use crate::state::{
    ActivePickerKind, AppState, CanvasTool, ColorBalanceView, ColorEditorMode, CompareReference,
    CursorColorReadout, CurveChannel, InspectorTab, LevelsChannel, PHOTO_VIEWPORT_MARK,
    PinnedReadout, ProofMargin, RailResizeState, SettingsSection, ShortcutAction, SpeedEditParam,
    WorkspaceMode,
};
use crate::tokens::{DialogSize, border, color, radius, size, space, ty};
use crate::toolbar::{overlays_popover_overlay, top_toolbar};
use crate::ui::lighting::{MARK_OVERLAY, MARK_VIEWPORT_HUD};
use crate::ui::{
    AmbientLightingMode, SliderStyle, StudioButton, StudioButtonVariant, StudioKeycap, StudioTheme,
    ThemeMode, studio_v_divider,
};
use crate::widgets::{floating_info_popover, right_inspector_with_key};

/// Compact high-contrast dual-theme pill for active viewer diagnostics (`Clipping`, `Focus Mask`, `Crop`).
fn diagnostic_hud_pill(k: &Kit, key: &'static str, label: &'static str, fg: Color) -> El {
    let theme = tokens::active_theme();
    StudioTheme::apply_shadows(
        el().key(key)
            .px(space::MD)
            .py(space::TINY)
            .radius(theme.pill_radius)
            .continuous_corners()
            .fill(color::hud_surface_strong(k))
            .border(border::HAIRLINE, fg)
            .child(text(label).font(ty::badge_label(k)).color(fg)),
        &theme.pill_shadows,
    )
}

/// Returns `true` when the photo viewport renders overlays (pinned readout markers, crop /
/// straighten / keystone guides, or gradient / heal / AI Select vector guides) whose screen
/// coordinates depend on `viewport_rect_pts`.
fn has_viewport_guides_or_pins(s: &AppState) -> bool {
    if !s.pinned_readouts.is_empty() || s.camera.crop_mode {
        return true;
    }
    if s.active_tab == InspectorTab::Crop
        && (s.recipe.geometry.straighten_deg.abs() > 1e-4
            || s.recipe.geometry.keystone_vertical.abs() > 1e-4
            || s.recipe.geometry.keystone_horizontal.abs() > 1e-4)
    {
        return true;
    }
    let show_layer_guides = s.active_tab == InspectorTab::Layers
        || matches!(
            s.active_tool,
            CanvasTool::LinearGradient | CanvasTool::RadialGradient
        );
    let has_gradient_guide = show_layer_guides
        && s.active_layer_index
            .and_then(|i| s.recipe.layers.get(i))
            .is_some_and(|l| {
                l.masks.iter().any(|m| {
                    m.enabled
                        && matches!(
                            m.shape,
                            MaskShape::LinearGradient { .. } | MaskShape::RadialGradient { .. }
                        )
                })
            });
    let show_heal_guides = !s.recipe.heal_spots.is_empty()
        && (s.active_tab == InspectorTab::Layers
            || matches!(s.active_tool, CanvasTool::Heal | CanvasTool::Clone));
    let show_ai_guides = s.active_tool == CanvasTool::AiSelect
        && (!s.ai_select_points.is_empty()
            || s.ai_select_bbox_preview.is_some()
            || s.ai_select_bbox.is_some());
    has_gradient_guide || show_heal_guides || show_ai_guides
}

/// Central color-accurate GPU photo viewport surrounded by opaque neutral `#121212` matte
/// (`k.c.page`), strictly obeying Apple HIG's rule against vibrancy/translucency behind
/// color-critical canvases.
fn photo_viewport(s: &AppState, k: &Kit) -> El {
    let cursor = if s.active_picker_kind().is_some()
        || s.camera.crop_mode
        || s.active_tool.is_retouch_or_mask()
    {
        Cursor::Crosshair
    } else if s.speed_edit.is_some() {
        Cursor::ResizeEw
    } else if s.camera.zoom > 1.01 {
        Cursor::Grab
    } else {
        Cursor::Default
    };

    let gpu_slot = effect(PHOTO_VIEWPORT_MARK)
        .key("photo-gpu-slot")
        .w_full()
        .h_full()
        .cursor(cursor)
        .on_layout_tx(|s: &mut AppState, rect, tx| {
            let prev = s.viewport_rect_pts;
            let next = [rect[2], rect[3]];
            let resized = (next[0] - prev[0]).abs() >= 0.5 || (next[1] - prev[1]).abs() >= 0.5;
            s.viewport_rect_pts = next;
            s.viewport_scale = tx.scale();
            if !resized || !has_viewport_guides_or_pins(s) {
                tx.live_only();
            }
        })
        .on_pointer_move_local(|s: &mut AppState, p: PointerEvent, tx| {
            s.update_viewport_cursor(p.x, p.y);
            let readout_changed = s.update_cursor_readout_changed(p.x, p.y);
            let loupe_changed = if s.camera.loupe_enabled {
                s.update_loupe_uv_changed(p.x, p.y)
            } else {
                false
            };
            if !readout_changed && !loupe_changed {
                tx.live_only();
            }
        })
        .on_hover_change(|s: &mut AppState, inside, tx| {
            if !inside {
                s.clear_viewport_cursor_hover();
                if s.cursor_readout.take().is_some() {
                    s.bump_cursor_rev();
                } else {
                    tx.live_only();
                }
            } else {
                tx.live_only();
            }
        })
        .on_secondary_press_local(|s: &mut AppState, p: PointerEvent, tx: &mut Tx| {
            context_menu::show_canvas_menu(s, p.window(), Some((p.x, p.y)), tx);
        })
        .on_magnify(|s: &mut AppState, ev: MagnifyEvent, tx| {
            let anchor = s.viewport_local_to_uv(ev.x, ev.y);
            let factor = (1.0 + ev.delta).clamp(0.5, 2.0);
            s.apply_continuous_zoom_at_tx(factor, anchor, ev.phase, ev.wheel, tx);
            true
        })
        .on_rotate(|s: &mut AppState, ev: RotateEvent, _| {
            s.camera.rotation_deg = (s.camera.rotation_deg + ev.degrees).clamp(-180.0, 180.0);
            true
        })
        .on_smart_magnify(|s: &mut AppState, x, y, tx| {
            let anchor = s.viewport_local_to_uv(x, y);
            s.toggle_double_click_zoom_at_tx(anchor, tx);
            true
        })
        .on_wheel(|s: &mut AppState, ev: WheelEvent, tx| {
            if s.speed_edit.is_some() {
                if s.scrub_speed_edit(ev.dy * 0.008) {
                    tx.instant();
                }
                return true;
            }
            if ev.mods.cmd || ev.mods.ctrl {
                let anchor = s.viewport_local_to_uv(ev.x, ev.y);
                let factor = (1.0 + ev.dy * 0.005).clamp(0.8, 1.25);
                s.apply_continuous_zoom_at_tx(factor, anchor, ev.phase, !ev.precise, tx);
            } else if s.camera.zoom > 1.01 {
                s.camera.pan_by(ev.dx * 0.0025, ev.dy * 0.0025);
            } else {
                return false;
            }
            true
        })
        .on_drag(|s: &mut AppState, d: &mut Drag, tx| {
            if s.normalize.picker.is_some() {
                if matches!(d.phase, Phase::Down) {
                    s.pick_normalize_at_viewport_tx(d.x, d.y, tx);
                }
                return;
            }
            if s.smart.levels_picker.is_some() {
                if matches!(d.phase, Phase::Down) {
                    s.pick_levels_at_viewport_tx(d.x, d.y, tx);
                }
                return;
            }
            if s.pickers.armed.is_some() {
                if matches!(d.phase, Phase::Down) {
                    s.pick_wave3_at_viewport_tx(d.x, d.y, tx);
                }
                return;
            }
            if s.wb_eyedropper_active {
                if matches!(d.phase, Phase::Down) {
                    s.pick_wb_at_viewport_tx(d.x, d.y, tx);
                }
                return;
            }
            if s.film_base_picker_active {
                if matches!(d.phase, Phase::Down) {
                    s.pick_film_base_at_viewport_tx(d.x, d.y, tx);
                }
                return;
            }
            if s.color_slice_picker_active {
                if matches!(d.phase, Phase::Down) {
                    s.pick_color_slice_at_viewport_tx(d.x, d.y, tx);
                }
                return;
            }
            if s.skin_picker_active {
                if matches!(d.phase, Phase::Down) {
                    s.pick_skin_tone_at_viewport_tx(d.x, d.y, tx);
                }
                return;
            }
            if s.readout_picker_active {
                if matches!(d.phase, Phase::Down) {
                    s.pin_color_readout_at_viewport_tx(d.x, d.y, tx);
                }
                return;
            }

            if s.speed_edit.is_some() {
                match d.phase {
                    Phase::Down => s.last_drag_pos = Some((d.x, d.y)),
                    Phase::Move => {
                        if let Some((lx, _)) = s.last_drag_pos {
                            let dx = d.x - lx;
                            if s.scrub_speed_edit(dx * 0.004) {
                                tx.instant();
                            }
                        }
                        s.last_drag_pos = Some((d.x, d.y));
                    }
                    Phase::Up => {
                        s.last_drag_pos = None;
                    }
                }
                return;
            }

            if s.camera.crop_mode {
                match d.phase {
                    Phase::Down => s.begin_crop_drag(d.x, d.y, d.w, d.h),
                    Phase::Move => {
                        s.update_crop_drag(d.x, d.y, d.w, d.h);
                        tx.instant();
                    }
                    Phase::Up => s.end_crop_drag_tx(tx),
                }
                return;
            }

            if s.active_tool.is_retouch_or_mask() {
                match d.phase {
                    Phase::Down => {
                        s.begin_canvas_tool_drag(d.x, d.y);
                        tx.instant();
                    }
                    Phase::Move => {
                        s.update_canvas_tool_drag(d.x, d.y);
                        tx.instant();
                    }
                    Phase::Up => s.end_canvas_tool_drag_tx(tx),
                }
                return;
            }

            match d.phase {
                Phase::Down => {
                    let on_split_handle = s.camera.split_compare
                        && d.w > 1.0
                        && ((d.x / d.w).clamp(0.05, 0.95) - s.camera.split_pos).abs() < 0.08;
                    if d.clicks >= 2 && !on_split_handle {
                        let anchor = if d.w > 1.0 && d.h > 1.0 {
                            let uv = [(d.x / d.w).clamp(0.0, 1.0), (d.y / d.h).clamp(0.0, 1.0)];
                            s.record_viewport_cursor_uv(uv);
                            uv
                        } else {
                            s.viewport_local_to_uv(d.x, d.y)
                        };
                        s.toggle_double_click_zoom_at_tx(anchor, tx);
                        s.last_drag_pos = None;
                        return;
                    }
                    s.last_drag_pos = Some((d.x, d.y));
                    if on_split_handle {
                        s.camera.split_pos = (d.x / d.w).clamp(0.05, 0.95);
                    }
                }
                Phase::Move => {
                    if s.camera.split_compare && d.w > 1.0 && s.camera.zoom <= 1.02 {
                        s.camera.split_pos = (d.x / d.w).clamp(0.05, 0.95);
                    } else if s.camera.zoom > 1.01
                        && let Some((lx, ly)) = s.last_drag_pos
                    {
                        let dx = (d.x - lx) / d.w.max(1.0) * 2.0;
                        let dy = (d.y - ly) / d.h.max(1.0) * 2.0;
                        s.camera.pan_by(dx, dy);
                    }
                    if s.last_drag_pos.is_some() {
                        s.last_drag_pos = Some((d.x, d.y));
                    }
                }
                Phase::Up => {
                    s.last_drag_pos = None;
                }
            }
        });

    let theme = tokens::active_theme();
    let mat_pad = s.proof_margin.extra_padding_pts();
    let mat_fill = match s.proof_margin {
        ProofMargin::Compact => theme.viewport_mat_bg,
        ProofMargin::Studio => theme.proof_margin_studio,
        ProofMargin::Exhibition => theme.proof_margin_exhibition,
    };
    let stage_child = if mat_pad > 0.0 {
        el().key("proof-margin-frame")
            .w_full()
            .h_full()
            .fill(theme.viewport_mat_bg)
            .border(border::HAIRLINE, theme.border_strong)
            .child(gpu_slot)
    } else {
        gpu_slot
    };

    let mut container = el()
        .key("viewport-container")
        .grow(1.0)
        .w_full()
        .min_h(0.0)
        .padding(mat_pad)
        .fill(mat_fill)
        .border(
            if s.drop_hover {
                border::DROP_TARGET
            } else {
                border::NONE
            },
            if s.drop_hover {
                k.c.border_focus
            } else {
                Color::TRANSPARENT
            },
        )
        .accepts_files(|p| p.is_dir() || darkrune_decode::raw::is_supported_photo(p))
        .on_drop_hover_within(|s: &mut AppState, over, _| {
            s.drop_hover = over;
        })
        .on_drop_files(|s: &mut AppState, files, tx| {
            s.drop_hover = false;
            if let Some(first) = files.first() {
                if first.is_dir() {
                    s.open_folder_tx(first.clone(), tx);
                } else {
                    s.open_image_path_tx(first.clone(), tx);
                }
            }
        })
        .child(stage_child);

    if s.camera.split_compare {
        let before_pill = StudioTheme::apply_shadows(
            el().key("hud-before")
                .pin(Some(space::HUD_X), Some(space::HUD_Y), None, None)
                .px(space::LG)
                .py(space::XS)
                .radius(theme.pill_radius)
                .continuous_corners()
                .fill(color::hud_surface_strong(k))
                .border(border::HAIRLINE, theme.hud_border)
                .child(
                    text("Before")
                        .font(ty::group_label(k))
                        .color(theme.ink_muted),
                ),
            &theme.pill_shadows,
        );
        let after_pill = StudioTheme::apply_shadows(
            el().key("hud-after")
                .pin(None, Some(space::HUD_Y), Some(space::HUD_X), None)
                .px(space::LG)
                .py(space::XS)
                .radius(theme.pill_radius)
                .continuous_corners()
                .fill(color::hud_surface_strong(k))
                .border(border::HAIRLINE, theme.accent.alpha(0.5))
                .child(text("After").font(ty::group_label(k)).color(theme.accent)),
            &theme.pill_shadows,
        );
        container = container
            .child(before_pill.mark(MARK_VIEWPORT_HUD))
            .child(after_pill.mark(MARK_VIEWPORT_HUD));
    }

    if s.camera.exposure_warning
        || s.camera.soft_proof.is_active()
        || s.camera.focus_mask
        || s.camera.crop_mode
        || s.camera.view_color_range >= 0
        || s.camera.loupe_enabled
        || s.camera.mask_overlay_mode != 0
        || s.active_tool.is_retouch_or_mask()
        || s.recipe.processing_mode == ProcessingMode::FilmNegative
        || s.compare_reference.is_some()
    {
        let mut diag_row = row()
            .key("hud-diagnostics")
            .pin(
                Some(space::HUD_X),
                Some(if s.camera.split_compare {
                    space::HUD_BELOW_SPLIT
                } else {
                    space::HUD_Y
                }),
                None,
                None,
            )
            .items_center()
            .gap(space::SM);
        if s.compare_reference.is_some() {
            diag_row = diag_row.child(diagnostic_hud_pill(
                k,
                "hud-candidate",
                "Candidate",
                theme.ink,
            ));
        }
        if s.recipe.processing_mode == ProcessingMode::FilmNegative {
            diag_row = diag_row.child(diagnostic_hud_pill(
                k,
                "hud-film-negative",
                "Film Negative",
                color::film_negative_accent(),
            ));
        }
        if s.camera.mask_overlay_mode == 1 {
            diag_row = diag_row.child(diagnostic_hud_pill(
                k,
                "hud-mask-red",
                "Mask: Red (M)",
                color::mask_overlay_red(),
            ));
        } else if s.camera.mask_overlay_mode == 2 {
            diag_row = diag_row.child(diagnostic_hud_pill(
                k,
                "hud-mask-gray",
                "Mask: Gray (⌥M)",
                color::mask_overlay_gray(),
            ));
        }
        if s.active_tool.is_retouch_or_mask() {
            diag_row = diag_row.child(diagnostic_hud_pill(
                k,
                "hud-canvas-tool",
                s.active_tool.hud_badge(),
                color::mask_guide_primary(),
            ));
        }
        if s.camera.loupe_enabled {
            diag_row = diag_row.child(diagnostic_hud_pill(
                k,
                "hud-loupe",
                "Loupe 2.5×",
                theme.accent,
            ));
        }
        if s.camera.exposure_warning {
            diag_row = diag_row.child(diagnostic_hud_pill(k, "hud-clip", "Clipping", theme.danger));
        }
        if s.camera.focus_mask {
            diag_row = diag_row.child(diagnostic_hud_pill(
                k,
                "hud-focus",
                "Focus Mask",
                theme.green,
            ));
        }
        if s.camera.crop_mode {
            diag_row = diag_row.child(diagnostic_hud_pill(k, "hud-crop", "Crop", theme.accent));
        }
        if let Some(label) = s.proof_hud_label() {
            diag_row = diag_row.child(diagnostic_hud_pill(k, "hud-proof", label, theme.accent));
        }
        if s.camera.view_color_range >= 0 {
            diag_row = diag_row.child(diagnostic_hud_pill(
                k,
                "hud-color-range",
                "Color Range",
                color::color_range_hud(),
            ));
        }
        container = container.child(diag_row.mark(MARK_VIEWPORT_HUD));
    }

    // Phase 4 vector canvas guides (Linear Gradient 3-line guide, Radial dashed ellipse,
    // and Heal/Clone target -> source circles & dashed connectors).
    if let Some(guides) = canvas_vector_guides(s) {
        container = container.child(guides.mark(MARK_VIEWPORT_HUD));
    }

    // Pinned Color Readout markers (#1..#4) overlaid directly on the photo canvas.
    if !s.pinned_readouts.is_empty() {
        let vw = if s.viewport_rect_pts[0] > 1.0 {
            s.viewport_rect_pts[0]
        } else {
            1024.0
        };
        let vh = if s.viewport_rect_pts[1] > 1.0 {
            s.viewport_rect_pts[1]
        } else {
            784.0
        };
        let sz = size::PIN_MARKER;
        for (idx, pin) in s.pinned_readouts.iter().enumerate() {
            let px = (pin.slot_uv[0] * vw - sz * 0.5)
                .clamp(space::XS, (vw - sz - space::XS).max(space::XS));
            let py = (pin.slot_uv[1] * vh - sz * 0.5)
                .clamp(space::XS, (vh - sz - space::XS).max(space::XS));
            container = container.child(
                row()
                    .key(format!("canvas-pin-marker-{idx}"))
                    .absolute(px, py)
                    .size(sz, sz)
                    .center()
                    .radius(radius::circle(sz))
                    .fill(theme.hud_bg)
                    .border(border::ACTIVE, color::pin_marker_ring())
                    .child(
                        text(format!("{}", idx + 1))
                            .font(ty::mono_micro(k))
                            .color(theme.ink),
                    )
                    .mark(MARK_VIEWPORT_HUD)
                    .a11y_hidden(),
            );
        }
    }

    if let Some(param) = s.speed_edit {
        let pill = StudioTheme::apply_shadows(
            row()
                .key("hud-speed-edit")
                .items_center()
                .gap(space::LG)
                .px(space::XXL)
                .py(space::CONTROL)
                .radius(theme.card_radius)
                .continuous_corners()
                .backdrop_blur(size::HUD_BLUR_STRONG)
                .fill(theme.popover_bg)
                .border(border::HAIRLINE, theme.accent.alpha(0.5))
                .child(
                    StudioKeycap::new(param.key_label())
                        .compact(true)
                        .build(theme),
                )
                .child(
                    text("Speed Edit")
                        .font(ty::group_label(k))
                        .color(theme.ink_muted),
                )
                .child(text("•").font(ty::caption(k)).color(theme.ink_faint))
                .child(
                    text(param.label())
                        .font(ty::control_label_medium(k))
                        .color(theme.ink),
                )
                .child(
                    text(param.format_value(&s.recipe))
                        .font(ty::mono_hud(k))
                        .color(theme.accent),
                )
                .child(
                    text("Drag or scroll")
                        .font(ty::caption(k))
                        .color(theme.ink_faint),
                ),
            &theme.card_shadows,
        );
        container = container.child(
            row()
                .pin(Some(0.0), None, Some(0.0), Some(space::HUD_X))
                .justify_center()
                .mark(MARK_VIEWPORT_HUD)
                .child(pill),
        );
    } else if s.active_picker_kind().is_some() {
        let (badge, hint) = if let Some(hud) = s.normalize_picker_hud() {
            hud
        } else if let Some(hud) = s.pickers_hud() {
            hud
        } else if let Some(white) = s.smart.levels_picker {
            (
                if white {
                    "Levels White Point"
                } else {
                    "Levels Black Point"
                },
                "Click the photo to set the Levels point  •  Esc to cancel".to_owned(),
            )
        } else if s.wb_eyedropper_active {
            (
                "WB Eyedropper",
                "Click neutral gray on photo  •  Esc to cancel".to_owned(),
            )
        } else if s.film_base_picker_active {
            (
                "Film Base Picker",
                "Click unexposed orange film border on photo  •  Esc to cancel".to_owned(),
            )
        } else if s.color_slice_picker_active {
            (
                "Color Picker",
                format!(
                    "Click a color on photo for Slice {}  •  Esc to cancel",
                    s.selected_color_slice + 1
                ),
            )
        } else if s.skin_picker_active {
            (
                "Skin Tone Picker",
                "Click skin on photo to sample target  •  Esc to cancel".to_owned(),
            )
        } else {
            (
                "Pin Readout",
                "Click photo to pin live RGB/Lab marker (#1–#4)  •  Esc to cancel".to_owned(),
            )
        };
        let pill = StudioTheme::apply_shadows(
            row()
                .key("hud-wb-picker")
                .items_center()
                .gap(space::MD)
                .px(space::XXL)
                .py(space::CONTROL)
                .radius(theme.card_radius)
                .continuous_corners()
                .backdrop_blur(size::HUD_BLUR_STRONG)
                .fill(theme.popover_bg)
                .border(border::HAIRLINE, theme.accent.alpha(0.5))
                .child(text(badge).font(ty::group_label(k)).color(theme.accent))
                .child(text(hint).font(ty::control_label(k)).color(theme.ink_muted)),
            &theme.card_shadows,
        );
        container = container.child(
            row()
                .pin(Some(0.0), None, Some(0.0), Some(space::HUD_X))
                .justify_center()
                .mark(MARK_VIEWPORT_HUD)
                .child(pill),
        );
    } else if s.active_tool == CanvasTool::AiSelect {
        let mode_hint = if s.ai_select_include_mode {
            "Click: +Include  •  ⌥Click: −Exclude  •  ⇧Drag: Box  •  Esc: Done"
        } else {
            "Exclude Mode — Click: −Exclude  •  ⇧Drag: Box  •  Esc: Done"
        };
        let pill = StudioTheme::apply_shadows(
            row()
                .key("hud-ai-select")
                .items_center()
                .gap(space::MD)
                .px(space::XXL)
                .py(space::CONTROL)
                .radius(theme.card_radius)
                .continuous_corners()
                .backdrop_blur(size::HUD_BLUR_STRONG)
                .fill(theme.popover_bg)
                .border(border::HAIRLINE, theme.accent.alpha(0.5))
                .child(
                    text("AI Select")
                        .font(ty::group_label(k))
                        .color(theme.accent),
                )
                .child(
                    text(mode_hint)
                        .font(ty::control_label(k))
                        .color(theme.ink_muted),
                ),
            &theme.card_shadows,
        );
        container = container.child(
            row()
                .pin(Some(0.0), None, Some(0.0), Some(space::HUD_X))
                .justify_center()
                .mark(MARK_VIEWPORT_HUD)
                .child(pill),
        );
    }

    container
}

/// Renders crisp Capture One Pro vector guides directly over the GPU photo viewport:
/// - Linear Gradient: 3 parallel lines (start, center, end feather) + axis & center handles.
/// - Radial Gradient: dashed rotated ellipse + center crosshair.
/// - Interactive AI Select: green `+` positive points, red `−` negative points, dashed bounding box.
/// - Spot Heal & Clone: target circle (orange Heal / cyan Clone) + dashed connector + source circle.
fn canvas_vector_guides(s: &AppState) -> Option<El> {
    let show_layer_guides = s.active_tab == InspectorTab::Layers
        || matches!(
            s.active_tool,
            CanvasTool::LinearGradient | CanvasTool::RadialGradient
        );
    let show_heal_guides = !s.recipe.heal_spots.is_empty()
        && (s.active_tab == InspectorTab::Layers
            || matches!(s.active_tool, CanvasTool::Heal | CanvasTool::Clone));
    let active_bbox = s.ai_select_bbox_preview.or(s.ai_select_bbox);
    let show_ai_guides = s.active_tool == CanvasTool::AiSelect
        && (!s.ai_select_points.is_empty() || active_bbox.is_some());

    let active_layer = if show_layer_guides {
        s.active_layer_index.and_then(|i| s.recipe.layers.get(i))
    } else {
        None
    };

    let has_gradient_guide = active_layer.is_some_and(|l| {
        l.masks.iter().any(|m| {
            m.enabled
                && matches!(
                    m.shape,
                    MaskShape::LinearGradient { .. } | MaskShape::RadialGradient { .. }
                )
        })
    });

    if !has_gradient_guide && !show_heal_guides && !show_ai_guides {
        return None;
    }

    let vw = if s.viewport_rect_pts[0] > 1.0 {
        s.viewport_rect_pts[0]
    } else {
        size::WINDOW_DEFAULT.0 - size::INSPECTOR_W
    };
    let vh = if s.viewport_rect_pts[1] > 1.0 {
        s.viewport_rect_pts[1]
    } else {
        size::WINDOW_DEFAULT.1 - size::TITLEBAR_H - size::STATUS_BAR_H
    };

    let mut shape = Shape::new().view_box(vw, vh);

    if let Some(layer) = active_layer {
        for mask in &layer.masks {
            if !mask.enabled {
                continue;
            }
            match mask.shape {
                MaskShape::LinearGradient { start, end, .. } => {
                    let p0 = s.source_uv_to_viewport_local(start, vw, vh);
                    let p1 = s.source_uv_to_viewport_local(end, vw, vh);
                    let mid = [(p0[0] + p1[0]) * 0.5, (p0[1] + p1[1]) * 0.5];
                    let dx = p1[0] - p0[0];
                    let dy = p1[1] - p0[1];
                    let len = dx.hypot(dy).max(1.0);
                    let px = -dy / len;
                    let py = dx / len;
                    let half_w = (vw.min(vh) * 0.24).clamp(72.0, 220.0);

                    // 3 parallel guide lines (Start, Center, End)
                    for &(anchor, col, stroke_w) in &[
                        (p0, color::mask_guide_feather(), border::REGULAR),
                        (mid, color::mask_guide_primary(), border::ACTIVE),
                        (p1, color::mask_guide_feather(), border::REGULAR),
                    ] {
                        shape = shape.line(
                            [anchor[0] - px * half_w, anchor[1] - py * half_w],
                            [anchor[0] + px * half_w, anchor[1] + py * half_w],
                            stroke_w,
                            LineCap::Round,
                            col,
                        );
                    }
                    // Gradient direction axis + handle dots
                    shape = shape.line(
                        p0,
                        p1,
                        border::REGULAR,
                        LineCap::Round,
                        color::mask_guide_feather(),
                    );
                    for pt in [p0, mid, p1] {
                        let r = 4.0_f32;
                        let mut ring = Vec::with_capacity(13);
                        for i in 0..=12 {
                            let a = (i as f32 / 12.0) * std::f32::consts::TAU;
                            ring.push([pt[0] + a.cos() * r, pt[1] + a.sin() * r]);
                        }
                        shape = shape.stroke(ring, border::ACTIVE, color::mask_guide_primary());
                    }
                }
                MaskShape::RadialGradient {
                    center,
                    radius,
                    angle_deg,
                    ..
                } => {
                    let segs = 40usize;
                    let (sn, cs) = angle_deg.to_radians().sin_cos();
                    let sample_pt = |i: usize| {
                        let a = (i as f32 / segs as f32) * std::f32::consts::TAU;
                        let lx = a.cos() * radius[0];
                        let ly = a.sin() * radius[1];
                        let u = center[0] + lx * cs - ly * sn;
                        let v = center[1] + lx * sn + ly * cs;
                        s.source_uv_to_viewport_local([u, v], vw, vh)
                    };
                    // Dashed ellipse
                    for i in (0..segs).step_by(2) {
                        let a = sample_pt(i);
                        let b = sample_pt(i + 1);
                        shape = shape.line(
                            a,
                            b,
                            border::ACTIVE,
                            LineCap::Round,
                            color::mask_guide_primary(),
                        );
                    }
                    // Center crosshair handle
                    let c = s.source_uv_to_viewport_local(center, vw, vh);
                    let arm = 6.0_f32;
                    shape = shape
                        .line(
                            [c[0] - arm, c[1]],
                            [c[0] + arm, c[1]],
                            border::ACTIVE,
                            LineCap::Round,
                            color::mask_guide_primary(),
                        )
                        .line(
                            [c[0], c[1] - arm],
                            [c[0], c[1] + arm],
                            border::ACTIVE,
                            LineCap::Round,
                            color::mask_guide_primary(),
                        );
                }
                _ => {}
            }
        }
    }

    if show_heal_guides {
        for spot in &s.recipe.heal_spots {
            let t = s.source_uv_to_viewport_local(spot.target, vw, vh);
            let src = s.source_uv_to_viewport_local(spot.source, vw, vh);
            let edge = s.source_uv_to_viewport_local(
                [spot.target[0] + spot.radius, spot.target[1]],
                vw,
                vh,
            );
            let r_pts = (edge[0] - t[0]).hypot(edge[1] - t[1]).clamp(10.0, 120.0);
            let target_col = match spot.mode {
                HealMode::Heal => color::heal_target_ring(),
                HealMode::Clone => color::clone_target_ring(),
            };

            let circle_pts = |c: [f32; 2], r: f32| -> Vec<[f32; 2]> {
                let mut pts = Vec::with_capacity(25);
                for i in 0..=24 {
                    let a = (i as f32 / 24.0) * std::f32::consts::TAU;
                    pts.push([c[0] + a.cos() * r, c[1] + a.sin() * r]);
                }
                pts
            };

            // Target ring + Source ring
            shape = shape
                .stroke(circle_pts(t, r_pts), border::CURVE_ACTIVE, target_col)
                .stroke(
                    circle_pts(src, r_pts),
                    border::REGULAR,
                    color::heal_source_ring(),
                );

            // Dashed connector from source rim -> target rim
            let dx = t[0] - src[0];
            let dy = t[1] - src[1];
            let dist = dx.hypot(dy);
            if dist > r_pts * 2.1 {
                let ux = dx / dist;
                let uy = dy / dist;
                let p_start = [src[0] + ux * r_pts, src[1] + uy * r_pts];
                let p_end = [t[0] - ux * r_pts, t[1] - uy * r_pts];
                let dashes = 7usize;
                for i in (0..dashes).step_by(2) {
                    let t0 = i as f32 / dashes as f32;
                    let t1 = ((i + 1) as f32 / dashes as f32).min(1.0);
                    let a = [
                        p_start[0] + (p_end[0] - p_start[0]) * t0,
                        p_start[1] + (p_end[1] - p_start[1]) * t0,
                    ];
                    let b = [
                        p_start[0] + (p_end[0] - p_start[0]) * t1,
                        p_start[1] + (p_end[1] - p_start[1]) * t1,
                    ];
                    shape = shape.line(
                        a,
                        b,
                        border::REGULAR,
                        LineCap::Round,
                        color::heal_connector_line(),
                    );
                }
            }
        }
    }

    if show_ai_guides {
        // Dashed bounding box (live preview while Shift+Dragging, or committed PromptBox)
        if let Some(bbox) = active_bbox {
            let p00 = s.source_uv_to_viewport_local([bbox.x0, bbox.y0], vw, vh);
            let p10 = s.source_uv_to_viewport_local([bbox.x1, bbox.y0], vw, vh);
            let p11 = s.source_uv_to_viewport_local([bbox.x1, bbox.y1], vw, vh);
            let p01 = s.source_uv_to_viewport_local([bbox.x0, bbox.y1], vw, vh);
            let edges = [(p00, p10), (p10, p11), (p11, p01), (p01, p00)];
            for (a, b) in edges {
                let len = (b[0] - a[0]).hypot(b[1] - a[1]);
                let dashes = ((len / 10.0).ceil() as usize).clamp(4, 32);
                for i in (0..dashes).step_by(2) {
                    let t0 = i as f32 / dashes as f32;
                    let t1 = ((i + 1) as f32 / dashes as f32).min(1.0);
                    let da = [a[0] + (b[0] - a[0]) * t0, a[1] + (b[1] - a[1]) * t0];
                    let db = [a[0] + (b[0] - a[0]) * t1, a[1] + (b[1] - a[1]) * t1];
                    shape = shape.line(
                        da,
                        db,
                        border::CURVE_ACTIVE,
                        LineCap::Round,
                        color::ai_bbox_stroke(),
                    );
                }
            }
            // Crisp corner ticks
            for corner in [p00, p10, p11, p01] {
                let r = 3.5_f32;
                let mut ring = Vec::with_capacity(13);
                for i in 0..=12 {
                    let ang = (i as f32 / 12.0) * std::f32::consts::TAU;
                    ring.push([corner[0] + ang.cos() * r, corner[1] + ang.sin() * r]);
                }
                shape = shape.fill(ring, color::ai_bbox_stroke());
            }
        }

        // Crisp prompt point markers: green `+` dot for positive, red `−` dot for negative
        let white = Color {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 0.96,
        };
        let dark_halo = Color {
            r: 0.02,
            g: 0.02,
            b: 0.02,
            a: 0.72,
        };
        for pt in &s.ai_select_points {
            let c = s.source_uv_to_viewport_local([pt.x, pt.y], vw, vh);
            let fill_col = if pt.positive {
                color::ai_point_positive()
            } else {
                color::ai_point_negative()
            };
            let circle_pts = |radius: f32| -> Vec<[f32; 2]> {
                let mut pts = Vec::with_capacity(21);
                for i in 0..=20 {
                    let ang = (i as f32 / 20.0) * std::f32::consts::TAU;
                    pts.push([c[0] + ang.cos() * radius, c[1] + ang.sin() * radius]);
                }
                pts
            };
            shape = shape
                .fill(circle_pts(9.5), dark_halo)
                .fill(circle_pts(7.5), fill_col)
                .stroke(circle_pts(7.5), border::ACTIVE, white);

            // Centered `+` or `−` glyph
            let arm = 3.6_f32;
            shape = shape.line(
                [c[0] - arm, c[1]],
                [c[0] + arm, c[1]],
                border::CURVE_ACTIVE,
                LineCap::Round,
                white,
            );
            if pt.positive {
                shape = shape.line(
                    [c[0], c[1] - arm],
                    [c[0], c[1] + arm],
                    border::CURVE_ACTIVE,
                    LineCap::Round,
                    white,
                );
            }
        }
    }

    Some(
        el().key("canvas-vector-guides")
            .absolute(0.0, 0.0)
            .size(vw, vh)
            .shape(shape)
            .a11y_hidden(),
    )
}

fn status_divider(theme: &StudioTheme) -> El {
    studio_v_divider(theme, size::DIVIDER_STATUS_H)
}

fn status_key_hint(theme: &StudioTheme, keys: &[&str], label: &'static str) -> El {
    let k = &theme.kit;
    let joined = keys.join("");
    row()
        .items_center()
        .gap(space::XS)
        .child(StudioKeycap::new(joined).compact(true).build(theme))
        .child(text(label).font(ty::caption(k)).color(theme.ink_faint))
}

fn status_bar(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let mono = ty::mono_status(k);

    let zoom_label = if (s.camera.zoom - 1.0).abs() < 0.02 {
        "Zoom Fit".to_owned()
    } else {
        let zoom_pct = (s.camera.zoom * 100.0).round() as i32;
        format!("Zoom {zoom_pct}%")
    };
    let rot_str = if s.camera.rotation_deg.abs() > 0.1 {
        format!("  ·  {:.1}°", s.camera.rotation_deg)
    } else {
        String::new()
    };

    let is_studio = s.is_studio_mode();
    let [disp_w, disp_h] = s.active_display_dims();
    let format_display: String = if is_studio {
        let stripped = s
            .image
            .format_label
            .replace(" • 16-bit Linear FP16", "")
            .replace("16-bit Linear FP16", "");
        let trimmed = stripped.trim().trim_matches('•').trim();
        if trimmed.is_empty() {
            format!("{disp_w}×{disp_h}")
        } else {
            format!("{disp_w}×{disp_h}  ·  {trimmed}")
        }
    } else {
        format!("{disp_w}×{disp_h}  ·  {}", s.image.format_label)
    };
    let mut left = row()
        .items_center()
        .gap(space::MD)
        .min_w(0.0)
        .shrink()
        .child(text(format_display).font(mono).color(theme.ink_muted));

    if let Some(exif) = s.image.exif.as_ref() {
        let mut exif_parts = Vec::with_capacity(3);
        if let Some(cam) = exif.camera_model.as_deref() {
            exif_parts.push(cam.to_owned());
        }
        if let Some(lens) = exif.lens_model.as_deref() {
            exif_parts.push(lens.to_owned());
        }
        let exp = exif.exposure_summary();
        if !exp.is_empty() {
            exif_parts.push(exp);
        }
        if !exif_parts.is_empty() {
            left = left.child(status_divider(theme)).child(
                text(exif_parts.join("  ·  "))
                    .font(mono)
                    .color(theme.ink)
                    .truncate_fade(),
            );
        }
    }

    if let Some(msg) = s.status_message.as_deref()
        && !msg.is_empty()
        && !(is_studio && msg.starts_with("Studio Mode •"))
    {
        left = left.child(status_divider(theme)).child(
            text(msg)
                .font(ty::caption(k))
                .color(theme.ink_muted)
                .truncate_fade(),
        );
    }

    let mut right = row().items_center().gap(space::LG);
    if s.proof_margin != ProofMargin::Compact {
        right = right
            .child(
                row()
                    .key("status-proof-margin")
                    .role("button")
                    .label(format!(
                        "Proof margin: {} (click to cycle)",
                        s.proof_margin.label()
                    ))
                    .help("Click to cycle Proof Margin (⌘⇧M)")
                    .px(space::SM)
                    .h(18.0)
                    .items_center()
                    .radius(theme.thumb_radius)
                    .continuous_corners()
                    .hover(theme.recessed_hover)
                    .mark(crate::ui::lighting::MARK_CONTROL)
                    .child(
                        text(format!("Proof: {}", s.proof_margin.label()))
                            .font(mono)
                            .color(theme.ink),
                    )
                    .on_press(|s: &mut AppState, tx: &mut rune::Tx| s.cycle_proof_margin_tx(tx)),
            )
            .child(status_divider(theme));
    }
    let crop_key = s.shortcuts.display_key(ShortcutAction::Crop);
    let compare_key = s.shortcuts.display_key(ShortcutAction::CompareSplit);
    let mut right = right
        .child(
            row()
                .key("status-zoom-reset")
                .role("button")
                .label(format!("{zoom_label}{rot_str} — click to fit"))
                .help("Click to reset zoom & view rotation (⌘0)")
                .px(space::SM)
                .h(18.0)
                .items_center()
                .radius(theme.thumb_radius)
                .continuous_corners()
                .hover(theme.recessed_hover)
                .mark(crate::ui::lighting::MARK_CONTROL)
                .child(
                    text(format!("{zoom_label}{rot_str}"))
                        .font(mono)
                        .color(theme.ink_muted),
                )
                .on_press(|s: &mut AppState, tx: &mut rune::Tx| {
                    s.reset_zoom_to_fit();
                    s.bump_chrome_rev();
                    s.bump_status_rev();
                    s.sync_window_state(tx);
                }),
        )
        .child(status_divider(theme));
    if !is_studio {
        right = right
            .child(status_key_hint(theme, &["Q"], "Speed Edit"))
            .child(status_key_hint(theme, &[crop_key.as_str()], "Crop"));
    }
    let right = right
        .child(status_key_hint(theme, &[compare_key.as_str()], "Compare"))
        .child(status_key_hint(theme, &["⌘", "Z"], "Undo"));

    row()
        .key("status-bar")
        .role("status")
        .w_full()
        .h(size::STATUS_BAR_H)
        .px(space::XXL)
        .items_center()
        .justify_between()
        .gap(space::XL)
        .fill(theme.chrome_bg)
        .border_sides(
            [border::REGULAR, border::NONE, border::NONE, border::NONE],
            theme.divider,
        )
        .child(left)
        .child(right)
}

fn about_dialog_overlay(k: &Kit, win_size: (f32, f32), app_icon: app_icon::AppIconVariant) -> El {
    let theme = tokens::active_theme();
    let dialog_w = DialogSize::Normal.width(win_size.0).max(280.0);
    let card = StudioTheme::apply_shadows(
        col()
            .key("about-card")
            .role("dialog")
            .label("About Darkrune")
            .w(dialog_w)
            .gap(space::XL)
            .padding(space::MODAL_PAD)
            .radius(theme.card_radius)
            .continuous_corners()
            .fill(theme.card_bg)
            .transition(Transition::scale(0.97))
            .motion(tokens::PANEL_SPRING)
            .modal(true, |s: &mut AppState| s.show_about = false)
            .on_press(|_: &mut AppState| {})
            .child(
                row()
                    .items_center()
                    .gap(space::CARD_GAP)
                    .child(app_icon::brand_icon_el(app_icon, 48.0))
                    .child(
                        col()
                            .gap(space::XXS)
                            .child(
                                text("Darkrune")
                                    .font(ty::dialog_title(k))
                                    .color(theme.ink),
                            )
                            .child(
                                text(app_icon.label())
                                    .font(ty::caption(k))
                                    .color(theme.ink_muted),
                            ),
                    ),
            )
            .child(
                text("GPU-accelerated 16-bit linear FP16 photo darkroom powered by Rune, wgpu, and Custom Studio UI tokens.")
                    .font(ty::dialog_body(k))
                    .color(theme.ink_muted)
                    .wrap(),
            )
            .child(
                row().w_full().justify_end().child(
                    StudioButton::new("Done")
                        .variant(StudioButtonVariant::PrimaryCta)
                        .on_press(|s: &mut AppState| s.show_about = false)
                        .build(theme),
                ),
            ),
        &theme.card_shadows,
    );

    el().key("about-scrim")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .fill(k.c.scrim)
        .center()
        .raise()
        .child(card)
}

fn close_confirm_overlay(k: &Kit, win_size: (f32, f32)) -> El {
    let theme = tokens::active_theme();
    let dialog_w = DialogSize::Normal.width(win_size.0).max(280.0);
    let card = StudioTheme::apply_shadows(
        col()
            .key("close-confirm-card")
            .role("dialog")
            .label("Unsaved adjustments")
            .w(dialog_w)
            .gap(space::XL)
            .padding(space::MODAL_PAD)
            .radius(theme.card_radius)
            .continuous_corners()
            .fill(theme.card_bg)
            .transition(Transition::scale(0.97))
            .motion(tokens::PANEL_SPRING)
            .modal(true, |s: &mut AppState| s.confirm_close = false)
            .on_press(|_: &mut AppState| {})
            .child(
                text("Save adjustments before closing?")
                    .font(ty::dialog_title(k))
                    .color(theme.ink),
            )
            .child(
                text("Your develop adjustments have not been saved to a .darkrune-edit.json sidecar yet.")
                    .font(ty::dialog_body(k))
                    .color(theme.ink_muted)
                    .wrap(),
            )
            .child(
                row()
                    .w_full()
                    .justify_end()
                    .gap(space::MD)
                    .child(
                        StudioButton::new("Cancel")
                            .variant(StudioButtonVariant::Ghost)
                            .on_press(|s: &mut AppState| s.confirm_close = false)
                            .build(theme),
                    )
                    .child(
                        StudioButton::new("Discard")
                            .variant(StudioButtonVariant::Danger)
                            .on_press_tx(|s: &mut AppState, tx| {
                                s.confirm_close = false;
                                s.saved_recipe = s.recipe.clone();
                                s.cancel_all_model_downloads();
                                tx.close_window();
                            })
                            .build(theme),
                    )
                    .child(
                        StudioButton::new("Save Sidecar")
                            .variant(StudioButtonVariant::PrimaryCta)
                            .on_press_tx(|s: &mut AppState, tx| {
                                s.save_sidecar_tx(tx);
                                s.confirm_close = false;
                                s.cancel_all_model_downloads();
                                tx.close_window();
                            })
                            .build(theme),
                    ),
            ),
        &theme.card_shadows,
    );

    el().key("close-scrim")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .fill(k.c.scrim)
        .center()
        .raise()
        .child(card)
}

fn handle_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if slideshow::handle_key(s, ev, tx) {
        return true;
    }
    let cmd = ev.mods.cmd || ev.mods.ctrl;
    if (cmd || ev.mods.alt) && s.speed_edit.is_some() {
        s.end_speed_edit_tx(tx);
    }

    // `⌘⇧L` quick-toggles Light / Dark appearance cleanly from any workspace view.
    if !s.show_about
        && !s.confirm_close
        && s.recording_shortcut.is_none()
        && cmd
        && ev.mods.shift
        && !ev.mods.alt
        && matches!(&ev.key, Key::Text(ch) if ch.eq_ignore_ascii_case("l"))
    {
        let current_dark = tokens::last_resolved_dark();
        s.toggle_light_dark_tx(current_dark, tx);
        return true;
    }

    // `⌘K` toggles the Darkroom Command Palette cleanly (blocked by blocking dialogs or shortcut capture).
    if !s.show_about && !s.confirm_close && s.recording_shortcut.is_none() {
        if command_palette::is_toggle_shortcut(ev) {
            if s.command_palette.open {
                s.close_command_palette();
                tx.instant();
            } else {
                s.open_command_palette_tx(tx);
            }
            return true;
        }
        if s.command_palette.open {
            return command_palette::handle_key(s, ev, tx);
        }
    }

    // Interactive shortcut recording inside Settings → Shortcuts & Workflow
    if let Some(action) = s.recording_shortcut {
        match &ev.key {
            Key::Escape => {
                s.recording_shortcut = None;
                s.recording_shortcut_error = None;
                s.status_message = Some("Cancelled shortcut rebind".to_owned());
                return true;
            }
            Key::Text(ch) if !cmd && !ev.mods.alt && !ch.trim().is_empty() => {
                let _ = s.set_shortcut_binding_tx(action, ch, tx);
                return true;
            }
            _ => {
                let msg = "Press a single letter or punctuation key (Esc to cancel)".to_owned();
                s.recording_shortcut_error = Some(msg.clone());
                s.status_message = Some(msg);
                return true;
            }
        }
    }

    match &ev.key {
        Key::Escape => {
            if !matches!(s.rail_resize, RailResizeState::Idle) {
                s.cancel_rail_resize();
                return true;
            }
            if s.workspace.drag.is_some() {
                s.end_workspace_drag_tx(true, tx);
                return true;
            }
            if s.show_about {
                s.show_about = false;
                return true;
            }
            if s.confirm_close {
                s.confirm_close = false;
                return true;
            }
            if s.workspace.panel_editor.is_some() {
                s.close_panel_editor();
                s.workspace.jiggle.kick();
                return true;
            }
            if s.any_text_input_focused() && s.blur_all_text_inputs() {
                tx.blur();
                return true;
            }
            if s.overlays_popover_open {
                s.overlays_popover_open = false;
                return true;
            }
            if s.workspace.add_tool_picker_open || s.workspace.add_toolbar_picker_open {
                s.set_add_tool_picker_open(false);
                s.set_add_toolbar_picker_open(false);
                s.workspace.jiggle.kick();
                return true;
            }
            if s.show_settings {
                s.set_show_settings_tx(false, tx);
                return true;
            }
            if s.show_export {
                s.set_show_export_tx(false, tx);
                return true;
            }
            if s.workspace.edit_mode {
                s.set_workspace_edit_mode_tx(false, tx);
                return true;
            }
            if s.speed_edit.is_some() {
                s.end_speed_edit_tx(tx);
                return true;
            }
            if let Some(picker) = s.active_picker_kind() {
                s.clear_all_pickers();
                s.status_message = Some(
                    match picker {
                        ActivePickerKind::NormalizeSource | ActivePickerKind::NormalizeTarget => {
                            "Cancelled Normalize eyedropper"
                        }
                        ActivePickerKind::LevelsBlack | ActivePickerKind::LevelsWhite => {
                            "Cancelled Levels eyedropper"
                        }
                        ActivePickerKind::CurvePoint => "Cancelled picker",
                        ActivePickerKind::WhiteBalance => "Cancelled WB Eyedropper",
                        ActivePickerKind::FilmBase => "Cancelled Film Base Picker",
                        ActivePickerKind::ColorSlice => "Cancelled Color Picker",
                        ActivePickerKind::SkinTone => "Cancelled Skin Tone Picker",
                        ActivePickerKind::ColorReadout => "Pin Readout tool OFF",
                    }
                    .to_owned(),
                );
                s.bump_all_ui_revs();
                return true;
            }
            if s.camera.view_color_range >= 0 {
                s.camera.view_color_range = -1;
                s.status_message = Some("View Selected Color Range OFF".to_owned());
                return true;
            }
            if s.camera.loupe_enabled {
                s.toggle_loupe_tx(tx);
                return true;
            }
            if s.compare_reference.is_some() {
                s.clear_compare_variant_tx(tx);
                return true;
            }
            if s.active_tool == CanvasTool::AiSelect {
                s.ai_select_done_tx(tx);
                return true;
            }
            if s.active_tool.is_retouch_or_mask() {
                s.set_canvas_tool_tx(CanvasTool::Hand, tx);
                return true;
            }
            if s.camera.crop_mode {
                s.toggle_crop_mode_tx(tx);
                return true;
            }
            false
        }
        Key::Text(ch) if cmd && ch == "," => {
            let next = !s.show_settings;
            s.set_show_settings_tx(next, tx);
            true
        }
        Key::Text(ch) if cmd && ev.mods.shift && ch.eq_ignore_ascii_case("e") => {
            let next = !s.show_export;
            s.set_show_export_tx(next, tx);
            true
        }
        Key::Text(ch) if cmd && ev.mods.alt && ch.eq_ignore_ascii_case("e") => {
            trigger_export_dialog(s, tx);
            true
        }
        _ if s.show_about
            || s.confirm_close
            || s.show_settings
            || s.show_export
            || s.workspace.edit_mode
            || s.workspace.any_modal_or_picker_open()
            || s.any_text_input_focused() =>
        {
            false
        }
        Key::Enter if cmd => {
            s.toggle_compare_variant_tx(tx);
            true
        }
        Key::Left if !cmd => {
            s.select_prev_photo_tx(tx);
            true
        }
        Key::Right if !cmd => {
            s.select_next_photo_tx(tx);
            true
        }
        Key::Up if !cmd && s.show_grid_browser => {
            if s.browser_list_view {
                s.select_prev_photo_tx(tx);
            } else {
                browser::step_grid_browser_row_tx(s, -1, tx);
            }
            true
        }
        Key::Down if !cmd && s.show_grid_browser => {
            if s.browser_list_view {
                s.select_next_photo_tx(tx);
            } else {
                browser::step_grid_browser_row_tx(s, 1, tx);
            }
            true
        }
        Key::Text(ch)
            if !cmd && !ev.mods.alt && s.shortcuts.matches(ShortcutAction::CompareSplit, ch) =>
        {
            s.camera.split_compare = !s.camera.split_compare;
            s.sync_window_state(tx);
            true
        }
        Key::Text(ch)
            if !cmd && !ev.mods.alt && s.shortcuts.matches(ShortcutAction::GridBrowser, ch) =>
        {
            s.toggle_grid_browser_tx(tx);
            true
        }
        Key::Text(ch) if !cmd && !ev.mods.alt && s.shortcuts.matches(ShortcutAction::Brush, ch) => {
            s.set_canvas_tool_tx(CanvasTool::Brush, tx);
            true
        }
        Key::Text(ch)
            if !cmd && !ev.mods.alt && s.shortcuts.matches(ShortcutAction::LinearMask, ch) =>
        {
            s.set_canvas_tool_tx(CanvasTool::LinearGradient, tx);
            true
        }
        Key::Text(ch) if !cmd && ev.mods.alt && ch.eq_ignore_ascii_case("l") => {
            s.toggle_loupe_tx(tx);
            true
        }
        Key::Text(ch) if !cmd && ev.mods.alt && ch.eq_ignore_ascii_case("o") => {
            s.remove_dust_tx(tx);
            true
        }
        Key::Text(ch) if !cmd && !ev.mods.alt && s.shortcuts.matches(ShortcutAction::Loupe, ch) => {
            s.toggle_loupe_tx(tx);
            true
        }
        Key::Text(ch)
            if !cmd && !ev.mods.alt && s.shortcuts.matches(ShortcutAction::RedMaskOverlay, ch) =>
        {
            s.toggle_red_mask_overlay_tx(tx);
            true
        }
        Key::Text(ch) if !cmd && ev.mods.alt && ch.eq_ignore_ascii_case("m") => {
            s.toggle_gray_mask_overlay_tx(tx);
            true
        }
        Key::Text(ch)
            if !cmd
                && !ev.mods.alt
                && (s.active_tab == InspectorTab::Layers || s.active_tool.is_retouch_or_mask())
                && s.shortcuts.matches(ShortcutAction::AiSelect, ch) =>
        {
            s.set_canvas_tool_tx(CanvasTool::AiSelect, tx);
            true
        }
        Key::Text(ch)
            if !cmd
                && !ev.mods.alt
                && (s.active_tab == InspectorTab::Layers || s.active_tool.is_retouch_or_mask())
                && s.shortcuts.matches(ShortcutAction::Eraser, ch) =>
        {
            s.set_canvas_tool_tx(CanvasTool::Eraser, tx);
            true
        }
        Key::Text(ch)
            if !cmd
                && !ev.mods.alt
                && (s.active_tab == InspectorTab::Layers || s.active_tool.is_retouch_or_mask())
                && s.shortcuts.matches(ShortcutAction::RadialMask, ch) =>
        {
            s.set_canvas_tool_tx(CanvasTool::RadialGradient, tx);
            true
        }
        Key::Text(ch)
            if !cmd
                && !ev.mods.alt
                && (s.active_tab == InspectorTab::Layers || s.active_tool.is_retouch_or_mask())
                && s.shortcuts.matches(ShortcutAction::Heal, ch) =>
        {
            s.set_canvas_tool_tx(CanvasTool::Heal, tx);
            true
        }
        Key::Text(ch)
            if !cmd
                && !ev.mods.alt
                && (s.active_tab == InspectorTab::Layers || s.active_tool.is_retouch_or_mask())
                && s.shortcuts.matches(ShortcutAction::Clone, ch) =>
        {
            s.set_canvas_tool_tx(CanvasTool::Clone, tx);
            true
        }
        Key::Text(ch)
            if !cmd && !ev.mods.alt && s.shortcuts.matches(ShortcutAction::Filmstrip, ch) =>
        {
            s.show_filmstrip = !s.show_filmstrip;
            s.sync_window_state(tx);
            true
        }
        Key::Text(ch)
            if !cmd && !ev.mods.alt && s.shortcuts.matches(ShortcutAction::Inspector, ch) =>
        {
            s.toggle_inspector();
            s.sync_window_state(tx);
            true
        }
        Key::Text(ch) if !cmd && !ev.mods.alt && ev.mods.shift && ch.eq_ignore_ascii_case("x") => {
            s.switch_crop_orientation_tx(tx);
            true
        }
        Key::Text(ch) if !cmd && !ev.mods.alt && s.shortcuts.matches(ShortcutAction::Crop, ch) => {
            s.toggle_crop_mode_tx(tx);
            true
        }
        Key::Text(ch)
            if !cmd && !ev.mods.alt && s.shortcuts.matches(ShortcutAction::PickFlag, ch) =>
        {
            s.toggle_active_flag_tx(CullFlag::Pick, tx);
            true
        }
        Key::Text(ch)
            if !cmd && !ev.mods.alt && s.shortcuts.matches(ShortcutAction::RejectFlag, ch) =>
        {
            s.toggle_active_flag_tx(CullFlag::Reject, tx);
            true
        }
        Key::Text(ch)
            if !cmd
                && ev.mods.alt
                && matches!(ch.as_str(), "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7") =>
        {
            let tag = match ch.as_str() {
                "1" => ColorTag::Red,
                "2" => ColorTag::Orange,
                "3" => ColorTag::Yellow,
                "4" => ColorTag::Green,
                "5" => ColorTag::Blue,
                "6" => ColorTag::Purple,
                "7" => ColorTag::Pink,
                _ => ColorTag::None,
            };
            s.set_active_color_tag_tx(tag, tx);
            true
        }
        Key::Text(ch)
            if !cmd && !ev.mods.alt && matches!(ch.as_str(), "0" | "1" | "2" | "3" | "4" | "5") =>
        {
            if let Ok(r) = ch.parse::<u8>() {
                s.set_active_rating_tx(r, tx);
                return true;
            }
            false
        }
        Key::Text(ch) if !cmd && !ev.mods.alt => {
            if let Some(param) = SpeedEditParam::from_key(ch) {
                s.begin_speed_edit(param);
                return true;
            }
            false
        }
        Key::Text(ch) if cmd && ch.eq_ignore_ascii_case("z") => {
            if ev.mods.shift {
                s.redo_tx(tx);
            } else {
                s.undo_tx(tx);
            }
            true
        }
        Key::Text(ch) if cmd && ev.mods.shift && ch.eq_ignore_ascii_case("o") => {
            trigger_open_folder(tx);
            true
        }
        Key::Text(ch) if cmd && ch.eq_ignore_ascii_case("o") => {
            trigger_open_dialog(tx);
            true
        }
        Key::Text(ch) if cmd && !ev.mods.shift && ch.eq_ignore_ascii_case("e") => {
            s.toggle_exposure_warning_tx(tx);
            true
        }
        Key::Text(ch) if cmd && ev.mods.shift && ch.eq_ignore_ascii_case("m") => {
            s.cycle_proof_margin_tx(tx);
            true
        }
        Key::Text(ch) if cmd && !ev.mods.shift && ch.eq_ignore_ascii_case("m") => {
            s.toggle_focus_mask_tx(tx);
            true
        }
        Key::Text(ch) if cmd && !ev.mods.shift && ch.eq_ignore_ascii_case("j") => {
            s.move_active_to_selects_tx(tx);
            true
        }
        Key::Text(ch) if cmd && ev.mods.shift && ch.eq_ignore_ascii_case("w") => {
            s.edit_with_external_editor_tx(tx);
            true
        }
        Key::Text(ch) if cmd && ch.eq_ignore_ascii_case("s") => {
            s.save_sidecar_tx(tx);
            true
        }
        Key::Text(ch) if cmd && ev.mods.shift && ch.eq_ignore_ascii_case("c") => {
            s.copy_adjustments_tx(tx);
            true
        }
        Key::Text(ch) if cmd && ev.mods.shift && ch.eq_ignore_ascii_case("v") => {
            s.paste_selected_adjustments_tx(tx);
            true
        }
        Key::Text(ch) if cmd && ch.eq_ignore_ascii_case("r") => {
            s.reset_recipe_tx(tx);
            true
        }
        Key::Text(ch) if cmd && ch == "0" => {
            s.reset_zoom_to_fit();
            true
        }
        Key::Text(ch) if cmd && !ev.mods.alt && (ch == "+" || ch == "=") => {
            s.zoom_step_tx(true, tx);
            true
        }
        Key::Text(ch) if cmd && !ev.mods.alt && (ch == "-" || ch == "_") => {
            s.zoom_step_tx(false, tx);
            true
        }
        Key::Text(ch) if cmd && ev.mods.alt && ch == "1" => {
            let anchor = s.active_zoom_anchor_uv();
            s.zoom_to_preset_at(1.5, anchor);
            true
        }
        Key::Text(ch) if cmd && ev.mods.alt && ch == "2" => {
            let anchor = s.active_zoom_anchor_uv();
            s.zoom_to_preset_at(2.0, anchor);
            true
        }
        Key::Text(ch) if cmd && !ev.mods.alt && ch == "1" => {
            s.set_workspace_mode_tx(WorkspaceMode::Studio, tx);
            true
        }
        Key::Text(ch) if cmd && !ev.mods.alt && ch == "2" => {
            s.set_workspace_mode_tx(WorkspaceMode::Develop, tx);
            true
        }
        _ => false,
    }
}

fn handle_key_up(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if let Some(active) = s.speed_edit {
        let modifier_exit = ev.mods.alt || ev.mods.ctrl || ev.mods.cmd;
        let matching_key =
            matches!(&ev.key, Key::Text(ch) if SpeedEditParam::from_key(ch) == Some(active));
        if modifier_exit || matching_key {
            s.end_speed_edit_tx(tx);
            return matching_key;
        }
    }
    false
}

/// Slim Capture One-style Variant Strip rendered above the viewport when multiple variants
/// exist or Compare Variant mode is active.
fn variant_strip_bar(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let v_count = s.active_variant_count();
    let v_active = s.active_variant_index();
    let mut left = row().items_center().gap(space::XS).child(
        text("Variants")
            .font(ty::group_label(k))
            .color(theme.ink_faint),
    );
    for idx in 0..v_count.min(6) {
        let active = idx == v_active;
        let label = format!("V{}", idx + 1);
        left = left.child(
            row()
                .key(format!("vp-variant-{idx}"))
                .role("radio")
                .label(format!("Variant {label}"))
                .checked(active)
                .cursor(Cursor::Default)
                .press_scale(0.97)
                .h(size::PILL_COMPACT_H)
                .px(space::MD)
                .center()
                .radius(theme.pill_radius)
                .continuous_corners()
                .fill(if active {
                    theme.accent_soft
                } else {
                    theme.recessed_bg
                })
                .hover(theme.recessed_hover)
                .border(
                    if active {
                        border::REGULAR
                    } else {
                        border::HAIRLINE
                    },
                    if active {
                        theme.accent.alpha(0.45)
                    } else {
                        theme.border
                    },
                )
                .mark(if active {
                    crate::ui::lighting::MARK_PILL
                } else {
                    crate::ui::lighting::MARK_CONTROL
                })
                .child(text(label).font(ty::mono_compact(k)).color(if active {
                    theme.accent
                } else {
                    theme.ink_muted
                }))
                .on_press(move |s: &mut AppState, tx: &mut rune::Tx| s.select_variant_tx(idx, tx)),
        );
    }
    left = left
        .child(
            StudioButton::new("+ New")
                .variant(StudioButtonVariant::Ghost)
                .compact(true)
                .on_press_tx(|s: &mut AppState, tx| s.new_variant_tx(None, tx))
                .build(theme),
        )
        .child(
            StudioButton::new("Clone")
                .variant(StudioButtonVariant::Ghost)
                .compact(true)
                .on_press_tx(|s: &mut AppState, tx| s.clone_variant_tx(None, tx))
                .build(theme),
        );

    let cmp_btn = if s.compare_reference.is_some() {
        StudioButton::new("Clear Compare")
            .variant(StudioButtonVariant::Secondary)
            .compact(true)
            .active(true)
            .help("Clear Compare Variant (⌘⏎)")
            .on_press_tx(|s: &mut AppState, tx| s.clear_compare_variant_tx(tx))
            .build(theme)
    } else {
        StudioButton::new("Compare Variant")
            .variant(StudioButtonVariant::Ghost)
            .compact(true)
            .help("Compare Variant side-by-side (⌘⏎)")
            .on_press_tx(|s: &mut AppState, tx| s.toggle_compare_variant_tx(tx))
            .build(theme)
    };

    row()
        .key("variant-strip-bar")
        .w_full()
        .h(size::VARIANT_STRIP_H)
        .px(space::XL)
        .items_center()
        .justify_between()
        .fill(theme.chrome_bg)
        .border_sides(
            [border::NONE, border::NONE, border::REGULAR, border::NONE],
            theme.divider,
        )
        .child(left)
        .child(cmp_btn)
}

/// Capture One Pro iconic orange-bordered Compare Variant Reference pane (`#E87A2A`).
fn compare_reference_panel(cmp: &CompareReference, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let ref_badge = StudioTheme::apply_shadows(
        row()
            .key("hud-compare-ref")
            .pin(Some(space::HUD_X), Some(space::HUD_Y), None, None)
            .items_center()
            .gap(space::SM)
            .px(space::LG)
            .py(space::TINY)
            .radius(theme.pill_radius)
            .continuous_corners()
            .fill(color::compare_reference_bg())
            .border(border::REGULAR, color::compare_reference_border())
            .child(
                text(format!("Reference · {} · {}", cmp.variant_tag, cmp.label))
                    .font(ty::group_label(k))
                    .color(color::compare_reference_fg()),
            ),
        &theme.pill_shadows,
    );

    el().key("compare-reference-pane")
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .padding(space::XXL)
        .fill(theme.viewport_mat_bg)
        .border(border::DROP_TARGET, color::compare_reference_border())
        .child(
            el().w_full()
                .h_full()
                .pixels_fit(&cmp.pixels, SurfaceFit::Fit),
        )
        .child(ref_badge.mark(MARK_VIEWPORT_HUD))
}

fn filmstrip_resize_handle(k: &Kit) -> El {
    el().key("filmstrip-resize-handle")
        .pin(
            Some(0.0),
            Some(-size::RESIZE_HANDLE_HIT * 0.5),
            Some(0.0),
            None,
        )
        .h(size::RESIZE_HANDLE_HIT)
        .hit()
        .cursor(Cursor::ResizeRow)
        .hover(k.c.border_focus.alpha(0.30))
        .on_drag(|s: &mut AppState, d: &mut Drag, tx| {
            s.step_filmstrip_split_drag(d, tx);
        })
        .a11y_hidden()
}

fn inspector_resize_handle(k: &Kit, side: InspectorSide) -> El {
    let half = -size::RESIZE_HANDLE_HIT * 0.5;
    let (pin_l, pin_r) = match side {
        InspectorSide::Left => (None, Some(half)),
        InspectorSide::Right => (Some(half), None),
    };
    el().key("inspector-resize-handle")
        .pin(pin_l, Some(0.0), pin_r, Some(0.0))
        .w(size::RESIZE_HANDLE_HIT)
        .hit()
        .cursor(Cursor::ResizeColumn)
        .hover(k.c.border_focus.alpha(0.30))
        .on_drag(|s: &mut AppState, d: &mut Drag, tx| {
            s.step_inspector_split_drag(d, tx);
        })
        .a11y_hidden()
}

fn view(s: &AppState, cx: &mut Cx<AppState>) -> El {
    let theme = tokens::studio_theme(s.appearance, cx.system_dark());
    tokens::set_active_theme(theme);
    let k = &theme.kit;
    let insets = cx.chrome_insets();
    let win_size = cx
        .layout_size("root")
        .map_or(size::WINDOW_DEFAULT, |[w, h]| (w, h));

    cx.foreground(k.c.text_base);
    cx.caption_color(theme.chrome_bg);
    cx.reduced_motion(cx.system_reduced_motion());
    cx.zoom(cx.system_text_scale().clamp(0.75, 2.0));
    cx.focus_ring(border::FOCUS_RING, border::FOCUS_OFFSET, k.c.border_focus);
    cx.web_focus();
    let tip = TooltipStyle::from_kit(k, TooltipAppearance::Compact);
    let mut help_look = tip
        .help_look()
        .on_focus(false)
        .keycaps(theme.recessed_bg, theme.ink, ty::mono_micro(k), false)
        .keycap_shape(18.0, 5.0, theme.thumb_radius, 4.0, 6.0);
    if info_popover::is_info_popover_visible(s) {
        // Never allow a built-in `.help(...)` tooltip to appear alongside the custom info popover.
        help_look = help_look.delay(3600.0).skip_delay(0.0);
    }
    cx.help_look(help_look);

    if s.slideshow.active {
        let stage = col()
            .key("root")
            .w_full()
            .h_full()
            .fill(k.c.black)
            .hover_motion_within(Anim::INSTANT, Anim::INSTANT)
            .on_key(handle_key)
            .on_key_up(handle_key_up)
            .child(slideshow::slideshow_view(s, k, photo_viewport(s, k)));
        return rune_kit::root(stage, Vec::new());
    }

    let body = if s.show_settings {
        settings_view(s, k)
    } else if s.show_export {
        export_view(s, k)
    } else {
        let mut stage_col = col()
            .key("stage-column")
            .grow(1.0)
            .h_full()
            .min_w(0.0)
            .min_h(0.0);

        if s.show_grid_browser {
            stage_col = stage_col.child(grid_browser_view(s, k));
        } else {
            if s.active_variant_count() > 1 || s.compare_reference.is_some() {
                stage_col = stage_col.child(variant_strip_bar(s, k));
            }
            if let Some(ref cmp) = s.compare_reference {
                let split_stage = row()
                    .key("compare-variant-stage")
                    .grow(1.0)
                    .w_full()
                    .min_h(0.0)
                    .gap(space::XS)
                    .fill(theme.viewport_mat_bg)
                    .child(compare_reference_panel(cmp, k))
                    .child(photo_viewport(s, k));
                stage_col = stage_col.child(split_stage);
            } else {
                stage_col = stage_col.child(photo_viewport(s, k));
            }
            if s.show_filmstrip {
                let resizing_filmstrip = matches!(s.rail_resize, RailResizeState::Filmstrip { .. });
                let filmstrip_motion = if resizing_filmstrip {
                    Spring::NONE
                } else {
                    tokens::PANEL_SPRING
                };
                let filmstrip_el =
                    rune::region_with("filmstrip-bar", s.filmstrip_region_key(), || {
                        filmstrip_bar(s, k)
                    });
                let mut filmstrip_rail = col()
                    .key("filmstrip-rail")
                    .w_full()
                    .h(s.filmstrip_h
                        .clamp(size::FILMSTRIP_MIN_H, size::FILMSTRIP_MAX_H))
                    .motion(filmstrip_motion)
                    .child(filmstrip_el)
                    .child(filmstrip_resize_handle(k));
                if resizing_filmstrip {
                    filmstrip_rail = filmstrip_rail.live_height(&s.filmstrip_live_h);
                }
                stage_col = stage_col.child(filmstrip_rail);
            }
        }

        let inspector_rail = s.show_inspector.then(|| {
            let resizing_inspector = matches!(s.rail_resize, RailResizeState::Inspector { .. });
            let inspector_motion = if resizing_inspector {
                Spring::NONE
            } else {
                tokens::PANEL_SPRING
            };
            let controls_key = s.inspector_controls_region_key();
            let inspector_el = rune::region_with(
                "develop-inspector",
                s.inspector_region_key_with(controls_key),
                || right_inspector_with_key(s, k, controls_key),
            );
            let rail_key = match s.workspace.config.inspector_side {
                InspectorSide::Left => "inspector-rail-left",
                InspectorSide::Right => "inspector-rail-right",
            };
            let mut rail = row()
                .key(rail_key)
                .w(s.inspector_w
                    .clamp(size::INSPECTOR_MIN_W, size::INSPECTOR_MAX_W))
                .h_full()
                .min_h(0.0)
                .motion(inspector_motion)
                .child(inspector_el)
                .child(inspector_resize_handle(
                    k,
                    s.workspace.config.inspector_side,
                ));
            if resizing_inspector {
                rail = rail.live_width(&s.inspector_live_w);
            }
            rail
        });

        let mut workspace = row().key("workspace-body").w_full().grow(1.0).min_h(0.0);

        match s.workspace.config.inspector_side {
            InspectorSide::Left => {
                if let Some(rail) = inspector_rail {
                    workspace = workspace.child(rail);
                }
                workspace = workspace.child(stage_col);
            }
            InspectorSide::Right => {
                workspace = workspace.child(stage_col);
                if let Some(rail) = inspector_rail {
                    workspace = workspace.child(rail);
                }
            }
        }
        workspace
    };

    let toolbar_el = rune::region_with("toolbar", s.toolbar_region_key(insets), || {
        top_toolbar(s, k, insets)
    });
    let status_el = rune::region_with("status-bar", s.status_region_key(), || status_bar(s, k));

    let base = col()
        .key("root")
        .w_full()
        .h_full()
        .fill(k.c.page)
        .hover_motion_within(Anim::INSTANT, Anim::INSTANT)
        .on_key(handle_key)
        .on_key_up(handle_key_up)
        .child(toolbar_el)
        .child(body)
        .child(status_el);

    let mut overlays = Vec::new();
    if let Some(hud) = workspace_edit_ui::edit_mode_hud_overlay(s, k, win_size) {
        overlays.push(hud);
    }
    if s.workspace.add_toolbar_picker_open {
        overlays.push(workspace_toolbar_ui::add_toolbar_popover_overlay(s, k));
    }
    if s.overlays_popover_open {
        overlays.push(overlays_popover_overlay(s, k));
    }
    if let Some(info_card) = floating_info_popover(s, k) {
        overlays.push(info_card);
    }
    if let Some(toasts) = toast_view::overlay(s, k) {
        overlays.push(toasts);
    }
    overlays.extend(workspace_edit_ui::edit_mode_modal_overlays(s, k, win_size));
    if let Some(palette) = command_palette::overlay(s, k, win_size) {
        overlays.push(palette);
    }
    if s.show_about {
        overlays.push(about_dialog_overlay(k, win_size, s.appearance.app_icon));
    }
    if s.confirm_close {
        overlays.push(close_confirm_overlay(k, win_size));
    }

    let overlays: Vec<El> = overlays.into_iter().map(|o| o.mark(MARK_OVERLAY)).collect();
    rune_kit::root(base, overlays)
}

fn scene_editorial(s: &mut AppState) {
    s.active_tab = InspectorTab::Light;
    s.base_open = true;
    s.wb_open = true;
    s.tone_open = true;
    s.levels_open = false;
    s.curve_open = false;
    s.recipe.film_curve = FilmCurve::FilmExtraShadow;
    s.recipe.apply_wb_preset(WbPreset::Daylight);
    s.recipe.exposure = 0.12;
    s.recipe.contrast = 0.14;
    s.recipe.highlights = -0.18;
    s.recipe.shadows = 0.12;
    s.recipe.whites = 0.06;
    s.recipe.blacks = -0.05;
    s.recipe.vibrance = 0.10;
    s.recipe.vignette = -0.08;
    s.recipe.preset_name = None;
    s.status_message = Some("Subtle editorial grade • Film Extra Shadow • Daylight".to_owned());
    s.recompute_histogram();
}

fn scene_color(s: &mut AppState) {
    s.active_tab = InspectorTab::Color;
    s.color_balance_open = true;
    s.presence_open = true;
    s.hsl_open = true;
    s.color_balance_view = ColorBalanceView::ThreeWay;
    s.bw_open = false;
    s.selected_hsl_band = 1;
    s.recipe.exposure = 0.08;
    s.recipe.contrast = 0.12;
    s.recipe.highlights = -0.14;
    s.recipe.shadows = 0.10;
    s.recipe.vibrance = 0.12;
    s.recipe.saturation = -0.04;
    s.recipe.shadows_wheel = ColorWheel::new(-0.18, -0.12, -0.04);
    s.recipe.midtones_wheel = ColorWheel::new(0.14, 0.08, 0.02);
    s.recipe.highlights_wheel = ColorWheel::new(0.24, 0.14, 0.04);
    s.recipe.hsl[1] = HslBand::new(-0.06, 0.16, 0.08);
    s.recipe.preset_name = None;
    s.status_message = Some("3-Way Color Balance + Skin/Ceramic HSL".to_owned());
    s.recompute_histogram();
}

fn scene_color_master(s: &mut AppState) {
    scene_color(s);
    s.color_balance_view = ColorBalanceView::Master;
    s.recipe.master_wheel = ColorWheel::new(0.26, 0.14, 0.06);
    s.status_message = Some("Master Color Balance Wheel • Global Grade".to_owned());
    s.recompute_histogram();
}

fn scene_tone_curve(s: &mut AppState) {
    s.active_tab = InspectorTab::Light;
    s.base_open = false;
    s.wb_open = false;
    s.tone_open = false;
    s.levels_open = false;
    s.curve_open = true;
    s.curve_channel = CurveChannel::Rgb;
    s.recipe.exposure = 0.20;
    s.recipe.contrast = 0.15;
    s.recipe.highlights = -0.35;
    s.recipe.shadows = 0.25;
    s.recipe.curves = ToneCurves {
        rgb: vec![[0.0, 0.02], [0.28, 0.22], [0.72, 0.78], [1.0, 0.98]],
        luma: vec![
            [0.0, 0.04],
            [0.25, 0.18],
            [0.52, 0.54],
            [0.78, 0.84],
            [1.0, 0.97],
        ],
        blue: vec![[0.0, 0.05], [0.50, 0.48], [1.0, 0.94]],
        ..ToneCurves::default()
    };
    s.cursor_readout = Some(CursorColorReadout {
        rgb8: [198, 162, 134],
        hsl: [26.0, 41.0, 65.0],
        lab: [69.0, 10.0, 19.0],
    });
    s.status_message = Some("5-Tab Tone Curve (RGB + Luma) • Live Tonal Indicator".to_owned());
    s.recompute_histogram();
}

fn scene_split(s: &mut AppState) {
    s.apply_preset("moody_dusk");
    s.camera.split_compare = true;
    s.camera.split_pos = 0.5;
    s.active_tab = InspectorTab::Light;
}

fn scene_filmstrip(s: &mut AppState) {
    scene_editorial(s);
    s.show_filmstrip = true;
    s.active_tab = InspectorTab::Presets;
    s.recipe.preset_name = Some("Warm Film".to_owned());
    s.status_message = Some("Session culling filmstrip • 5 frames".to_owned());
}

fn scene_crop(s: &mut AppState) {
    scene_editorial(s);
    s.active_tab = InspectorTab::Crop;
    s.camera.crop_mode = true;
    s.recipe.geometry.crop = [0.08, 0.08, 0.84, 0.84];
    s.recipe
        .geometry
        .apply_aspect_preset(CropAspect::FourThree, s.image.width, s.image.height);
    s.recipe.geometry.straighten_deg = 2.4;
    s.recipe.geometry.grid = CompositionGrid::RuleOfThirds;
    s.status_message = Some("Interactive Crop & Straighten • Rule of Thirds".to_owned());
}

fn scene_crop_spiral(s: &mut AppState) {
    scene_crop(s);
    s.recipe.geometry.straighten_deg = 0.0;
    s.recipe.geometry.grid = CompositionGrid::GoldenSpiral;
    s.recipe.geometry.grid_orientation = darkrune_core::geometry::GRID_ORIENT_FLIP_H;
    s.grid_open = true;
    s.crop_open = false;
    s.rotate_open = false;
    s.status_message = Some("Crop • Golden Spiral (flipped)".to_owned());
}

fn scene_levels(s: &mut AppState) {
    s.active_tab = InspectorTab::Light;
    s.base_open = false;
    s.wb_open = false;
    s.tone_open = false;
    s.levels_open = true;
    s.levels_advanced_open = true;
    s.curve_open = false;
    s.levels_channel = LevelsChannel::Red;
    s.recipe.brightness = 0.16;
    s.recipe.contrast = 0.12;
    s.recipe.levels = auto_levels(&s.image.histogram_proxy);
    s.recipe.levels.red.in_black = 0.04;
    s.recipe.levels.red.in_mid = 0.14;
    s.recipe.levels.red.in_white = 0.96;
    s.recipe.levels.blue.in_mid = -0.10;
    s.recipe.preset_name = None;
    s.status_message = Some("Per-Channel Levels (RGB / R / G / B) • Auto 0.1% clip".to_owned());
    s.recompute_histogram();
}

fn scene_bw(s: &mut AppState) {
    s.active_tab = InspectorTab::Color;
    s.color_balance_open = false;
    s.presence_open = false;
    s.bw_open = true;
    s.bw_split_open = true;
    s.hsl_open = false;
    s.recipe.contrast = 0.24;
    s.recipe.clarity = 0.18;
    s.recipe.structure = 0.22;
    s.recipe.bw.enabled = true;
    s.recipe.bw.red = 0.34;
    s.recipe.bw.yellow = 0.20;
    s.recipe.bw.cyan = -0.25;
    s.recipe.bw.blue = -0.45;
    s.recipe.bw.split_shadow_hue = 215.0;
    s.recipe.bw.split_shadow_sat = 0.24;
    s.recipe.bw.split_highlight_hue = 38.0;
    s.recipe.bw.split_highlight_sat = 0.18;
    s.recipe.preset_name = None;
    s.status_message = Some("6-Channel Black & White + Split Tones".to_owned());
    s.recompute_histogram();
}

fn scene_detail(s: &mut AppState) {
    s.active_tab = InspectorTab::Detail;
    s.clarity_open = true;
    s.clarity_advanced_open = true;
    s.sharpen_open = true;
    s.sharpen_advanced_open = true;
    s.nr_open = true;
    s.grain_open = true;
    s.vignette_open = true;
    s.recipe.clarity_method = ClarityMethod::Punch;
    s.recipe.clarity = 0.22;
    s.recipe.structure = 0.18;
    s.recipe.dehaze = 0.10;
    s.recipe.sharpen = 0.34;
    s.recipe.sharpen_radius = 1.4;
    s.recipe.sharpen_threshold = 0.12;
    s.recipe.sharpen_halo = 0.28;
    s.recipe.noise_reduction = 0.18;
    s.recipe.nr_color = 0.32;
    s.recipe.grain_type = GrainType::SilverRich;
    s.recipe.grain = 0.24;
    s.recipe.grain_size = 0.48;
    s.recipe.vignette = -0.14;
    s.recipe.preset_name = None;
    s.status_message = Some("Clarity Method • Sharpening • NR • Silver Rich Grain".to_owned());
    s.recompute_histogram();
}

fn scene_grain(s: &mut AppState) {
    scene_detail(s);
    s.clarity_open = false;
    s.sharpen_open = false;
    s.nr_open = true;
    s.grain_open = true;
    s.grain_advanced_open = true;
    s.vignette_open = true;
    s.vignette_advanced_open = true;
    s.recipe.vignette_method = VignetteMethod::CircularOnCrop;
    s.status_message =
        Some("Noise Reduction • Film Grain Profiles • Crop-Aware Vignetting".to_owned());
}

fn scene_color_advanced(s: &mut AppState) {
    s.active_tab = InspectorTab::Color;
    s.color_balance_open = false;
    s.presence_open = false;
    s.bw_open = false;
    s.hsl_open = true;
    s.color_adv_range_open = true;
    s.color_editor_mode = ColorEditorMode::Advanced;
    s.selected_color_slice = 0;
    s.recipe.advanced_color[0].enabled = true;
    s.recipe.advanced_color[0].target_hue = 24.0;
    s.recipe.advanced_color[0].target_sat = 0.56;
    s.recipe.advanced_color[0].hue_range = 36.0;
    s.recipe.advanced_color[0].sat_range = 0.50;
    s.recipe.advanced_color[0].smoothness = 0.45;
    s.recipe.advanced_color[0].uniformity = 0.35;
    s.recipe.advanced_color[0].hue_shift = -0.18;
    s.recipe.advanced_color[0].saturation = 0.24;
    s.recipe.advanced_color[0].lightness = 0.08;
    s.recipe.advanced_color[1].enabled = true;
    s.recipe.advanced_color[1].target_hue = 135.0;
    s.recipe.advanced_color[1].target_sat = 0.42;
    s.recipe.advanced_color[1].saturation = -0.15;
    s.recipe.preset_name = None;
    s.status_message = Some("Advanced Color Editor • Custom Slice 1 & Uniformity".to_owned());
    s.recompute_histogram();
}

fn scene_skin_tone(s: &mut AppState) {
    s.active_tab = InspectorTab::Color;
    s.color_balance_open = false;
    s.presence_open = false;
    s.bw_open = false;
    s.hsl_open = true;
    s.skin_tone_advanced_open = true;
    s.color_editor_mode = ColorEditorMode::SkinTone;
    s.recipe.skin_tone.enabled = true;
    s.recipe.skin_tone.target_hue = 22.0;
    s.recipe.skin_tone.target_sat = 0.44;
    s.recipe.skin_tone.target_lightness = 0.64;
    s.recipe.skin_tone.smoothness = 0.50;
    s.recipe.skin_tone.uniformity_hue = 0.45;
    s.recipe.skin_tone.uniformity_sat = 0.32;
    s.recipe.skin_tone.uniformity_lightness = 0.20;
    s.recipe.skin_tone.amount_hue = 0.08;
    s.recipe.skin_tone.amount_sat = -0.06;
    s.recipe.skin_tone.amount_lightness = 0.10;
    s.recipe.preset_name = None;
    s.status_message = Some("Skin Tone Uniformity • Target Hue/Sat/Lightness".to_owned());
    s.recompute_histogram();
}

fn scene_lens_keystone(s: &mut AppState) {
    s.active_tab = InspectorTab::Crop;
    s.crop_open = false;
    s.rotate_open = false;
    s.keystone_open = true;
    s.keystone_advanced_open = true;
    s.lens_open = true;
    s.lens_advanced_open = true;
    s.grid_open = false;
    s.recipe.geometry.keystone_vertical = -0.16;
    s.recipe.geometry.keystone_horizontal = 0.08;
    s.recipe.geometry.keystone_aspect = 0.10;
    s.recipe.geometry.keystone_amount = 0.80;
    s.recipe.lens.distortion = -0.14;
    s.recipe.lens.chromatic_aberration = 0.18;
    s.recipe.lens.purple_fringing = 0.25;
    s.recipe.lens.light_falloff = 0.32;
    s.recipe.preset_name = None;
    s.status_message = Some("Keystone Homography & Optical Lens Correction".to_owned());
    s.recompute_histogram();
}

fn scene_warnings(s: &mut AppState) {
    s.active_tab = InspectorTab::Detail;
    s.recipe.exposure = 2.40;
    s.recipe.contrast = 0.35;
    s.recipe.blacks = -0.65;
    s.recipe.structure = 0.28;
    s.recipe.dehaze = 0.18;
    s.camera.exposure_warning = true;
    s.camera.focus_mask = true;
    s.speed_edit = Some(SpeedEditParam::Exposure);
    s.cursor_readout = Some(CursorColorReadout {
        rgb8: [218, 184, 152],
        hsl: [29.0, 44.0, 73.0],
        lab: [76.0, 8.0, 21.0],
    });
    s.status_message = Some("Viewer diagnostics: Clipping + Focus Mask + Speed Edit".to_owned());
    s.recompute_histogram();
}

fn scene_settings(s: &mut AppState) {
    s.show_settings = true;
    s.settings_section = SettingsSection::AgentMcp;
    s.settings_mcp_tools_open = false;
    s.mcp_request_count = 14;
    s.mcp_last_activity = Some("darkrune_edit_photo • ok".to_owned());
    s.status_message = Some("Settings — Local MCP Server (2025-11-25)".to_owned());
}

fn scene_grid_browser(s: &mut AppState) {
    scene_editorial(s);
    if let Some(meta) = s.catalog.entries.get_mut(0).map(|e| &mut e.meta) {
        meta.clone_variant(Some("Warm Study".to_owned()));
        meta.select_variant(0);
    }
    s.show_grid_browser = true;
    s.auto_advance = true;
    s.active_tab = InspectorTab::Light;
    s.status_message = Some("Grid Browser • 7 Color Tags • Variants & Auto-Advance".to_owned());
}

fn scene_ai_review(s: &mut AppState) {
    scene_grid_browser(s);
    crate::assist_ui::seed_demo_scores(s);
}

fn scene_list_view(s: &mut AppState) {
    scene_grid_browser(s);
    s.browser_list_view = true;
    s.status_message = Some("Session Browser • List View".to_owned());
}

fn scene_compare_variant(s: &mut AppState) {
    scene_editorial(s);
    s.pin_compare_variant();
    s.clone_variant(Some("Editorial B&W".to_owned()));
    s.apply_preset("editorial_bw");
    s.active_tab = InspectorTab::Presets;
    s.status_message = Some("Compare Variant • Reference V1 (Orange) vs. Candidate V2".to_owned());
}

fn scene_clipboard_styles(s: &mut AppState) {
    scene_editorial(s);
    s.active_tab = InspectorTab::Presets;
    s.stack_styles = true;
    s.variants_open = false;
    s.styles_open = false;
    s.style_strength = 0.75;
    s.user_styles_open = true;
    s.user_styles_advanced_open = true;
    s.clipboard_open = true;
    s.clipboard_groups_open = true;
    s.catalog.copy_adjustments(&s.recipe);
    s.autoselect_adjusted_groups();
    if s.user_styles.is_empty()
        && let Ok(demo_style) = UserStyle::from_recipe(
            "Studio Warm Portrait",
            "Warm highlights + soft shadows",
            &s.recipe,
            &["wb".to_owned(), "tone".to_owned(), "color".to_owned()],
        )
    {
        s.user_styles.push(demo_style);
    }
    s.status_message = Some("Styles, Stacking & Selective Adjustments Clipboard".to_owned());
}

fn scene_export_recipes(s: &mut AppState) {
    scene_editorial(s);
    s.show_export = true;
    s.export_watermark_enabled = true;
    s.export_watermark_opacity = 0.42;
    s.export_watermark_position = WatermarkPosition::BottomRight;
    s.export_color_space = ExportColorSpace::DisplayP3;
    s.export_strip_metadata = false;
    s.status_message =
        Some("Multi-Recipe Export • Dynamic Naming, Watermark & Display P3".to_owned());
}

fn scene_export_output(s: &mut AppState) {
    scene_export_recipes(s);
    s.export_color_space = ExportColorSpace::AdobeRgb;
    s.export_output.scale_mode = 6;
    s.export_output.scale_a = rune::TextEdit::new("1920");
    s.export_output.scale_b = rune::TextEdit::new("1080");
    s.export_output.sharpen_mode = 3;
    s.export_output.sharpen_amount = 0.4;
    s.export_output.logo_enabled = true;
    s.export_output.logo_path = Some(std::path::PathBuf::from("studio-logo.png"));
    s.export_output.logo_position = WatermarkPosition::TopLeft;
    s.export_output.logo_offset_x = 4.0;
    s.status_message =
        Some("Process Recipe Output • Fit Box, Print Sharpening & Adobe RGB".to_owned());
}

fn scene_loupe(s: &mut AppState) {
    scene_editorial(s);
    s.camera.loupe_enabled = true;
    s.camera.loupe_uv = [0.49, 0.35];
    s.camera.loupe_zoom = 2.5;
    s.camera.loupe_radius_px = 96.0;
    s.pinned_readouts = vec![
        PinnedReadout {
            source_uv: [0.46, 0.38],
            slot_uv: [0.56, 0.44],
        },
        PinnedReadout {
            source_uv: [0.33, 0.50],
            slot_uv: [0.39, 0.50],
        },
        PinnedReadout {
            source_uv: [0.62, 0.78],
            slot_uv: [0.58, 0.76],
        },
    ];
    s.status_message = Some("120Hz GPU Loupe (2.5×) • 3 Pinned Color Readout Markers".to_owned());
}

fn scene_layers_mask(s: &mut AppState) {
    scene_editorial(s);
    s.active_tab = InspectorTab::Layers;
    s.layers_open = true;
    s.layers_mask_actions_open = true;
    s.masks_open = true;
    s.local_adj_open = true;
    s.heal_open = false;
    let mut sky_layer =
        AdjustmentLayer::new("layer-1".to_owned(), "Sky & Portrait Glow".to_owned());
    sky_layer.opacity = 0.85;
    sky_layer.masks = vec![
        LayerMaskItem::new(MaskShape::LinearGradient {
            start: [0.50, 0.14],
            end: [0.50, 0.62],
            feather: 0.72,
        }),
        LayerMaskItem {
            enabled: true,
            op: MaskCombineOp::Subtract,
            inverted: false,
            shape: MaskShape::RadialGradient {
                center: [0.50, 0.42],
                radius: [0.22, 0.28],
                angle_deg: 0.0,
                feather: 0.48,
            },
            feather: 0.0,
            source: None,
        },
    ];
    sky_layer.adjustments = LocalAdjustments {
        exposure: -0.45,
        contrast: 0.18,
        highlights: -0.25,
        temperature: -0.14,
        clarity: 0.16,
        ..LocalAdjustments::default()
    };
    let mut ai_layer = AdjustmentLayer::new_with_mask(
        "layer-2".to_owned(),
        "AI Subject Pop".to_owned(),
        darkrune_decode::generate_subject_mask(&s.image, false),
    );
    ai_layer.adjustments = LocalAdjustments {
        exposure: 0.22,
        clarity: 0.14,
        sharpen: 0.25,
        ..LocalAdjustments::default()
    };
    s.recipe.layers = vec![sky_layer, ai_layer];
    s.active_layer_index = Some(0);
    s.camera.active_layer_index = 0;
    s.camera.mask_overlay_mode = 1;
    s.active_tool = CanvasTool::LinearGradient;
    s.status_message = Some("Layers • Linear − Radial Combined Mask • Red Overlay (M)".to_owned());
    s.recompute_histogram();
}

fn scene_layers_grayscale(s: &mut AppState) {
    scene_editorial(s);
    s.active_tab = InspectorTab::Layers;
    s.layers_open = true;
    s.layers_mask_actions_open = true;
    s.masks_open = true;
    s.local_adj_open = false;
    s.heal_open = false;
    let mut luma_layer = AdjustmentLayer::new_with_mask(
        "layer-1".to_owned(),
        "Highlight Luma Range".to_owned(),
        MaskShape::LumaRange {
            low: 0.42,
            high: 1.0,
            low_falloff: 0.18,
            high_falloff: 0.05,
        },
    );
    luma_layer.adjustments = LocalAdjustments {
        highlights: -0.38,
        temperature: 0.16,
        clarity: 0.12,
        ..LocalAdjustments::default()
    };
    s.recipe.layers = vec![luma_layer];
    s.active_layer_index = Some(0);
    s.camera.active_layer_index = 0;
    s.camera.mask_overlay_mode = 2;
    s.status_message = Some("Layers • Luma Range Mask • Grayscale View (⌥M)".to_owned());
    s.recompute_histogram();
}

fn scene_heal_clone(s: &mut AppState) {
    scene_editorial(s);
    s.active_tab = InspectorTab::Layers;
    s.layers_open = false;
    s.masks_open = false;
    s.local_adj_open = false;
    s.heal_open = true;
    s.heal_advanced_open = true;
    s.active_tool = CanvasTool::Heal;
    s.recipe.heal_spots = vec![
        HealSpot {
            id: "heal-1".to_owned(),
            target: [0.36, 0.34],
            source: [0.24, 0.30],
            radius: 0.038,
            feather: 0.45,
            opacity: 1.0,
            mode: HealMode::Heal,
        },
        HealSpot {
            id: "heal-2".to_owned(),
            target: [0.64, 0.46],
            source: [0.76, 0.42],
            radius: 0.034,
            feather: 0.40,
            opacity: 0.95,
            mode: HealMode::Heal,
        },
        HealSpot {
            id: "heal-3".to_owned(),
            target: [0.58, 0.70],
            source: [0.72, 0.72],
            radius: 0.042,
            feather: 0.35,
            opacity: 0.90,
            mode: HealMode::Clone,
        },
    ];
    s.status_message = Some("Spot Heal & Clone • 3 Retouch Pins (Target → Source)".to_owned());
    s.recompute_histogram();
}

fn scene_film_negative(s: &mut AppState) {
    s.active_tab = InspectorTab::Light;
    s.base_open = true;
    s.film_neg_open = true;
    s.film_neg_advanced_open = true;
    s.wb_open = false;
    s.tone_open = false;
    s.levels_open = false;
    s.curve_open = false;
    s.recipe.processing_mode = ProcessingMode::FilmNegative;
    s.recipe.film_negative = FilmNegativeParams {
        base_r: 0.94,
        base_g: 0.56,
        base_b: 0.34,
        density: 0.18,
        contrast: 0.24,
        black_clip: 0.03,
        white_clip: 0.96,
    };
    s.recipe.preset_name = None;
    s.status_message =
        Some("Film Negative Conversion • C-41 Orange Mask Base Calibration".to_owned());
    s.recompute_histogram();
}

fn scene_camera_profiles(s: &mut AppState) {
    s.active_tab = InspectorTab::Light;
    s.base_open = true;
    s.profile_picker_open = true;
    s.base_advanced_open = false;
    s.wb_open = false;
    s.tone_open = false;
    s.levels_open = false;
    s.curve_open = false;
    s.recipe.camera_profile = "classic_chrome".to_owned();
    s.recipe.profile_strength = 0.85;
    s.recipe.film_curve = FilmCurve::FilmStandard;
    s.recipe.preset_name = None;
    s.status_message = Some("Camera Profile: Classic Chrome (85%) • 33³ Linear 3D LUT".to_owned());
    s.recompute_histogram();
}

fn scene_proof_margin(s: &mut AppState) {
    scene_editorial(s);
    s.proof_margin = ProofMargin::Exhibition;
    s.status_message = Some("Proof Margin: Exhibition (84 pt Gallery Mat • ⌘⇧M)".to_owned());
}

fn scene_layers_ai_select(s: &mut AppState) {
    scene_editorial(s);
    s.active_tab = InspectorTab::Layers;
    s.layers_open = true;
    s.layers_mask_actions_open = false;
    s.masks_open = true;
    s.local_adj_open = true;
    s.heal_open = false;
    s.set_canvas_tool(CanvasTool::AiSelect);
    s.ai_select_include_mode = true;
    s.ai_select_points = vec![
        PromptPoint::new(0.49, 0.36, true),
        PromptPoint::new(0.50, 0.62, true),
        PromptPoint::new(0.18, 0.24, false),
    ];
    s.ai_select_bbox = Some(PromptBox::new(0.26, 0.12, 0.74, 0.90));
    s.run_ai_select_segmentation();
    if let Some(layer) = s.recipe.layers.first_mut() {
        layer.adjustments = LocalAdjustments {
            exposure: 0.24,
            clarity: 0.16,
            sharpen: 0.22,
            ..LocalAdjustments::default()
        };
    }
    s.camera.mask_overlay_mode = 1;
    s.recompute_histogram();
}

fn scene_settings_ai_models(s: &mut AppState) {
    s.show_settings = true;
    s.settings_section = SettingsSection::AiModels;
    s.refresh_ai_models();
    s.status_message = Some("Settings — AI Models & Smart Selection".to_owned());
}

fn scene_settings_shortcuts(s: &mut AppState) {
    s.show_settings = true;
    s.settings_section = SettingsSection::Shortcuts;
    s.proof_margin = ProofMargin::Studio;
    s.hot_folder_style = Some("warm_film".to_owned());
    s.hot_folder_dir = Some(std::path::PathBuf::from(
        "/Users/studio/Sessions/Editorial/Capture",
    ));
    let _ = s.shortcuts.set_key(ShortcutAction::Loupe, "v");
    s.status_message = Some("Settings — Keyboard Shortcuts & Hot Folder Auto-Ingest".to_owned());
}

fn scene_settings_appearance_light(s: &mut AppState) {
    s.appearance.theme_mode = ThemeMode::Light;
    s.show_settings = true;
    s.settings_section = SettingsSection::Appearance;
    s.status_message = Some("Settings — Appearance & Style Lab (Light)".to_owned());
}

fn scene_settings_appearance_dark(s: &mut AppState) {
    s.appearance.theme_mode = ThemeMode::Dark;
    s.show_settings = true;
    s.settings_section = SettingsSection::Appearance;
    s.status_message = Some("Settings — Appearance & Style Lab (Dark)".to_owned());
}

fn scene_settings_mcp_light(s: &mut AppState) {
    s.appearance.theme_mode = ThemeMode::Light;
    scene_settings(s);
    s.status_message = Some("Settings — Local MCP Server (Light)".to_owned());
}

fn scene_editorial_light(s: &mut AppState) {
    scene_editorial(s);
    s.appearance.theme_mode = ThemeMode::Light;
}

fn scene_color_light(s: &mut AppState) {
    scene_color(s);
    s.appearance.theme_mode = ThemeMode::Light;
}

fn scene_editorial_paddle_light(s: &mut AppState) {
    scene_editorial(s);
    s.appearance.theme_mode = ThemeMode::Light;
    s.appearance.slider_style = SliderStyle::Paddle;
}

fn scene_ambient_studio(s: &mut AppState) {
    scene_editorial(s);
    s.appearance.theme_mode = ThemeMode::Dark;
    s.appearance.ambient_lighting = AmbientLightingMode::Studio;
    s.show_filmstrip = true;
    s.recipe.exposure = 0.25;
    s.recipe.vibrance = 0.28;
    s.recipe.temperature = 0.22;
    s.recompute_histogram();
    s.status_message = Some("Ambient Image Lighting · Studio (Dark)".to_owned());
}

fn scene_ambient_flipped(s: &mut AppState) {
    scene_ambient_studio(s);
    s.recipe.geometry.flip_h = true;
    s.recipe.geometry.flip_v = true;
    s.recompute_histogram();
    s.status_message =
        Some("Ambient Image Lighting · Flipped H+V (Light Direction Reversed)".to_owned());
}

fn scene_ambient_warm(s: &mut AppState) {
    scene_ambient_studio(s);
    s.recipe.temperature = 0.72;
    s.recipe.tint = 0.14;
    s.recipe.highlights_wheel = ColorWheel {
        hue_x: 0.42,
        hue_y: 0.26,
        luma: 0.08,
    };
    s.recompute_histogram();
    s.status_message = Some("Ambient Image Lighting · Golden Hour Warm Grade".to_owned());
}

fn scene_ambient_cool(s: &mut AppState) {
    scene_ambient_studio(s);
    s.recipe.temperature = -0.68;
    s.recipe.tint = -0.10;
    s.recipe.highlights_wheel = ColorWheel {
        hue_x: -0.38,
        hue_y: -0.28,
        luma: 0.05,
    };
    s.recompute_histogram();
    s.status_message = Some("Ambient Image Lighting · Arctic Cyan Cool Grade".to_owned());
}

fn scene_ambient_light_mode(s: &mut AppState) {
    scene_editorial(s);
    s.appearance.theme_mode = ThemeMode::Light;
    s.appearance.ambient_lighting = AmbientLightingMode::Balanced;
    s.show_filmstrip = true;
    s.recipe.temperature = 0.28;
    s.recipe.vibrance = 0.25;
    s.recompute_histogram();
    s.status_message = Some("Ambient Image Lighting · Balanced (Light Mode)".to_owned());
}

fn scene_ambient_off(s: &mut AppState) {
    scene_editorial(s);
    s.appearance.theme_mode = ThemeMode::Dark;
    s.appearance.ambient_lighting = AmbientLightingMode::Off;
    s.status_message = Some("Ambient Image Lighting · Off (Zero-Cost Bypass)".to_owned());
}

fn scene_workspace_edit(s: &mut AppState) {
    scene_editorial(s);
    s.workspace.config.custom_panels.push(CustomPanelSpec {
        id: "portrait-demo".to_owned(),
        name: "Portrait".to_owned(),
        icon: WorkspaceIconId::Sparkles,
        items: vec![
            CustomPanelItem::Tool {
                card: ToolCardId::WhiteBalance,
            },
            CustomPanelItem::Tool {
                card: ToolCardId::ExposureTone,
            },
            CustomPanelItem::Action {
                button: CustomButtonSpec {
                    id: "demo-auto-tone".to_owned(),
                    label: None,
                    icon: None,
                    action: CustomButtonAction::AutoTone,
                },
            },
        ],
    });
    s.workspace.edit_mode = true;
    s.status_message = Some("Workspace Edit Mode • Drag cards, custom panels & toolbar".to_owned());
    s.workspace.jiggle.kick();
}

fn scene_studio(s: &mut AppState) {
    s.set_workspace_mode(WorkspaceMode::Studio);
    let base = s.recipe.clone();
    if let Ok(look) = darkrune_core::resolve_look("portra_400_cotton", None) {
        let mut next = base.clone();
        if darkrune_core::apply_look_with_seed(
            &mut next,
            &look,
            1.0,
            Some("studio_scene"),
            true,
            darkrune_core::SeedOverride::UsePolicy,
        )
        .is_ok()
        {
            s.studio.look_base_recipe = Some(std::sync::Arc::new(base));
            s.recipe = next;
            s.rehydrate_studio_from_recipe();
            s.status_message = None;
        }
    }
    s.studio.creative_stack_open = false;
    s.studio.selected_creative_layer_id = None;
    s.studio.look_gallery_open = true;
    s.studio.quick_tune_open = false;
    s.recompute_histogram();
}

fn scene_creative_stack(s: &mut AppState) {
    s.set_workspace_mode(WorkspaceMode::Studio);
    let base = s.recipe.clone();
    if let Ok(look) = darkrune_core::resolve_look("cinestill_800t_halation", None) {
        let mut next = base.clone();
        if darkrune_core::apply_look_with_seed(
            &mut next,
            &look,
            1.0,
            Some("creative_stack_scene"),
            true,
            darkrune_core::SeedOverride::UsePolicy,
        )
        .is_ok()
        {
            let mut selected_tex_id = None;
            if let Some(tex) = next.creative_layers.iter_mut().find(|l| {
                matches!(
                    l.kind,
                    darkrune_core::CreativeLayerKind::TextureStack { .. }
                )
            }) {
                tex.blend_if_underlying =
                    Some(darkrune_core::BlendIfRange::new(0.06, 0.22, 0.78, 0.94));
                selected_tex_id = Some(tex.id.clone());
            }
            if let Some(ref mut meta) = next.active_look {
                meta.edited = true;
            }
            s.studio.look_base_recipe = Some(std::sync::Arc::new(base));
            s.recipe = next;
            s.rehydrate_studio_from_recipe();
            if let Some(tid) = selected_tex_id {
                s.studio.selected_creative_layer_id = Some(tid);
            }
            s.status_message = Some(format!(
                "Creative Stack • {} + Screen/Diff Grain + Blend-If",
                look.name
            ));
        }
    }
    s.studio.creative_stack_open = true;
    s.studio.blend_if_open = true;
    s.studio.look_gallery_open = false;
    s.studio.quick_tune_open = false;
    s.recompute_histogram();
}

fn scene_look_remix(s: &mut AppState) {
    s.set_workspace_mode(WorkspaceMode::Studio);
    let base = s.recipe.clone();
    if let (Ok(a), Ok(b)) = (
        darkrune_core::resolve_look("portra_400_cotton", None),
        darkrune_core::resolve_look("cyanotype_sunprint", None),
    ) {
        let remixed = darkrune_core::remix_looks(&a, &b, 0.5, None, None);
        let mut next = base.clone();
        if darkrune_core::apply_look_with_seed(
            &mut next,
            &remixed,
            0.9,
            Some("remix_scene"),
            true,
            darkrune_core::SeedOverride::UsePolicy,
        )
        .is_ok()
        {
            let remix_caption = remixed.name.clone();
            s.studio.look_base_recipe = Some(std::sync::Arc::new(base));
            s.studio.remix_parents = Some((a, b));
            s.studio.active_look_def = Some(std::sync::Arc::new(remixed));
            s.recipe = next;
            s.rehydrate_studio_from_recipe();
            s.status_message = Some(format!("Look Remix • {remix_caption} + Creative Knowledge"));
        }
    }
    let analysis = darkrune_core::analyze_linear_proxy(&s.image.histogram_proxy, &s.recipe, None);
    s.studio.suggestions = darkrune_core::suggest_looks_for_analysis(&analysis);
    s.studio.creative_stack_open = false;
    s.studio.look_gallery_open = true;
    s.studio.knowledge_open = true;
    s.studio.quick_tune_open = true;
    s.recompute_histogram();
}

fn scene_inspector_right(s: &mut AppState) {
    scene_editorial(s);
    s.workspace.config.inspector_side = InspectorSide::Right;
    s.status_message = Some("Inspector Position • Docked Right".to_owned());
}

/// Frame poll handler: advances 180ms hover-intent popovers without requiring extra mouse
/// movement, steps Workspace Edit Mode's jiggle until it settles, and prunes expired floating toasts.
fn poll_app(s: &mut AppState, t: f64, tx: &mut Tx) -> bool {
    app_icon::sync_dock_icon_or_retry(s.appearance.app_icon, tx);
    let now = std::time::Instant::now();
    s.maybe_request_fullres_promotion();
    let mut changed = s.poll_fullres_promotion_tx(tx);
    changed |= s.poll_hover_intent(now);
    if !changed
        && s.hovered_info.is_some()
        && !s.hover_intent.hover_info_ready
        && let Some(since) = s.hover_intent.hovered_info_since
    {
        let elapsed = now.saturating_duration_since(since);
        let delay = std::time::Duration::from_millis(crate::state::HOVER_INTENT_DELAY_MS);
        if elapsed < delay {
            tx.wake_after_key(power::WAKE_HOVER_INTENT, delay - elapsed);
        }
    }
    changed |= s.prune_expired_toasts_at(now);
    match s.next_toast_expiry_instant() {
        Some(deadline) => {
            if s.toast_wake_deadline.get() != Some(deadline) {
                s.toast_wake_deadline.set(Some(deadline));
                tx.wake_after_key(power::WAKE_TOAST, deadline.saturating_duration_since(now));
            }
        }
        None => s.toast_wake_deadline.set(None),
    }
    if !rune::tooling::is_headless() {
        changed |= s.poll_slideshow_tx(tx);
    }
    if s.workspace.edit_mode {
        let allowed = s.window_focused
            && !s.show_settings
            && !s.show_export
            && !s.show_grid_browser
            && !s.slideshow.active
            && !s.workspace.any_modal_or_picker_open()
            && !s.command_palette.open
            && !s.show_about
            && !s.confirm_close
            && !rune::tooling::is_headless();
        let (moved, next) = s.workspace.jiggle.step(t, allowed);
        changed |= moved;
        if let Some(delay) = next {
            tx.wake_after_key(power::WAKE_JIGGLE, delay);
        }
    }
    changed
}

/// Named states for `--scene`, `--snap` and the at-rest tests.
#[allow(clippy::type_complexity)]
const SCENES: &[(&str, fn(&mut AppState))] = &[
    ("default", |_| {}),
    ("studio", scene_studio),
    ("creative-stack", scene_creative_stack),
    ("look-remix", scene_look_remix),
    ("editorial", scene_editorial),
    ("color", scene_color),
    ("color-master", scene_color_master),
    ("color-advanced", scene_color_advanced),
    ("skin-tone", scene_skin_tone),
    ("tone-curve", scene_tone_curve),
    ("split", scene_split),
    ("filmstrip", scene_filmstrip),
    ("grid-browser", scene_grid_browser),
    ("list-view", scene_list_view),
    ("ai-review", scene_ai_review),
    ("compare-variant", scene_compare_variant),
    ("clipboard-styles", scene_clipboard_styles),
    ("export-recipes", scene_export_recipes),
    ("export-output", scene_export_output),
    ("loupe", scene_loupe),
    ("layers", scene_layers_ai_select),
    ("layers-ai-select", scene_layers_ai_select),
    ("layers-mask", scene_layers_mask),
    ("layers-magic", crate::masks_ui::scene_layers_magic),
    ("layers-auto-mask", crate::masks_ui::scene_layers_auto_mask),
    (
        "layers-magic-masks",
        crate::masks_ui::scene_layers_magic_masks,
    ),
    ("layers-grayscale", scene_layers_grayscale),
    ("heal-clone", scene_heal_clone),
    ("film-negative", scene_film_negative),
    ("camera-profiles", scene_camera_profiles),
    ("proof-margin", scene_proof_margin),
    ("settings-ai-models", scene_settings_ai_models),
    ("settings-shortcuts", scene_settings_shortcuts),
    ("settings-appearance-light", scene_settings_appearance_light),
    ("settings-appearance-dark", scene_settings_appearance_dark),
    ("settings-mcp-light", scene_settings_mcp_light),
    ("editorial-light", scene_editorial_light),
    ("color-light", scene_color_light),
    ("editorial-paddle-light", scene_editorial_paddle_light),
    ("ambient-studio", scene_ambient_studio),
    ("ambient-flipped", scene_ambient_flipped),
    ("ambient-warm", scene_ambient_warm),
    ("ambient-cool", scene_ambient_cool),
    ("ambient-light-mode", scene_ambient_light_mode),
    ("ambient-off", scene_ambient_off),
    ("workspace-edit", scene_workspace_edit),
    ("inspector-right", scene_inspector_right),
    ("crop", scene_crop),
    ("crop-spiral", scene_crop_spiral),
    ("lens-keystone", scene_lens_keystone),
    ("levels", scene_levels),
    ("bw", scene_bw),
    ("detail", scene_detail),
    ("grain", scene_grain),
    ("warnings", scene_warnings),
    ("settings", scene_settings),
    ("metadata", crate::metadata_view::scene_metadata),
    ("soft-proof", crate::proof_ui::scene_soft_proof),
    ("color-midtone", |s| {
        scene_color(s);
        s.color_balance_view = ColorBalanceView::Midtones;
    }),
    ("warm-film", |s| s.apply_preset("warm_film")),
    ("editorial-bw", |s| s.apply_preset("editorial_bw")),
    ("slideshow", |s| {
        s.start_slideshow(4.0);
    }),
];

fn main() {
    let headless_snap = std::env::args().any(|a| a == "--snap" || a.starts_with("--snap="));
    let has_scene = std::env::args().any(|a| a == "--scene" || a.starts_with("--scene="));
    if !headless_snap && !has_scene {
        rune::promote_launch_qos();
        // Keep a single live Darkrune GUI instance (including bundled macOS `.app` launches via
        // `dr open <photo>`) so secondary invocations forward args into the live window instead of
        // colliding on Local MCP / sidecars.
        if !rune::single_instance_with(
            "app.darkrune.desktop",
            rune::SingleInstanceOptions::new().macos_bundled(true),
        ) {
            return;
        }
        rune::prewarm_gpu();
        // Dirty sidecars are flushed on `on_visibility(false)`, `on_power`,
        // `on_quit_request_with_reason` (SessionEnd), and `on_quit` before `fast_exit` runs.
        rune::fast_exit(|| {});
    }

    rune::text::set_pretty_wrap(true);
    let spec = AppSpec::<AppState> {
        min_size: Some(size::WINDOW_MIN),
        fonts: rune_theme_opencode::FONTS,
        families: rune_theme_opencode::FAMILIES,
        poll: Some(poll_app),
        scenes: SCENES,
        ..AppSpec::new("Darkrune", size::WINDOW_DEFAULT, AppState::default, view)
    };

    let mut initial_state = AppState::default();
    if headless_snap || has_scene {
        initial_state.appearance = crate::ui::UiAppearanceConfig::default();
        initial_state.workspace = workspace_state::WorkspaceRuntimeState::default();
        initial_state.ephemeral_scene = true;
    } else {
        // On Windows/Linux, `rune::set_app_icon` attaches the icon to newly created windows when
        // called before `App::run()`. On macOS this safely defers until `isFinishedLaunching()`.
        app_icon::sync_dock_icon_if_needed(initial_state.appearance.app_icon);
    }
    let initial_scheme = initial_state.appearance.window_color_scheme();
    let initial_menus = build_menu_items(&initial_state);

    let mut app = App::new(spec)
        .color_scheme(initial_scheme)
        .titlebar(Titlebar::new(size::TITLEBAR_H))
        .standard_menus()
        .tab_visits_controls(true)
        .macos_window(MacWindowOptions::default().color_space(MacColorSpace::Srgb))
        .prewarm_effects(PrewarmEffects::NONE)
        // Motion nobody is steering (light fades, settling panels) looks the same at 60 Hz and
        // costs half of 120. An unfocused window needs less still.
        .ambient_fps(60.0)
        .unfocused_fps(30.0)
        .release_gpu_when_minimized(std::time::Duration::from_secs(30))
        .trim_c_heap_at_rest(true)
        .compositor(DarkroomCompositor::default())
        .on_rest(|s, _tx| s.on_rest_reclaim())
        .on_active_trim(|s, _tx| s.on_active_trim())
        .on_visibility(|s, visible, tx| {
            if !visible {
                s.flush_dirty_sidecar_quiet_tx(tx);
            }
        })
        .on_power(|s, _event, tx| {
            s.flush_dirty_sidecar_quiet_tx(tx);
        })
        .on_placement(|s, placement, _tx| {
            if !s.ephemeral_scene {
                window_placement::save_window_placement(placement);
            }
            false
        })
        .on_modifiers(|s, mods, tx| {
            s.current_mods = mods;
            tx.live_only();
        })
        .on_focus(|s, focused, tx| {
            s.window_focused = focused;
            if !focused {
                s.current_mods = Mods::default();
                s.cancel_rail_resize();
                s.end_workspace_drag_tx(true, tx);
                s.end_speed_edit_tx(tx);
            } else {
                app_icon::refresh_dock_tile_display();
                s.workspace.jiggle.kick();
            }
        })
        .on_close_request(|s, _| {
            if s.is_dirty() && s.image.source_path.is_some() {
                s.confirm_close = true;
                CloseResponse::Defer
            } else {
                s.cancel_all_model_downloads();
                CloseResponse::Close
            }
        })
        .on_quit_request_with_reason(|s, reason, tx| {
            if reason.is_session_end() {
                s.flush_dirty_sidecar_quiet_tx(tx);
                rune::QuitResponse::Quit
            } else if s.is_dirty() && s.image.source_path.is_some() {
                s.confirm_close = true;
                rune::QuitResponse::Defer
            } else {
                rune::QuitResponse::Quit
            }
        })
        .on_quit(|s, tx| {
            s.flush_dirty_sidecar_quiet_tx(tx);
            s.cancel_all_model_downloads();
        })
        .on_open_files(|s, files, tx| {
            if let Some(first) = files.first() {
                if first.is_dir() {
                    s.open_folder_tx(first.clone(), tx);
                } else {
                    s.open_image_path_tx(first.clone(), tx);
                }
            }
        })
        .on_open_args(|s, launch, tx| {
            let args: Vec<String> = launch
                .args()
                .iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            s.apply_launch_args_tx(&args, launch.cwd(), tx);
        });

    if !headless_snap
        && !has_scene
        && let Some(saved) = window_placement::load_window_placement()
    {
        app = app.window_placement(saved);
    }

    for item in initial_menus {
        app = app.menu_item(item);
    }

    let handle = app.handle();
    app.init(move || {
        initial_state.app_handle = Some(handle.clone());
        initial_state.updater_available =
            crate::updater::start(headless_snap || has_scene || rune::tooling::is_headless())
                .is_ok();
        // The native menu was built before launch (updater not yet started); resend it once now so
        // "Check for Updates…" is enabled without waiting for the first user action.
        handle.update_if(|s: &mut AppState, _| {
            s.sync_native_menu();
            false
        });
        if !headless_snap {
            initial_state.init_mcp_if_enabled();
        }
        if !headless_snap && !has_scene {
            let extra = rune::tooling::extra_args().to_vec();
            let cwd = std::env::current_dir().ok();
            let (has_target, has_slideshow) =
                lifecycle::parse_launch_target_and_slideshow(&extra, cwd.as_deref());
            if has_target.is_some() || has_slideshow.is_some() {
                handle.update_if(move |s, tx| s.apply_launch_args_tx(&extra, cwd.as_deref(), tx));
            }
        }
        initial_state
    })
    .run();
}

#[cfg(test)]
mod power_tests;
#[cfg(test)]
mod scroll_tests;
#[cfg(test)]
mod studio_layout_tests;
#[cfg(test)]
mod wave1a_tests;
#[cfg(test)]
mod workspace_tests;
