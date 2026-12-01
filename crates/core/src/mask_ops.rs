//! Single shared entry point for the 2026-11 wave-2 mask operations (Magic Brush, Refine Mask,
//! Copy Mask From, Feather) so the GUI, `dr layer …` CLI and MCP `darkrune_edit_layers` apply
//! byte-identical edits to a recipe's adjustment layers.

use serde::{Deserialize, Serialize};

use crate::CoreError;
use crate::layers::{AdjustmentLayer, MAX_ADJUSTMENT_LAYERS, MAX_MASKS_PER_LAYER, MaskShape};
use crate::magic_mask::{MagicMaskParams, MaskGuide, copy_layer_mask, magic_mask_item};
use crate::mask_refine::{RefineParams, refine_mask_item, sanitize_feather};

/// A mask operation targeting `layers[...]` of a [`crate::DevelopRecipe`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum MaskOp {
    /// Magic Brush colour select at `params.seed`, pushed as an `Add`/`Subtract` mask item.
    /// `layer: None` creates a new "Magic Brush" layer.
    Magic {
        layer: Option<usize>,
        params: MagicMaskParams,
        #[serde(default)]
        subtract: bool,
        #[serde(default)]
        feather: f32,
    },
    /// Guided-filter refinement of `mask` (or every spatial mask when `None`) against the image.
    Refine {
        layer: usize,
        mask: Option<usize>,
        params: RefineParams,
    },
    /// Replace `dst`'s masks with a copy of `src`'s (optionally the exact complement).
    CopyFrom {
        src: usize,
        dst: usize,
        #[serde(default)]
        invert: bool,
    },
    /// Edge-aware Auto Mask brush: dabs weighted by colour similarity to the colour under each
    /// dab centre, painted into the layer's Auto Mask raster item.
    AutoBrush {
        layer: usize,
        dabs: Vec<crate::layers::BrushDab>,
        tolerance: f32,
    },
    /// Set the Gaussian feather of `mask` (or every mask when `None`).
    Feather {
        layer: usize,
        mask: Option<usize>,
        amount: f32,
    },
}

impl MaskOp {
    /// Whether the op needs the image guide (Magic Brush / Refine).
    pub const fn needs_guide(&self) -> bool {
        matches!(
            self,
            Self::Magic { .. } | Self::Refine { .. } | Self::AutoBrush { .. }
        )
    }
}

/// Outcome of [`apply_mask_op`]: the touched layer index and a human summary.
#[derive(Clone, Debug, PartialEq)]
pub struct MaskOpOutcome {
    pub layer: usize,
    pub summary: String,
}

fn check_layer(layers: &[AdjustmentLayer], idx: usize) -> Result<(), CoreError> {
    if idx >= layers.len() {
        return Err(CoreError::Validation(format!(
            "Layer #{idx} not found (photo has {} layer(s))",
            layers.len()
        )));
    }
    Ok(())
}

fn unique_layer_id(layers: &[AdjustmentLayer]) -> String {
    let mut n = layers.len() + 1;
    loop {
        let id = format!("layer-{n}");
        if !layers.iter().any(|l| l.id == id) {
            return id;
        }
        n += 1;
    }
}

/// Applies `op` to `layers`. `guide` is required for [`MaskOp::needs_guide`] ops.
pub fn apply_mask_op(
    layers: &mut Vec<AdjustmentLayer>,
    op: &MaskOp,
    guide: Option<&MaskGuide>,
) -> Result<MaskOpOutcome, CoreError> {
    let need_guide = || {
        guide.ok_or_else(|| CoreError::Validation("This mask operation needs the image".to_owned()))
    };
    match op {
        MaskOp::Magic {
            layer,
            params,
            subtract,
            feather,
        } => {
            let g = need_guide()?;
            let idx = match layer {
                Some(i) => {
                    check_layer(layers, *i)?;
                    *i
                }
                None => {
                    if layers.len() >= MAX_ADJUSTMENT_LAYERS {
                        return Err(CoreError::Validation(format!(
                            "Maximum {MAX_ADJUSTMENT_LAYERS} adjustment layers reached"
                        )));
                    }
                    let id = unique_layer_id(layers);
                    layers.push(AdjustmentLayer::new(id, "Magic Brush"));
                    layers.len() - 1
                }
            };
            if layers[idx].masks.len() >= MAX_MASKS_PER_LAYER {
                return Err(CoreError::Validation(format!(
                    "Layer #{idx} already has the maximum {MAX_MASKS_PER_LAYER} masks"
                )));
            }
            let item = magic_mask_item(g, *params, *subtract, *feather);
            let p = item
                .source
                .as_ref()
                .and_then(|s| s.magic)
                .unwrap_or(*params);
            layers[idx].masks.push(item);
            Ok(MaskOpOutcome {
                layer: idx,
                summary: format!(
                    "Magic Brush {} at ({:.3}, {:.3}) ΔE {:.1}{} on layer #{idx}",
                    if *subtract { "subtract" } else { "add" },
                    p.seed[0],
                    p.seed[1],
                    p.tolerance,
                    if p.contiguous {
                        " contiguous"
                    } else {
                        " global"
                    },
                ),
            })
        }
        MaskOp::Refine {
            layer,
            mask,
            params,
        } => {
            let g = need_guide()?;
            check_layer(layers, *layer)?;
            let l = &mut layers[*layer];
            let targets: Vec<usize> = match mask {
                Some(m) if *m < l.masks.len() => vec![*m],
                Some(m) => {
                    return Err(CoreError::Validation(format!(
                        "Mask #{m} not found on layer #{layer} ({} mask(s))",
                        l.masks.len()
                    )));
                }
                None => (0..l.masks.len())
                    .filter(|&i| !matches!(l.masks[i].shape, MaskShape::LumaRange { .. }))
                    .collect(),
            };
            if targets.is_empty() {
                return Err(CoreError::Validation(format!(
                    "Layer #{layer} has no spatial mask to refine"
                )));
            }
            for &m in &targets {
                l.masks[m] = refine_mask_item(&l.masks[m], g, *params)?;
            }
            let p = params.sanitized();
            Ok(MaskOpOutcome {
                layer: *layer,
                summary: format!(
                    "Refined {} mask(s) on layer #{layer} (radius {:.0}px, ε {:.4})",
                    targets.len(),
                    p.radius,
                    p.epsilon
                ),
            })
        }
        MaskOp::AutoBrush {
            layer,
            dabs,
            tolerance,
        } => {
            let g = need_guide()?;
            check_layer(layers, *layer)?;
            if dabs.is_empty() || dabs.len() > crate::layers::MAX_BRUSH_DABS_PER_MASK {
                return Err(CoreError::Validation(format!(
                    "Auto Mask brush needs 1..={} dabs",
                    crate::layers::MAX_BRUSH_DABS_PER_MASK
                )));
            }
            let m = crate::magic_mask::apply_auto_brush(&mut layers[*layer], g, dabs, *tolerance)?;
            Ok(MaskOpOutcome {
                layer: *layer,
                summary: format!(
                    "Auto Mask brush: {} dab(s) into mask #{m} on layer #{layer}",
                    dabs.len()
                ),
            })
        }
        MaskOp::CopyFrom { src, dst, invert } => {
            copy_layer_mask(layers, *src, *dst, *invert)?;
            Ok(MaskOpOutcome {
                layer: *dst,
                summary: format!(
                    "Copied{} mask from layer #{src} to layer #{dst}",
                    if *invert { " inverted" } else { "" }
                ),
            })
        }
        MaskOp::Feather {
            layer,
            mask,
            amount,
        } => {
            check_layer(layers, *layer)?;
            let f = sanitize_feather(*amount);
            let l = &mut layers[*layer];
            match mask {
                Some(m) => {
                    let n = l.masks.len();
                    let item = l.masks.get_mut(*m).ok_or_else(|| {
                        CoreError::Validation(format!(
                            "Mask #{m} not found on layer #{layer} ({n} mask(s))"
                        ))
                    })?;
                    item.feather = f;
                }
                None => l.masks.iter_mut().for_each(|item| item.feather = f),
            }
            Ok(MaskOpOutcome {
                layer: *layer,
                summary: format!("Feather {:.1}% on layer #{layer}", f * 100.0),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guide() -> MaskGuide {
        MaskGuide::from_linear_rgb(64, 64, 64, |x, _| {
            if x < 32 {
                [0.5, 0.1, 0.1]
            } else {
                [0.1, 0.1, 0.5]
            }
        })
    }

    #[test]
    fn ops_roundtrip_and_validate() {
        let g = guide();
        let mut layers = Vec::new();
        let magic = MaskOp::Magic {
            layer: None,
            params: MagicMaskParams {
                seed: [0.2, 0.5],
                tolerance: 15.0,
                contiguous: true,
            },
            subtract: false,
            feather: 0.01,
        };
        // Needs guide.
        assert!(apply_mask_op(&mut layers, &magic, None).is_err());
        let out = apply_mask_op(&mut layers, &magic, Some(&g)).unwrap();
        assert_eq!(out.layer, 0);
        assert_eq!(layers[0].masks.len(), 1);
        assert!((layers[0].masks[0].feather - 0.01).abs() < 1e-6);

        // JSON round trip of the op (MCP / batch transport).
        let js = serde_json::to_string(&magic).unwrap();
        assert_eq!(serde_json::from_str::<MaskOp>(&js).unwrap(), magic);

        apply_mask_op(
            &mut layers,
            &MaskOp::Refine {
                layer: 0,
                mask: None,
                params: RefineParams::default(),
            },
            Some(&g),
        )
        .unwrap();
        let src = layers[0].masks[0].source.clone().unwrap();
        assert!(src.magic.is_some() && src.refine.is_some());

        layers.push(AdjustmentLayer::new("b", "B"));
        apply_mask_op(
            &mut layers,
            &MaskOp::CopyFrom {
                src: 0,
                dst: 1,
                invert: true,
            },
            None,
        )
        .unwrap();
        assert!(layers[1].inverted);
        apply_mask_op(
            &mut layers,
            &MaskOp::Feather {
                layer: 1,
                mask: None,
                amount: 9.0,
            },
            None,
        )
        .unwrap();
        assert_eq!(
            layers[1].masks[0].feather,
            crate::mask_refine::MAX_MASK_FEATHER
        );
        assert!(
            apply_mask_op(
                &mut layers,
                &MaskOp::Feather {
                    layer: 7,
                    mask: None,
                    amount: 0.1
                },
                None
            )
            .is_err()
        );

        // Old sidecars without the new fields still load.
        let legacy = r#"{"enabled":true,"op":"add","inverted":false,"shape":{"type":"filled"}}"#;
        let item: crate::LayerMaskItem = serde_json::from_str(legacy).unwrap();
        assert_eq!(item.feather, 0.0);
        assert!(item.source.is_none());
        // Default-valued fields are omitted on save (sidecar stays byte-identical for old masks).
        assert!(!serde_json::to_string(&item).unwrap().contains("feather"));
    }
}
