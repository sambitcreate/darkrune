//! `rd fx` — Non-destructive Creative Layer Stack CLI (`CreativeLayer` & `Blend-If` & Special-8 Fill).
//!
//! Subcommands:
//! - `rd fx schema`
//! - `rd fx list <photo>`
//! - `rd fx add <photo> --type <kind> [--name ...] [--blend <mode>] [--opacity <0..1>] [--fill <0..1>] [--blend-if <b0,b1,w0,w1>] [--texture <id>] [--seed <u64>] [--param key=val]...`
//! - `rd fx update <photo> --index <i> [--blend ...] [--opacity ...] [--fill ...] [--blend-if <b0,b1,w0,w1>|none|clear] [--enabled true|false] [--param key=val]...`
//! - `rd fx reorder <photo> --from <i> --to <j>`
//! - `rd fx mask-add <photo> --index <i> --kind filled|linear|radial|luma [--op add|subtract|intersect]`
//! - `rd fx reroll <photo> [--index <i>] [--seed <u64>]`
//! - `rd fx remove <photo> --index <i>`
//! - `rd fx clear <photo>`

use std::path::{Path, PathBuf};

use clap::Subcommand;
use rune_editor_core::{
    BlendIfRange, BlendMode, BorderStyle, CreativeLayer, CreativeLayerKind, CreativeLayerOp,
    EditActor, GradientStop, HalftonePattern, LayerMaskItem, LightLeakStyle, MAX_CREATIVE_LAYERS,
    MAX_GRADIENT_MAP_STOPS, MAX_MASKS_PER_LAYER, MaskCombineOp, MaskShape, PhotoMeta,
    TextureStackMode, apply_creative_ops, creative_kind_param_schema, is_valid_camera_profile_id,
    is_valid_texture_id, recipe_field_diffs,
};
use serde_json::{Value, json};

use crate::{CliError, RuntimeOpts, emit_ok, exit_code};

const BLEND_MODE_HELP_LIST: &str = "normal, multiply, screen, overlay, soft_light, hard_light, linear_dodge, color_dodge, color_burn, linear_burn, vivid_light, linear_light, hard_mix, difference, exclusion, color, luminosity (hyphens also accepted, e.g. vivid-light, linear-light, hard-mix)";

#[derive(Subcommand, Debug)]
pub enum FxCmd {
    /// Print the authoritative single-source schema for all creative layer kinds, parameters, and 17 blend modes (including Special-8).
    Schema,
    /// List ordered creative layers, blend modes, fill/opacity, masks, and active look seed on a photo.
    List {
        /// Photo file path.
        photo: PathBuf,
    },
    /// Add a creative layer (optical halation/bloom, headroom, substrate, texture stack, grain, dust, light leak, LUT, gradient map, halftone, or border).
    Add {
        /// Photo file path.
        photo: PathBuf,
        /// Creative layer kind (`halation`, `bloom`, `lens_blur`, `chromatic_dispersion`, `tonal_headroom`, `base_substrate`, `texture_stack`, `analog_grain`, `dust_and_scratches`, `light_leak`, `film_lut`, `gradient_map`, `halftone`, `border_frame`).
        #[arg(long = "type")]
        kind: String,
        /// Display name for the layer.
        #[arg(long)]
        name: Option<String>,
        /// Optional explicit layer ID (auto-generated when omitted).
        #[arg(long)]
        id: Option<String>,
        /// Blend mode (`normal`, `multiply`, `screen`, `overlay`, `soft_light`, `hard_light`, `linear_dodge`, `color_dodge`, `color_burn`, `linear_burn`, `vivid_light`, `linear_light`, `hard_mix`, `difference`, `exclusion`, `color`, `luminosity`; hyphenated aliases accepted).
        #[arg(long)]
        blend: Option<String>,
        /// Linear compositing opacity (`0.0..=1.0`).
        #[arg(long)]
        opacity: Option<f32>,
        /// Adobe Special-8 fill opacity (`0.0..=1.0`).
        #[arg(long)]
        fill: Option<f32>,
        /// Underlying-luminance Blend-If feather range `b0,b1,w0,w1` (values in `0.0..=1.0`).
        #[arg(long = "blend-if", value_name = "B0,B1,W0,W1")]
        blend_if: Option<String>,
        /// Primary texture ID (for `texture_stack` or `base_substrate`).
        #[arg(long)]
        texture: Option<String>,
        /// Deterministic per-layer seed.
        #[arg(long)]
        seed: Option<u64>,
        /// Optional zero-based insertion index (defaults to appending at end).
        #[arg(long)]
        index: Option<usize>,
        /// Repeatable layer-specific parameters (`key=val`).
        #[arg(long = "param", value_name = "KEY=VAL")]
        params: Vec<String>,
    },
    /// Update an existing creative layer's blend mode, opacity, fill, enabled state, or kind parameters.
    Update {
        /// Photo file path.
        photo: PathBuf,
        /// Zero-based creative layer index.
        #[arg(long)]
        index: usize,
        /// Optional new display name.
        #[arg(long)]
        name: Option<String>,
        /// Optional new blend mode (supports all 17 modes including Special-8 `vivid-light`, `linear-light`, `hard-mix`).
        #[arg(long)]
        blend: Option<String>,
        /// Optional linear opacity (`0.0..=1.0`).
        #[arg(long)]
        opacity: Option<f32>,
        /// Optional Adobe Special-8 fill opacity (`0.0..=1.0`).
        #[arg(long)]
        fill: Option<f32>,
        /// Optional underlying-luminance Blend-If range `b0,b1,w0,w1`, or `none`/`clear` to clear.
        #[arg(long = "blend-if", value_name = "B0,B1,W0,W1|none|clear")]
        blend_if: Option<String>,
        /// Optional primary texture ID (for `texture_stack` or `base_substrate`).
        #[arg(long)]
        texture: Option<String>,
        /// Optional new layer seed.
        #[arg(long)]
        seed: Option<u64>,
        /// Enable or disable the layer (`true` or `false`).
        #[arg(long)]
        enabled: Option<bool>,
        /// Repeatable layer-specific parameters (`key=val`).
        #[arg(long = "param", value_name = "KEY=VAL")]
        params: Vec<String>,
    },
    /// Reorder a creative layer from index `--from` to index `--to`.
    Reorder {
        /// Photo file path.
        photo: PathBuf,
        /// Current zero-based layer index.
        #[arg(long)]
        from: usize,
        /// Destination zero-based layer index.
        #[arg(long)]
        to: usize,
    },
    /// Add a composable spatial or luma mask to a creative layer.
    MaskAdd {
        /// Photo file path.
        photo: PathBuf,
        /// Zero-based creative layer index.
        #[arg(long)]
        index: usize,
        /// Mask shape kind: `filled`, `linear`, `radial`, or `luma`.
        #[arg(long)]
        kind: String,
        /// Mask combine operation: `add`, `subtract`, or `intersect`.
        #[arg(long, default_value = "add")]
        op: String,
        /// Invert this mask item.
        #[arg(long)]
        invert: bool,
        /// Linear gradient start `x,y` (normalized `0..=1`).
        #[arg(long)]
        start: Option<String>,
        /// Linear gradient end `x,y` (normalized `0..=1`).
        #[arg(long)]
        end: Option<String>,
        /// Radial gradient center `x,y` (normalized `0..=1`).
        #[arg(long)]
        center: Option<String>,
        /// Radial gradient radius `rx,ry` (normalized `0.01..=1.5`).
        #[arg(long)]
        radius: Option<String>,
        /// Gradient feather (`0.0..=1.0`).
        #[arg(long)]
        feather: Option<f32>,
        /// Radial gradient rotation angle in degrees.
        #[arg(long)]
        angle: Option<f32>,
        /// Luma range low threshold (`0.0..=1.0`).
        #[arg(long)]
        low: Option<f32>,
        /// Luma range high threshold (`0.0..=1.0`).
        #[arg(long)]
        high: Option<f32>,
        /// Luma range low falloff (`0.0..=0.5`).
        #[arg(long = "low-falloff")]
        low_falloff: Option<f32>,
        /// Luma range high falloff (`0.0..=0.5`).
        #[arg(long = "high-falloff")]
        high_falloff: Option<f32>,
    },
    /// Deterministically reroll the photo `look_seed` (or a specific layer's seed with `--index`).
    Reroll {
        /// Photo file path.
        photo: PathBuf,
        /// Optional zero-based layer index (omit to reroll global `look_seed`).
        #[arg(long)]
        index: Option<usize>,
        /// Optional explicit seed value (deterministically advanced via SplitMix64 when omitted).
        #[arg(long)]
        seed: Option<u64>,
    },
    /// Remove a creative layer by zero-based index.
    Remove {
        /// Photo file path.
        photo: PathBuf,
        /// Zero-based creative layer index.
        #[arg(long)]
        index: usize,
    },
    /// Clear all creative layers from a photo.
    Clear {
        /// Photo file path.
        photo: PathBuf,
    },
}

fn ensure_photo_exists(path: &Path) -> Result<(), CliError> {
    if !path.exists() {
        return Err(CliError::not_found(format!(
            "Photo does not exist: {}",
            path.display()
        )));
    }
    Ok(())
}

pub(crate) fn canonical_layer_type_slug(raw: &str) -> Result<&'static str, CliError> {
    match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
        "halation" => Ok("halation"),
        "bloom" | "promist" | "pro_mist" => Ok("bloom"),
        "lens_blur" | "blur" | "tilt_shift" => Ok("lens_blur"),
        "chromatic_dispersion" | "dispersion" | "prism" => Ok("chromatic_dispersion"),
        "tonal_headroom" | "headroom" => Ok("tonal_headroom"),
        "base_substrate" | "substrate" => Ok("base_substrate"),
        "texture_stack" | "texture" => Ok("texture_stack"),
        "analog_grain" | "grain" => Ok("analog_grain"),
        "dust_and_scratches" | "dust" | "scratches" => Ok("dust_and_scratches"),
        "light_leak" | "leak" => Ok("light_leak"),
        "film_lut" | "lut" => Ok("film_lut"),
        "gradient_map" | "gradient" | "duotone" => Ok("gradient_map"),
        "halftone" => Ok("halftone"),
        "border_frame" | "border" | "frame" => Ok("border_frame"),
        other => Err(CliError::validation(format!(
            "Unknown creative layer type '{other}'. Valid: halation, bloom, lens_blur, chromatic_dispersion, tonal_headroom, base_substrate, texture_stack, analog_grain, dust_and_scratches, light_leak, film_lut, gradient_map, halftone, border_frame"
        ))),
    }
}

fn default_layer_kind(raw: &str) -> Result<CreativeLayerKind, CliError> {
    let slug = canonical_layer_type_slug(raw)?;
    serde_json::from_value(json!({ "type": slug })).map_err(|e| {
        CliError::validation(format!(
            "Failed to construct default creative layer kind '{slug}': {e}"
        ))
    })
}

fn default_layer_label(kind: &CreativeLayerKind) -> String {
    match kind {
        CreativeLayerKind::Halation { .. } => "Halation",
        CreativeLayerKind::Bloom { .. } => "Optical Bloom",
        CreativeLayerKind::LensBlur { .. } => "Lens Blur",
        CreativeLayerKind::ChromaticDispersion { .. } => "Chromatic Dispersion",
        CreativeLayerKind::TonalHeadroom { .. } => "Tonal Headroom",
        CreativeLayerKind::BaseSubstrate { .. } => "Base Substrate",
        CreativeLayerKind::TextureStack { .. } => "Texture Stack",
        CreativeLayerKind::AnalogGrain { .. } => "Analog Grain",
        CreativeLayerKind::DustAndScratches { .. } => "Dust & Scratches",
        CreativeLayerKind::LightLeak { .. } => "Light Leak",
        CreativeLayerKind::FilmLut { .. } => "Film LUT",
        CreativeLayerKind::GradientMap { .. } => "Gradient Map",
        CreativeLayerKind::Halftone { .. } => "Halftone",
        CreativeLayerKind::BorderFrame { .. } => "Border Frame",
    }
    .to_owned()
}

fn parse_unit_f32(raw: f32, flag: &str) -> Result<f32, CliError> {
    if !raw.is_finite() || !(0.0..=1.0).contains(&raw) {
        return Err(CliError::validation(format!(
            "--{flag} must be finite within 0.0..=1.0 (got {raw})"
        )));
    }
    Ok(raw)
}

fn parse_blend_if_str(raw: &str) -> Result<BlendIfRange, CliError> {
    let parts: Vec<&str> = raw.split(',').map(str::trim).collect();
    if parts.len() != 4 {
        return Err(CliError::validation(format!(
            "--blend-if expects 4 comma-separated floats `b0,b1,w0,w1` in 0.0..=1.0 (got '{raw}')"
        )));
    }
    let mut vals = [0.0_f32; 4];
    for (i, p) in parts.iter().enumerate() {
        let v: f32 = p.parse().map_err(|_| {
            CliError::validation(format!("Invalid float '{p}' in --blend-if '{raw}'"))
        })?;
        if !v.is_finite() || !(0.0..=1.0).contains(&v) {
            return Err(CliError::validation(format!(
                "--blend-if value {v} out of range 0.0..=1.0"
            )));
        }
        vals[i] = v;
    }
    if !(vals[0] <= vals[1] && vals[1] <= vals[2] && vals[2] <= vals[3]) {
        return Err(CliError::validation(format!(
            "--blend-if requires monotonic b0 <= b1 <= w0 <= w1 (got '{raw}')"
        )));
    }
    Ok(BlendIfRange::new(vals[0], vals[1], vals[2], vals[3]).sanitized())
}

fn parse_f32_param(key: &str, val: &str, min: f32, max: f32) -> Result<f32, CliError> {
    let parsed: f32 = val.trim().parse().map_err(|_| {
        CliError::validation(format!("Param '{key}' expects a number, got '{val}'"))
    })?;
    if !parsed.is_finite() || parsed < min || parsed > max {
        return Err(CliError::validation(format!(
            "Param '{key}' must be within {min}..={max} (got {parsed})"
        )));
    }
    Ok(parsed)
}

fn parse_bool_param(key: &str, val: &str) -> Result<bool, CliError> {
    match val.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        _ => Err(CliError::validation(format!(
            "Param '{key}' expects true|false, got '{val}'"
        ))),
    }
}

fn parse_vec2_param(key: &str, val: &str, min: f32, max: f32) -> Result<[f32; 2], CliError> {
    let parts: Vec<&str> = val.split(',').map(str::trim).collect();
    if parts.len() != 2 {
        return Err(CliError::validation(format!(
            "Param '{key}' expects `x,y`, got '{val}'"
        )));
    }
    Ok([
        parse_f32_param(key, parts[0], min, max)?,
        parse_f32_param(key, parts[1], min, max)?,
    ])
}

fn parse_rgb_param(key: &str, val: &str) -> Result<[f32; 3], CliError> {
    let parts: Vec<&str> = val.split(',').map(str::trim).collect();
    if parts.len() != 3 {
        return Err(CliError::validation(format!(
            "Param '{key}' expects `r,g,b` in 0.0..=1.0, got '{val}'"
        )));
    }
    Ok([
        parse_f32_param(key, parts[0], 0.0, 1.0)?,
        parse_f32_param(key, parts[1], 0.0, 1.0)?,
        parse_f32_param(key, parts[2], 0.0, 1.0)?,
    ])
}

fn validate_texture_param(key: &str, val: &str) -> Result<String, CliError> {
    let trimmed = val.trim();
    if !is_valid_texture_id(trimmed) {
        return Err(CliError::validation(format!(
            "Invalid texture ID '{trimmed}' for '{key}'. Run `rd creative textures list` to see valid IDs."
        )));
    }
    Ok(trimmed.to_owned())
}

fn apply_texture_shorthand(kind: &mut CreativeLayerKind, tex_id: &str) -> Result<(), CliError> {
    let valid = validate_texture_param("texture", tex_id)?;
    match kind {
        CreativeLayerKind::TextureStack { texture_id, .. } => {
            *texture_id = valid;
            Ok(())
        }
        CreativeLayerKind::BaseSubstrate {
            paper_texture_id, ..
        } => {
            *paper_texture_id = valid;
            Ok(())
        }
        other => Err(CliError::validation(format!(
            "`--texture` is only supported on `texture_stack` and `base_substrate` layers (got `{}`)",
            other.type_slug()
        ))),
    }
}

fn apply_kv_params(kind: &mut CreativeLayerKind, params: &[String]) -> Result<(), CliError> {
    for expr in params {
        let Some((raw_k, raw_v)) = expr.split_once('=') else {
            return Err(CliError::validation(format!(
                "Invalid --param '{expr}': expected `key=val`"
            )));
        };
        let key = raw_k.trim().to_ascii_lowercase().replace('-', "_");
        let val = raw_v.trim();
        apply_single_param(kind, &key, val)?;
    }
    Ok(())
}

fn apply_single_param(kind: &mut CreativeLayerKind, key: &str, val: &str) -> Result<(), CliError> {
    match kind {
        CreativeLayerKind::Halation {
            amount,
            threshold,
            radius,
            scatter,
            red_shift,
            tint,
        } => match key {
            "amount" => *amount = parse_f32_param(key, val, 0.0, 2.0)?,
            "threshold" => *threshold = parse_f32_param(key, val, 0.1, 4.0)?,
            "radius" => *radius = parse_f32_param(key, val, 0.05, 2.0)?,
            "scatter" => *scatter = parse_f32_param(key, val, 0.0, 1.0)?,
            "red_shift" => *red_shift = parse_f32_param(key, val, 0.0, 1.0)?,
            "tint" => *tint = parse_rgb_param(key, val)?,
            _ => {
                return Err(CliError::validation(format!(
                    "Unknown halation param '{key}'. Valid: amount, threshold, radius, scatter, red_shift, tint"
                )));
            }
        },
        CreativeLayerKind::Bloom {
            amount,
            threshold,
            radius,
            warmth,
            contrast_preserve,
        } => match key {
            "amount" => *amount = parse_f32_param(key, val, 0.0, 2.0)?,
            "threshold" => *threshold = parse_f32_param(key, val, 0.05, 4.0)?,
            "radius" => *radius = parse_f32_param(key, val, 0.05, 2.0)?,
            "warmth" => *warmth = parse_f32_param(key, val, -1.0, 1.0)?,
            "contrast_preserve" => *contrast_preserve = parse_f32_param(key, val, 0.0, 1.0)?,
            _ => {
                return Err(CliError::validation(format!(
                    "Unknown bloom param '{key}'. Valid: amount, threshold, radius, warmth, contrast_preserve"
                )));
            }
        },
        CreativeLayerKind::LensBlur {
            amount,
            focus_center,
            focus_radius,
            feather,
            tilt_deg,
            linear_band,
        } => match key {
            "amount" => *amount = parse_f32_param(key, val, 0.0, 1.0)?,
            "focus_center" => *focus_center = parse_vec2_param(key, val, 0.0, 1.0)?,
            "focus_radius" => *focus_radius = parse_f32_param(key, val, 0.02, 1.5)?,
            "feather" => *feather = parse_f32_param(key, val, 0.02, 1.0)?,
            "tilt_deg" => *tilt_deg = parse_f32_param(key, val, -180.0, 180.0)?,
            "linear_band" => *linear_band = parse_bool_param(key, val)?,
            _ => {
                return Err(CliError::validation(format!(
                    "Unknown lens_blur param '{key}'. Valid: amount, focus_center, focus_radius, feather, tilt_deg, linear_band"
                )));
            }
        },
        CreativeLayerKind::ChromaticDispersion {
            amount,
            radial_falloff,
            angle_deg,
            cyan_red_balance,
        } => match key {
            "amount" => *amount = parse_f32_param(key, val, 0.0, 1.0)?,
            "radial_falloff" => *radial_falloff = parse_f32_param(key, val, 0.0, 1.0)?,
            "angle_deg" => *angle_deg = parse_f32_param(key, val, -180.0, 180.0)?,
            "cyan_red_balance" => *cyan_red_balance = parse_f32_param(key, val, -1.0, 1.0)?,
            _ => {
                return Err(CliError::validation(format!(
                    "Unknown chromatic_dispersion param '{key}'. Valid: amount, radial_falloff, angle_deg, cyan_red_balance"
                )));
            }
        },
        CreativeLayerKind::TonalHeadroom {
            shadow_lift,
            shadow_range_lo,
            shadow_range_hi,
            highlight_pull,
            highlight_range_lo,
            highlight_range_hi,
        } => match key {
            "shadow_lift" => *shadow_lift = parse_f32_param(key, val, 0.0, 1.0)?,
            "shadow_range_lo" => *shadow_range_lo = parse_f32_param(key, val, 0.0, 0.9)?,
            "shadow_range_hi" => *shadow_range_hi = parse_f32_param(key, val, 0.01, 1.0)?,
            "highlight_pull" => *highlight_pull = parse_f32_param(key, val, 0.0, 1.0)?,
            "highlight_range_lo" => *highlight_range_lo = parse_f32_param(key, val, 0.0, 0.99)?,
            "highlight_range_hi" => *highlight_range_hi = parse_f32_param(key, val, 0.1, 1.0)?,
            _ => {
                return Err(CliError::validation(format!(
                    "Unknown tonal_headroom param '{key}'. Valid: shadow_lift, shadow_range_lo, shadow_range_hi, highlight_pull, highlight_range_lo, highlight_range_hi"
                )));
            }
        },
        CreativeLayerKind::BaseSubstrate {
            grain_texture_id,
            grain_opacity,
            halftone_texture_id,
            halftone_opacity,
            paper_texture_id,
            paper_opacity,
            scale,
            orthogonal_weave,
        } => match key {
            "grain_texture_id" => *grain_texture_id = validate_texture_param(key, val)?,
            "grain_opacity" => *grain_opacity = parse_f32_param(key, val, 0.0, 1.0)?,
            "halftone_texture_id" => *halftone_texture_id = validate_texture_param(key, val)?,
            "halftone_opacity" => *halftone_opacity = parse_f32_param(key, val, 0.0, 1.0)?,
            "paper_texture_id" => *paper_texture_id = validate_texture_param(key, val)?,
            "paper_opacity" => *paper_opacity = parse_f32_param(key, val, 0.0, 1.0)?,
            "scale" => *scale = parse_f32_param(key, val, 0.25, 8.0)?,
            "orthogonal_weave" => *orthogonal_weave = parse_bool_param(key, val)?,
            _ => {
                return Err(CliError::validation(format!(
                    "Unknown base_substrate param '{key}'. Valid: grain_texture_id, grain_opacity, halftone_texture_id, halftone_opacity, paper_texture_id, paper_opacity, scale, orthogonal_weave"
                )));
            }
        },
        CreativeLayerKind::TextureStack {
            texture_id,
            secondary_texture_id,
            mode,
            pass_count,
            scale,
            contrast,
            randomize_passes,
            tint,
            tint_strength,
        } => match key {
            "texture_id" => *texture_id = validate_texture_param(key, val)?,
            "secondary_texture_id" => {
                if val.eq_ignore_ascii_case("none") || val.is_empty() {
                    *secondary_texture_id = None;
                } else {
                    *secondary_texture_id = Some(validate_texture_param(key, val)?);
                }
            }
            "mode" => {
                *mode = match val.to_ascii_lowercase().replace('-', "_").as_str() {
                    "screen_diff" | "screendiff" => TextureStackMode::ScreenDiff,
                    "paper_burn" | "paperburn" => TextureStackMode::PaperBurn,
                    "soft_weave" | "softweave" => TextureStackMode::SoftWeave,
                    "single" => TextureStackMode::Single,
                    _ => {
                        return Err(CliError::validation(format!(
                            "Unknown texture_stack mode '{val}'. Valid: screen_diff, paper_burn, soft_weave, single"
                        )));
                    }
                };
            }
            "pass_count" => {
                let n: u8 = val.parse().map_err(|_| {
                    CliError::validation(format!("pass_count must be 1..=4, got '{val}'"))
                })?;
                if !(1..=4).contains(&n) {
                    return Err(CliError::validation(format!(
                        "pass_count must be 1..=4, got {n}"
                    )));
                }
                *pass_count = n;
            }
            "scale" => *scale = parse_f32_param(key, val, 0.25, 8.0)?,
            "contrast" => *contrast = parse_f32_param(key, val, -1.0, 1.0)?,
            "randomize_passes" => *randomize_passes = parse_bool_param(key, val)?,
            "tint" => *tint = parse_rgb_param(key, val)?,
            "tint_strength" => *tint_strength = parse_f32_param(key, val, 0.0, 1.0)?,
            _ => {
                return Err(CliError::validation(format!(
                    "Unknown texture_stack param '{key}'. Valid: texture_id, secondary_texture_id, mode, pass_count, scale, contrast, randomize_passes, tint, tint_strength"
                )));
            }
        },
        CreativeLayerKind::AnalogGrain {
            amount,
            size,
            roughness,
            color_chroma,
            shadow_weight,
            highlight_rolloff,
        } => match key {
            "amount" => *amount = parse_f32_param(key, val, 0.0, 1.0)?,
            "size" => *size = parse_f32_param(key, val, 0.0, 1.0)?,
            "roughness" => *roughness = parse_f32_param(key, val, 0.0, 1.0)?,
            "color_chroma" => *color_chroma = parse_f32_param(key, val, 0.0, 1.0)?,
            "shadow_weight" => *shadow_weight = parse_f32_param(key, val, 0.0, 1.0)?,
            "highlight_rolloff" => *highlight_rolloff = parse_f32_param(key, val, 0.0, 1.0)?,
            _ => {
                return Err(CliError::validation(format!(
                    "Unknown analog_grain param '{key}'. Valid: amount, size, roughness, color_chroma, shadow_weight, highlight_rolloff"
                )));
            }
        },
        CreativeLayerKind::DustAndScratches {
            dust_density,
            hair_density,
            scratch_density,
            brightness,
            size,
            contrast,
        } => match key {
            "dust_density" => *dust_density = parse_f32_param(key, val, 0.0, 1.0)?,
            "hair_density" => *hair_density = parse_f32_param(key, val, 0.0, 1.0)?,
            "scratch_density" => *scratch_density = parse_f32_param(key, val, 0.0, 1.0)?,
            "brightness" => *brightness = parse_f32_param(key, val, 0.0, 1.0)?,
            "size" => *size = parse_f32_param(key, val, 0.1, 2.0)?,
            "contrast" => *contrast = parse_f32_param(key, val, 0.0, 1.0)?,
            _ => {
                return Err(CliError::validation(format!(
                    "Unknown dust_and_scratches param '{key}'. Valid: dust_density, hair_density, scratch_density, brightness, size, contrast"
                )));
            }
        },
        CreativeLayerKind::LightLeak {
            style,
            amount,
            position,
            angle_deg,
            spread,
            color_a,
            color_b,
        } => match key {
            "style" => {
                *style = match val.to_ascii_lowercase().replace('-', "_").as_str() {
                    "corner_glow" => LightLeakStyle::CornerGlow,
                    "edge_streak" => LightLeakStyle::EdgeStreak,
                    "dual_edge" => LightLeakStyle::DualEdge,
                    "burn_strip" => LightLeakStyle::BurnStrip,
                    _ => {
                        return Err(CliError::validation(format!(
                            "Unknown light_leak style '{val}'. Valid: corner_glow, edge_streak, dual_edge, burn_strip"
                        )));
                    }
                };
            }
            "amount" => *amount = parse_f32_param(key, val, 0.0, 1.5)?,
            "position" => *position = parse_vec2_param(key, val, -0.5, 1.5)?,
            "angle_deg" => *angle_deg = parse_f32_param(key, val, -180.0, 180.0)?,
            "spread" => *spread = parse_f32_param(key, val, 0.05, 1.5)?,
            "color_a" => *color_a = parse_rgb_param(key, val)?,
            "color_b" => *color_b = parse_rgb_param(key, val)?,
            _ => {
                return Err(CliError::validation(format!(
                    "Unknown light_leak param '{key}'. Valid: style, amount, position, angle_deg, spread, color_a, color_b"
                )));
            }
        },
        CreativeLayerKind::FilmLut {
            profile_id,
            strength,
            shadow_toe_crush,
            matte_white_cap,
            dither,
        } => match key {
            "profile_id" => {
                if !is_valid_camera_profile_id(val) {
                    return Err(CliError::validation(format!(
                        "Unknown camera profile '{val}' for film_lut.profile_id"
                    )));
                }
                *profile_id = rune_editor_core::canonical_profile_id(val);
            }
            "strength" => *strength = parse_f32_param(key, val, 0.0, 1.0)?,
            "shadow_toe_crush" => *shadow_toe_crush = parse_f32_param(key, val, 0.0, 0.25)?,
            "matte_white_cap" => *matte_white_cap = parse_f32_param(key, val, 0.75, 1.0)?,
            "dither" => *dither = parse_f32_param(key, val, 0.0, 0.03)?,
            _ => {
                return Err(CliError::validation(format!(
                    "Unknown film_lut param '{key}'. Valid: profile_id, strength, shadow_toe_crush, matte_white_cap, dither"
                )));
            }
        },
        CreativeLayerKind::GradientMap {
            stops,
            preserve_luma,
        } => match key {
            "preserve_luma" => *preserve_luma = parse_f32_param(key, val, 0.0, 1.0)?,
            "stops" => {
                let mut parsed = Vec::new();
                for chunk in val.split(';') {
                    let c = chunk.trim();
                    if c.is_empty() {
                        continue;
                    }
                    let Some((pos_s, rgb_s)) = c.split_once(':') else {
                        return Err(CliError::validation(format!(
                            "Invalid gradient stop '{c}': expected `pos:r,g,b` separated by `;`"
                        )));
                    };
                    let pos = parse_f32_param("stops.pos", pos_s, 0.0, 1.0)?;
                    let rgb = parse_rgb_param("stops.color", rgb_s)?;
                    parsed.push(GradientStop::new(pos, rgb));
                }
                if parsed.len() < 2 || parsed.len() > MAX_GRADIENT_MAP_STOPS {
                    return Err(CliError::validation(format!(
                        "gradient_map.stops requires 2..={MAX_GRADIENT_MAP_STOPS} stops"
                    )));
                }
                *stops = parsed;
            }
            _ => {
                return Err(CliError::validation(format!(
                    "Unknown gradient_map param '{key}'. Valid: stops, preserve_luma"
                )));
            }
        },
        CreativeLayerKind::Halftone {
            pattern,
            frequency,
            angle_deg,
            contrast,
            dot_gain,
            ink_color,
            paper_color,
            color_mix,
        } => match key {
            "pattern" => {
                *pattern = match val.to_ascii_lowercase().as_str() {
                    "dot" => HalftonePattern::Dot,
                    "line" => HalftonePattern::Line,
                    "crosshatch" => HalftonePattern::Crosshatch,
                    _ => {
                        return Err(CliError::validation(format!(
                            "Unknown halftone pattern '{val}'. Valid: dot, line, crosshatch"
                        )));
                    }
                };
            }
            "frequency" => *frequency = parse_f32_param(key, val, 16.0, 400.0)?,
            "angle_deg" => *angle_deg = parse_f32_param(key, val, -180.0, 180.0)?,
            "contrast" => *contrast = parse_f32_param(key, val, 0.0, 1.0)?,
            "dot_gain" => *dot_gain = parse_f32_param(key, val, -0.5, 0.5)?,
            "ink_color" => *ink_color = parse_rgb_param(key, val)?,
            "paper_color" => *paper_color = parse_rgb_param(key, val)?,
            "color_mix" => *color_mix = parse_f32_param(key, val, 0.0, 1.0)?,
            _ => {
                return Err(CliError::validation(format!(
                    "Unknown halftone param '{key}'. Valid: pattern, frequency, angle_deg, contrast, dot_gain, ink_color, paper_color, color_mix"
                )));
            }
        },
        CreativeLayerKind::BorderFrame {
            style,
            width,
            aspect_inner,
            roughness,
            corner_radius,
            color,
            inner_shadow,
        } => match key {
            "style" => {
                *style = match val.to_ascii_lowercase().replace('-', "_").as_str() {
                    "clean_frame" | "clean" => BorderStyle::CleanFrame,
                    "film_rebate" | "rebate" => BorderStyle::FilmRebate,
                    "polaroid" => BorderStyle::Polaroid,
                    "deckled_paper" | "deckled" => BorderStyle::DeckledPaper,
                    _ => {
                        return Err(CliError::validation(format!(
                            "Unknown border_frame style '{val}'. Valid: clean_frame, film_rebate, polaroid, deckled_paper"
                        )));
                    }
                };
            }
            "width" => *width = parse_f32_param(key, val, 0.005, 0.25)?,
            "aspect_inner" => *aspect_inner = parse_f32_param(key, val, 0.0, 4.0)?,
            "roughness" => *roughness = parse_f32_param(key, val, 0.0, 1.0)?,
            "corner_radius" => *corner_radius = parse_f32_param(key, val, 0.0, 0.15)?,
            "color" => *color = parse_rgb_param(key, val)?,
            "inner_shadow" => *inner_shadow = parse_f32_param(key, val, 0.0, 1.0)?,
            _ => {
                return Err(CliError::validation(format!(
                    "Unknown border_frame param '{key}'. Valid: style, width, aspect_inner, roughness, corner_radius, color, inner_shadow"
                )));
            }
        },
    }
    Ok(())
}

fn save_fx_mutation(
    photo: &Path,
    meta: &mut PhotoMeta,
    before: rune_editor_core::DevelopRecipe,
    summary: String,
    opts: &RuntimeOpts,
) -> Result<usize, CliError> {
    meta.recipe = std::mem::take(&mut meta.recipe).sanitized();
    let diffs = recipe_field_diffs(&before, &meta.recipe);
    if !diffs.is_empty() {
        meta.recipe.preset_name = None;
        if !opts.dry_run {
            meta.push_history(
                EditActor::Agent {
                    name: "fx".to_owned(),
                    job_id: None,
                },
                summary,
                diffs.clone(),
                Some(before),
            );
            meta.save_sidecar_in_place(photo)?;
        }
    }
    Ok(diffs.len())
}

fn creative_stack_json(layers: &[CreativeLayer]) -> Vec<Value> {
    layers
        .iter()
        .enumerate()
        .map(|(i, l)| {
            json!({
                "index": i,
                "id": l.id,
                "name": l.name,
                "type": l.kind.type_slug(),
                "stage": l.stage(),
                "enabled": l.enabled,
                "blend_mode": l.blend_mode.cli_slug(),
                "is_special_eight": l.blend_mode.is_special_eight(),
                "opacity": l.opacity,
                "fill_opacity": l.fill_opacity,
                "blend_if_underlying": l.blend_if_underlying,
                "seed": l.seed,
                "seed_str": l.seed.to_string(),
                "mask_count": l.masks.len(),
                "mask_inverted": l.mask_inverted,
                "kind": l.kind,
            })
        })
        .collect()
}

pub fn cmd_fx(sub: FxCmd, opts: &RuntimeOpts) -> Result<u8, CliError> {
    match sub {
        FxCmd::Schema => {
            let schema = creative_kind_param_schema();
            let human = serde_json::to_string_pretty(&schema).unwrap_or_default();
            emit_ok(opts, "fx.schema", schema, &human);
            Ok(exit_code::OK)
        }
        FxCmd::List { photo } => {
            ensure_photo_exists(&photo)?;
            let meta = PhotoMeta::load_sidecar(&photo)?.unwrap_or_default();
            let items = creative_stack_json(&meta.recipe.creative_layers);
            let mut lines = vec![format!(
                "{}: {} creative layer(s) (look_seed={})",
                photo.display(),
                items.len(),
                meta.recipe.look_seed
            )];
            for (i, l) in meta.recipe.creative_layers.iter().enumerate() {
                lines.push(format!(
                    "  [{i}] {:20} {:18} {:12} op={:.0}% fill={:.0}% {} masks={}",
                    l.id,
                    l.kind.type_slug(),
                    l.blend_mode.cli_slug(),
                    l.opacity * 100.0,
                    l.fill_opacity * 100.0,
                    if l.enabled { "on" } else { "off" },
                    l.masks.len()
                ));
            }
            emit_ok(
                opts,
                "fx.list",
                json!({
                    "path": photo,
                    "look_seed": meta.recipe.look_seed,
                    "look_seed_str": meta.recipe.look_seed.to_string(),
                    "seed": meta.recipe.look_seed,
                    "seed_str": meta.recipe.look_seed.to_string(),
                    "active_look": meta.recipe.active_look,
                    "layer_count": items.len(),
                    "layers": items,
                }),
                &lines.join("\n"),
            );
            Ok(exit_code::OK)
        }
        FxCmd::Add {
            photo,
            kind,
            name,
            id,
            blend,
            opacity,
            fill,
            blend_if,
            texture,
            seed,
            index,
            params,
        } => {
            ensure_photo_exists(&photo)?;
            let mut meta = PhotoMeta::load_sidecar(&photo)?.unwrap_or_default();
            if meta.recipe.creative_layers.len() >= MAX_CREATIVE_LAYERS {
                return Err(CliError::validation(format!(
                    "Maximum of {MAX_CREATIVE_LAYERS} creative layers reached"
                )));
            }
            let before = meta.recipe.clone();
            let mut layer_kind = default_layer_kind(&kind)?;
            if let Some(ref tex) = texture {
                apply_texture_shorthand(&mut layer_kind, tex)?;
            }
            apply_kv_params(&mut layer_kind, &params)?;
            let slug = layer_kind.type_slug();
            let layer_id =
                id.unwrap_or_else(|| format!("{slug}_{}", meta.recipe.creative_layers.len() + 1));
            let layer_name = name.unwrap_or_else(|| default_layer_label(&layer_kind));
            let mut layer = CreativeLayer::new(layer_id, layer_name, layer_kind);
            if let Some(b) = blend {
                layer.blend_mode = BlendMode::from_cli_str(&b).ok_or_else(|| {
                    CliError::validation(format!(
                        "Unknown blend mode '{b}'. Valid: {BLEND_MODE_HELP_LIST}"
                    ))
                })?;
            }
            if let Some(op) = opacity {
                layer.opacity = parse_unit_f32(op, "opacity")?;
            }
            if let Some(fl) = fill {
                layer.fill_opacity = parse_unit_f32(fl, "fill")?;
            }
            if let Some(ref bi) = blend_if {
                layer.blend_if_underlying = Some(parse_blend_if_str(bi)?);
            }
            if let Some(s) = seed {
                layer.seed = s;
            }
            let insert_idx = index
                .unwrap_or(meta.recipe.creative_layers.len())
                .min(meta.recipe.creative_layers.len());
            apply_creative_ops(
                &mut meta.recipe.creative_layers,
                &mut meta.recipe.look_seed,
                &[CreativeLayerOp::Add {
                    layer,
                    index: Some(insert_idx),
                }],
            )?;
            let added = meta.recipe.creative_layers[insert_idx].clone();
            let changed = save_fx_mutation(
                &photo,
                &mut meta,
                before,
                format!("rd fx add '{}' ({})", added.name, added.kind.type_slug()),
                opts,
            )?;
            let human = format!(
                "{} creative layer [{insert_idx}] '{}' ({}) on {}",
                if opts.dry_run {
                    "[dry-run] Would add"
                } else {
                    "Added"
                },
                added.name,
                added.kind.type_slug(),
                photo.display()
            );
            emit_ok(
                opts,
                "fx.add",
                json!({
                    "path": photo,
                    "index": insert_idx,
                    "layer": added,
                    "seed": added.seed,
                    "seed_str": added.seed.to_string(),
                    "layer_count": meta.recipe.creative_layers.len(),
                    "changed_count": changed,
                    "revision": meta.revision,
                }),
                &human,
            );
            Ok(exit_code::OK)
        }
        FxCmd::Update {
            photo,
            index,
            name,
            blend,
            opacity,
            fill,
            blend_if,
            texture,
            seed,
            enabled,
            params,
        } => {
            ensure_photo_exists(&photo)?;
            let mut meta = PhotoMeta::load_sidecar(&photo)?.unwrap_or_default();
            if index >= meta.recipe.creative_layers.len() {
                return Err(CliError::validation(format!(
                    "Creative layer index {index} out of range (photo has {} layer(s))",
                    meta.recipe.creative_layers.len()
                )));
            }
            let before = meta.recipe.clone();
            let layer = &mut meta.recipe.creative_layers[index];
            if let Some(n) = name {
                layer.name = n;
            }
            if let Some(b) = blend {
                layer.blend_mode = BlendMode::from_cli_str(&b).ok_or_else(|| {
                    CliError::validation(format!(
                        "Unknown blend mode '{b}'. Valid: {BLEND_MODE_HELP_LIST}"
                    ))
                })?;
            }
            if let Some(op) = opacity {
                layer.opacity = parse_unit_f32(op, "opacity")?;
            }
            if let Some(fl) = fill {
                layer.fill_opacity = parse_unit_f32(fl, "fill")?;
            }
            if let Some(ref bi) = blend_if {
                let norm = bi.trim();
                if norm.eq_ignore_ascii_case("none")
                    || norm.eq_ignore_ascii_case("clear")
                    || norm.eq_ignore_ascii_case("null")
                {
                    layer.blend_if_underlying = None;
                } else {
                    layer.blend_if_underlying = Some(parse_blend_if_str(bi)?);
                }
            }
            if let Some(s) = seed {
                layer.seed = s;
            }
            if let Some(en) = enabled {
                layer.enabled = en;
            }
            if let Some(ref tex) = texture {
                apply_texture_shorthand(&mut layer.kind, tex)?;
            }
            apply_kv_params(&mut layer.kind, &params)?;
            *layer = layer.sanitized();
            let updated = layer.clone();
            let changed = save_fx_mutation(
                &photo,
                &mut meta,
                before,
                format!("rd fx update #{index} '{}'", updated.name),
                opts,
            )?;
            emit_ok(
                opts,
                "fx.update",
                json!({
                    "path": photo,
                    "index": index,
                    "layer": updated,
                    "seed": updated.seed,
                    "seed_str": updated.seed.to_string(),
                    "changed_count": changed,
                    "revision": meta.revision,
                }),
                &format!(
                    "Updated creative layer #{index} '{}' on {}",
                    updated.name,
                    photo.display()
                ),
            );
            Ok(exit_code::OK)
        }
        FxCmd::Reorder { photo, from, to } => {
            ensure_photo_exists(&photo)?;
            let mut meta = PhotoMeta::load_sidecar(&photo)?.unwrap_or_default();
            let len = meta.recipe.creative_layers.len();
            if from >= len || to >= len {
                return Err(CliError::validation(format!(
                    "Reorder indices ({from} -> {to}) out of range for {len} creative layer(s)"
                )));
            }
            let before = meta.recipe.clone();
            let id = meta.recipe.creative_layers[from].id.clone();
            apply_creative_ops(
                &mut meta.recipe.creative_layers,
                &mut meta.recipe.look_seed,
                &[CreativeLayerOp::Reorder { id, new_index: to }],
            )?;
            let changed = save_fx_mutation(
                &photo,
                &mut meta,
                before,
                format!("rd fx reorder {from} -> {to}"),
                opts,
            )?;
            emit_ok(
                opts,
                "fx.reorder",
                json!({
                    "path": photo,
                    "from": from,
                    "to": to,
                    "layers": creative_stack_json(&meta.recipe.creative_layers),
                    "changed_count": changed,
                    "revision": meta.revision,
                }),
                &format!("Moved creative layer {from} -> {to} on {}", photo.display()),
            );
            Ok(exit_code::OK)
        }
        FxCmd::MaskAdd {
            photo,
            index,
            kind,
            op,
            invert,
            start,
            end,
            center,
            radius,
            feather,
            angle,
            low,
            high,
            low_falloff,
            high_falloff,
        } => {
            ensure_photo_exists(&photo)?;
            let mut meta = PhotoMeta::load_sidecar(&photo)?.unwrap_or_default();
            if index >= meta.recipe.creative_layers.len() {
                return Err(CliError::validation(format!(
                    "Creative layer index {index} out of range (photo has {} layer(s))",
                    meta.recipe.creative_layers.len()
                )));
            }
            if meta.recipe.creative_layers[index].masks.len() >= MAX_MASKS_PER_LAYER {
                return Err(CliError::validation(format!(
                    "Creative layer #{index} already has maximum {MAX_MASKS_PER_LAYER} masks"
                )));
            }
            let combine_op = MaskCombineOp::from_cli_str(&op).ok_or_else(|| {
                CliError::validation(format!(
                    "Unknown mask --op '{op}'. Valid: add, subtract, intersect"
                ))
            })?;
            let shape = match kind.trim().to_ascii_lowercase().as_str() {
                "filled" | "full" => MaskShape::Filled,
                "linear" => {
                    let s = start
                        .as_deref()
                        .map(|v| parse_vec2_param("start", v, 0.0, 1.0))
                        .transpose()?
                        .unwrap_or([0.5, 0.0]);
                    let e = end
                        .as_deref()
                        .map(|v| parse_vec2_param("end", v, 0.0, 1.0))
                        .transpose()?
                        .unwrap_or([0.5, 0.55]);
                    let f = feather
                        .map(|v| parse_unit_f32(v, "feather"))
                        .transpose()?
                        .unwrap_or(1.0);
                    MaskShape::LinearGradient {
                        start: s,
                        end: e,
                        feather: f,
                    }
                }
                "radial" => {
                    let c = center
                        .as_deref()
                        .map(|v| parse_vec2_param("center", v, 0.0, 1.0))
                        .transpose()?
                        .unwrap_or([0.5, 0.5]);
                    let r = radius
                        .as_deref()
                        .map(|v| parse_vec2_param("radius", v, 0.01, 1.5))
                        .transpose()?
                        .unwrap_or([0.35, 0.35]);
                    let f = feather
                        .map(|v| parse_unit_f32(v, "feather"))
                        .transpose()?
                        .unwrap_or(0.4);
                    let ang = angle.unwrap_or(0.0);
                    if !ang.is_finite() {
                        return Err(CliError::validation("--angle must be finite"));
                    }
                    MaskShape::RadialGradient {
                        center: c,
                        radius: r,
                        angle_deg: ang.clamp(-180.0, 180.0),
                        feather: f,
                    }
                }
                "luma" => {
                    let lo = low
                        .map(|v| parse_unit_f32(v, "low"))
                        .transpose()?
                        .unwrap_or(0.5);
                    let hi = high
                        .map(|v| parse_unit_f32(v, "high"))
                        .transpose()?
                        .unwrap_or(1.0);
                    let lf = low_falloff
                        .map(|v| parse_f32_param("low-falloff", &v.to_string(), 0.0, 0.5))
                        .transpose()?
                        .unwrap_or(0.15);
                    let hf = high_falloff
                        .map(|v| parse_f32_param("high-falloff", &v.to_string(), 0.0, 0.5))
                        .transpose()?
                        .unwrap_or(0.1);
                    MaskShape::LumaRange {
                        low: lo,
                        high: hi,
                        low_falloff: lf,
                        high_falloff: hf,
                    }
                }
                other => {
                    return Err(CliError::validation(format!(
                        "Unknown creative mask kind '{other}'. Valid: filled, linear, radial, luma"
                    )));
                }
            };
            let before = meta.recipe.clone();
            let mut item = LayerMaskItem::new(shape);
            item.op = combine_op;
            item.inverted = invert;
            meta.recipe.creative_layers[index]
                .masks
                .push(item.sanitized());
            let mask_count = meta.recipe.creative_layers[index].masks.len();
            let changed = save_fx_mutation(
                &photo,
                &mut meta,
                before,
                format!(
                    "rd fx mask-add #{index} ({kind}, {})",
                    combine_op.cli_slug()
                ),
                opts,
            )?;
            emit_ok(
                opts,
                "fx.mask_add",
                json!({
                    "path": photo,
                    "index": index,
                    "mask_count": mask_count,
                    "changed_count": changed,
                    "revision": meta.revision,
                }),
                &format!(
                    "Added {kind} mask ({}) to creative layer #{index} on {}",
                    combine_op.cli_slug(),
                    photo.display()
                ),
            );
            Ok(exit_code::OK)
        }
        FxCmd::Reroll { photo, index, seed } => {
            ensure_photo_exists(&photo)?;
            let mut meta = PhotoMeta::load_sidecar(&photo)?.unwrap_or_default();
            let before = meta.recipe.clone();
            let layer_id = if let Some(idx) = index {
                if idx >= meta.recipe.creative_layers.len() {
                    return Err(CliError::validation(format!(
                        "Creative layer index {idx} out of range (photo has {} layer(s))",
                        meta.recipe.creative_layers.len()
                    )));
                }
                Some(meta.recipe.creative_layers[idx].id.clone())
            } else {
                None
            };
            apply_creative_ops(
                &mut meta.recipe.creative_layers,
                &mut meta.recipe.look_seed,
                &[CreativeLayerOp::RerollSeed {
                    id: layer_id.clone(),
                    seed,
                }],
            )?;
            let new_seed = match index {
                Some(idx) => meta.recipe.creative_layers[idx].seed,
                None => meta.recipe.look_seed,
            };
            let changed = save_fx_mutation(
                &photo,
                &mut meta,
                before,
                format!("rd fx reroll -> seed={new_seed}"),
                opts,
            )?;
            emit_ok(
                opts,
                "fx.reroll",
                json!({
                    "path": photo,
                    "index": index,
                    "layer_id": layer_id,
                    "seed": new_seed,
                    "seed_str": new_seed.to_string(),
                    "look_seed": meta.recipe.look_seed,
                    "look_seed_str": meta.recipe.look_seed.to_string(),
                    "changed_count": changed,
                    "revision": meta.revision,
                }),
                &format!("Rerolled seed -> {new_seed} on {}", photo.display()),
            );
            Ok(exit_code::OK)
        }
        FxCmd::Remove { photo, index } => {
            ensure_photo_exists(&photo)?;
            let mut meta = PhotoMeta::load_sidecar(&photo)?.unwrap_or_default();
            if index >= meta.recipe.creative_layers.len() {
                return Err(CliError::validation(format!(
                    "Creative layer index {index} out of range (photo has {} layer(s))",
                    meta.recipe.creative_layers.len()
                )));
            }
            let before = meta.recipe.clone();
            let removed = meta.recipe.creative_layers.remove(index);
            let changed = save_fx_mutation(
                &photo,
                &mut meta,
                before,
                format!("rd fx remove #{index} '{}'", removed.name),
                opts,
            )?;
            emit_ok(
                opts,
                "fx.remove",
                json!({
                    "path": photo,
                    "removed_index": index,
                    "removed_id": removed.id,
                    "layer_count": meta.recipe.creative_layers.len(),
                    "changed_count": changed,
                    "revision": meta.revision,
                }),
                &format!(
                    "Removed creative layer '{}' from {}",
                    removed.name,
                    photo.display()
                ),
            );
            Ok(exit_code::OK)
        }
        FxCmd::Clear { photo } => {
            ensure_photo_exists(&photo)?;
            let mut meta = PhotoMeta::load_sidecar(&photo)?.unwrap_or_default();
            let before = meta.recipe.clone();
            let cleared = meta.recipe.creative_layers.len();
            meta.recipe.creative_layers.clear();
            meta.recipe.active_look = None;
            let changed = save_fx_mutation(
                &photo,
                &mut meta,
                before,
                format!("rd fx clear ({cleared} layer(s))"),
                opts,
            )?;
            emit_ok(
                opts,
                "fx.clear",
                json!({
                    "path": photo,
                    "cleared_count": cleared,
                    "changed_count": changed,
                    "revision": meta.revision,
                }),
                &format!("Cleared {cleared} creative layer(s) on {}", photo.display()),
            );
            Ok(exit_code::OK)
        }
    }
}
