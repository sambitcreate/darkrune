//! `rd export` Process Recipe output flags (ICC embedding, output scaling, output sharpening,
//! image/logo watermark), flattened into `ExportArgs` and applied onto [`ExportOptions`], plus
//! the matching `rd batch run` export-target mapping.

use std::path::{Path, PathBuf};

use clap::Args;
use rune_editor_core::export_output::{
    ImageWatermark, OutputScale, OutputSharpenMode, PRINT_DISTANCE_RANGE_CM, PRINT_PPI_RANGE,
    WatermarkPosition,
};
use rune_editor_core::patch::ExportTargetSpec;
use rune_editor_decode::export_output::validate_logo_path;
use rune_editor_decode::{ExportColorSpace, ExportOptions};

use rune_editor_core::PhotoMeta;
use rune_editor_decode::contact_sheet::{
    ContactSheetEntry, ContactSheetOptions, MAX_CONTACT_SHEET_ITEMS, SheetCaption,
    export_contact_sheet,
};
use serde_json::json;

use crate::{CliError, RuntimeOpts, emit_ok, exit_code};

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
    /// Image (logo) watermark: path to a `.png`, `.jpg`, `.jpeg`, or `.webp` file
    /// (≤ 64 MiB, ≤ 50 MP, never the source photo).
    #[arg(long, value_name = "PATH")]
    pub logo: Option<PathBuf>,
    /// Logo opacity `0.0..=1.0` (default `0.8`).
    #[arg(long, default_value_t = 0.8)]
    pub logo_opacity: f32,
    /// Logo long edge as % of the exported long edge, `1..=100` (default `15`).
    #[arg(long, default_value_t = 15.0)]
    pub logo_scale: f32,
    /// Logo anchor (`bottom_right`, `bottom_left`, `top_right`, `top_left`, `center`).
    #[arg(long, default_value = "bottom_right")]
    pub logo_position: String,
    /// Horizontal logo offset from the anchor, % of output width (`-50..=50`).
    #[arg(long, default_value_t = 0.0, allow_hyphen_values = true)]
    pub logo_offset_x: f32,
    /// Vertical logo offset from the anchor, % of output height (`-50..=50`).
    #[arg(long, default_value_t = 0.0, allow_hyphen_values = true)]
    pub logo_offset_y: f32,
    /// Render all input photos as one labelled contact sheet grid written to `--out` (a file).
    #[arg(long)]
    pub contact_sheet: bool,
    /// Contact sheet columns (`1..=12`, default `4`).
    #[arg(long, default_value_t = 4)]
    pub sheet_columns: u32,
    /// Contact sheet cell size in pixels (`64..=1600`, default `360`).
    #[arg(long, default_value_t = 360)]
    pub sheet_cell: u32,
    /// Contact sheet caption: `none`, `filename` (default), or `rating` (filename + N/5).
    #[arg(long, default_value = "filename")]
    pub sheet_caption: String,
    /// Optional contact sheet title.
    #[arg(long)]
    pub sheet_title: Option<String>,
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
        if let Some(path) = &self.logo {
            opts.logo_watermark = self.logo_watermark(path)?;
        }
        Ok(())
    }

    fn logo_watermark(&self, path: &Path) -> Result<ImageWatermark, CliError> {
        let in_range = |v: f32, lo: f32, hi: f32| v.is_finite() && (lo..=hi).contains(&v);
        if !in_range(self.logo_opacity, 0.0, 1.0) {
            return Err(CliError::validation(format!(
                "--logo-opacity must be within 0.0..=1.0 (got {})",
                self.logo_opacity
            )));
        }
        if !in_range(self.logo_scale, 1.0, 100.0) {
            return Err(CliError::validation(format!(
                "--logo-scale must be within 1..=100 (got {})",
                self.logo_scale
            )));
        }
        if !in_range(self.logo_offset_x, -50.0, 50.0) || !in_range(self.logo_offset_y, -50.0, 50.0)
        {
            return Err(CliError::validation(
                "--logo-offset-x/--logo-offset-y must be within -50..=50",
            ));
        }
        let position = WatermarkPosition::from_cli_str(&self.logo_position).ok_or_else(|| {
            CliError::validation(format!(
                "Unsupported --logo-position '{}' (expected bottom_right|bottom_left|top_right|top_left|center)",
                self.logo_position
            ))
        })?;
        validate_logo_path(path, None).map_err(|e| CliError::validation(e.to_string()))?;
        Ok(ImageWatermark {
            enabled: true,
            path: path.to_path_buf(),
            opacity: self.logo_opacity,
            scale: self.logo_scale,
            position,
            offset_x: self.logo_offset_x,
            offset_y: self.logo_offset_y,
        })
    }
}

/// `rd export --contact-sheet`: renders `files` as one labelled grid into `out`.
pub fn run_contact_sheet(
    files: &[PathBuf],
    out: &Path,
    overwrite: bool,
    args: &OutputArgs,
    export_opts: &ExportOptions,
    opts: &RuntimeOpts,
) -> Result<u8, CliError> {
    let caption = SheetCaption::from_slug(&args.sheet_caption).ok_or_else(|| {
        CliError::validation(format!(
            "Unsupported --sheet-caption '{}' (expected none, filename, or rating)",
            args.sheet_caption
        ))
    })?;
    let sheet = ContactSheetOptions {
        columns: args.sheet_columns,
        cell_px: args.sheet_cell,
        caption,
        title: args.sheet_title.clone().unwrap_or_default(),
    }
    .validated()?;
    if files.len() > MAX_CONTACT_SHEET_ITEMS {
        return Err(CliError::validation(format!(
            "--contact-sheet supports at most {MAX_CONTACT_SHEET_ITEMS} photos (got {})",
            files.len()
        )));
    }
    let entries: Vec<ContactSheetEntry> = files
        .iter()
        .map(|p| {
            let meta = PhotoMeta::load_sidecar(p)
                .ok()
                .flatten()
                .unwrap_or_default();
            ContactSheetEntry {
                path: p.clone(),
                recipe: meta.recipe,
                rating: meta.rating,
            }
        })
        .collect();
    if opts.dry_run {
        emit_ok(
            opts,
            "export",
            json!({ "contact_sheet": true, "dest": out, "photos": entries.len(), "status": "dry_run" }),
            &format!(
                "Would write contact sheet of {} photo(s) to {}",
                entries.len(),
                out.display()
            ),
        );
        return Ok(exit_code::OK);
    }
    let res = export_contact_sheet(&entries, out, &sheet, export_opts, overwrite)?;
    let failed: Vec<_> = res
        .failed
        .iter()
        .map(|(p, e)| json!({ "path": p, "message": e }))
        .collect();
    emit_ok(
        opts,
        "export",
        json!({
            "contact_sheet": true,
            "dest": res.path,
            "width": res.width,
            "height": res.height,
            "rendered": res.rendered,
            "failed": failed,
        }),
        &format!(
            "Wrote {}×{} contact sheet of {} photo(s) to {} ({} failed)",
            res.width,
            res.height,
            res.rendered,
            res.path.display(),
            res.failed.len()
        ),
    );
    Ok(if res.failed.is_empty() {
        exit_code::OK
    } else {
        exit_code::PARTIAL_OR_ASSERT
    })
}

/// Maps the Process Recipe fields of a `rd batch run` export target onto `base`.
pub fn batch_target_options(
    target: &ExportTargetSpec,
    mut base: ExportOptions,
    source: Option<&Path>,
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
        // Reject out-of-range values like `rd export --logo-*` and MCP do, instead of clamping.
        let in_range = |v: f32, lo: f32, hi: f32| v.is_finite() && (lo..=hi).contains(&v);
        if !in_range(logo.opacity, 0.0, 1.0)
            || !in_range(logo.scale, 1.0, 100.0)
            || !in_range(logo.offset_x, -50.0, 50.0)
            || !in_range(logo.offset_y, -50.0, 50.0)
        {
            return Err(CliError::validation(format!(
                "export target '{id}' logo_watermark: opacity must be within 0..=1, scale 1..=100, offset_x/offset_y -50..=50"
            )));
        }
        let logo = logo.sanitized();
        if logo.is_active() {
            validate_logo_path(&logo.path, source).map_err(|e| {
                CliError::validation(format!("export target '{id}' logo_watermark: {e}"))
            })?;
        }
        base.logo_watermark = logo;
    }
    Ok(base)
}

/// Rejects a `--logo` that is one of the photos being exported, up front (exit 2), so the
/// whole run fails before any item is written — matching how a missing logo is reported.
pub(crate) fn reject_logo_matching_inputs(
    opts: &ExportOptions,
    files: &[PathBuf],
) -> Result<(), CliError> {
    let logo = &opts.logo_watermark;
    if !logo.is_active() {
        return Ok(());
    }
    for src in files {
        validate_logo_path(&logo.path, Some(src))
            .map_err(|e| CliError::validation(e.to_string()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logo_equal_to_an_input_photo_is_rejected_up_front() {
        let dir = std::env::temp_dir().join(format!("rd-logo-src-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let photo = dir.join("photo.png");
        let other = dir.join("other.png");
        let logo = dir.join("logo.png");
        for p in [&photo, &other, &logo] {
            std::fs::write(p, b"png").unwrap();
        }
        let mut opts = ExportOptions {
            logo_watermark: ImageWatermark {
                enabled: true,
                path: photo.clone(),
                ..ImageWatermark::default()
            },
            ..ExportOptions::default()
        };
        let err = reject_logo_matching_inputs(&opts, &[other.clone(), photo.clone()]).unwrap_err();
        assert_eq!(err.code, "VALIDATION_ERROR");
        opts.logo_watermark.path = logo;
        assert!(reject_logo_matching_inputs(&opts, &[other, photo]).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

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
                logo: Some(PathBuf::from("/definitely/missing/logo.png")),
                logo_opacity: 0.8,
                logo_scale: 15.0,
                logo_position: "bottom_right".into(),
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

    #[test]
    fn batch_target_rejects_out_of_range_logo_watermark() {
        for logo in [
            serde_json::json!({ "path": "/tmp/logo.png", "scale": 1000 }),
            serde_json::json!({ "path": "/tmp/logo.png", "opacity": 7 }),
            serde_json::json!({ "path": "/tmp/logo.png", "offset_x": -80 }),
        ] {
            let target: ExportTargetSpec = serde_json::from_value(serde_json::json!({
                "id": "web", "output_dir": "/tmp", "format": "jpeg", "logo_watermark": logo
            }))
            .unwrap();
            let err = batch_target_options(&target, ExportOptions::default(), None)
                .expect_err("out-of-range logo_watermark must be rejected");
            assert!(err.message.contains("logo_watermark"), "{}", err.message);
        }
    }
}
