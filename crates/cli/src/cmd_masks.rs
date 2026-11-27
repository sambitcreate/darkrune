//! `rd layer magic|refine|copy-mask|feather` — Capture One-style Magic Brush, Refine Mask,
//! Copy Mask From and per-mask Feather (2026-11 parity wave 2). All four route through
//! [`rune_editor_core::mask_ops::apply_mask_op`], shared with the GUI and MCP.

use std::path::{Path, PathBuf};

use clap::Args;
use rune_editor_core::{
    AdjustmentLayer, BrushDab, EditActor, PhotoMeta,
    magic_mask::{MAGIC_DEFAULT_TOLERANCE, MagicMaskParams},
    mask_ops::{MaskOp, apply_mask_op},
    mask_refine::{MAX_MASK_FEATHER, RefineParams},
    recipe_field_diffs,
};
use rune_editor_decode::{load_file_proxy, mask_guide_from_image};
use serde_json::json;

use crate::{CliError, RuntimeOpts, emit_ok, exit_code};

/// `rd layer magic` — Magic Brush colour selection from a seed point.
#[derive(Args, Debug, Clone)]
pub struct MagicArgs {
    pub photo: PathBuf,
    /// Target layer (zero-based index or ID). Omit to create a new "Magic Brush" layer.
    #[arg(long)]
    pub layer: Option<String>,
    /// Seed point `x,y` in normalized `0..=1` source-image coordinates.
    #[arg(long, value_name = "X,Y")]
    pub at: String,
    /// CIEDE2000 colour tolerance (`1..=100`).
    #[arg(long, default_value_t = MAGIC_DEFAULT_TOLERANCE)]
    pub tolerance: f32,
    /// Contiguous flood fill from the seed (the default, matching the GUI and MCP).
    /// Accepted for explicitness; conflicts with `--global`.
    #[arg(long, default_value_t = false, conflicts_with = "global")]
    pub contiguous: bool,
    /// Global colour select across the whole frame instead of a contiguous flood fill.
    #[arg(long, default_value_t = false)]
    pub global: bool,
    /// Subtract the selection from the layer mask instead of adding it.
    #[arg(long, default_value_t = false)]
    pub subtract: bool,
    /// Gaussian feather as a fraction of the image edge (`0..=0.1`).
    #[arg(long, default_value_t = 0.0)]
    pub feather: f32,
}

/// `rd layer refine` — edge-aware guided-filter refinement of a layer's mask(s).
#[derive(Args, Debug, Clone)]
pub struct RefineArgs {
    pub photo: PathBuf,
    /// Layer (zero-based index or ID).
    #[arg(long)]
    pub layer: String,
    /// Zero-based mask index (default: every spatial mask on the layer).
    #[arg(long)]
    pub mask: Option<usize>,
    /// Guided-filter radius in 512-px mask-tile pixels (`1..=32`).
    #[arg(long, default_value_t = 8.0)]
    pub radius: f32,
    /// Edge regulariser ε (`0.00001..=0.25`; smaller = snappier edges).
    #[arg(long, default_value_t = 0.01)]
    pub epsilon: f32,
}

/// `rd layer copy-mask` — Copy Mask From another layer (optionally inverted).
#[derive(Args, Debug, Clone)]
pub struct CopyMaskArgs {
    pub photo: PathBuf,
    /// Source layer (index or ID).
    #[arg(long)]
    pub from: String,
    /// Destination layer (index or ID); its masks are replaced.
    #[arg(long)]
    pub to: String,
    /// Copy the exact complement of the source mask.
    #[arg(long, default_value_t = false)]
    pub invert: bool,
}

/// `rd layer feather` — set the Gaussian feather of one or all masks on a layer.
#[derive(Args, Debug, Clone)]
pub struct FeatherArgs {
    pub photo: PathBuf,
    /// Layer (index or ID).
    #[arg(long)]
    pub layer: String,
    /// Zero-based mask index (default: all masks on the layer).
    #[arg(long)]
    pub mask: Option<usize>,
    /// Feather amount as a fraction of the image edge (`0..=0.1`; `0` disables).
    #[arg(long)]
    pub amount: f32,
}

fn resolve_layer(layers: &[AdjustmentLayer], selector: &str) -> Result<usize, CliError> {
    let sel = selector.trim();
    if let Ok(i) = sel.parse::<usize>()
        && i < layers.len()
    {
        return Ok(i);
    }
    layers.iter().position(|l| l.id == sel).ok_or_else(|| {
        CliError::validation(format!(
            "Layer '{selector}' not found (photo has {} layer(s))",
            layers.len()
        ))
    })
}

fn parse_xy(raw: &str) -> Result<[f32; 2], CliError> {
    let (xs, ys) = raw
        .split_once(',')
        .ok_or_else(|| CliError::validation(format!("Expected `x,y`, got '{raw}'")))?;
    let p = |s: &str| {
        s.trim()
            .parse::<f32>()
            .ok()
            .filter(|v| (0.0..=1.0).contains(v))
            .ok_or_else(|| CliError::validation(format!("Coordinate '{s}' must be in 0..=1")))
    };
    Ok([p(xs)?, p(ys)?])
}

fn check_range(name: &str, v: f32, lo: f32, hi: f32) -> Result<(), CliError> {
    if !v.is_finite() || v < lo || v > hi {
        return Err(CliError::validation(format!(
            "--{name} must be within {lo}..={hi} (got {v})"
        )));
    }
    Ok(())
}

/// `rd layer auto-brush` — edge-aware Auto Mask brush dabs (similar colour to each dab centre).
#[derive(Args, Debug, Clone)]
pub struct AutoBrushArgs {
    pub photo: PathBuf,
    /// Layer (index or ID).
    #[arg(long)]
    pub layer: String,
    /// Repeatable dab centre `x,y` (normalized `0..=1`).
    #[arg(long = "dab", value_name = "X,Y", required = true)]
    pub dabs: Vec<String>,
    /// Dab radius (normalized, `0.002..=0.5`).
    #[arg(long, default_value_t = 0.06)]
    pub radius: f32,
    /// Dab hardness (`0..=1`).
    #[arg(long, default_value_t = 0.5)]
    pub hardness: f32,
    /// Dab opacity / flow (`0..=1`).
    #[arg(long, default_value_t = 1.0)]
    pub opacity: f32,
    /// Erase instead of paint.
    #[arg(long, default_value_t = false)]
    pub erase: bool,
    /// CIEDE2000 colour tolerance (`1..=100`).
    #[arg(long, default_value_t = MAGIC_DEFAULT_TOLERANCE)]
    pub tolerance: f32,
}

/// Validates CLI args into a [`MaskOp`] against the photo's current layers.
fn build_op(meta: &PhotoMeta, cmd: &MaskCmd) -> Result<MaskOp, CliError> {
    let layers = &meta.recipe.layers;
    Ok(match cmd {
        MaskCmd::Magic(a) => {
            check_range("tolerance", a.tolerance, 1.0, 100.0)?;
            check_range("feather", a.feather, 0.0, MAX_MASK_FEATHER)?;
            MaskOp::Magic {
                layer: a
                    .layer
                    .as_deref()
                    .map(|s| resolve_layer(layers, s))
                    .transpose()?,
                params: MagicMaskParams {
                    seed: parse_xy(&a.at)?,
                    tolerance: a.tolerance,
                    contiguous: !a.global,
                },
                subtract: a.subtract,
                feather: a.feather,
            }
        }
        MaskCmd::Refine(a) => {
            check_range("radius", a.radius, 1.0, 32.0)?;
            check_range("epsilon", a.epsilon, 1e-5, 0.25)?;
            MaskOp::Refine {
                layer: resolve_layer(layers, &a.layer)?,
                mask: a.mask,
                params: RefineParams {
                    radius: a.radius,
                    epsilon: a.epsilon,
                },
            }
        }
        MaskCmd::CopyMask(a) => MaskOp::CopyFrom {
            src: resolve_layer(layers, &a.from)?,
            dst: resolve_layer(layers, &a.to)?,
            invert: a.invert,
        },
        MaskCmd::AutoBrush(a) => {
            check_range("tolerance", a.tolerance, 1.0, 100.0)?;
            check_range("radius", a.radius, 0.002, 0.5)?;
            check_range("hardness", a.hardness, 0.0, 1.0)?;
            check_range("opacity", a.opacity, 0.0, 1.0)?;
            if a.dabs.len() > rune_editor_core::MAX_BRUSH_DABS_PER_MASK {
                return Err(CliError::validation("Too many --dab values"));
            }
            let dabs = a
                .dabs
                .iter()
                .map(|d| {
                    let [x, y] = parse_xy(d)?;
                    Ok(BrushDab {
                        x,
                        y,
                        radius: a.radius,
                        hardness: a.hardness,
                        opacity: a.opacity,
                        erase: a.erase,
                    })
                })
                .collect::<Result<Vec<_>, CliError>>()?;
            rune_editor_core::magic_mask::validate_auto_brush_budget(&dabs)
                .map_err(|e| CliError::validation(e.to_string()))?;
            MaskOp::AutoBrush {
                layer: resolve_layer(layers, &a.layer)?,
                dabs,
                tolerance: a.tolerance,
            }
        }
        MaskCmd::Feather(a) => {
            check_range("amount", a.amount, 0.0, MAX_MASK_FEATHER)?;
            MaskOp::Feather {
                layer: resolve_layer(layers, &a.layer)?,
                mask: a.mask,
                amount: a.amount,
            }
        }
    })
}

/// The four wave-2 mask subcommands.
#[derive(Debug, Clone)]
pub enum MaskCmd {
    Magic(MagicArgs),
    Refine(RefineArgs),
    CopyMask(CopyMaskArgs),
    Feather(FeatherArgs),
    AutoBrush(AutoBrushArgs),
}

impl MaskCmd {
    fn photo(&self) -> &Path {
        match self {
            Self::Magic(a) => &a.photo,
            Self::Refine(a) => &a.photo,
            Self::CopyMask(a) => &a.photo,
            Self::Feather(a) => &a.photo,
            Self::AutoBrush(a) => &a.photo,
        }
    }

    const fn slug(&self) -> &'static str {
        match self {
            Self::Magic(_) => "magic",
            Self::Refine(_) => "refine",
            Self::CopyMask(_) => "copy-mask",
            Self::Feather(_) => "feather",
            Self::AutoBrush(_) => "auto-brush",
        }
    }
}

/// Runs `rd layer magic|refine|copy-mask|feather`.
pub fn cmd_layer_mask_op(cmd: MaskCmd, opts: &RuntimeOpts) -> Result<u8, CliError> {
    let photo = cmd.photo().to_path_buf();
    if !photo.exists() {
        return Err(CliError::not_found(format!(
            "Path does not exist: {}",
            photo.display()
        )));
    }
    let mut meta = PhotoMeta::load_sidecar(&photo)?.unwrap_or_default();
    let op = build_op(&meta, &cmd)?;
    // Deterministic 512² guide from the 1024-px proxy (same source the AI masks use).
    let guide = if op.needs_guide() {
        Some(mask_guide_from_image(&load_file_proxy(&photo, Some(1024))?))
    } else {
        None
    };
    let before = meta.recipe.clone();
    let outcome = apply_mask_op(&mut meta.recipe.layers, &op, guide.as_ref())?;
    meta.recipe.preset_name = None;
    let diffs = recipe_field_diffs(&before, &meta.recipe);
    if !opts.dry_run && !diffs.is_empty() {
        meta.push_history(
            EditActor::Agent {
                name: "layer".to_owned(),
                job_id: None,
            },
            format!("rd layer {}: {}", cmd.slug(), outcome.summary),
            diffs,
            Some(before),
        );
        meta.save_sidecar_in_place(&photo)?;
    }
    let layer = &meta.recipe.layers[outcome.layer];
    let data = json!({
        "path": photo,
        "op": op,
        "layer": outcome.layer,
        "layer_id": layer.id,
        "layer_inverted": layer.inverted,
        "mask_count": layer.masks.len(),
        "masks": layer.masks.iter().map(|m| json!({
            "kind": m.shape.kind_label(),
            "op": m.op.cli_slug(),
            "inverted": m.inverted,
            "feather": m.feather,
            "source": m.source,
        })).collect::<Vec<_>>(),
        "summary": outcome.summary,
    });
    emit_ok(
        opts,
        &format!("layer.{}", cmd.slug().replace('-', "_")),
        data,
        &format!("{} ({})", outcome.summary, photo.display()),
    );
    Ok(exit_code::OK)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BackendMode, ResolvedFormat};
    use rune_editor_core::{DevelopRecipe, MaskCombineOp, MaskShape};
    use rune_editor_decode::{ExportFormat, ExportOptions, export_image_with_options};

    fn opts(dry_run: bool) -> RuntimeOpts {
        RuntimeOpts {
            format: ResolvedFormat::Json,
            dry_run,
            quiet: true,
            verbose: false,
            backend: BackendMode::Cpu,
        }
    }

    #[test]
    fn rd_layer_magic_refine_copy_feather_end_to_end() {
        let dir = std::env::temp_dir().join(format!("rune_cli_masks_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let photo = dir.join("scene.png");
        let img = rune_editor_decode::generate_demo_hdr_scene(160, 96);
        export_image_with_options(
            &img,
            &DevelopRecipe::default(),
            &photo,
            &ExportOptions {
                format: ExportFormat::Png8,
                max_edge: None,
                respect_crop: false,
                output_sharpen: 0.0,
                ..ExportOptions::default()
            },
        )
        .expect("png");

        let magic = |subtract: bool, layer: Option<&str>, dry: bool| {
            cmd_layer_mask_op(
                MaskCmd::Magic(MagicArgs {
                    photo: photo.clone(),
                    layer: layer.map(str::to_owned),
                    at: "0.5,0.2".to_owned(),
                    tolerance: 20.0,
                    contiguous: true,
                    global: false,
                    subtract,
                    feather: 0.01,
                }),
                &opts(dry),
            )
        };
        // Dry run writes nothing.
        magic(false, None, true).expect("dry");
        assert!(PhotoMeta::load_sidecar(&photo).expect("load").is_none());

        magic(false, None, false).expect("magic add (new layer)");
        magic(true, Some("0"), false).expect("magic subtract");
        let meta = PhotoMeta::load_sidecar(&photo).unwrap().unwrap();
        let l = &meta.recipe.layers[0];
        assert_eq!(l.name, "Magic Brush");
        assert_eq!(l.masks.len(), 2);
        assert_eq!(l.masks[1].op, MaskCombineOp::Subtract);
        assert!(matches!(l.masks[0].shape, MaskShape::RasterMask { .. }));
        let p = l.masks[0].source.as_ref().unwrap().magic.unwrap();
        assert_eq!(p.seed, [0.5, 0.2]);

        cmd_layer_mask_op(
            MaskCmd::Refine(RefineArgs {
                photo: photo.clone(),
                layer: "0".to_owned(),
                mask: Some(0),
                radius: 6.0,
                epsilon: 0.005,
            }),
            &opts(false),
        )
        .expect("refine");
        let meta = PhotoMeta::load_sidecar(&photo).unwrap().unwrap();
        let src = meta.recipe.layers[0].masks[0].source.clone().unwrap();
        assert!(src.magic.is_some() && src.refine.is_some());
        assert!(
            meta.recipe.layers[0].masks[1]
                .source
                .as_ref()
                .unwrap()
                .refine
                .is_none()
        );

        // A second layer receives an inverted copy; then feather it.
        magic(false, None, false).expect("second layer");
        cmd_layer_mask_op(
            MaskCmd::CopyMask(CopyMaskArgs {
                photo: photo.clone(),
                from: "0".to_owned(),
                to: "1".to_owned(),
                invert: true,
            }),
            &opts(false),
        )
        .expect("copy");
        cmd_layer_mask_op(
            MaskCmd::Feather(FeatherArgs {
                photo: photo.clone(),
                layer: "1".to_owned(),
                mask: None,
                amount: 0.02,
            }),
            &opts(false),
        )
        .expect("feather");
        cmd_layer_mask_op(
            MaskCmd::AutoBrush(AutoBrushArgs {
                photo: photo.clone(),
                layer: "1".to_owned(),
                dabs: vec!["0.5,0.5".to_owned(), "0.52,0.5".to_owned()],
                radius: 0.08,
                hardness: 0.5,
                opacity: 1.0,
                erase: false,
                tolerance: 15.0,
            }),
            &opts(false),
        )
        .expect("auto-brush");
        let mut meta = PhotoMeta::load_sidecar(&photo).unwrap().unwrap();
        let rec = meta.recipe.layers[1]
            .masks
            .last()
            .unwrap()
            .source
            .clone()
            .unwrap();
        assert_eq!(rec.auto_brush.unwrap().dabs.len(), 2);
        meta.recipe.layers[1].masks.pop();
        let (a, b) = (&meta.recipe.layers[0], &meta.recipe.layers[1]);
        assert_eq!(a.masks.len(), b.masks.len());
        assert_eq!(b.inverted, !a.inverted);
        assert!(b.masks.iter().all(|m| (m.feather - 0.02).abs() < 1e-6));
        assert!(meta.history.len() >= 5);

        // Validation errors.
        assert!(magic(false, Some("9"), false).is_err());
        assert!(
            cmd_layer_mask_op(
                MaskCmd::Feather(FeatherArgs {
                    photo: photo.clone(),
                    layer: "0".to_owned(),
                    mask: None,
                    amount: 0.5,
                }),
                &opts(false),
            )
            .is_err()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
