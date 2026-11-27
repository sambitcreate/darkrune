//! MCP argument parsing + validation for Process Recipe output options on
//! `rune_cull_or_export` (`action: "export"`): ICC embedding, output scaling, output sharpening,
//! and image/logo watermarks. All inputs are treated as untrusted and bounds-checked.

use rune_editor_decode::ExportOptions;
use serde_json::Value;

use crate::protocol::tool_err;

/// Extra top-level argument keys accepted by `rune_cull_or_export`.
pub(crate) const OUTPUT_ARG_KEYS: &[&str] = &["embed_icc"];

/// Validates the output arguments in `args` and applies them onto `opts`.
pub(crate) fn apply_mcp_output_args(args: &Value, opts: &mut ExportOptions) -> Result<(), Value> {
    if let Some(v) = args.get("embed_icc") {
        let Some(b) = v.as_bool() else {
            return Err(tool_err(
                "VALIDATION_ERROR",
                "`embed_icc` must be a boolean.",
                None,
            ));
        };
        opts.embed_icc = b;
    }
    Ok(())
}
