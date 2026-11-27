//! MCP argument parsing + validation for Process Recipe output options on
//! `rune_cull_or_export` (`action: "export"`): ICC embedding, output scaling, output sharpening,
//! and image/logo watermarks. All inputs are treated as untrusted and bounds-checked.

use std::path::PathBuf;

use rune_editor_core::export_output::{
    ImageWatermark, OutputScale, OutputSharpenMode, PRINT_DISTANCE_RANGE_CM, PRINT_PPI_RANGE,
    WatermarkPosition,
};
use rune_editor_decode::ExportOptions;
use rune_editor_decode::export_output::validate_logo_path;
use serde_json::{Value, json};

use crate::protocol::tool_err;

/// Extra top-level argument keys accepted by `rune_cull_or_export`.
pub(crate) const OUTPUT_ARG_KEYS: &[&str] = &[
    "embed_icc",
    "resize",
    "allow_upscale",
    "output_sharpen",
    "sharpen_mode",
    "print_viewing_distance_cm",
    "print_ppi",
    "logo_watermark",
];

fn invalid(msg: impl Into<String>) -> Value {
    tool_err("VALIDATION_ERROR", msg, None)
}

/// Parses `resize` as either a compact string spec (`"width:1200"`, `"50%"`, `"1920x1080"`) or
/// a tagged object (`{ "mode": "long_edge", "pixels": 2048 }`).
fn parse_resize(v: &Value) -> Result<OutputScale, Value> {
    let scale = match v {
        Value::String(s) => {
            OutputScale::parse_spec(s).map_err(|e| invalid(format!("`resize`: {e}")))?
        }
        Value::Object(_) => serde_json::from_value::<OutputScale>(v.clone())
            .map_err(|e| invalid(format!("Invalid `resize` object: {e}")))?,
        _ => {
            return Err(invalid(
                "`resize` must be a spec string (e.g. `width:1200`) or `{ mode, ... }` object.",
            ));
        }
    };
    scale
        .validated()
        .map_err(|e| invalid(format!("`resize`: {e}")))
}

/// Parses + validates `logo_watermark: { path, enabled?, opacity?, scale?, position?,
/// offset_x?, offset_y? }` (path must exist, be a regular `.png`/`.jpg`/`.jpeg`/`.webp` file
/// within 64 MiB; the source-photo identity check runs again at export time).
fn parse_logo(v: &Value) -> Result<ImageWatermark, Value> {
    let Some(obj) = v.as_object() else {
        return Err(invalid(
            "`logo_watermark` must be an object `{ path, opacity?, scale?, position?, offset_x?, offset_y? }`.",
        ));
    };
    const KEYS: [&str; 7] = [
        "enabled", "path", "opacity", "scale", "position", "offset_x", "offset_y",
    ];
    if let Some(k) = obj.keys().find(|k| !KEYS.contains(&k.as_str())) {
        return Err(invalid(format!("Unknown key '{k}' in `logo_watermark`.")));
    }
    let mut wm = ImageWatermark {
        enabled: true,
        ..ImageWatermark::default()
    };
    if let Some(e) = obj.get("enabled") {
        wm.enabled = e
            .as_bool()
            .ok_or_else(|| invalid("`logo_watermark.enabled` must be a boolean."))?;
    }
    let path = obj
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|p| !p.is_empty() && p.len() <= 4096 && !p.contains('\0'))
        .ok_or_else(|| invalid("`logo_watermark.path` must be a non-empty file path."))?;
    wm.path = PathBuf::from(path);
    let num = |key: &str, lo: f64, hi: f64, slot: &mut f32| -> Result<(), Value> {
        if let Some(v) = obj.get(key) {
            match v.as_f64() {
                Some(f) if f.is_finite() && (lo..=hi).contains(&f) => *slot = f as f32,
                _ => {
                    return Err(invalid(format!(
                        "`logo_watermark.{key}` must be a number within {lo}..={hi}."
                    )));
                }
            }
        }
        Ok(())
    };
    num("opacity", 0.0, 1.0, &mut wm.opacity)?;
    num("scale", 1.0, 100.0, &mut wm.scale)?;
    num("offset_x", -50.0, 50.0, &mut wm.offset_x)?;
    num("offset_y", -50.0, 50.0, &mut wm.offset_y)?;
    if let Some(p) = obj.get("position") {
        wm.position = p
            .as_str()
            .and_then(WatermarkPosition::from_cli_str)
            .ok_or_else(|| {
                invalid("Invalid `logo_watermark.position` (expected bottom_right|bottom_left|top_right|top_left|center).")
            })?;
    }
    if wm.enabled {
        validate_logo_path(&wm.path, None).map_err(|e| invalid(e.to_string()))?;
    }
    Ok(wm)
}

/// Validates the output arguments in `args` and applies them onto `opts`.
pub(crate) fn apply_mcp_output_args(args: &Value, opts: &mut ExportOptions) -> Result<(), Value> {
    let get_bool = |key: &str| -> Result<Option<bool>, Value> {
        match args.get(key) {
            None => Ok(None),
            Some(v) => v
                .as_bool()
                .map(Some)
                .ok_or_else(|| invalid(format!("`{key}` must be a boolean."))),
        }
    };
    if let Some(b) = get_bool("embed_icc")? {
        opts.embed_icc = b;
    }
    if let Some(v) = args.get("resize") {
        let scale = parse_resize(v)?;
        if scale != OutputScale::Original && opts.max_edge.is_some() {
            return Err(invalid("Use either `max_edge` or `resize`, not both."));
        }
        opts.scale = scale;
    }
    if let Some(b) = get_bool("allow_upscale")? {
        opts.allow_upscale = b;
    }
    if let Some(v) = args.get("output_sharpen") {
        match v.as_f64() {
            Some(f) if f.is_finite() && (0.0..=1.0).contains(&f) => opts.output_sharpen = f as f32,
            _ => {
                return Err(invalid(
                    "`output_sharpen` must be a number within 0.0..=1.0.",
                ));
            }
        }
    }
    if let Some(v) = args.get("sharpen_mode") {
        opts.sharpen_mode = v
            .as_str()
            .and_then(OutputSharpenMode::from_slug)
            .ok_or_else(|| invalid("`sharpen_mode` must be `off`, `screen`, or `print`."))?;
    }
    if let Some(v) = args.get("print_viewing_distance_cm") {
        let (lo, hi) = PRINT_DISTANCE_RANGE_CM;
        match v.as_f64() {
            Some(f) if f.is_finite() && (lo as f64..=hi as f64).contains(&f) => {
                opts.print_viewing_distance_cm = f as f32;
            }
            _ => {
                return Err(invalid(format!(
                    "`print_viewing_distance_cm` must be a number within {lo}..={hi}."
                )));
            }
        }
    }
    if let Some(v) = args.get("logo_watermark") {
        opts.logo_watermark = parse_logo(v)?;
    }
    if let Some(v) = args.get("print_ppi") {
        let (lo, hi) = PRINT_PPI_RANGE;
        match v.as_u64() {
            Some(n) if (lo as u64..=hi as u64).contains(&n) => opts.print_ppi = n as u32,
            _ => {
                return Err(invalid(format!(
                    "`print_ppi` must be an integer within {lo}..={hi}."
                )));
            }
        }
    }
    Ok(())
}

/// JSON-schema properties for the output arguments (merged into `rune_cull_or_export`).
pub(crate) fn output_schema_properties() -> Value {
    json!({
        "embed_icc": { "type": "boolean", "default": true, "description": "Embed the ICC output profile (kept even with `strip_metadata`, since it is color data)." },
        "resize": {
            "description": "Capture One scaling (replaces `max_edge`): spec string (`50%`, `width:1200`, `height:800`, `long:2048`, `short:1080`, `1920x1080`) or object `{ mode: original|percent|width|height|long_edge|short_edge|dimensions, percent?, width?, height?, pixels? }`. Never upscales unless `allow_upscale: true`.",
            "oneOf": [ { "type": "string" }, { "type": "object" } ]
        },
        "allow_upscale": { "type": "boolean", "default": false },
        "output_sharpen": { "type": "number", "minimum": 0.0, "maximum": 1.0, "default": 0.2, "description": "Output sharpening amount applied after resize." },
        "sharpen_mode": { "type": "string", "enum": ["off", "screen", "print"], "default": "screen" },
        "print_viewing_distance_cm": { "type": "number", "minimum": 10.0, "maximum": 1000.0, "default": 50.0 },
        "print_ppi": { "type": "integer", "minimum": 72, "maximum": 1200, "default": 300 },
        "logo_watermark": {
            "type": "object",
            "additionalProperties": false,
            "required": ["path"],
            "description": "PNG/JPEG/WebP logo watermark composited in premultiplied linear light (file ≤ 64 MiB, ≤ 50 MP, never the source photo).",
            "properties": {
                "enabled": { "type": "boolean", "default": true },
                "path": { "type": "string" },
                "opacity": { "type": "number", "minimum": 0.0, "maximum": 1.0, "default": 0.8 },
                "scale": { "type": "number", "minimum": 1.0, "maximum": 100.0, "default": 15.0, "description": "Logo long edge as % of the exported long edge." },
                "position": { "type": "string", "enum": ["bottom_right", "bottom_left", "top_right", "top_left", "center"], "default": "bottom_right" },
                "offset_x": { "type": "number", "minimum": -50.0, "maximum": 50.0, "default": 0.0 },
                "offset_y": { "type": "number", "minimum": -50.0, "maximum": 50.0, "default": 0.0 }
            }
        }
    })
}

/// Merges [`output_schema_properties`] into the `rune_cull_or_export` input schema.
pub(crate) fn extend_export_schema(defs: &mut [crate::protocol::ToolDef]) {
    let Some(def) = defs.iter_mut().find(|d| d.name == "rune_cull_or_export") else {
        return;
    };
    let (Some(props), Value::Object(extra)) = (
        def.input_schema
            .get_mut("properties")
            .and_then(Value::as_object_mut),
        output_schema_properties(),
    ) else {
        return;
    };
    for (k, v) in extra {
        props.insert(k, v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_output_args_validate_untrusted_input() {
        let mut o = ExportOptions::default();
        apply_mcp_output_args(
            &json!({ "resize": { "mode": "long_edge", "pixels": 1600 }, "sharpen_mode": "print",
                     "print_ppi": 360, "output_sharpen": 0.5, "embed_icc": false }),
            &mut o,
        )
        .unwrap();
        assert_eq!(o.scale, OutputScale::LongEdge { pixels: 1600 });
        assert_eq!(
            (o.sharpen_mode, o.print_ppi, o.output_sharpen, o.embed_icc),
            (OutputSharpenMode::Print, 360, 0.5, false)
        );

        let mut o = ExportOptions::default();
        apply_mcp_output_args(&json!({ "resize": "25%" }), &mut o).unwrap();
        assert_eq!(o.scale, OutputScale::Percent { percent: 25.0 });

        for bad in [
            json!({ "resize": { "mode": "width", "width": 0 } }),
            json!({ "resize": { "mode": "teleport" } }),
            json!({ "resize": 12 }),
            json!({ "output_sharpen": 3.0 }),
            json!({ "sharpen_mode": "max" }),
            json!({ "print_ppi": 100000 }),
            json!({ "print_viewing_distance_cm": "far" }),
            json!({ "embed_icc": "yes" }),
        ] {
            assert!(
                apply_mcp_output_args(&bad, &mut ExportOptions::default()).is_err(),
                "{bad}"
            );
        }
        // Logo watermark validation (untrusted paths).
        let dir = std::env::temp_dir().join(format!("rune_mcp_logo_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let logo = dir.join("logo.png");
        image::RgbaImage::new(4, 4).save(&logo).unwrap();
        let notes = dir.join("notes.txt");
        std::fs::write(&notes, b"x").unwrap();
        let mut o = ExportOptions::default();
        apply_mcp_output_args(
            &json!({ "logo_watermark": { "path": logo, "opacity": 0.5, "position": "tl", "offset_x": -10 } }),
            &mut o,
        )
        .unwrap();
        assert!(o.logo_watermark.is_active());
        assert_eq!(o.logo_watermark.position, WatermarkPosition::TopLeft);
        for bad in [
            json!({ "logo_watermark": { "path": notes } }),
            json!({ "logo_watermark": { "path": dir } }),
            json!({ "logo_watermark": { "path": dir.join("missing.png") } }),
            json!({ "logo_watermark": { "path": logo, "scale": 500 } }),
            json!({ "logo_watermark": { "path": logo, "evil": true } }),
            json!({ "logo_watermark": { "opacity": 0.5 } }),
            json!({ "logo_watermark": "logo.png" }),
        ] {
            assert!(
                apply_mcp_output_args(&bad, &mut ExportOptions::default()).is_err(),
                "{bad}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
        let mut capped = ExportOptions {
            max_edge: Some(512),
            ..ExportOptions::default()
        };
        assert!(apply_mcp_output_args(&json!({ "resize": "width:100" }), &mut capped).is_err());
        assert!(output_schema_properties().get("resize").is_some());
        let defs = crate::tools::tool_definitions();
        let export = defs
            .iter()
            .find(|d| d.name == "rune_cull_or_export")
            .unwrap();
        for key in OUTPUT_ARG_KEYS {
            assert!(
                export.input_schema["properties"].get(*key).is_some(),
                "schema missing {key}"
            );
        }
    }
}
