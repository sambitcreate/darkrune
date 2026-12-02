//! Layers-tab hooks for the 2026-11 wave-2 masking tools: **Magic Brush** canvas tool
//! (click = add, ⌥Click = subtract), per-mask **Feather** + **Refine**, and **Copy Mask From**.
//! Every edit routes through [`darkrune_core::mask_ops::apply_mask_op`] (shared with
//! `dr layer …` and MCP `darkrune_edit_layers`) and lands as one undoable recipe change.

use std::sync::Arc;

use darkrune_core::{
    DevelopRecipe, LayerMaskItem, MAX_ADJUSTMENT_LAYERS, MaskShape,
    magic_mask::{MAGIC_DEFAULT_TOLERANCE, MagicMaskParams, MaskGuide},
    mask_ops::{MaskOp, apply_mask_op},
    mask_refine::{MAX_MASK_FEATHER, RefineParams},
};
use darkrune_decode::mask_guide_from_image;
use rune::{El, Tx, col, row, text};
use rune_kit::Kit;

use crate::layers_panel::tool_param_capsule;
use crate::state::{AppState, CanvasTool};
use crate::tokens::{self, border, size, space, ty};
use crate::ui::lighting::MARK_FLAT;
use crate::widgets::{crop_pill_btn, develop_slider_sized};

/// Transient (non-recipe) Magic Brush / Refine tool settings plus a per-image guide cache.
pub struct MasksUiState {
    pub magic_tolerance: f32,
    pub magic_contiguous: bool,
    pub magic_subtract: bool,
    pub refine: RefineParams,
    pub copy_invert: bool,
    /// Brush/Eraser "Auto Mask": on release, the stroke's dabs are re-applied edge-aware.
    pub auto_mask: bool,
    /// Keyed by a `Weak` to the decoded image (not a raw address), so a later photo that is
    /// allocated at the same address can never be served the previous photo's guide.
    guide_cache: Option<(
        std::sync::Weak<darkrune_decode::LinearImage>,
        Arc<MaskGuide>,
    )>,
}

impl Default for MasksUiState {
    fn default() -> Self {
        Self {
            magic_tolerance: MAGIC_DEFAULT_TOLERANCE,
            magic_contiguous: true,
            magic_subtract: false,
            refine: RefineParams::default(),
            copy_invert: false,
            auto_mask: false,
            guide_cache: None,
        }
    }
}

impl MasksUiState {
    pub fn hash_ui_state(&self, h: &mut impl std::hash::Hasher) {
        use std::hash::Hash;
        self.magic_tolerance.to_bits().hash(h);
        self.magic_contiguous.hash(h);
        self.magic_subtract.hash(h);
        self.refine.radius.to_bits().hash(h);
        self.refine.epsilon.to_bits().hash(h);
        self.copy_invert.hash(h);
        self.auto_mask.hash(h);
    }
}

impl AppState {
    /// Lazily builds (and caches per decoded image) the deterministic 512² Lab mask guide.
    fn mask_guide(&mut self) -> Arc<MaskGuide> {
        if let Some((k, g)) = &self.masks_ui.guide_cache
            && k.upgrade()
                .is_some_and(|img| Arc::ptr_eq(&img, &self.image))
        {
            return g.clone();
        }
        let g = Arc::new(mask_guide_from_image(&self.image));
        self.masks_ui.guide_cache = Some((Arc::downgrade(&self.image), g.clone()));
        g
    }

    /// Applies a shared [`MaskOp`] to the live recipe as a single undoable change.
    pub fn apply_mask_op_live(&mut self, op: MaskOp) {
        let guide = op.needs_guide().then(|| self.mask_guide());
        let mut next = self.recipe.clone();
        match apply_mask_op(&mut next.layers, &op, guide.as_deref()) {
            Ok(out) => {
                next.preset_name = None;
                self.active_layer_index = Some(out.layer);
                self.commit_recipe_change(next, out.summary);
            }
            Err(e) => self.status_message = Some(e.to_string()),
        }
    }

    pub fn apply_mask_op_tx(&mut self, op: MaskOp, tx: &mut Tx) {
        self.apply_mask_op_live(op);
        self.sync_window_state(tx);
    }

    /// Brush/Eraser drag release with **Auto Mask** on: moves the dabs this drag appended to the
    /// `BrushStrokes` item at `(layer_idx, mask_idx)` into an edge-aware Auto Mask raster item
    /// (colour similarity to each dab centre). Undo is handled by the caller's drag snapshot.
    pub fn auto_mask_finish_brush_drag(&mut self, layer_idx: usize, mask_idx: usize) {
        if !self.masks_ui.auto_mask {
            return;
        }
        let Some(snapshot) = self.drag_undo_snapshot.as_ref() else {
            return;
        };
        let prev_item = snapshot
            .layers
            .get(layer_idx)
            .and_then(|l| l.masks.get(mask_idx))
            .cloned();
        let prev_len = match prev_item.as_ref().map(|m| &m.shape) {
            Some(MaskShape::BrushStrokes { strokes }) => strokes.len(),
            _ => 0,
        };
        let Some(layer) = self.recipe.layers.get_mut(layer_idx) else {
            return;
        };
        let Some(MaskShape::BrushStrokes { strokes }) =
            layer.masks.get_mut(mask_idx).map(|m| &mut m.shape)
        else {
            return;
        };
        if strokes.len() <= prev_len {
            return;
        }
        let dabs: Vec<_> = strokes.drain(prev_len..).collect();
        if prev_item.is_none() {
            // The BrushStrokes item was created by this drag; drop it again.
            layer.masks.remove(mask_idx);
        }
        let tolerance = self.masks_ui.magic_tolerance;
        let guide = self.mask_guide();
        let op = MaskOp::AutoBrush {
            layer: layer_idx,
            dabs,
            tolerance,
        };
        if let Err(e) = apply_mask_op(&mut self.recipe.layers, &op, Some(&guide)) {
            self.status_message = Some(e.to_string());
        } else {
            self.status_message = Some(format!("Auto Mask brush (ΔE {tolerance:.0})"));
        }
    }

    /// Magic Brush click at source UV: adds (or with ⌥ / Subtract mode, subtracts) a colour
    /// selection on the active layer, creating a "Magic Brush" layer when none is selected.
    pub fn magic_brush_click(&mut self, uv: [f32; 2]) {
        let subtract = self.masks_ui.magic_subtract ^ self.current_mods.alt;
        let layer = self
            .active_layer_index
            .filter(|&i| i < self.recipe.layers.len());
        self.apply_mask_op_live(MaskOp::Magic {
            layer,
            params: MagicMaskParams {
                seed: uv,
                tolerance: self.masks_ui.magic_tolerance,
                contiguous: self.masks_ui.magic_contiguous,
            },
            subtract,
            feather: 0.0,
        });
    }
}

/// Magic Brush tool pill (third tool row in MASK TOOLS).
pub fn magic_tool_row(s: &AppState, k: &Kit) -> El {
    row().w_full().gap(space::XS).child(crop_pill_btn(
        k,
        "tool-magic-brush",
        "radio",
        "Magic Brush: click to select similar colour, ⌥Click to subtract",
        "Magic Brush",
        size::PILL_COMPACT_H,
        s.active_tool == CanvasTool::MagicBrush,
        k.c.text_muted,
        |s, tx| s.set_canvas_tool_tx(CanvasTool::MagicBrush, tx),
    ))
}

/// Magic Brush options sub-panel (shown while the tool is active).
pub fn magic_brush_panel(s: &AppState, k: &Kit) -> Option<El> {
    if s.active_tool != CanvasTool::MagicBrush {
        return None;
    }
    let m = &s.masks_ui;
    let mode_row = row()
        .key("magic-mode-row")
        .role("radiogroup")
        .label("Magic Brush selection mode")
        .w_full()
        .gap(space::PILL_GAP)
        .child(crop_pill_btn(
            k,
            "magic-contiguous",
            "radio",
            "Contiguous flood fill from the clicked point",
            "Contiguous",
            size::PILL_COMPACT_H,
            m.magic_contiguous,
            k.c.text_muted,
            |s, _| s.masks_ui.magic_contiguous = true,
        ))
        .child(crop_pill_btn(
            k,
            "magic-global",
            "radio",
            "Select similar colour across the whole image",
            "Global",
            size::PILL_COMPACT_H,
            !m.magic_contiguous,
            k.c.text_muted,
            |s, _| s.masks_ui.magic_contiguous = false,
        ));
    let op_row = row()
        .key("magic-op-row")
        .role("radiogroup")
        .label("Magic Brush combine mode")
        .w_full()
        .gap(space::PILL_GAP)
        .child(crop_pill_btn(
            k,
            "magic-add",
            "radio",
            "Add selection to the layer mask (Click)",
            "+ Add",
            size::PILL_COMPACT_H,
            !m.magic_subtract,
            k.c.text_muted,
            |s, _| s.masks_ui.magic_subtract = false,
        ))
        .child(crop_pill_btn(
            k,
            "magic-subtract",
            "radio",
            "Subtract selection from the layer mask (⌥Click)",
            "− Subtract",
            size::PILL_COMPACT_H,
            m.magic_subtract,
            k.c.text_muted,
            |s, _| s.masks_ui.magic_subtract = true,
        ));
    let theme = tokens::active_theme();
    Some(
        col()
            .key("magic-brush-controls")
            .w_full()
            .gap(space::SM)
            .py(space::MD)
            .radius(theme.control_radius)
            .continuous_corners()
            .fill(theme.recessed_bg)
            .border(border::HAIRLINE, theme.border)
            .mark(MARK_FLAT)
            .child(
                row().w_full().px(space::MD).child(
                    text("Click a colour on the photo · ⌥Click subtracts")
                        .font(ty::caption(k))
                        .color(theme.ink_faint),
                ),
            )
            .child(tool_param_capsule(
                k,
                "sl-magic-tolerance",
                "Tolerance ΔE",
                m.magic_tolerance,
                1.0..=100.0,
                format!("{:.0}", m.magic_tolerance),
                MAGIC_DEFAULT_TOLERANCE,
                |s, v| s.masks_ui.magic_tolerance = v,
            ))
            .child(row().w_full().px(space::MD).child(mode_row))
            .child(row().w_full().px(space::MD).child(op_row)),
    )
}

/// Brush/Eraser **Auto Mask** toggle + similarity tolerance (shown while Brush/Eraser is active).
pub fn auto_mask_brush_controls(s: &AppState, k: &Kit) -> Option<El> {
    if !matches!(s.active_tool, CanvasTool::Brush | CanvasTool::Eraser) {
        return None;
    }
    let on = s.masks_ui.auto_mask;
    let mut c = col().w_full().gap(space::XS).child(crop_pill_btn(
        k,
        "brush-auto-mask",
        "checkbox",
        "Auto Mask: only paint colours similar to the brush centre (applied on release)",
        if on { "Auto Mask ✓" } else { "Auto Mask" },
        size::PILL_COMPACT_H,
        on,
        k.c.text_muted,
        |s, _| s.masks_ui.auto_mask = !s.masks_ui.auto_mask,
    ));
    if on {
        c = c.child(tool_param_capsule(
            k,
            "sl-auto-mask-tolerance",
            "Auto Mask ΔE",
            s.masks_ui.magic_tolerance,
            1.0..=100.0,
            format!("{:.0}", s.masks_ui.magic_tolerance),
            MAGIC_DEFAULT_TOLERANCE,
            |s, v| s.masks_ui.magic_tolerance = v,
        ));
    }
    Some(c)
}

/// Per-mask Post-Blur slider (omitted for gradient shapes with native Feather) + Refine button.
pub fn mask_item_tools(
    s: &AppState,
    k: &Kit,
    layer_idx: usize,
    mask_idx: usize,
    item: &LayerMaskItem,
    width: f32,
) -> El {
    let mut c = col().w_full().gap(space::XS);
    let has_native_feather = matches!(
        item.shape,
        MaskShape::LinearGradient { .. } | MaskShape::RadialGradient { .. }
    );
    if !has_native_feather {
        c = c.child(develop_slider_sized(
            k,
            format!("sl-mask-feather-{layer_idx}-{mask_idx}"),
            "Post-Blur",
            None,
            width,
            item.feather,
            0.0..=MAX_MASK_FEATHER,
            format!("{:.1}%", item.feather * 100.0),
            0.0,
            true,
            move |rec: &mut DevelopRecipe, v: f32| {
                if let Some(l) = rec.layers.get_mut(layer_idx)
                    && let Some(m) = l.masks.get_mut(mask_idx)
                {
                    m.feather = v.clamp(0.0, MAX_MASK_FEATHER);
                }
            },
        ));
    }
    if !matches!(item.shape, MaskShape::LumaRange { .. }) {
        let refined = item.source.as_ref().is_some_and(|p| p.refine.is_some());
        let params = s.masks_ui.refine;
        c = c.child(row().w_full().gap(space::XS).child(crop_pill_btn(
            k,
            format!("mask-refine-{layer_idx}-{mask_idx}"),
            "button",
            "Refine Mask: snap this mask to image edges (guided filter)",
            if refined {
                "Refine Again"
            } else {
                "Refine Mask"
            },
            size::PILL_COMPACT_H,
            refined,
            k.c.text_muted,
            move |s, tx| {
                s.apply_mask_op_tx(
                    MaskOp::Refine {
                        layer: layer_idx,
                        mask: Some(mask_idx),
                        params,
                    },
                    tx,
                );
            },
        )));
    }
    c
}

const COPY_LABELS: [&str; MAX_ADJUSTMENT_LAYERS] = [
    "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16",
];
/// Copy-source pills per row (16 layers → at most 2 rows of 8).
const COPY_PILLS_PER_ROW: usize = 8;

/// "Copy Mask From" row: one pill per other layer + an Invert toggle.
pub fn copy_mask_row(s: &AppState, k: &Kit, layer_idx: usize) -> Option<El> {
    let n = s.recipe.layers.len().min(MAX_ADJUSTMENT_LAYERS);
    if n < 2 {
        return None;
    }
    let sources: Vec<usize> = (0..n).filter(|&i| i != layer_idx).collect();
    let mut pills = col().w_full().gap(space::XXS);
    for chunk in sources.chunks(COPY_PILLS_PER_ROW) {
        let mut pill_row = row().w_full().items_center().gap(space::XXS);
        for &src in chunk {
            pill_row = pill_row.child(crop_pill_btn(
                k,
                format!("mask-copy-from-{layer_idx}-{src}"),
                "button",
                format!("Copy mask from layer {}", src + 1),
                COPY_LABELS[src],
                size::PILL_COMPACT_H,
                false,
                k.c.text_muted,
                move |s, tx| {
                    let invert = s.masks_ui.copy_invert;
                    s.apply_mask_op_tx(
                        MaskOp::CopyFrom {
                            src,
                            dst: layer_idx,
                            invert,
                        },
                        tx,
                    );
                },
            ));
        }
        pills = pills.child(pill_row);
    }
    Some(
        col()
            .key(format!("mask-copy-row-{layer_idx}"))
            .w_full()
            .gap(space::XS)
            .child(
                row()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(space::XS)
                    .child(
                        text("Copy Mask From Layer")
                            .font(ty::caption(k))
                            .color(k.c.text_muted),
                    )
                    .child(crop_pill_btn(
                        k,
                        format!("mask-copy-invert-{layer_idx}"),
                        "checkbox",
                        "Copy the inverted mask",
                        "Invert Copy",
                        size::PILL_COMPACT_H,
                        s.masks_ui.copy_invert,
                        k.c.text_muted,
                        |s, _| s.masks_ui.copy_invert = !s.masks_ui.copy_invert,
                    )),
            )
            .child(pills),
    )
}

/// Caption for a Magic Brush raster mask item.
pub fn magic_mask_caption(w: u32, h: u32, m: MagicMaskParams, item: &LayerMaskItem) -> String {
    format!(
        "{w}×{h} Magic Brush · ΔE {:.0} · {}{}",
        m.tolerance,
        if m.contiguous { "contiguous" } else { "global" },
        if item.source.as_ref().is_some_and(|p| p.refine.is_some()) {
            " · refined"
        } else {
            ""
        }
    )
}

/// Headless `--scene layers-magic`: Magic Brush active with a magic + refined mask, a feathered
/// gradient, and the Copy Mask From row visible.
pub fn scene_layers_magic(s: &mut AppState) {
    crate::scene_layers_mask(s);
    s.active_layer_index = Some(0);
    s.set_canvas_tool(CanvasTool::MagicBrush);
    s.masks_ui.magic_tolerance = 18.0;
    if let Some(l) = s.recipe.layers.get_mut(0) {
        l.masks.truncate(1);
        if let Some(m) = l.masks.first_mut() {
            m.feather = 0.02;
        }
    }
    s.magic_brush_click([0.5, 0.2]);
    s.apply_mask_op_live(MaskOp::Refine {
        layer: 0,
        mask: Some(1),
        params: RefineParams::default(),
    });
}

/// Headless `--scene layers-magic-masks`: same as `layers-magic` with the LAYERS card collapsed
/// so the COMBINE MASKS card (Feather / Refine / Copy Mask From) is on screen.
pub fn scene_layers_magic_masks(s: &mut AppState) {
    scene_layers_magic(s);
    s.layers_open = false;
    // Fill to 12 layers so the Copy Mask From pills wrap onto a second row.
    while s.recipe.layers.len() < 12 {
        let n = s.recipe.layers.len() + 1;
        s.recipe
            .layers
            .push(darkrune_core::AdjustmentLayer::new_filled(
                format!("layer-{n}"),
                format!("Layer {n}"),
            ));
    }
    s.active_layer_index = Some(0);
}

/// Headless `--scene layers-auto-mask`: Brush tool with Auto Mask on (COMBINE MASKS visible).
pub fn scene_layers_auto_mask(s: &mut AppState) {
    scene_layers_magic(s);
    s.recipe.layers.truncate(1);
    if let Some(l) = s.recipe.layers.get_mut(0) {
        l.masks.truncate(1);
    }
    s.set_canvas_tool(CanvasTool::Brush);
    s.masks_ui.auto_mask = true;
    s.layers_open = false;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gui_magic_brush_refine_copy_and_undo() {
        let mut s = AppState::default();
        crate::scene_layers_mask(&mut s);
        let layers_before = s.recipe.layers.len();
        s.active_layer_index = None;
        s.set_canvas_tool(CanvasTool::MagicBrush);
        assert_eq!(s.active_tool, CanvasTool::MagicBrush);
        s.magic_brush_click([0.5, 0.2]);
        assert_eq!(
            s.recipe.layers.len(),
            layers_before + 1,
            "new Magic Brush layer"
        );
        let idx = s.active_layer_index.unwrap();
        let item = &s.recipe.layers[idx].masks[0];
        assert!(item.source.as_ref().unwrap().magic.is_some());

        // ⌥Click subtracts on the active layer.
        s.current_mods.alt = true;
        s.magic_brush_click([0.5, 0.8]);
        s.current_mods.alt = false;
        assert_eq!(
            s.recipe.layers[idx].masks[1].op,
            darkrune_core::MaskCombineOp::Subtract
        );

        s.apply_mask_op_live(MaskOp::Refine {
            layer: idx,
            mask: Some(0),
            params: RefineParams::default(),
        });
        assert!(
            s.recipe.layers[idx].masks[0]
                .source
                .as_ref()
                .unwrap()
                .refine
                .is_some()
        );

        s.apply_mask_op_live(MaskOp::CopyFrom {
            src: idx,
            dst: 0,
            invert: true,
        });
        assert_eq!(s.recipe.layers[0].masks, s.recipe.layers[idx].masks);
        assert_eq!(s.recipe.layers[0].inverted, !s.recipe.layers[idx].inverted);

        // Auto Mask brush: a brush drag is converted into an edge-aware raster item on release.
        s.masks_ui.auto_mask = true;
        s.active_layer_index = Some(idx);
        s.set_canvas_tool(CanvasTool::Brush);
        let before_masks = s.recipe.layers[idx].masks.len();
        s.drag_undo_snapshot = Some(s.recipe.clone());
        s.recipe.layers[idx]
            .masks
            .push(LayerMaskItem::new(MaskShape::BrushStrokes {
                strokes: vec![darkrune_core::BrushDab::default()],
            }));
        let mi = s.recipe.layers[idx].masks.len() - 1;
        s.layer_drag = Some(crate::state::LayerDragState::Brush {
            layer_idx: idx,
            mask_idx: mi,
            erase: false,
        });
        s.finish_canvas_tool_drag();
        let masks = &s.recipe.layers[idx].masks;
        assert_eq!(
            masks.len(),
            before_masks + 1,
            "BrushStrokes replaced by Auto Mask raster"
        );
        assert!(
            masks
                .last()
                .unwrap()
                .source
                .as_ref()
                .unwrap()
                .auto_brush
                .is_some()
        );

        // Every op is one undo step: undo the auto-mask drag, then the copy.
        s.undo();
        assert_eq!(s.recipe.layers[0].masks, s.recipe.layers[idx].masks);
        s.undo();
        assert_ne!(s.recipe.layers[0].masks, s.recipe.layers[idx].masks);
    }
}
