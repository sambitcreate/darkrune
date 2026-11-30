//! MCP `rune_edit_layers` wave-2 mask actions: `magic_brush`, `refine_mask`, `copy_mask`,
//! `mask_feather`. Child module of `tools` (shares target resolution, bounded-argument parsing
//! and the commit/live-canvas path). Inputs are untrusted: every number is range-checked and
//! every index bounds-checked before reaching [`apply_mask_op`].

use rune_editor_core::magic_mask::{MAGIC_DEFAULT_TOLERANCE, MagicMaskParams};
use rune_editor_core::mask_ops::MaskOp;
use rune_editor_core::mask_refine::{MAX_MASK_FEATHER, RefineParams};
use serde_json::Value;

use super::*;
use rune_editor_core::BrushDab;

/// Actions handled by this module.
pub(crate) const MASK_OP_ACTIONS: [&str; 5] = [
    "magic_brush",
    "refine_mask",
    "copy_mask",
    "mask_feather",
    "auto_brush",
];

fn opt_index(args: &Value, field: &str) -> Result<Option<usize>, Value> {
    match args.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .filter(|n| *n < 1024)
            .map(|n| Some(n as usize))
            .ok_or_else(|| {
                tool_err(
                    "VALIDATION_ERROR",
                    format!("`{field}` must be a small non-negative integer."),
                    None,
                )
            }),
    }
}

fn xy(args: &Value, field: &str) -> Result<[f32; 2], Value> {
    let arr = args.get(field).and_then(Value::as_array);
    let parsed = arr.filter(|a| a.len() == 2).and_then(|a| {
        let x = a[0].as_f64()? as f32;
        let y = a[1].as_f64()? as f32;
        ((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y)).then_some([x, y])
    });
    parsed.ok_or_else(|| {
        tool_err(
            "VALIDATION_ERROR",
            format!("`{field}` must be `[x, y]` with both in 0..=1."),
            None,
        )
    })
}

/// Merges the wave-2 mask-op argument schemas into `rune_edit_layers`' `input_schema`
/// (kept out of the main `json!` literal to stay under the macro recursion limit).
pub(crate) fn with_mask_op_props(mut schema: Value) -> Value {
    let extra = serde_json::json!({
                    "at": { "type": "array", "items": { "type": "number", "minimum": 0.0, "maximum": 1.0 }, "minItems": 2, "maxItems": 2, "description": "`magic_brush` seed point `[x, y]` (normalized source UV)." },
                    "tolerance": { "type": "number", "minimum": 1.0, "maximum": 100.0, "default": 12.0, "description": "`magic_brush` CIEDE2000 colour tolerance." },
                    "contiguous": { "type": "boolean", "default": true, "description": "`magic_brush`: contiguous flood fill (`true`) or global colour select (`false`)." },
                    "subtract": { "type": "boolean", "default": false, "description": "`magic_brush`: subtract from (instead of add to) the layer mask." },
                    "mask": { "type": "integer", "minimum": 0, "description": "`refine_mask`/`mask_feather` zero-based mask index (default: all masks)." },
                    "epsilon": { "type": "number", "minimum": 0.00001, "maximum": 0.25, "default": 0.01, "description": "`refine_mask` guided-filter ε (with `radius` 1..=32 tile px, default 8)." },
                    "from": { "type": "integer", "minimum": 0, "description": "`copy_mask` source layer index." },
                    "to": { "type": "integer", "minimum": 0, "description": "`copy_mask` destination layer index (masks replaced; `invert: true` copies the complement)." },
                    "amount": { "type": "number", "minimum": 0.0, "maximum": 0.1, "description": "`mask_feather` Gaussian sigma as a fraction of the image edge (`magic_brush` uses `feather` in the same 0..=0.1 range)." }
    });
    if let (Some(props), Some(extra)) = (
        schema.get_mut("properties").and_then(Value::as_object_mut),
        extra.as_object(),
    ) {
        for (k, v) in extra {
            props.insert(k.clone(), v.clone());
        }
    }
    schema
}

/// Parses a wave-2 mask action into a validated [`MaskOp`].
pub(crate) fn parse_mask_op(
    action: &str,
    args: &Value,
    layers: &[AdjustmentLayer],
) -> Result<MaskOp, Value> {
    let feather = |field: &str| parse_opt_f32_range(args.get(field), field, 0.0, MAX_MASK_FEATHER);
    match action {
        "magic_brush" => {
            let has_layer = args.get("index").is_some()
                || args.get("layer_index").is_some()
                || args.get("id").is_some();
            let layer = if has_layer {
                Some(resolve_mcp_layer_index(layers, args)?)
            } else {
                None
            };
            Ok(MaskOp::Magic {
                layer,
                params: MagicMaskParams {
                    seed: xy(args, "at")?,
                    tolerance: parse_opt_f32_range(args.get("tolerance"), "tolerance", 1.0, 100.0)?
                        .unwrap_or(MAGIC_DEFAULT_TOLERANCE),
                    contiguous: parse_opt_bool(args.get("contiguous"), "contiguous")?
                        .unwrap_or(true),
                },
                subtract: parse_opt_bool(args.get("subtract"), "subtract")?.unwrap_or(false),
                feather: feather("feather")?.unwrap_or(0.0),
            })
        }
        "refine_mask" => {
            let d = RefineParams::default();
            Ok(MaskOp::Refine {
                layer: resolve_mcp_layer_index(layers, args)?,
                mask: opt_index(args, "mask")?,
                params: RefineParams {
                    radius: parse_opt_f32_range(args.get("radius"), "radius", 1.0, 32.0)?
                        .unwrap_or(d.radius),
                    epsilon: parse_opt_f32_range(args.get("epsilon"), "epsilon", 1e-5, 0.25)?
                        .unwrap_or(d.epsilon),
                },
            })
        }
        "copy_mask" => {
            let src = opt_index(args, "from")?.ok_or_else(|| {
                tool_err(
                    "VALIDATION_ERROR",
                    "`copy_mask` requires `from` (layer index).",
                    None,
                )
            })?;
            let dst = opt_index(args, "to")?.ok_or_else(|| {
                tool_err(
                    "VALIDATION_ERROR",
                    "`copy_mask` requires `to` (layer index).",
                    None,
                )
            })?;
            Ok(MaskOp::CopyFrom {
                src,
                dst,
                invert: parse_opt_bool(args.get("invert"), "invert")?.unwrap_or(false),
            })
        }
        "mask_feather" => Ok(MaskOp::Feather {
            layer: resolve_mcp_layer_index(layers, args)?,
            mask: opt_index(args, "mask")?,
            amount: feather("amount")?.ok_or_else(|| {
                tool_err(
                    "VALIDATION_ERROR",
                    format!("`mask_feather` requires `amount` in 0..={MAX_MASK_FEATHER}."),
                    None,
                )
            })?,
        }),
        "auto_brush" => {
            let layer = resolve_mcp_layer_index(layers, args)?;
            let arr = args.get("strokes").and_then(Value::as_array).ok_or_else(|| {
                tool_err(
                    "VALIDATION_ERROR",
                    "`auto_brush` requires `strokes: [{x, y, radius, hardness, opacity, erase}]`.",
                    None,
                )
            })?;
            if arr.is_empty() || arr.len() > MAX_BRUSH_DABS_PER_MASK {
                return Err(tool_err(
                    "VALIDATION_ERROR",
                    format!("`strokes` must hold 1..={MAX_BRUSH_DABS_PER_MASK} dabs."),
                    None,
                ));
            }
            let dabs: Vec<BrushDab> =
                serde_json::from_value(Value::Array(arr.clone())).map_err(|e| {
                    tool_err(
                        "VALIDATION_ERROR",
                        format!("Invalid `strokes` for auto_brush: {e}"),
                        None,
                    )
                })?;
            rune_editor_core::magic_mask::validate_auto_brush_budget(&dabs)
                .map_err(|e| tool_err("VALIDATION_ERROR", e.to_string(), None))?;
            Ok(MaskOp::AutoBrush {
                layer,
                dabs: dabs.into_iter().map(|d| d.sanitized()).collect(),
                tolerance: parse_opt_f32_range(args.get("tolerance"), "tolerance", 1.0, 100.0)?
                    .unwrap_or(MAGIC_DEFAULT_TOLERANCE),
            })
        }
        other => Err(tool_err(
            "VALIDATION_ERROR",
            format!("Unknown mask action '{other}'."),
            None,
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_mask_ops_validates_untrusted_input() {
        let layers = vec![
            AdjustmentLayer::new("a", "A"),
            AdjustmentLayer::new("b", "B"),
        ];
        let ok = parse_mask_op(
            "magic_brush",
            &json!({ "at": [0.2, 0.3], "tolerance": 30, "subtract": true }),
            &layers,
        )
        .unwrap();
        assert!(matches!(
            ok,
            MaskOp::Magic {
                layer: None,
                subtract: true,
                ..
            }
        ));
        for bad in [
            json!({ "at": [1.2, 0.3] }),
            json!({ "at": [0.2] }),
            json!({ "at": [0.2, 0.3], "tolerance": 1e9 }),
            json!({ "at": [0.2, 0.3], "feather": 0.5 }),
            json!({ "at": [0.2, 0.3], "index": 7 }),
        ] {
            assert!(
                parse_mask_op("magic_brush", &bad, &layers).is_err(),
                "{bad}"
            );
        }
        assert!(
            parse_mask_op(
                "refine_mask",
                &json!({ "index": 0, "epsilon": 0.0 }),
                &layers
            )
            .is_err()
        );
        assert!(parse_mask_op("copy_mask", &json!({ "from": 0 }), &layers).is_err());
        assert!(parse_mask_op("copy_mask", &json!({ "from": 0, "to": 99999 }), &layers).is_err());
        assert!(parse_mask_op("mask_feather", &json!({ "index": 1 }), &layers).is_err());
        assert!(
            parse_mask_op(
                "mask_feather",
                &json!({ "index": 1, "amount": 0.05 }),
                &layers
            )
            .is_ok()
        );
    }

    struct LiveHost {
        snap: std::sync::Mutex<crate::ActiveCanvasSnapshot>,
    }

    impl crate::McpHostBridge for LiveHost {
        fn active_canvas(&self) -> Option<crate::ActiveCanvasSnapshot> {
            Some(self.snap.lock().unwrap().clone())
        }
        fn apply_live_recipe(
            &self,
            _target: Option<&std::path::Path>,
            new_recipe: DevelopRecipe,
            _summary: String,
        ) -> Result<bool, String> {
            self.snap.lock().unwrap().recipe = new_recipe;
            Ok(true)
        }
    }

    #[test]
    fn rune_edit_layers_magic_refine_copy_feather_live_canvas() {
        let host = Arc::new(LiveHost {
            snap: std::sync::Mutex::new(crate::ActiveCanvasSnapshot {
                display_name: "masks.dng".to_owned(),
                source_path: None,
                image: Arc::new(rune_editor_decode::generate_demo_hdr_scene(120, 80)),
                is_working_proxy: false,
                native_dims: None,
                recipe: DevelopRecipe::default(),
                rating: 0,
                flag: rune_editor_core::CullFlag::None,
                color_tag: rune_editor_core::ColorTag::None,
                demo_mode: true,
                folder: None,
                catalog_len: 1,
            }),
        });
        let svc = crate::McpService::new(host.clone());
        let call = |id: u64, arguments: Value| {
            svc.handle_request(&crate::protocol::JsonRpcRequest {
                jsonrpc: "2.0".to_owned(),
                id: Some(json!(id)),
                method: "tools/call".to_owned(),
                params: Some(json!({ "name": "rune_edit_layers", "arguments": arguments })),
            })
            .unwrap()["result"]["structuredContent"]
                .clone()
        };
        let r = call(
            1,
            json!({ "action": "magic_brush", "at": [0.5, 0.2], "tolerance": 25 }),
        );
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(r["index"], 0);
        let r = call(
            2,
            json!({ "action": "magic_brush", "index": 0, "at": [0.5, 0.8], "subtract": true, "contiguous": false }),
        );
        assert_eq!(r["ok"], true, "{r}");
        let r = call(
            3,
            json!({ "action": "refine_mask", "index": 0, "mask": 0, "radius": 6 }),
        );
        assert_eq!(r["ok"], true, "{r}");
        call(4, json!({ "action": "layer_add", "name": "Copy" }));
        let r = call(
            5,
            json!({ "action": "copy_mask", "from": 0, "to": 1, "invert": true }),
        );
        assert_eq!(r["ok"], true, "{r}");
        let r = call(
            6,
            json!({ "action": "mask_feather", "index": 1, "amount": 0.03 }),
        );
        assert_eq!(r["ok"], true, "{r}");
        let r = call(
            8,
            json!({ "action": "auto_brush", "index": 1, "tolerance": 20,
                    "strokes": [{ "x": 0.5, "y": 0.5, "radius": 0.08 }] }),
        );
        assert_eq!(r["ok"], true, "{r}");
        let bad = call(
            9,
            json!({ "action": "auto_brush", "index": 1, "strokes": [] }),
        );
        assert_ne!(bad["ok"], true, "{bad}");
        // Unknown args / out-of-range input rejected.
        let bad = call(
            7,
            json!({ "action": "magic_brush", "at": [0.5, 0.5], "tolerance": -4 }),
        );
        assert_ne!(bad["ok"], true, "{bad}");

        let recipe = host.snap.lock().unwrap().recipe.clone();
        assert_eq!(recipe.layers.len(), 2);
        let (a, b) = (&recipe.layers[0], &recipe.layers[1]);
        assert_eq!(a.masks.len(), 2);
        let src = a.masks[0].source.clone().unwrap();
        assert!(src.magic.is_some() && src.refine.is_some());
        assert_eq!(b.masks.len(), 3, "two copied + one auto-mask brush item");
        assert_eq!(b.inverted, !a.inverted);
        assert!(b.masks[..2].iter().all(|m| (m.feather - 0.03).abs() < 1e-6));
        assert!(b.masks[2].source.as_ref().unwrap().auto_brush.is_some());
    }
}
