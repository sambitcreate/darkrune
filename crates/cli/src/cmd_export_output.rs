//! `rd export` Process Recipe output flags (ICC embedding, output scaling, output sharpening,
//! image/logo watermark), flattened into `ExportArgs` and applied onto [`ExportOptions`], plus
//! the matching `rd batch run` export-target mapping.

use std::path::Path;

use clap::Args;
use rune_editor_core::export_output::{
    OutputScale, OutputSharpenMode, PRINT_DISTANCE_RANGE_CM, PRINT_PPI_RANGE,
};
use rune_editor_core::patch::ExportTargetSpec;
use rune_editor_decode::{ExportColorSpace, ExportOptions};

use crate::CliError;

#[derive(Args, Debug, Default, Clone)]
pub struct OutputArgs {
    /// Do not embed the ICC output profile (embedded by default, even with `--strip-metadata`,
    /// because it is color data rather than camera metadata).
    #[arg(long)]
    pub no_icc: bool,
    /// Capture One scaling: `50%`, `width:1200`, `height:800`, `long:2048`, `short:1080`,
    /// `1920x1080` (fit box), or `original`. Never upscales unless `--allow-upscale`.
    #[arg(long, value_name = "SPEC")]
    pub resize: Option<String>,
    /// Allow `--resize` to enlarge images (bounded to 400% / 32768 px / 200 MP).
    #[arg(long)]
    pub allow_upscale: bool,
    /// Output sharpening mode applied after resize: `off`, `screen` (default), or `print`.
    /// The amount is `--output-sharpen`.
    #[arg(long, value_name = "MODE")]
    pub sharpen_mode: Option<String>,
    /// Print sharpening viewing distance in cm (`10..=1000`, default `50`).
    #[arg(long, value_name = "CM")]
    pub print_distance_cm: Option<f32>,
    /// Print sharpening resolution in pixels per inch (`72..=1200`, default `300`).
    #[arg(long, value_name = "PPI")]
    pub print_ppi: Option<u32>,
}

/// Validates a print viewing distance (cm).
pub fn validate_print_distance(cm: f32) -> Result<f32, CliError> {
    let (lo, hi) = PRINT_DISTANCE_RANGE_CM;
    if !cm.is_finite() || !(lo..=hi).contains(&cm) {
        return Err(CliError::validation(format!(
            "print viewing distance must be within {lo}..={hi} cm (got {cm})"
        )));
    }
    Ok(cm)
}

/// Validates a print resolution (ppi).
pub fn validate_print_ppi(ppi: u32) -> Result<u32, CliError> {
    let (lo, hi) = PRINT_PPI_RANGE;
    if !(lo..=hi).contains(&ppi) {
        return Err(CliError::validation(format!(
            "print resolution must be within {lo}..={hi} ppi (got {ppi})"
        )));
    }
    Ok(ppi)
}

impl OutputArgs {
    /// Validates the flags and applies them onto `opts`.
    pub fn apply(&self, opts: &mut ExportOptions) -> Result<(), CliError> {
        if self.no_icc {
            opts.embed_icc = false;
        }
        if let Some(spec) = &self.resize {
            let scale = OutputScale::parse_spec(spec)
                .map_err(|e| CliError::validation(format!("--resize: {e}")))?;
            if scale != OutputScale::Original && opts.max_edge.is_some() {
                return Err(CliError::validation(
                    "Use either --max-edge or --resize, not both (--resize long:N replaces --max-edge N).",
                ));
            }
            opts.scale = scale;
        }
        opts.allow_upscale = self.allow_upscale;
        if let Some(mode) = &self.sharpen_mode {
            opts.sharpen_mode = OutputSharpenMode::from_slug(mode).ok_or_else(|| {
                CliError::validation(format!(
                    "Unsupported --sharpen-mode '{mode}' (expected off, screen, or print)"
                ))
            })?;
        }
        if let Some(cm) = self.print_distance_cm {
            opts.print_viewing_distance_cm = validate_print_distance(cm)?;
        }
        if let Some(ppi) = self.print_ppi {
            opts.print_ppi = validate_print_ppi(ppi)?;
        }
        Ok(())
    }
}

/// Maps the Process Recipe fields of a `rd batch run` export target onto `base`.
pub fn batch_target_options(
    target: &ExportTargetSpec,
    mut base: ExportOptions,
    _source: Option<&Path>,
) -> Result<ExportOptions, CliError> {
    let id = &target.id;
    base.scale = target
        .scale
        .validated()
        .map_err(|e| CliError::validation(format!("export target '{id}' scale: {e}")))?;
    if base.scale != OutputScale::Original && base.max_edge.is_some() {
        return Err(CliError::validation(format!(
            "export target '{id}': use either `max_edge` or `scale`, not both"
        )));
    }
    base.allow_upscale = target.allow_upscale;
    base.sharpen_mode = target.sharpen_mode;
    if let Some(cm) = target.print_viewing_distance_cm {
        base.print_viewing_distance_cm = validate_print_distance(cm)?;
    }
    if let Some(ppi) = target.print_ppi {
        base.print_ppi = validate_print_ppi(ppi)?;
    }
    if let Some(cs) = &target.color_space {
        base.color_space = ExportColorSpace::from_cli_str(cs).ok_or_else(|| {
            CliError::validation(format!(
                "export target '{id}': unsupported color_space '{cs}' (expected srgb, display-p3, adobe-rgb)"
            ))
        })?;
    }
    if let Some(embed) = target.embed_icc {
        base.embed_icc = embed;
    }
    if let Some(logo) = &target.logo_watermark {
        base.logo_watermark = logo.sanitized();
    }
    Ok(base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_args_apply_and_validate() {
        let mut opts = ExportOptions::default();
        OutputArgs {
            resize: Some("width:1200".into()),
            sharpen_mode: Some("print".into()),
            print_distance_cm: Some(80.0),
            print_ppi: Some(240),
            no_icc: true,
            ..OutputArgs::default()
        }
        .apply(&mut opts)
        .unwrap();
        assert_eq!(opts.scale, OutputScale::Width { width: 1200 });
        assert_eq!(opts.sharpen_mode, OutputSharpenMode::Print);
        assert_eq!(
            (opts.print_viewing_distance_cm, opts.print_ppi),
            (80.0, 240)
        );
        assert!(!opts.embed_icc);

        let bad = |a: OutputArgs, mut o: ExportOptions| a.apply(&mut o).is_err();
        assert!(bad(
            OutputArgs {
                resize: Some("width:0".into()),
                ..OutputArgs::default()
            },
            ExportOptions::default()
        ));
        assert!(bad(
            OutputArgs {
                resize: Some("long:2048".into()),
                ..OutputArgs::default()
            },
            ExportOptions {
                max_edge: Some(1024),
                ..ExportOptions::default()
            }
        ));
        assert!(bad(
            OutputArgs {
                sharpen_mode: Some("blurry".into()),
                ..OutputArgs::default()
            },
            ExportOptions::default()
        ));
        assert!(bad(
            OutputArgs {
                print_ppi: Some(5),
                ..OutputArgs::default()
            },
            ExportOptions::default()
        ));
    }

    #[test]
    fn batch_target_json_accepts_output_options() {
        let target: ExportTargetSpec = serde_json::from_value(serde_json::json!({
            "id": "print",
            "output_dir": "/tmp/out",
            "format": "tiff16",
            "scale": { "mode": "dimensions", "width": 3000, "height": 2000 },
            "sharpen_mode": "print",
            "output_sharpen": 0.4,
            "print_viewing_distance_cm": 60.0,
            "color_space": "adobe-rgb",
            "embed_icc": true
        }))
        .unwrap();
        let opts = batch_target_options(&target, ExportOptions::default(), None).unwrap();
        assert_eq!(
            opts.scale,
            OutputScale::Dimensions {
                width: 3000,
                height: 2000
            }
        );
        assert_eq!(opts.color_space, ExportColorSpace::AdobeRgb);
        assert_eq!(opts.sharpen_mode, OutputSharpenMode::Print);
        assert_eq!(opts.print_viewing_distance_cm, 60.0);

        let bad: ExportTargetSpec = serde_json::from_value(serde_json::json!({
            "id": "x", "output_dir": "/tmp", "format": "jpeg", "color_space": "cmyk"
        }))
        .unwrap();
        assert!(batch_target_options(&bad, ExportOptions::default(), None).is_err());
    }
}
