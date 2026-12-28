//! Shared creative pipeline mathematics, bit-exact integer PRNGs, Adobe Special-8
//! blend modes, 7-level spatial optics pyramid, procedural analog generators, and
//! complete CPU creative stack evaluation matching future WGSL shaders 1:1.

use std::path::Path;
use std::sync::Arc;

use crate::creative::{
    BlendIfRange, BlendMode, BorderStyle, CreativeLayer, CreativeLayerKind, CreativeStage,
    GradientStop, HalftonePattern, LightLeakStyle, MAX_CREATIVE_LAYERS, MAX_TEXTURE_PASSES,
    TexturePassSpec, TextureStackMode,
};
use crate::film_grain::{GrainOctaves, grain_noise, hash_cell};
use crate::layers::{LayerMaskItem, MaskShape, evaluate_spatial_mask_shape, luma_range_mask};
use crate::profile_io::resolve_profile_lut;
use crate::profiles::ProfileLut3D;
use crate::textures::{
    MippedTexture, TextureBank, TextureTiling, pattern_lod, pattern_lod_base,
    sample_texture_pattern, texture_sampling,
};
use crate::{linear_to_srgb, srgb_to_linear};

// ── Bit-Exact Integer PRNG (Zero float sin/fract hashes) ────────────────────

/// PCG-RXS-M-XS 32-bit integer hash (bit-exact parity with WGSL `u32` arithmetic).
#[inline]
pub const fn pcg_hash_u32(v: u32) -> u32 {
    let state = v.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let shift = (state >> 28).wrapping_add(4);
    let word = ((state >> shift) ^ state).wrapping_mul(277_803_737);
    (word >> 22) ^ word
}

/// Deterministic 2D integer hash `(x, y, seed) -> u32` matching WGSL bit-for-bit.
#[inline]
pub const fn hash_u32_2d(x: u32, y: u32, seed: u32) -> u32 {
    let hx = pcg_hash_u32(x.wrapping_add(seed.wrapping_mul(0x9E37_79B9)));
    let hy = pcg_hash_u32(y.wrapping_add(hx ^ 0x85EB_CA6B));
    pcg_hash_u32(hx ^ hy.rotate_left(13) ^ seed)
}

/// Converts a `u32` hash uniformly into `[0.0, 1.0)` using the top 24 bits.
#[inline]
pub fn hash_u32_to_f32(h: u32) -> f32 {
    (h >> 8) as f32 * (1.0 / 16_777_216.0)
}

/// Advances a 64-bit SplitMix64 state deterministically.
#[inline]
pub const fn splitmix64_step(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Folds `(look_seed, layer_seed, pass_index)` into a deterministic `u32` pass seed.
#[inline]
pub const fn derive_seed_u32(look_seed: u64, layer_seed: u64, pass_index: u32) -> u32 {
    let mut st = look_seed
        ^ layer_seed.wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (pass_index as u64).wrapping_mul(0xD1B5_4A32_D192_ED03);
    let mixed = splitmix64_step(&mut st);
    pcg_hash_u32((mixed as u32) ^ ((mixed >> 32) as u32) ^ pass_index)
}

// ── Luminance & Blend-If Helpers ────────────────────────────────────────────

/// Rec.709 display luminance in `[0.0, 1.0]`.
#[inline]
pub fn luma709_display(rgb: [f32; 3]) -> f32 {
    (0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]).clamp(0.0, 1.0)
}

/// Display-equivalent luminance in `[0.0, 1.0]` for evaluating `blend_if_underlying` on
/// scene-referred HDR linear pixels (`PreTonemapLinear` layers), using Reinhard compression
/// `y / (1.0 + y)` on clamped non-negative Rec.709 linear luminance.
///
/// Mirrors WGSL `pre_tonemap_blend_if_luma` 1:1 (`y = max(dot(rgb, vec3(0.2126, 0.7152, 0.0722)), 0.0); clamp(y / (1.0 + y), 0.0, 1.0)`).
#[inline]
pub fn pre_tonemap_blend_if_luma(linear_rgb: [f32; 3]) -> f32 {
    let y = (0.2126 * linear_rgb[0] + 0.7152 * linear_rgb[1] + 0.0722 * linear_rgb[2]).max(0.0);
    (y / (1.0 + y)).clamp(0.0, 1.0)
}

/// Evaluates an optional [`BlendIfRange`] against underlying display luminance.
#[inline]
pub fn eval_blend_if(range: Option<BlendIfRange>, underlying_luma: f32) -> f32 {
    match range {
        Some(r) => r.evaluate(underlying_luma),
        None => 1.0,
    }
}

// ── Exact 17 Blend Modes + All 8 Adobe Special-8 Fill Opacity Modes ─────────

#[inline]
fn blend_channel_standard(b: f32, s: f32, mode: BlendMode) -> f32 {
    match mode {
        BlendMode::Normal => s,
        BlendMode::Multiply => b * s,
        BlendMode::Screen => 1.0 - (1.0 - b) * (1.0 - s),
        BlendMode::Overlay => {
            if b < 0.5 {
                2.0 * b * s
            } else {
                1.0 - 2.0 * (1.0 - b) * (1.0 - s)
            }
        }
        BlendMode::SoftLight => {
            // Exact W3C / Adobe Photoshop Soft Light formula.
            if s <= 0.5 {
                b - (1.0 - 2.0 * s) * b * (1.0 - b)
            } else {
                let d = if b <= 0.25 {
                    ((16.0 * b - 12.0) * b + 4.0) * b
                } else {
                    b.max(0.0).sqrt()
                };
                b + (2.0 * s - 1.0) * (d - b)
            }
        }
        BlendMode::HardLight => {
            if s < 0.5 {
                2.0 * b * s
            } else {
                1.0 - 2.0 * (1.0 - b) * (1.0 - s)
            }
        }
        BlendMode::Exclusion => b + s - 2.0 * b * s,
        // All 8 Special-8 modes handled in `blend_channel_special_eight`
        BlendMode::LinearDodge
        | BlendMode::ColorDodge
        | BlendMode::ColorBurn
        | BlendMode::LinearBurn
        | BlendMode::VividLight
        | BlendMode::LinearLight
        | BlendMode::HardMix
        | BlendMode::Difference => blend_channel_special_eight(b, s, mode, 1.0),
        // Non-separable modes handled in `blend_rgb`
        BlendMode::Color | BlendMode::Luminosity => s,
    }
}

/// Adobe Special-8 nonlinear blend formulas where `fill_opacity` (`f`) scales the source
/// operand *inside* the blend equation, creating a qualitatively different tonal response
/// from post-blend linear `opacity`.
#[inline]
fn blend_channel_special_eight(b: f32, s: f32, mode: BlendMode, fill_opacity: f32) -> f32 {
    let f = fill_opacity.clamp(0.0, 1.0);
    match mode {
        BlendMode::LinearDodge => (b + f * s).clamp(0.0, 1.0),
        BlendMode::ColorDodge => {
            if b <= 0.0 {
                0.0
            } else {
                let denom = (1.0 - f * s).max(1e-5);
                (b / denom).min(1.0)
            }
        }
        BlendMode::ColorBurn => {
            if b >= 1.0 {
                1.0
            } else {
                let denom = (1.0 - f * (1.0 - s)).max(1e-5);
                (1.0 - (1.0 - b) / denom).clamp(0.0, 1.0)
            }
        }
        BlendMode::LinearBurn => (b + f * (s - 1.0)).clamp(0.0, 1.0),
        BlendMode::VividLight => {
            if s <= 0.5 {
                if b >= 1.0 {
                    1.0
                } else {
                    let denom = (1.0 - f * (1.0 - 2.0 * s)).max(1e-5);
                    (1.0 - (1.0 - b) / denom).clamp(0.0, 1.0)
                }
            } else if b <= 0.0 {
                0.0
            } else {
                let denom = (1.0 - f * (2.0 * s - 1.0)).max(1e-5);
                (b / denom).clamp(0.0, 1.0)
            }
        }
        BlendMode::LinearLight => (b + f * (2.0 * s - 1.0)).clamp(0.0, 1.0),
        BlendMode::HardMix => {
            if f >= 1.0 - 1e-5 {
                if b + s >= 1.0 { 1.0 } else { 0.0 }
            } else {
                ((b + f * s - f) / (1.0 - f)).clamp(0.0, 1.0)
            }
        }
        BlendMode::Difference => (b - f * s).abs().clamp(0.0, 1.0),
        _ => blend_channel_standard(b, s, mode),
    }
}

/// PDF/Photoshop `SetLum` + `ClipColor` for exact non-separable `Color` & `Luminosity` modes.
#[inline]
fn set_lum_pdf(rgb: [f32; 3], target_l: f32) -> [f32; 3] {
    let cur_l = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
    let d = target_l - cur_l;
    let mut c = [rgb[0] + d, rgb[1] + d, rgb[2] + d];
    let l = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let n = c[0].min(c[1]).min(c[2]);
    let x = c[0].max(c[1]).max(c[2]);
    if n < 0.0 {
        let denom = (l - n).max(1e-5);
        for ch in &mut c {
            *ch = l + ((*ch - l) * l) / denom;
        }
    }
    if x > 1.0 {
        let denom = (x - l).max(1e-5);
        for ch in &mut c {
            *ch = l + ((*ch - l) * (1.0 - l)) / denom;
        }
    }
    [
        c[0].clamp(0.0, 1.0),
        c[1].clamp(0.0, 1.0),
        c[2].clamp(0.0, 1.0),
    ]
}

/// Composites display-referred `[0, 1]` `src` over `base` using `mode`, linear `opacity`,
/// and Adobe Special-8 `fill_opacity`.
#[inline]
pub fn blend_rgb(
    base: [f32; 3],
    src: [f32; 3],
    mode: BlendMode,
    opacity: f32,
    fill_opacity: f32,
) -> [f32; 3] {
    let op = opacity.clamp(0.0, 1.0);
    let fill = fill_opacity.clamp(0.0, 1.0);
    if op <= 1e-6 || fill <= 1e-6 {
        return base;
    }

    let b = [
        base[0].clamp(0.0, 1.0),
        base[1].clamp(0.0, 1.0),
        base[2].clamp(0.0, 1.0),
    ];
    let s = [
        src[0].clamp(0.0, 1.0),
        src[1].clamp(0.0, 1.0),
        src[2].clamp(0.0, 1.0),
    ];

    if mode.is_special_eight() {
        let blended = [
            blend_channel_special_eight(b[0], s[0], mode, fill),
            blend_channel_special_eight(b[1], s[1], mode, fill),
            blend_channel_special_eight(b[2], s[2], mode, fill),
        ];
        return [
            b[0] + (blended[0] - b[0]) * op,
            b[1] + (blended[1] - b[1]) * op,
            b[2] + (blended[2] - b[2]) * op,
        ];
    }

    let alpha = op * fill;
    let blended = match mode {
        BlendMode::Color => set_lum_pdf(s, luma709_display(b)),
        BlendMode::Luminosity => set_lum_pdf(b, luma709_display(s)),
        _ => [
            blend_channel_standard(b[0], s[0], mode),
            blend_channel_standard(b[1], s[1], mode),
            blend_channel_standard(b[2], s[2], mode),
        ],
    };

    [
        (b[0] + (blended[0] - b[0]) * alpha).clamp(0.0, 1.0),
        (b[1] + (blended[1] - b[1]) * alpha).clamp(0.0, 1.0),
        (b[2] + (blended[2] - b[2]) * alpha).clamp(0.0, 1.0),
    ]
}

// ── Deterministic Per-Pass UV Transform Derivation ──────────────────────────

/// Deterministic per-pass UV transform derived from `(look_seed, layer_seed, pass_index)`
/// in short-edge-normalized coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PassUvTransform {
    pub offset: [f32; 2],
    /// Tiles crossing the short edge (the inverse of the pattern size).
    pub scale: f32,
    pub rot_90: u8,
    pub flip_x: bool,
    pub flip_y: bool,
    pub angle_rad: f32,
}

/// Derives a deterministic UV transform for a texture pass whose tile covers `tile_span` of the
/// photo's short edge. A larger span gives a larger pattern.
///
/// `quarter_turns` sets the pass's direction in 90° steps, so crossed passes stay crossed and
/// directional fibers keep their direction; `None` leaves it to the seed.
/// When `randomize` is `true`, also derives UV phase offset, half turn, flips, and subtle `±8%`
/// micro-scale jitter from `(look_seed, layer_seed, pass_index)`.
pub fn derive_pass_uv_transform(
    look_seed: u64,
    layer_seed: u64,
    pass_index: u32,
    tile_span: f32,
    base_rot_deg: f32,
    randomize: bool,
    quarter_turns: Option<u8>,
) -> PassUvTransform {
    let s = 1.0 / tile_span.clamp(0.02, 8.0);
    if !randomize {
        return PassUvTransform {
            offset: [0.0, 0.0],
            scale: s,
            rot_90: quarter_turns.unwrap_or(0) & 3,
            flip_x: false,
            flip_y: false,
            angle_rad: base_rot_deg.to_radians(),
        };
    }

    let h0 = derive_seed_u32(look_seed, layer_seed, pass_index);
    let h1 = pcg_hash_u32(h0 ^ 0xA5A5_5A5A);
    let h2 = pcg_hash_u32(h1 ^ 0x3C6E_F372);
    let h3 = pcg_hash_u32(h2 ^ 0x517C_C1B7);

    let ox = hash_u32_to_f32(h0);
    let oy = hash_u32_to_f32(h1);
    let jitter = 0.92 + 0.16 * hash_u32_to_f32(h2);
    let random_turns = (h3 & 3) as u8;
    let rot_90 = quarter_turns.map_or(random_turns, |t| (t + (random_turns & 2)) & 3);
    let flip_x = ((h3 >> 2) & 1) != 0;
    let flip_y = ((h3 >> 3) & 1) != 0;

    PassUvTransform {
        offset: [ox, oy],
        scale: s * jitter,
        rot_90,
        flip_x,
        flip_y,
        angle_rad: base_rot_deg.to_radians(),
    }
}

/// Relative pattern size of the four [`CreativeLayerKind::BaseSubstrate`] passes: grain,
/// halftone, paper, and the slightly finer crossed paper.
pub const SUBSTRATE_PASS_SCALES: [f32; 4] = [0.875, 1.12, 1.0, 0.89];

/// Everything needed to sample one texture pass, shared by the CPU evaluator and the GPU
/// uniform builder.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TexturePattern {
    pub xf: PassUvTransform,
    pub tiling: TextureTiling,
    pub seed: u32,
    /// See [`pattern_lod_base`].
    pub lod_base: f32,
}

/// Resolves the UV transform, tiling and mip base for `texture_id` at user `scale`, where
/// `1.0` is the texture's natural size and larger values enlarge the pattern.
#[allow(clippy::too_many_arguments)]
pub fn derive_texture_pattern(
    look_seed: u64,
    layer_seed: u64,
    pass_index: u32,
    texture_id: &str,
    scale: f32,
    rotation_deg: f32,
    randomize: bool,
    quarter_turns: Option<u8>,
) -> TexturePattern {
    let sampling = texture_sampling(texture_id);
    let xf = derive_pass_uv_transform(
        look_seed,
        layer_seed,
        pass_index,
        sampling.tile_span * scale,
        rotation_deg,
        randomize,
        quarter_turns,
    );
    TexturePattern {
        xf,
        tiling: sampling.tiling,
        // Offset keeps patch seeds clear of the per-pass transform seeds.
        seed: derive_seed_u32(look_seed, layer_seed, pass_index + 64),
        lod_base: pattern_lod_base(xf.scale),
    }
}

/// Applies [`PassUvTransform`] in short-edge-normalized coordinates so textures maintain
/// true 1:1 physical aspect ratio regardless of photo orientation or crop ratio.
#[inline]
pub fn transform_pass_uv(
    uv: [f32; 2],
    width: u32,
    height: u32,
    xform: PassUvTransform,
) -> [f32; 2] {
    let w = width.max(1) as f32;
    let h = height.max(1) as f32;
    let short = w.min(h);
    let mut p = [
        (uv[0] - 0.5) * (w / short) * xform.scale,
        (uv[1] - 0.5) * (h / short) * xform.scale,
    ];

    if xform.angle_rad.abs() > 1e-5 {
        let (sa, ca) = xform.angle_rad.sin_cos();
        p = [p[0] * ca - p[1] * sa, p[0] * sa + p[1] * ca];
    }

    p = match xform.rot_90 & 3 {
        0 => p,
        1 => [-p[1], p[0]],
        2 => [-p[0], -p[1]],
        _ => [p[1], -p[0]],
    };

    if xform.flip_x {
        p[0] = -p[0];
    }
    if xform.flip_y {
        p[1] = -p[1];
    }

    [p[0] + 0.5 + xform.offset[0], p[1] + 0.5 + xform.offset[1]]
}

/// Expands a [`TextureStackMode`] into up to [`MAX_TEXTURE_PASSES`] concrete [`TexturePassSpec`]s.
/// Shared by both CPU evaluator and GPU uniform builder for guaranteed 1:1 parity.
///
/// `layer_blend` replaces the primary texture's blend mode unless it is `Normal`, the layer
/// default, so the layer's blend picker acts on every built-in mode. `Custom` passes keep their
/// own blend modes.
#[allow(clippy::too_many_arguments)]
pub fn resolve_texture_stack_passes(
    texture_id: &str,
    secondary_texture_id: Option<&str>,
    mode: &TextureStackMode,
    pass_count: u8,
    scale: f32,
    contrast: f32,
    layer_fill_opacity: f32,
    layer_blend: BlendMode,
) -> Vec<TexturePassSpec> {
    let count = (pass_count as usize).clamp(1, MAX_TEXTURE_PASSES);
    let secondary = secondary_texture_id.unwrap_or(texture_id);
    let chosen = (layer_blend != BlendMode::Normal).then_some(layer_blend);
    let pass = |id: &str, blend: BlendMode, opacity: f32, fill: f32, size: f32, rot: f32| {
        TexturePassSpec {
            texture_id: id.to_owned(),
            blend_mode: blend,
            opacity,
            fill_opacity: fill,
            scale: scale * size,
            rotation_deg: rot,
            contrast,
            ..TexturePassSpec::default()
        }
    };
    let primary = |blend: BlendMode, opacity: f32, size: f32, rot: f32| {
        // A chosen blend also takes the layer's fill, which Special-8 modes need.
        let fill = if chosen.is_some() {
            layer_fill_opacity
        } else {
            1.0
        };
        pass(
            texture_id,
            chosen.unwrap_or(blend),
            opacity,
            fill,
            size,
            rot,
        )
    };

    match mode {
        TextureStackMode::Custom { passes } => passes
            .iter()
            .take(MAX_TEXTURE_PASSES)
            .map(TexturePassSpec::sanitized)
            .collect(),
        TextureStackMode::Single => vec![TexturePassSpec {
            fill_opacity: layer_fill_opacity,
            ..primary(BlendMode::SoftLight, 1.0, 1.0, 0.0)
        }],
        TextureStackMode::SoftWeave => {
            let mut out = vec![primary(BlendMode::SoftLight, 0.80, 1.0, 0.0)];
            if count >= 2 {
                out.push(TexturePassSpec {
                    flip_x: true,
                    ..pass(secondary, BlendMode::SoftLight, 0.60, 1.0, 0.87, 90.0)
                });
            }
            out
        }
        TextureStackMode::PaperBurn => {
            // Paper reflectance in the lights, then toned ink catching the tooth in the darks.
            let mut out = vec![primary(BlendMode::Multiply, 0.50, 1.0, 0.0)];
            if count >= 2 {
                out.push(TexturePassSpec {
                    flip_x: true,
                    contrast: (contrast + 0.15).clamp(-1.0, 1.0),
                    ..pass(
                        secondary,
                        BlendMode::ColorBurn,
                        0.60,
                        (layer_fill_opacity * 0.42).clamp(0.05, 1.0),
                        0.89,
                        90.0,
                    )
                });
            }
            if count >= 3 {
                out.push(TexturePassSpec {
                    flip_y: true,
                    ..primary(BlendMode::SoftLight, 0.35, 0.69, 180.0)
                });
            }
            out
        }
        TextureStackMode::ScreenDiff => {
            // Crossed Screen passes with a finer Difference pass that breaks up their weave.
            let screen_passes = count.saturating_sub(1).max(1);
            let mut out: Vec<_> = (0..screen_passes)
                .map(|i| {
                    let step = i as f32;
                    TexturePassSpec {
                        flip_x: (i & 1) != 0,
                        flip_y: (i & 2) != 0,
                        ..primary(
                            BlendMode::Screen,
                            0.40 / (1.0 + 0.35 * step),
                            1.0 / (1.0 + 0.22 * step),
                            step * 90.0,
                        )
                    }
                })
                .collect();
            if count >= 2 {
                out.push(TexturePassSpec {
                    flip_x: true,
                    flip_y: true,
                    contrast: (contrast + 0.10).clamp(-1.0, 1.0),
                    ..pass(
                        secondary,
                        BlendMode::Difference,
                        0.60,
                        (layer_fill_opacity * 0.28).clamp(0.04, 0.85),
                        0.85,
                        90.0,
                    )
                });
            }
            out
        }
    }
}

// ── Resolution-Independent Procedural Analog Generators ─────────────────────

#[inline]
fn value_noise_2d_u32(x: f32, y: f32, seed: u32) -> f32 {
    let xi = x.floor() as i32;
    let yi = y.floor() as i32;
    let tx = x - xi as f32;
    let ty = y - yi as f32;
    let sx = tx * tx * (3.0 - 2.0 * tx);
    let sy = ty * ty * (3.0 - 2.0 * ty);

    let v00 = hash_u32_to_f32(hash_u32_2d(xi as u32, yi as u32, seed));
    let v10 = hash_u32_to_f32(hash_u32_2d((xi + 1) as u32, yi as u32, seed));
    let v01 = hash_u32_to_f32(hash_u32_2d(xi as u32, (yi + 1) as u32, seed));
    let v11 = hash_u32_to_f32(hash_u32_2d((xi + 1) as u32, (yi + 1) as u32, seed));
    let a = v00 + (v10 - v00) * sx;
    let b = v01 + (v11 - v01) * sx;
    a + (b - a) * sy
}

#[inline]
fn short_edge_coords(uv: [f32; 2], width: u32, height: u32) -> [f32; 2] {
    let w = width.max(1) as f32;
    let h = height.max(1) as f32;
    let short = w.min(h);
    [uv[0] * (w / short), uv[1] * (h / short)]
}

/// Size of one output pixel in units of the frame's short edge.
#[inline]
fn pixel_footprint(width: u32, height: u32) -> f32 {
    1.0 / width.min(height).max(1) as f32
}

/// Resolution-independent two-octave organic film grain centered around `0.5`
/// (zero mean bias for SoftLight / Overlay compositing).
///
/// Clumps keep their size relative to the frame. Once a pixel is larger than a grain the grain
/// is averaged as a scan of that resolution would, instead of aliasing.
pub fn eval_procedural_grain(
    uv: [f32; 2],
    width: u32,
    height: u32,
    size: f32,
    roughness: f32,
    color_chroma: f32,
    seed: u32,
) -> [f32; 3] {
    let p = short_edge_coords(uv, width, height);
    // Size in [0, 1] maps the coarse cell from 1/720 (ultra-fine) to 1/180 (3200 ISO) of the
    // short edge; the fine octave is half of that.
    let freq = 720.0 - size.clamp(0.0, 1.0) * 540.0;
    let rough = roughness.clamp(0.0, 1.0);
    let chroma = color_chroma.clamp(0.0, 1.0);

    let coarse = 0.65 - 0.25 * rough;
    let fine = 0.35 + 0.35 * rough;
    let energy = coarse * coarse + fine * fine;
    let grain = GrainOctaves::new(
        0.5 / freq,
        coarse * coarse / energy,
        pixel_footprint(width, height),
        seed,
    );
    let strength = 0.2145 * grain.gain;
    if chroma <= 1e-4 {
        let v = (0.5 + strength * energy.sqrt() * grain.sample(p)).clamp(0.0, 1.0);
        return [v, v, v];
    }
    grain
        .sample_rgb(p, strength * energy.sqrt(), strength * chroma * 0.55)
        .map(|v| (0.5 + v).clamp(0.0, 1.0))
}

/// Resolution-independent anisotropic brushed horizontal fibers in `[0.0, 1.0]`.
pub fn eval_procedural_brushed_fiber(uv: [f32; 2], scale: f32, seed: u32) -> f32 {
    let s = scale.clamp(0.25, 8.0);
    let n1 = value_noise_2d_u32(uv[0] * 14.0 * s, uv[1] * 220.0 * s, seed);
    let n2 = value_noise_2d_u32(uv[0] * 48.0 * s, uv[1] * 460.0 * s, seed.wrapping_add(73));
    (0.65 * n1 + 0.35 * n2).clamp(0.0, 1.0)
}

/// Resolution-independent procedural halftone dot / line / crosshatch screen returning
/// ink coverage (`0.0` = ink, `1.0` = paper).
///
/// The printed area follows `luma` linearly for every pattern, reaches solid ink and clean paper
/// at the ends, and edges are filtered to the pixel size. Screens finer than about two pixels
/// turn into the flat tone they stand for.
#[allow(clippy::too_many_arguments)]
pub fn eval_procedural_halftone(
    uv: [f32; 2],
    width: u32,
    height: u32,
    pattern: HalftonePattern,
    frequency: f32,
    angle_deg: f32,
    contrast: f32,
    dot_gain: f32,
    luma: f32,
) -> f32 {
    use std::f32::consts::{PI, TAU};

    // Dot gain spreads ink where there is some, and leaves bare paper and solid ink alone.
    let paper = luma.clamp(0.0, 1.0).powf((1.4 * dot_gain).exp2());
    // Pixel size in screen cells.
    let px = frequency * pixel_footprint(width, height);
    let flat = ((px - 0.3) * 4.0).clamp(0.0, 1.0);
    if flat >= 1.0 {
        return paper;
    }

    let p = short_edge_coords(uv, width, height);
    let (sa, ca) = angle_deg.to_radians().sin_cos();
    let rx = (p[0] * ca - p[1] * sa) * frequency;
    let ry = (p[0] * sa + p[1] * ca) * frequency;
    let fx = rx - rx.floor() - 0.5;
    let fy = ry - ry.floor() - 0.5;

    // `spot` runs from -1 to 1 (ink centre), `slope` is its change per cell, and ink prints
    // where `spot > level`, with `level` chosen so that the inked area is `1 - paper`.
    let (spot, slope, level) = match pattern {
        HalftonePattern::Dot => {
            // Euclidean dot: round ink dots, checkerboard at 50 %, round paper holes.
            let (sx, cx) = (TAU * fx).sin_cos();
            let (sy, cy) = (TAU * fy).sin_cos();
            let slope = (PI * PI * (sx * sx + sy * sy) + 100.0 * px * px).sqrt();
            let k = 2.0 * paper - 1.0;
            (
                0.5 * (cx + cy),
                slope,
                k * k.abs().sqrt() * (0.92 + 0.08 * k.abs()),
            )
        }
        HalftonePattern::Line => (1.0 - 4.0 * fy.abs(), 4.0, 2.0 * paper - 1.0),
        HalftonePattern::Crosshatch => (
            1.0 - 4.0 * fx.abs().min(fy.abs()),
            4.0,
            2.0 * paper.sqrt() - 1.0,
        ),
    };
    let softness = 0.70 - contrast.clamp(0.0, 1.0) * 0.62;
    let blur = 0.75 * px * slope;
    let half_width = (softness * softness + blur * blur).sqrt();
    // Pushes the level past the soft edge at the ends, so black and white print clean.
    let l2 = level * level;
    let level = level * (1.0 + half_width * l2 * l2);
    let t = (0.5 + (level - spot) / (2.0 * half_width)).clamp(0.0, 1.0);
    let printed = t * t * (3.0 - 2.0 * t);
    printed + (paper - printed) * flat
}

/// Both 16-bit halves of a hash as uniforms in `[0, 1]`.
#[inline]
fn hash_pair(h: u32) -> [f32; 2] {
    [
        (h & 0xFFFF) as f32 * (1.0 / 65535.0),
        (h >> 16) as f32 * (1.0 / 65535.0),
    ]
}

/// Smooth 1D value noise in `[-1, 1]`.
#[inline]
fn value_noise_1d(x: f32, seed: u32) -> f32 {
    let i = x.floor();
    let t = x - i;
    let s = t * t * (3.0 - 2.0 * t);
    let i = i as i32 as u32;
    let a = hash_u32_to_f32(pcg_hash_u32(i.wrapping_add(seed)));
    let b = hash_u32_to_f32(pcg_hash_u32(i.wrapping_add(1).wrapping_add(seed)));
    (a + (b - a) * s) * 2.0 - 1.0
}

/// Antialiased coverage at `inside` (distance into the shape) for an edge `2 * soft` wide.
#[inline]
fn soft_edge(inside: f32, soft: f32) -> f32 {
    let t = (0.5 + inside / (2.0 * soft)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// One irregular dust speck at offset `d` from its centre, in cells `px` pixels-per-cell⁻¹ wide.
fn dust_speck(d: [f32; 2], size: f32, px: f32, h: u32) -> f32 {
    let dist = d[0].hypot(d[1]);
    if dist > 0.1 * size + px * 1.6 {
        return 0.0;
    }
    let [u, phase] = hash_pair(pcg_hash_u32(h ^ 0x2468_ACE0));
    // Mostly fine dust with a few larger flakes.
    let radius = (0.012 + 0.05 * u * u * u) * size;
    if dist > radius * 1.6 + px * 1.6 {
        return 0.0;
    }
    // Specks smaller than a pixel keep their total light, spread over that pixel.
    let drawn = radius.max(0.55 * px);
    let theta = d[1].atan2(d[0]);
    let ph = phase * std::f32::consts::TAU;
    let [ph3, ph5] = hash_pair(pcg_hash_u32(h ^ 0x51ED_270B)).map(|p| p * std::f32::consts::TAU);
    let outline = 1.0
        + 0.28 * (2.0 * theta + ph).cos()
        + 0.09 * (3.0 * theta + ph3).cos()
        + 0.09 * (5.0 * theta + ph5).cos();
    let soft = (0.6 * px).max(0.2 * drawn);
    // A soft disc covers `1 + soft² / 5` times the area of a hard one (radius 1).
    let dim = radius / drawn;
    let area = 1.0 + 0.2 * (soft / drawn) * (soft / drawn);
    soft_edge(drawn * outline - dist, soft) * (dim * dim / area * (0.55 + 0.45 * u.sqrt()))
}

/// One curled fibre at offset `d` from its centre, in cells.
fn dust_hair(d: [f32; 2], size: f32, px: f32, h: u32) -> f32 {
    let reach = d[0].hypot(d[1]);
    if reach > 0.236 * size + px * 1.6 {
        return 0.0;
    }
    let h1 = pcg_hash_u32(h ^ 0x85EB_CA6B);
    let [len_u, ang_u] = hash_pair(h1);
    let half_len = (0.055 + 0.15 * len_u) * size;
    if reach > half_len * 1.15 + px * 1.6 {
        return 0.0;
    }
    let (sa, ca) = (ang_u * std::f32::consts::TAU).sin_cos();
    let x = d[0] * ca + d[1] * sa;
    let y = d[1] * ca - d[0] * sa;
    let [bow_u, wave_u] = hash_pair(pcg_hash_u32(h1));
    let bow = (bow_u - 0.5) * 1.5 * half_len;
    let wave = (wave_u - 0.5) * 1.3 * half_len;

    // Centre line `y(s) = bow (1/2 - s²) + wave s (1 - s²)`, `s` along the chord.
    let s = (x / half_len).clamp(-1.0, 1.0);
    let s2 = s * s;
    let line = bow * (0.5 - s2) + wave * s * (1.0 - s2);
    let slope = (wave * (1.0 - 3.0 * s2) - 2.0 * bow * s) / half_len;
    let across = (y - line).abs() / (1.0 + slope * slope).sqrt();
    let along = (x.abs() - half_len).max(0.0);
    let dist = across.hypot(along);

    let half_width = 0.0038 * size * (0.7 + 0.6 * wave_u);
    let drawn = half_width.max(0.5 * px);
    let taper = 1.0 - 0.6 * s2 * s2;
    soft_edge(drawn * taper - dist, (0.6 * px).max(0.35 * drawn))
        * (half_width / drawn * (0.55 + 0.35 * bow_u))
}

/// Non-tiling procedural irregular dust specks, curled fibres, and film transport scratches.
/// Returns artifact coverage in `0.0..=1.0`.
///
/// Every feature is drawn whole: each pixel looks at all cells whose features can reach it.
#[allow(clippy::too_many_arguments)]
pub fn eval_procedural_dust_scratches(
    uv: [f32; 2],
    width: u32,
    height: u32,
    dust_density: f32,
    hair_density: f32,
    scratch_density: f32,
    size: f32,
    seed: u32,
) -> f32 {
    let p = short_edge_coords(uv, width, height);
    let footprint = pixel_footprint(width, height);
    let sz = size.clamp(0.1, 2.0);
    let mut acc = 0.0_f32;

    // Features sit anywhere in their cell and reach at most half a cell, so the 2x2 cells
    // nearest to the pixel are all that can touch it.
    let mut scatter =
        |grid: f32, chance: f32, seed: u32, draw: fn([f32; 2], f32, f32, u32) -> f32| {
            let g = [p[0] * grid, p[1] * grid];
            let cell = [(g[0] - 0.5).floor(), (g[1] - 0.5).floor()];
            let px = (footprint * grid).min(0.12);
            for dy in 0..2 {
                let cy = cell[1] + dy as f32;
                for dx in 0..2 {
                    let cx = cell[0] + dx as f32;
                    let h0 = hash_cell(cx as i32 as u32, cy as i32 as u32, seed);
                    if hash_u32_to_f32(h0) >= chance {
                        continue;
                    }
                    let h1 = pcg_hash_u32(h0 ^ 0x1357_9BDF);
                    let [ox, oy] = hash_pair(h1);
                    let d = [g[0] - cx - ox, g[1] - cy - oy];
                    acc = acc.max(draw(d, sz, px, h1));
                }
            }
        };
    if dust_density > 1e-4 {
        scatter(24.0, dust_density * 0.38, seed, dust_speck);
    }
    if hair_density > 1e-4 {
        scatter(6.0, hair_density * 0.44, seed.wrapping_add(701), dust_hair);
    }

    // Scratches run along the film transport: thin, slightly wandering, broken and uneven.
    if scratch_density > 1e-4 {
        let cols = 48.0_f32;
        let gx = p[0] * cols;
        let first = (gx - 0.5).floor();
        let px = (footprint * cols).min(0.25);
        for k in 0..2 {
            let col = first + k as f32;
            let h0 = hash_cell(col as i32 as u32, 0, seed.wrapping_add(1337));
            if hash_u32_to_f32(h0) >= scratch_density * 0.22 {
                continue;
            }
            let h1 = pcg_hash_u32(h0 ^ 0x9E37_79B9);
            let [offset, u] = hash_pair(h1);
            let half_width = 0.019 * sz * (0.6 + 0.8 * u);
            let drawn = half_width.max(0.5 * px);
            let soft = (0.6 * px).max(0.3 * drawn);
            let x = gx - col - offset;
            if x.abs() > 0.24 + drawn + soft {
                continue;
            }
            let wander = 0.20 * value_noise_1d(p[1] * 1.7, h1)
                + 0.04 * value_noise_1d(p[1] * 9.0, h1.wrapping_add(0x51));
            let presence = soft_edge(value_noise_1d(p[1] * 3.5, h1.wrapping_add(0xA2)) + 0.1, 0.3);
            let grit = 0.7 + 0.3 * value_noise_1d(p[1] * 60.0, h1.wrapping_add(0xF3));
            acc = acc.max(
                soft_edge(drawn - (x - wander).abs(), soft)
                    * (half_width / drawn * presence * grit * (0.45 + 0.4 * u)),
            );
        }
    }

    acc.clamp(0.0, 1.0)
}

/// Leaks dimmer than this (a third of an 8-bit step) are skipped.
const LEAK_FLOOR: f32 = 0.0013;

/// Non-tiling procedural film-back light leak returning additive/screen RGB in `[0, 1]`.
///
/// Shapes are measured with square units (the frame has area 1), so angles and glows are not
/// stretched by the aspect ratio.
#[allow(clippy::too_many_arguments)]
pub fn eval_procedural_light_leak(
    uv: [f32; 2],
    width: u32,
    height: u32,
    style: LightLeakStyle,
    position: [f32; 2],
    angle_deg: f32,
    spread: f32,
    color_a: [f32; 3],
    color_b: [f32; 3],
    seed: u32,
) -> [f32; 3] {
    let sp = spread.clamp(0.05, 1.5);
    let (sa, ca) = angle_deg.to_radians().sin_cos();
    let ax = (width.max(1) as f32 / height.max(1) as f32).sqrt();
    let ay = 1.0 / ax;
    let dx = (uv[0] - position[0]) * ax;
    let dy = (uv[1] - position[1]) * ay;
    let rx = dx * ca - dy * sa;
    let ry = dx * sa + dy * ca;

    let (glow, grad_t) = match style {
        LightLeakStyle::CornerGlow => {
            let dist = (rx * rx + (ry * 0.75) * (ry * 0.75)).sqrt();
            let g = (-(dist * dist) / (sp * sp * 0.42).max(1e-4)).exp();
            (g, dist / sp.max(0.1))
        }
        LightLeakStyle::EdgeStreak => {
            let band = (-(rx * rx) / (sp * sp * 0.14).max(1e-4)).exp();
            let along = (-(ry * ry) / (sp * sp * 1.4).max(1e-4)).exp();
            (band * (0.35 + 0.65 * along), (ry + 0.5) * 0.5)
        }
        LightLeakStyle::DualEdge => {
            let l = uv[0] * ax;
            let r = (1.0 - uv[0]) * ax;
            let left = (-l * l / (sp * sp * 0.16).max(1e-4)).exp();
            let right = (-r * r / (sp * sp * 0.12).max(1e-4)).exp();
            ((left + 0.7 * right).min(1.0), uv[0])
        }
        LightLeakStyle::BurnStrip => {
            let strip = (-(rx * rx) / (sp * sp * 0.06).max(1e-4)).exp();
            (strip, rx.abs() / (sp * 0.4).max(0.05))
        }
    };
    if glow <= 0.5 * LEAK_FLOOR {
        return [0.0; 3];
    }

    // Uneven density of the leaking light, organic and non-tiling.
    let (ux, uy) = (uv[0] * ax, uv[1] * ay);
    let uneven = if style == LightLeakStyle::BurnStrip {
        0.75 + 0.107 * grain_noise(ux * 6.0, uy * 1.8, seed.wrapping_add(59))
    } else {
        1.0 + 0.054 * grain_noise(ux * 2.2, uy * 2.2, seed)
    };
    let intensity = glow * uneven;
    let t = grad_t.clamp(0.0, 1.0);
    std::array::from_fn(|c| {
        ((color_a[c] + (color_b[c] - color_a[c]) * t) * intensity).clamp(0.0, 1.0)
    })
}

/// What a border/frame does to one pixel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BorderSample {
    /// `1.0` inside the paper/rebate border, `0.0` inside the photo window.
    pub coverage: f32,
    /// Multiplier for the photo, below `1.0` in the inner shadow.
    pub shadow: f32,
    /// `1.0` inside a 35mm film perforation.
    pub hole: f32,
}

/// Colour seen through the film perforations: the light table behind dark film, or shade behind
/// a light border.
fn perforation_color(border: [f32; 3]) -> [f32; 3] {
    if luma709_display(border) < 0.5 {
        [0.93, 0.92, 0.89]
    } else {
        [0.16, 0.155, 0.15]
    }
}

/// Evaluates a physical border/frame at `uv`.
///
/// Evaluated in **normalized short-edge coordinates** (`span_x = w/short`, `span_y = h/short`,
/// `px = uv.x * span_x`, `py = uv.y * span_y`) so non-square photos (3:2, 16:9, 2:3) receive
/// uniform border thickness on all 4 sides, true circular corners, isotropic deckled roughness,
/// uniform inner shadow width, and constant-pitch 35mm sprocket holes.
#[allow(clippy::too_many_arguments)]
pub fn eval_procedural_border(
    uv: [f32; 2],
    width: u32,
    height: u32,
    style: BorderStyle,
    border_width: f32,
    aspect_inner: f32,
    roughness: f32,
    corner_radius: f32,
    inner_shadow: f32,
    seed: u32,
) -> BorderSample {
    const SHADOW_BAND: f32 = 0.018;

    let bw = border_width.clamp(0.005, 0.25);
    let w = width.max(1) as f32;
    let h = height.max(1) as f32;
    let short = w.min(h);
    let span_x = w / short;
    let span_y = h / short;
    let px = uv[0] * span_x;
    let py = uv[1] * span_y;

    let (mut left, mut right, mut top, mut bottom) = match style {
        BorderStyle::Polaroid => (bw, bw, bw, (bw * 3.1).min(span_y * 0.32)),
        BorderStyle::FilmRebate => (bw * 0.85, bw * 0.85, bw * 1.45, bw * 1.45),
        BorderStyle::CleanFrame | BorderStyle::DeckledPaper => (bw, bw, bw, bw),
    };

    if aspect_inner > 0.1 {
        let inner_w = (span_x - left - right).max(0.1);
        let inner_h = (span_y - top - bottom).max(0.1);
        let cur_inner_aspect = inner_w / inner_h;
        if cur_inner_aspect > aspect_inner {
            let target_w = inner_h * aspect_inner;
            let extra = (inner_w - target_w) * 0.5;
            left += extra;
            right += extra;
        } else {
            let target_h = inner_w / aspect_inner;
            let extra = (inner_h - target_h) * 0.5;
            top += extra;
            bottom += extra;
        }
    }

    // Signed distance to inner photo rectangle in short-edge space
    // (negative = inside photo, positive = inside border).
    let cx = 0.5 * (left + (span_x - right));
    let cy = 0.5 * (top + (span_y - bottom));
    let hx = (0.5 * (span_x - left - right)).max(0.05);
    let hy = (0.5 * (span_y - top - bottom)).max(0.05);
    let r = corner_radius.clamp(0.0, hx.min(hy) * 0.5);

    let qx = (px - cx).abs() - (hx - r);
    let qy = (py - cy).abs() - (hy - r);
    let outside = qx.max(0.0).hypot(qy.max(0.0));
    let inside = qx.max(qy).min(0.0);
    let mut sd = outside + inside - r;

    // Organic edge roughness, at most `rough_amp` either way, and the edge blur: one output
    // pixel, or the softness of the material when that is wider.
    let (rough_amp, material) = match style {
        BorderStyle::DeckledPaper => (roughness * 0.016, 0.0006),
        BorderStyle::FilmRebate => (roughness * 0.004, 0.0006),
        BorderStyle::CleanFrame | BorderStyle::Polaroid => (roughness * 0.002, 0.0003),
    };
    let aa = (1.2 / short).max(material);
    if sd < -(rough_amp + aa + SHADOW_BAND) {
        return BorderSample {
            coverage: 0.0,
            shadow: 1.0,
            hole: 0.0,
        };
    }
    if rough_amp > 1e-5 && sd < rough_amp + aa {
        let p = [px - 0.5 * span_x, py - 0.5 * span_y];
        let mut n = 0.15 * grain_noise(p[0] * 26.0, p[1] * 26.0, seed)
            + 0.07 * grain_noise(p[0] * 71.0, p[1] * 71.0, seed.wrapping_add(47));
        if style == BorderStyle::DeckledPaper {
            // Torn fibres.
            n += 0.035 * grain_noise(p[0] * 230.0, p[1] * 230.0, seed.wrapping_add(91));
        }
        sd += n * rough_amp;
    }
    let coverage = (0.5 + sd / aa).clamp(0.0, 1.0);

    // 35mm perforations with the proportions of real film: 2.8 x 2.0 mm holes with rounded
    // corners, 4.75 mm apart, in a 5.5 mm margin.
    let mut hole = 0.0;
    let margin = bw * 1.45;
    let from_edge = py.min(span_y - py);
    if style == BorderStyle::FilmRebate && from_edge < margin && coverage > 0.0 {
        let count = (span_x / (margin * 0.864)).round().max(1.0);
        let along = px * count / span_x;
        let radius = margin * 0.09;
        let ex = (along - along.floor() - 0.5).abs() * span_x / count - (margin * 0.18 - radius);
        let ey = (from_edge - margin * 0.55).abs() - (margin * 0.255 - radius);
        let d = ex.max(0.0).hypot(ey.max(0.0)) + ex.max(ey).min(0.0) - radius;
        hole = (0.5 - d / aa).clamp(0.0, 1.0);
    }

    // Soft inner shadow just inside the photo window (short-edge units).
    let shadow = if inner_shadow > 1e-4 && coverage < 1.0 {
        let t = (-sd / SHADOW_BAND).clamp(0.0, 1.0);
        1.0 - inner_shadow * 0.35 * (1.0 - t) * (1.0 - t)
    } else {
        1.0
    };

    BorderSample {
        coverage,
        shadow,
        hole,
    }
}

// ── Pre-Tonemap Optics: 7-Level Spatial Pyramid ─────────────────────────────

/// Long edge, in reference pixels, of the whole **uncropped** photo at pyramid level 0. Level `k`
/// is `1024 >> k` reference pixels wide (`1024 -> 512 -> ... -> 16`).
///
/// All blur sizes are expressed in reference pixels, i.e. as a fraction of the uncropped photo,
/// so halation, bloom and lens blur keep their size relative to the subject at every proxy size,
/// zoom, export size and crop. `shaders/creative_spatial.wgsl` mirrors this section 1:1.
pub const SPATIAL_PYRAMID_REF_LONG_EDGE: u32 = 1024;

/// Number of pyramid levels (`1024 ..= 16` reference pixels).
pub const SPATIAL_PYRAMID_LEVELS: usize = 7;

/// Standard deviation of one level-`k` B-spline sample is `PYRAMID_LEVEL_SIGMA * 2^k` reference
/// pixels (binomial downsample chain ≈ 0.25 texel² + cubic B-spline 1/3 texel²).
pub const PYRAMID_LEVEL_SIGMA: f32 = 0.75;

/// Lens-blur standard deviation in reference pixels at full strength (≈ 1.2% of the long edge):
/// exactly the sigma of the coarsest of the [`LENS_BLUR_LEVELS`] it samples.
pub const LENS_BLUR_MAX_SIGMA: f32 = 12.0;

/// Pyramid levels used by lens blur.
pub const LENS_BLUR_LEVELS: usize = 5;

/// Pyramid geometry for a `width × height` frame cut from a photo whose uncropped long edge
/// measures `photo_long` pixels at the same scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpatialPyramidSpec {
    pub dims: [[u32; 2]; SPATIAL_PYRAMID_LEVELS],
    /// Size of one frame pixel in reference pixels (`< 1` for photos larger than the reference).
    pub texel_ref: f32,
}

impl SpatialPyramidSpec {
    pub fn new(width: u32, height: u32, photo_long: f32) -> Self {
        let (w, h) = (width.max(1), height.max(1));
        let frame_long = w.max(h) as f32;
        let photo_long = if photo_long.is_finite() {
            photo_long.max(frame_long)
        } else {
            frame_long
        };
        let texel_ref = SPATIAL_PYRAMID_REF_LONG_EDGE as f32 / photo_long;
        // A level is never finer than the frame itself: small frames reuse their own pixels.
        let dims = std::array::from_fn(|k| {
            let s = (texel_ref / (1u32 << k) as f32).min(1.0);
            [w, h].map(|d| ((d as f32 * s).round() as u32).clamp(1, d))
        });
        Self { dims, texel_ref }
    }
}

/// Normalised level weights of the glow kernel for `radius` (`0.05..=2.0`).
///
/// A Gaussian over levels centred on `log2(radius)`: doubling the slider doubles the glow, and
/// the neighbouring wider levels give the soft long tail of real halation and diffusion.
pub fn spatial_glow_level_weights(radius: f32) -> [f32; SPATIAL_PYRAMID_LEVELS] {
    let r = if radius.is_finite() { radius } else { 0.5 }.clamp(0.05, 2.0);
    let centre = r.log2() + 3.6;
    let raw: [f32; SPATIAL_PYRAMID_LEVELS] = std::array::from_fn(|k| {
        let d = (k as f32 - centre) / 1.1;
        (-0.5 * d * d).exp()
    });
    let inv = 1.0 / raw.iter().sum::<f32>();
    raw.map(|w| w * inv)
}

/// Single mip level inside [`SpatialPyramidCpu`].
#[derive(Clone, Debug)]
pub struct PyramidLevelCpu {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[f32; 3]>,
}

/// Linear-light spatial pyramid (see [`SpatialPyramidSpec`]) matching the WGSL Pass 2 pyramid 1:1.
#[derive(Clone, Debug)]
pub struct SpatialPyramidCpu {
    pub levels: Vec<PyramidLevelCpu>,
    pub texel_ref: f32,
}

/// Maps NaN and negatives to `0` and caps infinities at the `Rgba16Float` maximum.
#[inline]
fn sanitize_hdr(rgb: [f32; 3]) -> [f32; 3] {
    rgb.map(|c| if c >= 0.0 { c.min(65504.0) } else { 0.0 })
}

/// Bilinearly samples a pyramid level at normalized UV `[0, 1]^2`.
#[inline]
pub fn sample_pyramid_level_bilinear(level: &PyramidLevelCpu, u: f32, v: f32) -> [f32; 3] {
    if level.width == 0 || level.height == 0 || level.pixels.is_empty() {
        return [0.0; 3];
    }
    let fx = (u.clamp(0.0, 1.0) * level.width as f32 - 0.5).clamp(0.0, (level.width - 1) as f32);
    let fy = (v.clamp(0.0, 1.0) * level.height as f32 - 0.5).clamp(0.0, (level.height - 1) as f32);
    let x0 = fx.floor() as usize;
    let y0 = fy.floor() as usize;
    let x1 = (x0 + 1).min(level.width as usize - 1);
    let y1 = (y0 + 1).min(level.height as usize - 1);
    let tx = fx - x0 as f32;
    let ty = fy - y0 as f32;

    let w = level.width as usize;
    let p00 = level.pixels[y0 * w + x0];
    let p10 = level.pixels[y0 * w + x1];
    let p01 = level.pixels[y1 * w + x0];
    let p11 = level.pixels[y1 * w + x1];
    let mut out = [0.0_f32; 3];
    for ch in 0..3 {
        let top = p00[ch] + (p10[ch] - p00[ch]) * tx;
        let bot = p01[ch] + (p11[ch] - p01[ch]) * tx;
        out[ch] = top + (bot - top) * ty;
    }
    out
}

/// Texel indices and weights of a uniform cubic B-spline along one axis (clamped to the edge).
#[inline]
fn bspline_axis(t: f32, len: u32) -> ([usize; 4], [f32; 4]) {
    let p = t.clamp(0.0, 1.0) * len as f32 - 0.5;
    let i = p.floor();
    let f = p - i;
    let g = 1.0 - f;
    let max = len as i32 - 1;
    let idx = std::array::from_fn(|k| (i as i32 + k as i32 - 1).clamp(0, max) as usize);
    let w = [
        g * g * g / 6.0,
        (4.0 - 6.0 * f * f + 3.0 * f * f * f) / 6.0,
        (4.0 - 6.0 * g * g + 3.0 * g * g * g) / 6.0,
        f * f * f / 6.0,
    ];
    (idx, w)
}

#[inline]
fn add_scaled(acc: &mut [f32; 3], c: [f32; 3], k: f32) {
    acc[0] += c[0] * k;
    acc[1] += c[1] * k;
    acc[2] += c[2] * k;
}

/// Samples a level with a cubic B-spline (C²-smooth, so coarse levels never show their texels).
pub fn sample_pyramid_level_bspline(level: &PyramidLevelCpu, u: f32, v: f32) -> [f32; 3] {
    let w = level.width as usize;
    let (xi, xw) = bspline_axis(u, level.width);
    let (yi, yw) = bspline_axis(v, level.height);
    let mut out = [0.0_f32; 3];
    for (&y, &ky) in yi.iter().zip(&yw) {
        let row = &level.pixels[y * w..(y + 1) * w];
        for (&x, &kx) in xi.iter().zip(&xw) {
            add_scaled(&mut out, row[x], kx * ky);
        }
    }
    out
}

/// [`sample_pyramid_level_bspline`] for one horizontal output line: the vertical filter runs once
/// per line instead of once per pixel.
struct BsplineRow {
    line: Vec<[f32; 3]>,
    width: u32,
}

impl BsplineRow {
    fn new(level: &PyramidLevelCpu, v: f32) -> Self {
        let w = level.width as usize;
        let (yi, yw) = bspline_axis(v, level.height);
        let mut line = vec![[0.0_f32; 3]; w];
        for (&y, &ky) in yi.iter().zip(&yw) {
            for (dst, &src) in line.iter_mut().zip(&level.pixels[y * w..(y + 1) * w]) {
                add_scaled(dst, src, ky);
            }
        }
        Self {
            line,
            width: level.width,
        }
    }

    #[inline]
    fn sample(&self, u: f32) -> [f32; 3] {
        let (xi, xw) = bspline_axis(u, self.width);
        let mut out = [0.0_f32; 3];
        for (&x, &k) in xi.iter().zip(&xw) {
            add_scaled(&mut out, self.line[x], k);
        }
        out
    }
}

/// Exact-area box reduction of `src` into the level-0 grid, sanitizing HDR input on the way.
fn reduce_to_level0(src: &[[f32; 3]], width: u32, height: u32, dims: [u32; 2]) -> Vec<[f32; 3]> {
    let (sw, sh) = (width as usize, height as usize);
    let (dw, dh) = (dims[0] as usize, dims[1] as usize);
    if (dw, dh) == (sw, sh) {
        return src[..sw * sh].iter().map(|&p| sanitize_hdr(p)).collect();
    }
    // Overlap of source cell `j` with destination cell `i`, in units of 1/(src·dst), is exact in
    // integers: source spans `[j·d, (j+1)·d)`, destination `[i·s, (i+1)·s)`.
    let spans = |s: usize, d: usize| -> Vec<Vec<(usize, f32)>> {
        (0..d)
            .map(|i| {
                let (lo, hi) = (i * s, (i + 1) * s);
                (lo / d..=(hi - 1) / d)
                    .map(|j| {
                        let cover = hi.min((j + 1) * d) - lo.max(j * d);
                        (j, cover as f32 / s as f32)
                    })
                    .collect()
            })
            .collect()
    };
    let xs = spans(sw, dw);
    let ys = spans(sh, dh);
    let mut out = vec![[0.0_f32; 3]; dw * dh];
    for (row, taps) in out.chunks_exact_mut(dw).zip(&ys) {
        for &(sy, ky) in taps {
            let line = &src[sy * sw..(sy + 1) * sw];
            for (dst, taps) in row.iter_mut().zip(&xs) {
                for &(sx, kx) in taps {
                    add_scaled(dst, sanitize_hdr(line[sx]), kx * ky);
                }
            }
        }
    }
    out
}

/// Offset, in destination texels, of the four bilinear downsample taps for one axis.
///
/// At a ratio of 2 this is the binomial `[1 3 3 1] / 8` kernel (every source texel contributes
/// equally, so thin lights neither flicker nor turn boxy); it shrinks to a plain copy at ratio 1.
#[inline]
pub fn pyramid_tap_offset(src: u32, dst: u32) -> f32 {
    let ratio = src as f32 / dst.max(1) as f32;
    0.375 * ((ratio * ratio - 1.0).max(0.0) / 3.0).sqrt()
}

fn downsample_level(prev: &PyramidLevelCpu, dims: [u32; 2]) -> PyramidLevelCpu {
    let [w, h] = dims;
    let ou = pyramid_tap_offset(prev.width, w) / w as f32;
    let ov = pyramid_tap_offset(prev.height, h) / h as f32;
    let mut pixels = Vec::with_capacity(w as usize * h as usize);
    for y in 0..h {
        let v = (y as f32 + 0.5) / h as f32;
        for x in 0..w {
            let u = (x as f32 + 0.5) / w as f32;
            let mut c = [0.0_f32; 3];
            for (du, dv) in [(-ou, -ov), (ou, -ov), (-ou, ov), (ou, ov)] {
                add_scaled(
                    &mut c,
                    sample_pyramid_level_bilinear(prev, u + du, v + dv),
                    0.25,
                );
            }
            pixels.push(c);
        }
    }
    PyramidLevelCpu {
        width: w,
        height: h,
        pixels,
    }
}

/// Builds the pyramid of `extract(area-averaged linear RGB)`.
///
/// Averaging runs before extraction so a highlight threshold sees the same values whether the
/// frame is a fit proxy or a 60MP export.
fn build_spatial_pyramid(
    src: &[[f32; 3]],
    width: u32,
    height: u32,
    photo_long: f32,
    level_count: usize,
    extract: impl Fn([f32; 3]) -> [f32; 3],
) -> SpatialPyramidCpu {
    let spec = SpatialPyramidSpec::new(width, height, photo_long);
    let mut pixels = reduce_to_level0(src, width, height, spec.dims[0]);
    for p in &mut pixels {
        *p = extract(*p);
    }
    let mut levels = Vec::with_capacity(level_count);
    levels.push(PyramidLevelCpu {
        width: spec.dims[0][0],
        height: spec.dims[0][1],
        pixels,
    });
    for dims in &spec.dims[1..level_count] {
        let next = downsample_level(&levels[levels.len() - 1], *dims);
        levels.push(next);
    }
    SpatialPyramidCpu {
        levels,
        texel_ref: spec.texel_ref,
    }
}

/// Builds the linear RGB pyramid of a whole (uncropped) `width × height` frame.
pub fn build_spatial_pyramid_cpu(src: &[[f32; 3]], width: u32, height: u32) -> SpatialPyramidCpu {
    build_spatial_pyramid(src, width, height, 0.0, SPATIAL_PYRAMID_LEVELS, |px| px)
}

/// Collapses a pyramid into one level-0 glow image: from the coarsest level up, each level is
/// scaled by its weight and receives the smoothly upsampled sum of all coarser levels.
fn collapse_glow(pyr: SpatialPyramidCpu, radius: f32) -> PyramidLevelCpu {
    let weights = spatial_glow_level_weights(radius);
    let mut levels = pyr.levels;
    let mut coarse = levels
        .pop()
        .expect("pyramid has SPATIAL_PYRAMID_LEVELS levels");
    let mut coarse_scale = weights[SPATIAL_PYRAMID_LEVELS - 1];
    while let Some(mut level) = levels.pop() {
        let weight = weights[levels.len()];
        let same = (level.width, level.height) == (coarse.width, coarse.height);
        let (w, h) = (level.width as usize, level.height as usize);
        for y in 0..h {
            let row = &mut level.pixels[y * w..(y + 1) * w];
            let up = (!same).then(|| BsplineRow::new(&coarse, (y as f32 + 0.5) / h as f32));
            for (x, px) in row.iter_mut().enumerate() {
                let c = match &up {
                    Some(line) => line.sample((x as f32 + 0.5) / w as f32),
                    None => coarse.pixels[y * w + x],
                };
                for ch in 0..3 {
                    px[ch] = px[ch] * weight + c[ch] * coarse_scale;
                }
            }
        }
        coarse = level;
        coarse_scale = 1.0;
    }
    coarse
}

/// Gaussian-like blur of standard deviation `sigma` (reference pixels), continuous from the
/// untouched `sharp` pixel up to the coarsest level.
fn sample_pyramid_blur(
    pyr: &SpatialPyramidCpu,
    sharp: [f32; 3],
    u: f32,
    v: f32,
    sigma: f32,
) -> [f32; 3] {
    // `q` and level sizes are in units of the level-0 reference sigma; variances add linearly.
    let q = sigma / PYRAMID_LEVEL_SIGMA;
    let finest = pyr.texel_ref.max(1.0);
    let (a, b, t) = if q <= finest {
        let b = sample_pyramid_level_bspline(&pyr.levels[0], u, v);
        (sharp, b, (q / finest) * (q / finest))
    } else {
        let k = (q.log2().floor() as usize).min(LENS_BLUR_LEVELS - 2);
        let lo = ((1u32 << k) as f32).max(finest);
        let hi = (2u32 << k) as f32;
        let t = ((q * q - lo * lo) / (hi * hi - lo * lo)).clamp(0.0, 1.0);
        (
            sample_pyramid_level_bspline(&pyr.levels[k], u, v),
            sample_pyramid_level_bspline(&pyr.levels[k + 1], u, v),
            t,
        )
    };
    std::array::from_fn(|c| a[c] + (b[c] - a[c]) * t)
}

/// Bright-pass colour of a linear pixel for halation and bloom.
///
/// Highlights clipped at `1.0` (every JPEG / HEIC) carry no headroom, so luminance above 0.5 is
/// first expanded by up to one stop; the default threshold of `1.0` then sits at a bright
/// near-white in every source. The excess is capped so a hot pixel cannot flood the frame.
#[inline]
pub fn extract_glow(px: [f32; 3], threshold: f32, knee_ratio: f32, tint: [f32; 3]) -> [f32; 3] {
    let y = 0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2];
    let e = y + crate::detail_ext::smoothstep_f32(0.5, 1.0, y);
    let knee = threshold * knee_ratio;
    let soft = ((e - threshold + knee) / (2.0 * knee).max(1e-4)).clamp(0.0, 1.0);
    // Quadratic knee that meets the linear part with matching value and slope.
    let excess = if e >= threshold + knee {
        e - threshold
    } else {
        soft * soft * knee
    }
    .min(GLOW_MAX_EXCESS);
    let scale = excess / y.max(1e-4);
    std::array::from_fn(|c| px[c] * scale * tint[c])
}

/// Upper bound of the bright-pass excess (four stops over diffuse white).
pub const GLOW_MAX_EXCESS: f32 = 16.0;

/// Linear luminance at which a pixel shows half of the light scattered onto it.
pub const GLOW_HALF_LUMA: f32 = 0.4;

/// Adds scattered light to `px`: only where the surroundings glow more than the pixel itself, so
/// edges bloom while the inside of a bright surface and the overall exposure stay put. The fade
/// with the pixel's own luminance `y` keeps folds and grain in near-white areas free of contours.
#[inline]
fn add_glow(px: [f32; 3], y: f32, glow: [f32; 3], own: [f32; 3], gain: [f32; 3]) -> [f32; 3] {
    let r = y / GLOW_HALF_LUMA;
    let fade = 1.0 / (1.0 + r * r);
    std::array::from_fn(|c| {
        let d = (glow[c] - own[c]).max(0.0);
        px[c] + d * d / (d + 0.03) * gain[c] * fade
    })
}

// ── Pre-Decoded Layer Mask Evaluation Helper ────────────────────────────────

/// Pre-decoded single-channel `R8` raster mask cached once per [`MaskShape::RasterMask`]
/// item before entering pixel loops (eliminates per-pixel base64 decoding).
#[derive(Clone, Debug)]
pub struct DecodedRasterMask {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl DecodedRasterMask {
    /// Bilinearly samples the decoded `R8` raster mask at `(u, v)` in `[0, 1]^2`,
    /// matching `layers::sample_raster_u8` bit-for-bit.
    #[inline]
    pub fn sample_bilinear(&self, u: f32, v: f32) -> f32 {
        let w = self.width as usize;
        let h = self.height as usize;
        if w == 0 || h == 0 || self.data.len() < w * h {
            return 0.0;
        }
        let fx = u.clamp(0.0, 1.0) * (w.saturating_sub(1)) as f32;
        let fy = v.clamp(0.0, 1.0) * (h.saturating_sub(1)) as f32;
        let x0 = fx.floor() as usize;
        let y0 = fy.floor() as usize;
        let x1 = (x0 + 1).min(w - 1);
        let y1 = (y0 + 1).min(h - 1);
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;
        let get = |x: usize, y: usize| self.data[y * w + x] as f32 * (1.0 / 255.0);
        let a = get(x0, y0) + (get(x1, y0) - get(x0, y0)) * tx;
        let b = get(x0, y1) + (get(x1, y1) - get(x0, y1)) * tx;
        (a + (b - a) * ty).clamp(0.0, 1.0)
    }
}

/// Owned, `Send + Sync` pre-decoded per-layer mask stack. Decodes every `MaskShape::RasterMask`
/// exactly ONCE before pixel iteration so 60MP exports evaluate raster masks in `O(1)` per pixel.
#[derive(Clone, Debug)]
pub struct PreparedLayerMasks {
    masks: Vec<LayerMaskItem>,
    mask_inverted: bool,
    decoded_rasters: Vec<Option<DecodedRasterMask>>,
}

impl PreparedLayerMasks {
    /// Pre-decodes all `MaskShape::RasterMask` entries in `masks` once.
    pub fn prepare(masks: &[LayerMaskItem], mask_inverted: bool) -> Self {
        let mut decoded_rasters = Vec::with_capacity(masks.len());
        for item in masks {
            if item.enabled && matches!(item.shape, MaskShape::RasterMask { .. }) {
                decoded_rasters.push(item.shape.decode_raster_u8().map(|(width, height, data)| {
                    DecodedRasterMask {
                        width,
                        height,
                        data,
                    }
                }));
            } else {
                decoded_rasters.push(None);
            }
        }
        Self {
            masks: masks.to_vec(),
            mask_inverted,
            decoded_rasters,
        }
    }

    /// Evaluates the prepared mask stack at `(u, v, luma_tone)` with zero base64 allocations.
    #[inline]
    pub fn evaluate(&self, u: f32, v: f32, luma_tone: f32) -> f32 {
        if self.masks.is_empty() {
            return if self.mask_inverted { 0.0 } else { 1.0 };
        }
        let mut m = 0.0_f32;
        let mut has_any = false;
        for (idx, item) in self.masks.iter().enumerate() {
            if !item.enabled {
                continue;
            }
            let raw = match &item.shape {
                MaskShape::LumaRange {
                    low,
                    high,
                    low_falloff,
                    high_falloff,
                } => luma_range_mask(luma_tone, *low, *high, *low_falloff, *high_falloff),
                MaskShape::RasterMask { .. } => self
                    .decoded_rasters
                    .get(idx)
                    .and_then(|o| o.as_ref())
                    .map_or(0.0, |r| r.sample_bilinear(u, v)),
                other => evaluate_spatial_mask_shape(other, u, v),
            };
            let val = if item.inverted { 1.0 - raw } else { raw };
            if !has_any {
                m = val;
                has_any = true;
            } else {
                m = item.op.combine(m, val);
            }
        }
        let out = if has_any { m } else { 1.0 };
        if self.mask_inverted {
            (1.0 - out).clamp(0.0, 1.0)
        } else {
            out.clamp(0.0, 1.0)
        }
    }
}

/// Evaluates composable [`LayerMaskItem`]s attached to a [`CreativeLayer`] at `(u, v, luma_tone)`.
///
/// For hot full-image pixel loops, prefer [`PreparedLayerMasks::prepare`] so raster masks are
/// base64-decoded once per layer instead of once per pixel.
pub fn evaluate_creative_layer_mask(
    masks: &[LayerMaskItem],
    mask_inverted: bool,
    u: f32,
    v: f32,
    luma_tone: f32,
) -> f32 {
    if masks.is_empty() {
        return if mask_inverted { 0.0 } else { 1.0 };
    }
    let mut m = 0.0_f32;
    let mut has_any = false;
    for item in masks {
        if !item.enabled {
            continue;
        }
        let raw = match &item.shape {
            MaskShape::LumaRange {
                low,
                high,
                low_falloff,
                high_falloff,
            } => luma_range_mask(luma_tone, *low, *high, *low_falloff, *high_falloff),
            other => evaluate_spatial_mask_shape(other, u, v),
        };
        let val = if item.inverted { 1.0 - raw } else { raw };
        if !has_any {
            m = val;
            has_any = true;
        } else {
            m = item.op.combine(m, val);
        }
    }
    let out = if has_any { m } else { 1.0 };
    if mask_inverted {
        (1.0 - out).clamp(0.0, 1.0)
    } else {
        out.clamp(0.0, 1.0)
    }
}

// ── Stage 1: Pre-Tonemap Scene-Linear Optical Stack (CPU + Row-Parallel API) ─

enum PreparedPreKind {
    /// Halation and bloom: collapsed glow image plus the parameters of the bright pass.
    Glow {
        glow: PyramidLevelCpu,
        gain: [f32; 3],
        threshold: f32,
        knee_ratio: f32,
        extract_tint: [f32; 3],
        contrast_preserve: f32,
    },
    LensBlur {
        pyr: SpatialPyramidCpu,
        max_sigma: f32,
        focus_center: [f32; 2],
        focus_radius: f32,
        feather: f32,
        sin_tilt: f32,
        cos_tilt: f32,
        linear_band: bool,
    },
    ChromaticDispersion {
        snapshot: PyramidLevelCpu,
        max_shift: f32,
        radial_falloff: f32,
        /// Fixed shift direction in frame UV units; `None` = radial from the frame centre.
        fixed_dir: Option<[f32; 2]>,
        r_scale: f32,
        b_scale: f32,
    },
}

/// Pre-built spatial pyramid/snapshot + pre-decoded masks for a single `PreTonemapLinear` layer.
///
/// `Send + Sync` so callers like `crates/decode/src/export.rs` can evaluate horizontal row chunks
/// in parallel with `rayon` (`par_chunks_mut`) via [`PreparedPreCreativeLayer::apply_rows`] or
/// [`evaluate_creative_pre_tonemap_rows`].
pub struct PreparedPreCreativeLayer {
    masks: PreparedLayerMasks,
    blend_if: Option<BlendIfRange>,
    kind: PreparedPreKind,
}

impl PreparedPreCreativeLayer {
    /// Prepares a single `PreTonemapLinear` layer from `linear_buf` (`width × height`).
    /// Returns `None` if the layer is disabled, has zero effective strength, or is not pre-tonemap.
    ///
    /// Treats the buffer as a whole photo; use [`Self::prepare_in_photo`] for a cropped frame.
    pub fn prepare(
        layer: &CreativeLayer,
        linear_buf: &[[f32; 3]],
        width: u32,
        height: u32,
    ) -> Option<Self> {
        Self::prepare_in_photo(layer, linear_buf, width, height, 0.0)
    }

    /// [`Self::prepare`] for a frame cropped out of a photo whose uncropped long edge measures
    /// `photo_long` pixels at the scale of `linear_buf`, so cropping never resizes a glow or blur
    /// relative to the subject.
    pub fn prepare_in_photo(
        layer: &CreativeLayer,
        linear_buf: &[[f32; 3]],
        width: u32,
        height: u32,
        photo_long: f32,
    ) -> Option<Self> {
        let w = width as usize;
        let h = height as usize;
        if width == 0
            || height == 0
            || linear_buf.len() < w * h
            || !layer.enabled
            || layer.opacity <= 1e-5
            || layer.stage() != CreativeStage::PreTonemapLinear
        {
            return None;
        }
        let op = layer.opacity.clamp(0.0, 1.0);
        let masks = PreparedLayerMasks::prepare(&layer.masks, layer.mask_inverted);
        let blend_if = layer.blend_if_underlying;

        let kind = match &layer.kind {
            CreativeLayerKind::Halation {
                amount,
                threshold,
                radius,
                scatter,
                red_shift,
                tint,
            } => {
                if *amount <= 1e-5 {
                    return None;
                }
                let gain = *amount * op * (0.65 + 0.7 * scatter);
                prepare_glow(
                    linear_buf,
                    [width, height],
                    photo_long,
                    *radius,
                    threshold.max(0.1),
                    HALATION_KNEE,
                    halation_extract_tint(*red_shift),
                    tint.map(|t| t * gain),
                    0.0,
                )
            }
            CreativeLayerKind::Bloom {
                amount,
                threshold,
                radius,
                warmth,
                contrast_preserve,
            } => {
                if *amount <= 1e-5 {
                    return None;
                }
                let gain = *amount * op * 0.6;
                let tint = [
                    1.0 + warmth.max(0.0) * 0.22 - (-warmth).max(0.0) * 0.12,
                    1.0 + warmth * 0.04,
                    1.0 - warmth.max(0.0) * 0.16 + (-warmth).max(0.0) * 0.22,
                ];
                prepare_glow(
                    linear_buf,
                    [width, height],
                    photo_long,
                    *radius,
                    threshold.max(0.05),
                    BLOOM_KNEE,
                    [1.0; 3],
                    tint.map(|t| t * gain),
                    *contrast_preserve,
                )
            }
            CreativeLayerKind::LensBlur {
                amount,
                focus_center,
                focus_radius,
                feather,
                tilt_deg,
                linear_band,
            } => {
                if *amount <= 1e-5 {
                    return None;
                }
                let (sin_tilt, cos_tilt) = tilt_deg.to_radians().sin_cos();
                PreparedPreKind::LensBlur {
                    pyr: build_spatial_pyramid(
                        linear_buf,
                        width,
                        height,
                        photo_long,
                        LENS_BLUR_LEVELS,
                        |px| px,
                    ),
                    max_sigma: *amount * op * LENS_BLUR_MAX_SIGMA,
                    focus_center: *focus_center,
                    focus_radius: *focus_radius,
                    feather: feather.max(0.02),
                    sin_tilt,
                    cos_tilt,
                    linear_band: *linear_band,
                }
            }
            CreativeLayerKind::ChromaticDispersion {
                amount,
                radial_falloff,
                angle_deg,
                cyan_red_balance,
            } => {
                if *amount <= 1e-5 {
                    return None;
                }
                PreparedPreKind::ChromaticDispersion {
                    snapshot: PyramidLevelCpu {
                        width,
                        height,
                        pixels: linear_buf[..w * h]
                            .iter()
                            .map(|&p| sanitize_hdr(p))
                            .collect(),
                    },
                    max_shift: *amount * 0.012 * op,
                    radial_falloff: *radial_falloff,
                    fixed_dir: dispersion_fixed_dir(*angle_deg, width as f32, height as f32),
                    r_scale: 1.0 + cyan_red_balance * 0.4,
                    b_scale: 1.0 - cyan_red_balance * 0.4,
                }
            }
            _ => return None,
        };

        Some(Self {
            masks,
            blend_if,
            kind,
        })
    }

    /// Evaluates this prepared pre-tonemap layer on a contiguous strip of rows starting at
    /// `y_start` of a `width × height` linear RGB frame.
    pub fn apply_rows(&self, rows: &mut [[f32; 3]], width: u32, height: u32, y_start: u32) {
        let w = width as usize;
        let h = height as usize;
        if w == 0 || h == 0 || rows.is_empty() {
            return;
        }
        let row_count = (rows.len() / w).min(h.saturating_sub(y_start as usize));
        if row_count == 0 {
            return;
        }
        let inv_w = 1.0 / w as f32;
        let inv_h = 1.0 / h as f32;

        match &self.kind {
            PreparedPreKind::Glow {
                glow,
                gain,
                threshold,
                knee_ratio,
                extract_tint,
                contrast_preserve,
            } => {
                let same = (glow.width, glow.height) == (width, height);
                for local_y in 0..row_count {
                    let y = y_start as usize + local_y;
                    let v = (y as f32 + 0.5) * inv_h;
                    let line = (!same).then(|| BsplineRow::new(glow, v));
                    let row = &mut rows[local_y * w..(local_y + 1) * w];
                    for (x, px_slot) in row.iter_mut().enumerate() {
                        let u = (x as f32 + 0.5) * inv_w;
                        let px = sanitize_hdr(*px_slot);
                        *px_slot = px;
                        let (y_lin, m) = self.pixel_mask(u, v, px);
                        if m <= 1e-5 {
                            continue;
                        }
                        let around = match &line {
                            Some(line) => line.sample(u),
                            None => glow.pixels[y * w + x],
                        };
                        let own = extract_glow(px, *threshold, *knee_ratio, *extract_tint);
                        let shadow_guard =
                            1.0 - *contrast_preserve * (1.0 - (y_lin * 4.0).clamp(0.0, 1.0));
                        let k = m * shadow_guard;
                        *px_slot = add_glow(px, y_lin, around, own, gain.map(|g| g * k));
                    }
                }
            }
            PreparedPreKind::LensBlur {
                pyr,
                max_sigma,
                focus_center,
                focus_radius,
                feather,
                sin_tilt,
                cos_tilt,
                linear_band,
            } => {
                let aspect = w as f32 / h as f32;
                for local_y in 0..row_count {
                    let y = y_start as usize + local_y;
                    let v = (y as f32 + 0.5) * inv_h;
                    let dy = v - focus_center[1];
                    let row = &mut rows[local_y * w..(local_y + 1) * w];
                    for (x, px_slot) in row.iter_mut().enumerate() {
                        let u = (x as f32 + 0.5) * inv_w;
                        let dx = (u - focus_center[0]) * aspect;
                        let dist = if *linear_band {
                            (dx * *sin_tilt + dy * *cos_tilt).abs()
                        } else {
                            dx.hypot(dy)
                        };
                        let coc = ((dist - *focus_radius) / *feather).clamp(0.0, 1.0);
                        let smooth = coc * coc * (3.0 - 2.0 * coc);
                        let px = sanitize_hdr(*px_slot);
                        *px_slot = px;
                        let (_, m) = self.pixel_mask(u, v, px);
                        let sigma = smooth * *max_sigma * m;
                        if sigma > 1e-3 {
                            *px_slot = sample_pyramid_blur(pyr, px, u, v, sigma);
                        }
                    }
                }
            }
            PreparedPreKind::ChromaticDispersion {
                snapshot,
                max_shift,
                radial_falloff,
                fixed_dir,
                r_scale,
                b_scale,
            } => {
                for local_y in 0..row_count {
                    let y = y_start as usize + local_y;
                    let v = (y as f32 + 0.5) * inv_h;
                    let dy = v - 0.5;
                    let row = &mut rows[local_y * w..(local_y + 1) * w];
                    for (x, px_slot) in row.iter_mut().enumerate() {
                        let u = (x as f32 + 0.5) * inv_w;
                        let dx = u - 0.5;
                        let r2 = (dx * dx + dy * dy) * 2.0;
                        let fall = (1.0 - *radial_falloff) + *radial_falloff * r2;
                        let [dir_x, dir_y] = fixed_dir.unwrap_or([dx, dy]);
                        let px = sanitize_hdr(*px_slot);
                        *px_slot = px;
                        let (_, m) = self.pixel_mask(u, v, px);
                        let shift = *max_shift * fall * m;
                        if shift <= 1e-6 {
                            continue;
                        }
                        let r_px = sample_pyramid_level_bilinear(
                            snapshot,
                            u + dir_x * shift * *r_scale,
                            v + dir_y * shift * *r_scale,
                        );
                        let b_px = sample_pyramid_level_bilinear(
                            snapshot,
                            u - dir_x * shift * *b_scale,
                            v - dir_y * shift * *b_scale,
                        );
                        *px_slot = [r_px[0], px[1], b_px[2]];
                    }
                }
            }
        }
    }

    /// Linear luminance of `px` and the combined layer mask × Blend-If weight.
    #[inline]
    fn pixel_mask(&self, u: f32, v: f32, px: [f32; 3]) -> (f32, f32) {
        let y_lin = 0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2];
        let m = self
            .masks
            .evaluate(u, v, linear_to_srgb(y_lin.clamp(0.0, 1.0)))
            * eval_blend_if(self.blend_if, pre_tonemap_blend_if_luma(px));
        (y_lin, m)
    }
}

/// Soft-knee width of the halation and bloom bright pass, relative to the threshold.
pub const HALATION_KNEE: f32 = 0.25;
pub const BLOOM_KNEE: f32 = 0.35;

/// Emulsion layers reached by light reflected off the film base: red first, green less, blue last.
pub fn halation_extract_tint(red_shift: f32) -> [f32; 3] {
    [1.0 + 0.8 * red_shift, 0.45 + 0.35 * (1.0 - red_shift), 0.15]
}

/// Fixed dispersion direction in frame UV units, or `None` for radial dispersion (`angle == 0`).
/// Every angle displaces by the same number of pixels whatever the frame's aspect ratio.
pub fn dispersion_fixed_dir(angle_deg: f32, frame_w: f32, frame_h: f32) -> Option<[f32; 2]> {
    if angle_deg.abs() <= 1e-4 {
        return None;
    }
    let (sin, cos) = angle_deg.to_radians().sin_cos();
    let long = frame_w.max(frame_h).max(1.0);
    Some([
        cos * 0.5 * long / frame_w.max(1.0),
        sin * 0.5 * long / frame_h.max(1.0),
    ])
}

#[allow(clippy::too_many_arguments)]
fn prepare_glow(
    linear_buf: &[[f32; 3]],
    [width, height]: [u32; 2],
    photo_long: f32,
    radius: f32,
    threshold: f32,
    knee_ratio: f32,
    extract_tint: [f32; 3],
    gain: [f32; 3],
    contrast_preserve: f32,
) -> PreparedPreKind {
    let pyr = build_spatial_pyramid(
        linear_buf,
        width,
        height,
        photo_long,
        SPATIAL_PYRAMID_LEVELS,
        |px| extract_glow(px, threshold, knee_ratio, extract_tint),
    );
    PreparedPreKind::Glow {
        glow: collapse_glow(pyr, radius),
        gain,
        threshold,
        knee_ratio,
        extract_tint,
        contrast_preserve,
    }
}

/// Evaluates a single [`PreparedPreCreativeLayer`] on a contiguous horizontal strip of rows
/// starting at `y_start` (designed for `rayon` parallel row-chunk export in `crates/decode`).
pub fn evaluate_creative_pre_tonemap_rows(
    prepared: &PreparedPreCreativeLayer,
    rows: &mut [[f32; 3]],
    width: u32,
    height: u32,
    y_start: u32,
) {
    prepared.apply_rows(rows, width, height, y_start);
}

/// Evaluates all enabled `PreTonemapLinear` creative layers (`Halation`, `Bloom`, `LensBlur`,
/// `ChromaticDispersion`) in scene-referred linear light.
pub fn evaluate_creative_pre_tonemap_cpu(
    linear_buf: &mut [[f32; 3]],
    width: u32,
    height: u32,
    layers: &[CreativeLayer],
    _look_seed: u64,
) {
    if width == 0 || height == 0 || linear_buf.len() < (width as usize) * (height as usize) {
        return;
    }
    for layer in layers.iter().take(MAX_CREATIVE_LAYERS) {
        if let Some(prepared) = PreparedPreCreativeLayer::prepare(layer, linear_buf, width, height)
        {
            prepared.apply_rows(linear_buf, width, height, 0);
        }
    }
}

// ── Stage 2: Ordered Post-Tonemap Display-Referred Analog Stack (CPU) ───────

/// Applies a pass's contrast and inversion around the pattern's neutral value.
#[inline]
fn adjust_texture_pattern(z: f32, contrast: f32, invert: bool) -> f32 {
    let factor = if contrast >= 0.0 {
        1.0 + contrast * 2.0
    } else {
        1.0 / (1.0 - contrast * 2.0)
    };
    if invert { -z * factor } else { z * factor }
}

/// Source level standing for "no texture" in `mode`. One-sided modes sit nearer their identity
/// value, which leaves room for the pattern before the blend clips.
#[inline]
const fn texture_neutral_level(mode: BlendMode) -> f32 {
    match mode {
        BlendMode::LinearDodge | BlendMode::ColorDodge | BlendMode::Difference => 0.25,
        BlendMode::LinearBurn | BlendMode::ColorBurn => 0.75,
        _ => 0.5,
    }
}

/// Tint multiplier normalized to unit luma, so a paper tint adds colour but no exposure.
#[inline]
pub fn texture_tint_multiplier(tint: [f32; 3], strength: f32) -> [f32; 3] {
    let ts = strength.clamp(0.0, 1.0);
    let t = tint.map(|c| 1.0 - ts + ts * c);
    let y = (0.2126 * t[0] + 0.7152 * t[1] + 0.0722 * t[2]).max(0.05);
    t.map(|c| c / y)
}

/// Lightens or darkens `base` by luma `d` without changing its hue. Eases off towards black and
/// white, so a strong pattern compresses instead of clipping into blotches.
#[inline]
fn add_texture_luma(base: [f32; 3], d: f32) -> [f32; 3] {
    let y = luma709_display(base);
    if d < 0.0 {
        let k = y / (y - d);
        base.map(|c| c * k)
    } else {
        let k = d / (1.0 - y + d).max(1e-6);
        base.map(|c| c + (1.0 - c) * k)
    }
}

/// Blends a zero-mean texture value `z` over `base` without a tone or hue shift.
///
/// Every blend mode moves exposure when its source is flat (Screen brightens, Color Burn
/// darkens). Subtracting the blend of a flat neutral source leaves only what the texture itself
/// adds, still shaped by the mode: Screen bites in shadows, Multiply in highlights. That part is
/// applied as luma because per-channel blending turns grey paper into coloured blotches; colour
/// comes from the tint alone. `Color` is exempt since replacing colour is its whole effect.
#[inline]
fn blend_texture_neutral(
    base: [f32; 3],
    z: f32,
    bias: f32,
    tint_mul: [f32; 3],
    mode: BlendMode,
    opacity: f32,
    fill_opacity: f32,
) -> [f32; 3] {
    let neutral = texture_neutral_level(mode);
    let blend = |level: f32, tint: [f32; 3]| {
        let src = tint.map(|t| (t * level).clamp(0.0, 1.0));
        blend_rgb(base, src, mode, opacity, fill_opacity)
    };
    let textured = blend(neutral + z + bias, tint_mul);
    if mode == BlendMode::Color {
        return textured;
    }
    let flat = blend(neutral + bias, tint_mul);
    let mut out = base;
    if bias != 0.0 || tint_mul != [1.0; 3] {
        let plain = blend(neutral, [1.0; 3]);
        for c in 0..3 {
            out[c] = (base[c] + flat[c] - plain[c]).clamp(0.0, 1.0);
        }
    }
    add_texture_luma(out, luma709_display(textured) - luma709_display(flat))
}

/// A texture pass with its mip chain resolved.
struct PreparedTexturePass {
    tex: Arc<MippedTexture>,
    pattern: TexturePattern,
    correlation: f32,
}

impl PreparedTexturePass {
    fn new(tex: Arc<MippedTexture>, pattern: TexturePattern) -> Self {
        let correlation = tex.patch_correlation(pattern.tiling);
        Self {
            tex,
            pattern,
            correlation,
        }
    }

    /// Mip level for a frame of this size.
    fn lod(&self, width: u32, height: u32) -> f32 {
        pattern_lod(self.pattern.lod_base, width.min(height) as f32)
    }

    /// Zero-mean pattern value at texture coordinate `suv`.
    #[inline]
    fn sample(&self, suv: [f32; 2], lod: f32) -> f32 {
        sample_texture_pattern(
            &self.tex,
            suv,
            lod,
            self.pattern.tiling,
            self.correlation,
            self.pattern.seed,
        )
    }

    #[inline]
    fn sample_at(&self, uv: [f32; 2], width: u32, height: u32, lod: f32) -> f32 {
        self.sample(transform_pass_uv(uv, width, height, self.pattern.xf), lod)
    }
}

#[inline]
fn eval_gradient_stops(stops: &[GradientStop], t: f32) -> [f32; 3] {
    if stops.is_empty() {
        return [t, t, t];
    }
    if t <= stops[0].pos || stops.len() == 1 {
        return stops[0].color;
    }
    let last = stops[stops.len() - 1];
    if t >= last.pos {
        return last.color;
    }
    for win in stops.windows(2) {
        let a = win[0];
        let b = win[1];
        if t >= a.pos && t <= b.pos {
            let span = (b.pos - a.pos).max(1e-5);
            let f = ((t - a.pos) / span).clamp(0.0, 1.0);
            return [
                a.color[0] + (b.color[0] - a.color[0]) * f,
                a.color[1] + (b.color[1] - a.color[1]) * f,
                a.color[2] + (b.color[2] - a.color[2]) * f,
            ];
        }
    }
    last.color
}

enum PreparedPostKind {
    TonalHeadroom {
        shadow_lift: f32,
        shadow_range_lo: f32,
        s_span: f32,
        highlight_pull: f32,
        highlight_range_lo: f32,
        h_span: f32,
    },
    BaseSubstrate {
        grain: Option<PreparedTexturePass>,
        grain_opacity: f32,
        halftone: Option<PreparedTexturePass>,
        halftone_opacity: f32,
        paper: Option<PreparedTexturePass>,
        /// Second paper pass, crossed at 90 degrees.
        weave: Option<PreparedTexturePass>,
        paper_opacity: f32,
    },
    TextureStack {
        passes: Vec<(TexturePassSpec, PreparedTexturePass)>,
        tint_mul: [f32; 3],
    },
    AnalogGrain {
        amount: f32,
        size: f32,
        roughness: f32,
        color_chroma: f32,
        shadow_weight: f32,
        highlight_rolloff: f32,
    },
    DustAndScratches {
        dust_density: f32,
        hair_density: f32,
        scratch_density: f32,
        brightness: f32,
        size: f32,
        contrast: f32,
    },
    LightLeak {
        style: LightLeakStyle,
        amount: f32,
        position: [f32; 2],
        angle_deg: f32,
        spread: f32,
        color_a: [f32; 3],
        color_b: [f32; 3],
    },
    FilmLut {
        lut: Option<Arc<ProfileLut3D>>,
        strength: f32,
        toe: f32,
        white_cap: f32,
        dither_amp: f32,
    },
    GradientMap {
        stops: Vec<GradientStop>,
        preserve_luma: f32,
    },
    Halftone {
        pattern: HalftonePattern,
        frequency: f32,
        angle_deg: f32,
        contrast: f32,
        dot_gain: f32,
        ink_color: [f32; 3],
        paper_color: [f32; 3],
        color_mix: f32,
    },
    BorderFrame {
        style: BorderStyle,
        border_width: f32,
        aspect_inner: f32,
        roughness: f32,
        corner_radius: f32,
        color: [f32; 3],
        inner_shadow: f32,
    },
}

struct PreparedPostLayer {
    layer_op: f32,
    layer_fill: f32,
    blend_mode: BlendMode,
    blend_if: Option<BlendIfRange>,
    layer_seed_u32: u32,
    masks: PreparedLayerMasks,
    kind: PreparedPostKind,
}

/// Pre-resolved, `Send + Sync` post-tonemap creative layer stack holding resolved texture tiles,
/// 3D Film LUTs, pass UV transforms, and pre-decoded raster masks.
///
/// Designed for zero-allocation multi-core `rayon` parallel row-chunk evaluation in
/// `crates/decode/src/export.rs` via [`PreparedPostCreativeStack::evaluate_rows`].
pub struct PreparedPostCreativeStack {
    layers: Vec<PreparedPostLayer>,
}

impl PreparedPostCreativeStack {
    /// Pre-resolves all enabled `PostTonemapDisplay` layers once before pixel/row evaluation.
    pub fn prepare(
        layers: &[CreativeLayer],
        look_seed: u64,
        textures: &TextureBank,
        profiles_dir: Option<&Path>,
    ) -> Self {
        let mut prepared = Vec::new();
        for layer in layers.iter().take(MAX_CREATIVE_LAYERS) {
            if !layer.enabled
                || layer.opacity <= 1e-5
                || layer.fill_opacity <= 1e-5
                || layer.stage() != CreativeStage::PostTonemapDisplay
            {
                continue;
            }
            let layer_op = layer.opacity.clamp(0.0, 1.0);
            let layer_fill = layer.fill_opacity.clamp(0.0, 1.0);
            let layer_seed_u32 = derive_seed_u32(look_seed, layer.seed, 0);
            let masks = PreparedLayerMasks::prepare(&layer.masks, layer.mask_inverted);

            let kind = match &layer.kind {
                CreativeLayerKind::TonalHeadroom {
                    shadow_lift,
                    shadow_range_lo,
                    shadow_range_hi,
                    highlight_pull,
                    highlight_range_lo,
                    highlight_range_hi,
                } => PreparedPostKind::TonalHeadroom {
                    shadow_lift: *shadow_lift,
                    shadow_range_lo: *shadow_range_lo,
                    s_span: (*shadow_range_hi - *shadow_range_lo).max(1e-4),
                    highlight_pull: *highlight_pull,
                    highlight_range_lo: *highlight_range_lo,
                    h_span: (*highlight_range_hi - *highlight_range_lo).max(1e-4),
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
                } => {
                    let pass = |i: usize, id: &str, opacity: f32, turns: Option<u8>| {
                        if opacity <= 1e-4 {
                            return None;
                        }
                        let pattern = derive_texture_pattern(
                            look_seed,
                            layer.seed,
                            i as u32,
                            id,
                            *scale * SUBSTRATE_PASS_SCALES[i],
                            0.0,
                            true,
                            turns,
                        );
                        Some(PreparedTexturePass::new(
                            textures.resolve_mipped(id)?,
                            pattern,
                        ))
                    };
                    PreparedPostKind::BaseSubstrate {
                        grain: pass(0, grain_texture_id, *grain_opacity, None),
                        grain_opacity: *grain_opacity,
                        halftone: pass(1, halftone_texture_id, *halftone_opacity, None),
                        halftone_opacity: *halftone_opacity,
                        paper: pass(2, paper_texture_id, *paper_opacity, Some(0)),
                        weave: orthogonal_weave
                            .then(|| pass(3, paper_texture_id, *paper_opacity, Some(1)))
                            .flatten(),
                        paper_opacity: *paper_opacity,
                    }
                }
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
                } => {
                    let passes = resolve_texture_stack_passes(
                        texture_id,
                        secondary_texture_id.as_deref(),
                        mode,
                        *pass_count,
                        *scale,
                        *contrast,
                        layer_fill,
                        layer.blend_mode,
                    );
                    let resolved: Vec<_> = passes
                        .into_iter()
                        .enumerate()
                        .filter_map(|(i, spec)| {
                            let tex = textures.resolve_mipped(&spec.texture_id)?;
                            let pattern = derive_texture_pattern(
                                look_seed,
                                layer.seed,
                                i as u32,
                                &spec.texture_id,
                                spec.scale,
                                spec.rotation_deg,
                                *randomize_passes,
                                Some(0),
                            );
                            Some((spec, PreparedTexturePass::new(tex, pattern)))
                        })
                        .collect();
                    if resolved.is_empty() {
                        continue;
                    }
                    PreparedPostKind::TextureStack {
                        passes: resolved,
                        tint_mul: texture_tint_multiplier(*tint, *tint_strength),
                    }
                }
                CreativeLayerKind::AnalogGrain {
                    amount,
                    size,
                    roughness,
                    color_chroma,
                    shadow_weight,
                    highlight_rolloff,
                } => {
                    if *amount <= 1e-5 {
                        continue;
                    }
                    PreparedPostKind::AnalogGrain {
                        amount: *amount,
                        size: *size,
                        roughness: *roughness,
                        color_chroma: *color_chroma,
                        shadow_weight: *shadow_weight,
                        highlight_rolloff: *highlight_rolloff,
                    }
                }
                CreativeLayerKind::DustAndScratches {
                    dust_density,
                    hair_density,
                    scratch_density,
                    brightness,
                    size,
                    contrast,
                } => PreparedPostKind::DustAndScratches {
                    dust_density: *dust_density,
                    hair_density: *hair_density,
                    scratch_density: *scratch_density,
                    brightness: *brightness,
                    size: *size,
                    contrast: *contrast,
                },
                CreativeLayerKind::LightLeak {
                    style,
                    amount,
                    position,
                    angle_deg,
                    spread,
                    color_a,
                    color_b,
                } => {
                    if *amount <= 1e-5 {
                        continue;
                    }
                    PreparedPostKind::LightLeak {
                        style: *style,
                        amount: *amount,
                        position: *position,
                        angle_deg: *angle_deg,
                        spread: *spread,
                        color_a: *color_a,
                        color_b: *color_b,
                    }
                }
                CreativeLayerKind::FilmLut {
                    profile_id,
                    strength,
                    shadow_toe_crush,
                    matte_white_cap,
                    dither,
                } => {
                    if *strength <= 1e-5 {
                        continue;
                    }
                    PreparedPostKind::FilmLut {
                        lut: resolve_profile_lut(profile_id, profiles_dir),
                        strength: *strength,
                        toe: shadow_toe_crush.clamp(0.0, 0.25),
                        white_cap: matte_white_cap.clamp(0.75, 1.0),
                        dither_amp: dither.clamp(0.0, 0.03),
                    }
                }
                CreativeLayerKind::GradientMap {
                    stops,
                    preserve_luma,
                } => PreparedPostKind::GradientMap {
                    stops: stops.clone(),
                    preserve_luma: *preserve_luma,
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
                } => PreparedPostKind::Halftone {
                    pattern: *pattern,
                    frequency: *frequency,
                    angle_deg: *angle_deg,
                    contrast: *contrast,
                    dot_gain: *dot_gain,
                    ink_color: *ink_color,
                    paper_color: *paper_color,
                    color_mix: color_mix.clamp(0.0, 1.0),
                },
                CreativeLayerKind::BorderFrame {
                    style,
                    width: border_width,
                    aspect_inner,
                    roughness,
                    corner_radius,
                    color,
                    inner_shadow,
                } => PreparedPostKind::BorderFrame {
                    style: *style,
                    border_width: *border_width,
                    aspect_inner: *aspect_inner,
                    roughness: *roughness,
                    corner_radius: *corner_radius,
                    color: *color,
                    inner_shadow: *inner_shadow,
                },
                _ => continue,
            };

            prepared.push(PreparedPostLayer {
                layer_op,
                layer_fill,
                blend_mode: layer.blend_mode,
                blend_if: layer.blend_if_underlying,
                layer_seed_u32,
                masks,
                kind,
            });
        }
        Self { layers: prepared }
    }

    /// Returns `true` when there are no enabled post-tonemap creative layers to evaluate.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.layers.is_empty()
    }

    /// Evaluates all prepared post-tonemap layers in exact stack order on a contiguous strip of
    /// horizontal rows starting at `y_start` of a `width × height` display sRGB buffer.
    pub fn evaluate_rows(&self, rows: &mut [[f32; 3]], width: u32, height: u32, y_start: u32) {
        let w = width as usize;
        let h = height as usize;
        if self.layers.is_empty() || w == 0 || h == 0 || rows.is_empty() {
            return;
        }
        let row_count = (rows.len() / w).min(h.saturating_sub(y_start as usize));
        if row_count == 0 {
            return;
        }
        let inv_w = 1.0 / w as f32;
        let inv_h = 1.0 / h as f32;

        for layer in &self.layers {
            let layer_op = layer.layer_op;
            let layer_fill = layer.layer_fill;
            let layer_seed_u32 = layer.layer_seed_u32;

            match &layer.kind {
                PreparedPostKind::TonalHeadroom {
                    shadow_lift,
                    shadow_range_lo,
                    s_span,
                    highlight_pull,
                    highlight_range_lo,
                    h_span,
                } => {
                    for local_y in 0..row_count {
                        let y = y_start as usize + local_y;
                        let v = (y as f32 + 0.5) * inv_h;
                        let row = &mut rows[local_y * w..(local_y + 1) * w];
                        for (x, px_slot) in row.iter_mut().enumerate() {
                            let u = (x as f32 + 0.5) * inv_w;
                            let base = *px_slot;
                            let luma = luma709_display(base);
                            let mask = layer.masks.evaluate(u, v, luma)
                                * eval_blend_if(layer.blend_if, luma);
                            if mask <= 1e-5 {
                                continue;
                            }
                            let mut cur = base;
                            if *shadow_lift > 1e-5 {
                                let sw = (1.0
                                    - ((luma - *shadow_range_lo) / *s_span).clamp(0.0, 1.0))
                                    * *shadow_lift
                                    * layer_op
                                    * mask;
                                if sw > 1e-5 {
                                    cur = blend_rgb(cur, [0.42; 3], BlendMode::Screen, sw, 1.0);
                                }
                            }
                            if *highlight_pull > 1e-5 {
                                let hw = ((luma - *highlight_range_lo) / *h_span).clamp(0.0, 1.0)
                                    * *highlight_pull
                                    * layer_op
                                    * mask;
                                if hw > 1e-5 {
                                    cur = blend_rgb(cur, [0.68; 3], BlendMode::LinearBurn, hw, 1.0);
                                }
                            }
                            *px_slot = cur;
                        }
                    }
                }
                PreparedPostKind::BaseSubstrate {
                    grain,
                    grain_opacity,
                    halftone,
                    halftone_opacity,
                    paper,
                    weave,
                    paper_opacity,
                } => {
                    let lod = |p: &Option<PreparedTexturePass>| {
                        p.as_ref().map_or(0.0, |p| p.lod(width, height))
                    };
                    let (g_lod, h_lod, p_lod, w_lod) =
                        (lod(grain), lod(halftone), lod(paper), lod(weave));
                    for local_y in 0..row_count {
                        let y = y_start as usize + local_y;
                        let v = (y as f32 + 0.5) * inv_h;
                        let row = &mut rows[local_y * w..(local_y + 1) * w];
                        for (x, px_slot) in row.iter_mut().enumerate() {
                            let u = (x as f32 + 0.5) * inv_w;
                            let base = *px_slot;
                            let luma = luma709_display(base);
                            let mask = layer.masks.evaluate(u, v, luma)
                                * eval_blend_if(layer.blend_if, luma);
                            if mask <= 1e-5 {
                                continue;
                            }
                            let mut cur = base;
                            let mut soft_light = |z: f32, opacity: f32| {
                                cur = blend_texture_neutral(
                                    cur,
                                    z,
                                    0.0,
                                    [1.0; 3],
                                    BlendMode::SoftLight,
                                    opacity * layer_op * mask,
                                    layer_fill,
                                );
                            };
                            if let Some(p) = grain {
                                soft_light(
                                    p.sample_at([u, v], width, height, g_lod),
                                    *grain_opacity,
                                );
                            }
                            if let Some(p) = halftone {
                                soft_light(
                                    p.sample_at([u, v], width, height, h_lod),
                                    *halftone_opacity,
                                );
                            }
                            if let Some(p) = paper {
                                let mut z = p.sample_at([u, v], width, height, p_lod);
                                if let Some(p2) = weave {
                                    // Averaged so that the crossed pair keeps one pass's contrast.
                                    z = (z + p2.sample_at([u, v], width, height, w_lod))
                                        * std::f32::consts::FRAC_1_SQRT_2;
                                }
                                soft_light(z, *paper_opacity);
                            }
                            *px_slot = cur;
                        }
                    }
                }
                PreparedPostKind::TextureStack { passes, tint_mul } => {
                    let lods: Vec<f32> = passes.iter().map(|(_, p)| p.lod(width, height)).collect();
                    for local_y in 0..row_count {
                        let y = y_start as usize + local_y;
                        let v = (y as f32 + 0.5) * inv_h;
                        let row = &mut rows[local_y * w..(local_y + 1) * w];
                        for (x, px_slot) in row.iter_mut().enumerate() {
                            let u = (x as f32 + 0.5) * inv_w;
                            let base = *px_slot;
                            let luma = luma709_display(base);
                            let mask = layer.masks.evaluate(u, v, luma)
                                * eval_blend_if(layer.blend_if, luma);
                            if mask <= 1e-5 {
                                continue;
                            }
                            let mut cur = base;
                            for ((spec, pass), &lod) in passes.iter().zip(&lods) {
                                let mut suv =
                                    transform_pass_uv([u, v], width, height, pass.pattern.xf);
                                if spec.flip_x {
                                    suv[0] = 1.0 - suv[0];
                                }
                                if spec.flip_y {
                                    suv[1] = 1.0 - suv[1];
                                }
                                let z = adjust_texture_pattern(
                                    pass.sample(suv, lod),
                                    spec.contrast,
                                    spec.invert,
                                );
                                cur = blend_texture_neutral(
                                    cur,
                                    z,
                                    spec.exposure_bias,
                                    *tint_mul,
                                    spec.blend_mode,
                                    spec.opacity * layer_op * mask,
                                    spec.fill_opacity,
                                );
                            }
                            *px_slot = cur;
                        }
                    }
                }
                PreparedPostKind::AnalogGrain {
                    amount,
                    size,
                    roughness,
                    color_chroma,
                    shadow_weight,
                    highlight_rolloff,
                } => {
                    for local_y in 0..row_count {
                        let y = y_start as usize + local_y;
                        let v = (y as f32 + 0.5) * inv_h;
                        let row = &mut rows[local_y * w..(local_y + 1) * w];
                        for (x, px_slot) in row.iter_mut().enumerate() {
                            let u = (x as f32 + 0.5) * inv_w;
                            let base = *px_slot;
                            let luma = luma709_display(base);
                            let mask = layer.masks.evaluate(u, v, luma)
                                * eval_blend_if(layer.blend_if, luma);
                            if mask <= 1e-5 {
                                continue;
                            }
                            let sh_boost = 1.0 + *shadow_weight * (1.0 - luma).powi(2) * 0.7;
                            let hi_atten = 1.0 - *highlight_rolloff * (luma * luma) * 0.65;
                            let env = (sh_boost * hi_atten).clamp(0.1, 1.5);
                            let g = eval_procedural_grain(
                                [u, v],
                                width,
                                height,
                                *size,
                                *roughness,
                                *color_chroma,
                                layer_seed_u32,
                            );
                            let eff_op = (*amount * env * layer_op * mask).clamp(0.0, 1.0);
                            *px_slot = blend_rgb(base, g, layer.blend_mode, eff_op, layer_fill);
                        }
                    }
                }
                PreparedPostKind::DustAndScratches {
                    dust_density,
                    hair_density,
                    scratch_density,
                    brightness,
                    size,
                    contrast,
                } => {
                    let gamma = 1.4 - contrast.clamp(0.0, 1.0) * 0.8;
                    for local_y in 0..row_count {
                        let y = y_start as usize + local_y;
                        let v = (y as f32 + 0.5) * inv_h;
                        let row = &mut rows[local_y * w..(local_y + 1) * w];
                        for (x, px_slot) in row.iter_mut().enumerate() {
                            let u = (x as f32 + 0.5) * inv_w;
                            let base = *px_slot;
                            let luma = luma709_display(base);
                            let mask = layer.masks.evaluate(u, v, luma)
                                * eval_blend_if(layer.blend_if, luma);
                            if mask <= 1e-5 {
                                continue;
                            }
                            let raw = eval_procedural_dust_scratches(
                                [u, v],
                                width,
                                height,
                                *dust_density,
                                *hair_density,
                                *scratch_density,
                                *size,
                                layer_seed_u32,
                            );
                            if raw <= 1e-4 {
                                continue;
                            }
                            // The debris covers the photo by `raw`: blending its colour through
                            // that coverage keeps soft edges right in every blend mode.
                            *px_slot = blend_rgb(
                                base,
                                [*brightness; 3],
                                layer.blend_mode,
                                raw.powf(gamma) * layer_op * mask,
                                layer_fill,
                            );
                        }
                    }
                }
                PreparedPostKind::LightLeak {
                    style,
                    amount,
                    position,
                    angle_deg,
                    spread,
                    color_a,
                    color_b,
                } => {
                    for local_y in 0..row_count {
                        let y = y_start as usize + local_y;
                        let v = (y as f32 + 0.5) * inv_h;
                        let row = &mut rows[local_y * w..(local_y + 1) * w];
                        for (x, px_slot) in row.iter_mut().enumerate() {
                            let u = (x as f32 + 0.5) * inv_w;
                            let base = *px_slot;
                            let luma = luma709_display(base);
                            let mask = layer.masks.evaluate(u, v, luma)
                                * eval_blend_if(layer.blend_if, luma);
                            if mask <= 1e-5 {
                                continue;
                            }
                            let leak = eval_procedural_light_leak(
                                [u, v],
                                width,
                                height,
                                *style,
                                *position,
                                *angle_deg,
                                *spread,
                                *color_a,
                                *color_b,
                                layer_seed_u32,
                            );
                            let peak = leak[0].max(leak[1]).max(leak[2]) * *amount;
                            if peak <= LEAK_FLOOR {
                                continue;
                            }
                            // Triangular noise of one 8-bit step breaks up gradient banding.
                            let h0 = hash_u32_2d(x as u32, y as u32, layer_seed_u32);
                            let tri = (h0 & 0xFFFF) as f32 - (h0 >> 16) as f32;
                            let dither = tri * (1.0 / (65535.0 * 255.0));
                            let scaled = leak.map(|c| (c * *amount + dither).clamp(0.0, 1.0));
                            *px_slot = blend_rgb(
                                base,
                                scaled,
                                layer.blend_mode,
                                layer_op * mask,
                                layer_fill,
                            );
                        }
                    }
                }
                PreparedPostKind::FilmLut {
                    lut,
                    strength,
                    toe,
                    white_cap,
                    dither_amp,
                } => {
                    let span = (1.0 - *toe).max(0.1);
                    let matte_floor = *toe * 0.28;
                    let matte_span = *white_cap - matte_floor;
                    for local_y in 0..row_count {
                        let y = y_start as usize + local_y;
                        let v = (y as f32 + 0.5) * inv_h;
                        let row = &mut rows[local_y * w..(local_y + 1) * w];
                        for (x, px_slot) in row.iter_mut().enumerate() {
                            let u = (x as f32 + 0.5) * inv_w;
                            let base = *px_slot;
                            let luma = luma709_display(base);
                            let mask = layer.masks.evaluate(u, v, luma)
                                * eval_blend_if(layer.blend_if, luma);
                            if mask <= 1e-5 {
                                continue;
                            }
                            let mut graded = if let Some(lut_3d) = lut {
                                let lin = [
                                    srgb_to_linear(base[0]),
                                    srgb_to_linear(base[1]),
                                    srgb_to_linear(base[2]),
                                ];
                                let lut_lin = lut_3d.sample_trilinear(lin);
                                [
                                    linear_to_srgb(lut_lin[0]),
                                    linear_to_srgb(lut_lin[1]),
                                    linear_to_srgb(lut_lin[2]),
                                ]
                            } else {
                                base
                            };
                            for ch in &mut graded {
                                let crushed = ((*ch - *toe).max(0.0) / span).clamp(0.0, 1.0);
                                let matte = matte_floor + crushed * matte_span;
                                *ch = matte.clamp(0.0, 1.0);
                            }
                            if *dither_amp > 1e-6 {
                                let h0 = hash_u32_2d(x as u32, y as u32, layer_seed_u32);
                                let h1 = pcg_hash_u32(h0 ^ 0x5555_AAAA);
                                let tri = hash_u32_to_f32(h0) - hash_u32_to_f32(h1);
                                let d = tri * *dither_amp;
                                graded[0] = (graded[0] + d).clamp(0.0, 1.0);
                                graded[1] = (graded[1] + d).clamp(0.0, 1.0);
                                graded[2] = (graded[2] + d).clamp(0.0, 1.0);
                            }
                            *px_slot = blend_rgb(
                                base,
                                graded,
                                layer.blend_mode,
                                *strength * layer_op * mask,
                                layer_fill,
                            );
                        }
                    }
                }
                PreparedPostKind::GradientMap {
                    stops,
                    preserve_luma,
                } => {
                    for local_y in 0..row_count {
                        let y = y_start as usize + local_y;
                        let v = (y as f32 + 0.5) * inv_h;
                        let row = &mut rows[local_y * w..(local_y + 1) * w];
                        for (x, px_slot) in row.iter_mut().enumerate() {
                            let u = (x as f32 + 0.5) * inv_w;
                            let base = *px_slot;
                            let luma = luma709_display(base);
                            let mask = layer.masks.evaluate(u, v, luma)
                                * eval_blend_if(layer.blend_if, luma);
                            if mask <= 1e-5 {
                                continue;
                            }
                            let mut mapped = eval_gradient_stops(stops, luma);
                            if *preserve_luma > 1e-4 {
                                let pl = set_lum_pdf(mapped, luma);
                                let k = preserve_luma.clamp(0.0, 1.0);
                                mapped = [
                                    mapped[0] + (pl[0] - mapped[0]) * k,
                                    mapped[1] + (pl[1] - mapped[1]) * k,
                                    mapped[2] + (pl[2] - mapped[2]) * k,
                                ];
                            }
                            *px_slot = blend_rgb(
                                base,
                                mapped,
                                layer.blend_mode,
                                layer_op * mask,
                                layer_fill,
                            );
                        }
                    }
                }
                PreparedPostKind::Halftone {
                    pattern,
                    frequency,
                    angle_deg,
                    contrast,
                    dot_gain,
                    ink_color,
                    paper_color,
                    color_mix,
                } => {
                    let cm = *color_mix;
                    for local_y in 0..row_count {
                        let y = y_start as usize + local_y;
                        let v = (y as f32 + 0.5) * inv_h;
                        let row = &mut rows[local_y * w..(local_y + 1) * w];
                        for (x, px_slot) in row.iter_mut().enumerate() {
                            let u = (x as f32 + 0.5) * inv_w;
                            let base = *px_slot;
                            let luma = luma709_display(base);
                            let mask = layer.masks.evaluate(u, v, luma)
                                * eval_blend_if(layer.blend_if, luma);
                            if mask <= 1e-5 {
                                continue;
                            }
                            let cov = eval_procedural_halftone(
                                [u, v],
                                width,
                                height,
                                *pattern,
                                *frequency,
                                *angle_deg,
                                *contrast,
                                *dot_gain,
                                luma,
                            );
                            let mono = [
                                ink_color[0] + (paper_color[0] - ink_color[0]) * cov,
                                ink_color[1] + (paper_color[1] - ink_color[1]) * cov,
                                ink_color[2] + (paper_color[2] - ink_color[2]) * cov,
                            ];
                            let tinted = [
                                mono[0] * (1.0 - cm) + (base[0] * (0.35 + 0.65 * cov)) * cm,
                                mono[1] * (1.0 - cm) + (base[1] * (0.35 + 0.65 * cov)) * cm,
                                mono[2] * (1.0 - cm) + (base[2] * (0.35 + 0.65 * cov)) * cm,
                            ];
                            *px_slot = blend_rgb(
                                base,
                                tinted,
                                layer.blend_mode,
                                layer_op * mask,
                                layer_fill,
                            );
                        }
                    }
                }
                PreparedPostKind::BorderFrame {
                    style,
                    border_width,
                    aspect_inner,
                    roughness,
                    corner_radius,
                    color,
                    inner_shadow,
                } => {
                    let hole_color = perforation_color(*color);
                    for local_y in 0..row_count {
                        let y = y_start as usize + local_y;
                        let v = (y as f32 + 0.5) * inv_h;
                        let row = &mut rows[local_y * w..(local_y + 1) * w];
                        for (x, px_slot) in row.iter_mut().enumerate() {
                            let u = (x as f32 + 0.5) * inv_w;
                            let base = *px_slot;
                            let luma = luma709_display(base);
                            let mask = layer.masks.evaluate(u, v, luma)
                                * eval_blend_if(layer.blend_if, luma);
                            if mask <= 1e-5 {
                                continue;
                            }
                            let border = eval_procedural_border(
                                [u, v],
                                width,
                                height,
                                *style,
                                *border_width,
                                *aspect_inner,
                                *roughness,
                                *corner_radius,
                                *inner_shadow,
                                layer_seed_u32,
                            );
                            if border.coverage <= 1e-4 && (1.0 - border.shadow) <= 1e-5 {
                                continue;
                            }
                            let framed: [f32; 3] = std::array::from_fn(|ch| {
                                let photo = base[ch] * border.shadow;
                                let paper = color[ch] + (hole_color[ch] - color[ch]) * border.hole;
                                photo + (paper - photo) * border.coverage
                            });
                            *px_slot = blend_rgb(
                                base,
                                framed,
                                layer.blend_mode,
                                layer_op * mask,
                                layer_fill,
                            );
                        }
                    }
                }
            }
        }
    }
}

/// Evaluates all enabled `PostTonemapDisplay` creative layers on a contiguous strip of rows
/// starting at `y_start` of a `width × height` display sRGB buffer.
///
/// For multi-threaded `rayon` chunk evaluation across many strips, prefer preparing once via
/// [`PreparedPostCreativeStack::prepare`] and calling [`PreparedPostCreativeStack::evaluate_rows`].
#[allow(clippy::too_many_arguments)]
pub fn evaluate_creative_post_tonemap_rows(
    rows: &mut [[f32; 3]],
    width: u32,
    height: u32,
    y_start: u32,
    layers: &[CreativeLayer],
    look_seed: u64,
    textures: &TextureBank,
    profiles_dir: Option<&Path>,
) {
    let stack = PreparedPostCreativeStack::prepare(layers, look_seed, textures, profiles_dir);
    stack.evaluate_rows(rows, width, height, y_start);
}

/// Evaluates all enabled `PostTonemapDisplay` creative layers in exact stack order on
/// display-referred `[0.0, 1.0]` sRGB pixels.
pub fn evaluate_creative_post_tonemap_cpu(
    srgb_buf: &mut [[f32; 3]],
    width: u32,
    height: u32,
    layers: &[CreativeLayer],
    look_seed: u64,
    textures: &TextureBank,
    profiles_dir: Option<&Path>,
) {
    if width == 0 || height == 0 || srgb_buf.len() < (width as usize) * (height as usize) {
        return;
    }
    let stack = PreparedPostCreativeStack::prepare(layers, look_seed, textures, profiles_dir);
    stack.evaluate_rows(srgb_buf, width, height, 0);
}

/// Complete end-to-end CPU creative stack evaluator combining pre-tonemap linear optics
/// and post-tonemap display-referred analog layers.
///
/// Takes a scene-referred linear RGB buffer, evaluates `PreTonemapLinear` layers, applies
/// `tonemap_fn` (e.g. `filmic_tonemap_with_curve` + `linear_to_srgb`), and then evaluates
/// all `PostTonemapDisplay` layers in order. Returns the resulting display sRGB `[0, 1]` buffer.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_creative_stack_cpu<F>(
    linear_buf: &mut [[f32; 3]],
    width: u32,
    height: u32,
    layers: &[CreativeLayer],
    look_seed: u64,
    textures: &TextureBank,
    profiles_dir: Option<&Path>,
    mut tonemap_to_srgb: F,
) -> Vec<[f32; 3]>
where
    F: FnMut([f32; 3]) -> [f32; 3],
{
    evaluate_creative_pre_tonemap_cpu(linear_buf, width, height, layers, look_seed);
    let mut srgb_buf: Vec<[f32; 3]> = linear_buf.iter().map(|&px| tonemap_to_srgb(px)).collect();
    evaluate_creative_post_tonemap_cpu(
        &mut srgb_buf,
        width,
        height,
        layers,
        look_seed,
        textures,
        profiles_dir,
    );
    srgb_buf
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prng_is_deterministic_and_uniform() {
        let a = hash_u32_2d(123, 456, 789);
        let b = hash_u32_2d(123, 456, 789);
        let c = hash_u32_2d(124, 456, 789);
        assert_eq!(a, b);
        assert_ne!(a, c);

        let mut sum = 0.0_f64;
        for i in 0..4096u32 {
            let v = hash_u32_to_f32(pcg_hash_u32(i));
            assert!((0.0..1.0).contains(&v));
            sum += f64::from(v);
        }
        let mean = sum / 4096.0;
        assert!((mean - 0.5).abs() < 0.03, "unexpected PRNG mean {mean}");
    }

    #[test]
    fn special_eight_fill_opacity_differs_from_linear_opacity() {
        let base = [0.4, 0.4, 0.4];
        let src = [0.8, 0.8, 0.8];

        // Difference:
        // fill=0.5, opacity=1.0 => |0.4 - 0.5*0.8| = 0.0
        // fill=1.0, opacity=0.5 => lerp(0.4, |0.4 - 0.8|, 0.5) = 0.4
        let with_fill = blend_rgb(base, src, BlendMode::Difference, 1.0, 0.5);
        let with_op = blend_rgb(base, src, BlendMode::Difference, 0.5, 1.0);
        assert!((with_fill[0] - 0.0).abs() < 1e-5);
        assert!((with_op[0] - 0.4).abs() < 1e-5);

        // ColorBurn with fill=0.5 vs opacity=0.5
        let cb_fill = blend_rgb(
            [0.6, 0.6, 0.6],
            [0.2, 0.2, 0.2],
            BlendMode::ColorBurn,
            1.0,
            0.5,
        );
        let cb_op = blend_rgb(
            [0.6, 0.6, 0.6],
            [0.2, 0.2, 0.2],
            BlendMode::ColorBurn,
            0.5,
            1.0,
        );
        assert!((cb_fill[0] - cb_op[0]).abs() > 0.02);

        // LinearBurn: clamp(0.6 + 0.5 * (0.2 - 1.0), 0, 1) = 0.2
        let lb = blend_rgb(
            [0.6, 0.6, 0.6],
            [0.2, 0.2, 0.2],
            BlendMode::LinearBurn,
            1.0,
            0.5,
        );
        assert!((lb[0] - 0.2).abs() < 1e-5);

        // Non-Special-8 (Screen): fill=0.5, op=1.0 == fill=1.0, op=0.5
        let sc_a = blend_rgb(base, src, BlendMode::Screen, 1.0, 0.5);
        let sc_b = blend_rgb(base, src, BlendMode::Screen, 0.5, 1.0);
        assert!((sc_a[0] - sc_b[0]).abs() < 1e-6);
    }

    #[test]
    fn all_14_blend_modes_are_finite_and_bounded() {
        for mode in BlendMode::ALL {
            for &b in &[0.0_f32, 0.25, 0.5, 0.75, 1.0] {
                for &s in &[0.0_f32, 0.25, 0.5, 0.75, 1.0] {
                    let out = blend_rgb([b, b * 0.7, 1.0 - b], [s, 0.5, s * 0.4], mode, 0.8, 0.6);
                    for ch in out {
                        assert!(ch.is_finite() && (0.0..=1.0).contains(&ch));
                    }
                }
            }
        }
    }

    #[test]
    fn pass_uv_transform_preserves_orthogonality_and_determinism() {
        let a = derive_pass_uv_transform(12345, 7, 0, 1.0, 0.0, true, Some(0));
        let b = derive_pass_uv_transform(12345, 7, 1, 1.0, 0.0, true, Some(1));
        assert_eq!(a.rot_90 % 2, 0);
        assert_eq!(b.rot_90 % 2, 1);
        assert_eq!(
            a,
            derive_pass_uv_transform(12345, 7, 0, 1.0, 0.0, true, Some(0))
        );
    }

    #[test]
    fn soft_weave_passes_cross_at_a_right_angle_for_every_seed() {
        let passes = resolve_texture_stack_passes(
            "paper_laid_vertical",
            None,
            &TextureStackMode::SoftWeave,
            2,
            1.0,
            0.0,
            1.0,
            BlendMode::Normal,
        );
        for seed in 0..32 {
            let turns = [0, 1].map(|i| {
                let p = &passes[i];
                let xf = derive_texture_pattern(
                    seed,
                    3,
                    i as u32,
                    &p.texture_id,
                    p.scale,
                    p.rotation_deg,
                    true,
                    Some(0),
                )
                .xf;
                i32::from(xf.rot_90) + (xf.angle_rad.to_degrees() / 90.0).round() as i32
            });
            assert_eq!((turns[1] - turns[0]).rem_euclid(2), 1, "seed {seed}");
        }
    }

    #[test]
    fn cpu_creative_stack_evaluates_all_layer_kinds_cleanly() {
        let w = 32u32;
        let h = 24u32;
        let mut linear = vec![[0.18_f32, 0.18, 0.18]; (w * h) as usize];
        // Bright specular highlight in center for Halation & Bloom
        linear[(h as usize / 2) * w as usize + (w as usize / 2)] = [4.0, 3.5, 2.8];

        let layers = vec![
            CreativeLayer::new(
                "hal",
                "Halation",
                CreativeLayerKind::Halation {
                    amount: 0.7,
                    threshold: 1.0,
                    radius: 0.6,
                    scatter: 0.5,
                    red_shift: 0.7,
                    tint: [1.0, 0.25, 0.1],
                },
            ),
            CreativeLayer::new(
                "bloom",
                "Bloom",
                CreativeLayerKind::Bloom {
                    amount: 0.4,
                    threshold: 0.9,
                    radius: 0.5,
                    warmth: 0.2,
                    contrast_preserve: 0.5,
                },
            ),
            CreativeLayer::new(
                "headroom",
                "Tonal Headroom",
                CreativeLayerKind::TonalHeadroom {
                    shadow_lift: 0.25,
                    shadow_range_lo: 0.0,
                    shadow_range_hi: 71.0 / 255.0,
                    highlight_pull: 0.20,
                    highlight_range_lo: 61.0 / 255.0,
                    highlight_range_hi: 1.0,
                },
            ),
            CreativeLayer::new(
                "base",
                "Base Substrate",
                CreativeLayerKind::BaseSubstrate {
                    grain_texture_id: "base_organic_grain".to_owned(),
                    grain_opacity: 0.4,
                    halftone_texture_id: "base_halftone_screen".to_owned(),
                    halftone_opacity: 0.15,
                    paper_texture_id: "paper_cotton_rag".to_owned(),
                    paper_opacity: 0.25,
                    scale: 1.0,
                    orthogonal_weave: true,
                },
            ),
            CreativeLayer::new(
                "tex",
                "Cotton Stack",
                CreativeLayerKind::TextureStack {
                    texture_id: "paper_cotton_rag".to_owned(),
                    secondary_texture_id: Some("fiber_brushed_horizontal".to_owned()),
                    mode: TextureStackMode::ScreenDiff,
                    pass_count: 3,
                    scale: 1.0,
                    contrast: 0.1,
                    randomize_passes: true,
                    tint: [1.0, 0.98, 0.94],
                    tint_strength: 0.15,
                },
            ),
            CreativeLayer::new(
                "lut",
                "Post Film LUT",
                CreativeLayerKind::FilmLut {
                    profile_id: "warm_portra".to_owned(),
                    strength: 0.85,
                    shadow_toe_crush: 0.05,
                    matte_white_cap: 0.95,
                    dither: 0.004,
                },
            ),
            CreativeLayer::new(
                "border",
                "Polaroid Frame",
                CreativeLayerKind::BorderFrame {
                    style: BorderStyle::Polaroid,
                    width: 0.06,
                    aspect_inner: 0.0,
                    roughness: 0.15,
                    corner_radius: 0.0,
                    color: [0.96, 0.95, 0.92],
                    inner_shadow: 0.2,
                },
            ),
        ];

        let bank = TextureBank::new();
        let out =
            evaluate_creative_stack_cpu(&mut linear, w, h, &layers, 2026, &bank, None, |lin| {
                [
                    linear_to_srgb(lin[0]),
                    linear_to_srgb(lin[1]),
                    linear_to_srgb(lin[2]),
                ]
            });
        assert_eq!(out.len(), (w * h) as usize);
        for px in &out {
            for &ch in px {
                assert!(ch.is_finite() && (0.0..=1.0).contains(&ch));
            }
        }
        // Border corner pixel should reflect the bright Polaroid frame color.
        assert!(out[0][0] > 0.85);
    }

    #[test]
    fn border_frame_inner_shadow_honors_layer_opacity_and_mask() {
        let w = 256u32;
        let h = 256u32;
        let base_buf = vec![[0.6_f32, 0.6, 0.6]; (w * h) as usize];
        let bank = TextureBank::new();

        let make_border = |opacity: f32, mask_inverted: bool| {
            let mut l = CreativeLayer::new(
                "frame",
                "Frame",
                CreativeLayerKind::BorderFrame {
                    style: BorderStyle::CleanFrame,
                    width: 0.05,
                    aspect_inner: 0.0,
                    roughness: 0.0,
                    corner_radius: 0.0,
                    color: [1.0, 1.0, 1.0],
                    inner_shadow: 1.0,
                },
            );
            l.opacity = opacity;
            l.mask_inverted = mask_inverted;
            l
        };

        let mut full = base_buf.clone();
        evaluate_creative_post_tonemap_cpu(
            &mut full,
            w,
            h,
            &[make_border(1.0, false)],
            1,
            &bank,
            None,
        );

        let mut half = base_buf.clone();
        evaluate_creative_post_tonemap_cpu(
            &mut half,
            w,
            h,
            &[make_border(0.5, false)],
            1,
            &bank,
            None,
        );

        let mut masked_out = base_buf.clone();
        evaluate_creative_post_tonemap_cpu(
            &mut masked_out,
            w,
            h,
            &[make_border(1.0, true)],
            1,
            &bank,
            None,
        );

        // Pixel inside photo just past the 5% border (x=14 -> u=0.0566, cov==0.0, dist_in=0.0066 < 0.018).
        let idx = (h as usize / 2) * (w as usize) + 14;
        assert!(
            full[idx][0] < 0.56,
            "expected inner_shadow to darken pixel (got {})",
            full[idx][0]
        );
        let expected_half = 0.6 + (full[idx][0] - 0.6) * 0.5;
        assert!(
            (half[idx][0] - expected_half).abs() < 1e-5,
            "inner_shadow must scale with layer.opacity (got {}, expected {})",
            half[idx][0],
            expected_half
        );
        assert!(
            (masked_out[idx][0] - 0.6).abs() < 1e-6,
            "inner_shadow must respect layer mask"
        );
    }

    #[test]
    fn special_eight_new_modes_vivid_linear_hardmix_are_distinct_from_opacity() {
        // HardMix at Fill=0.3 vs Opacity=0.3 on midtone base & bright texture:
        // Fill=0.3 => (0.5 + 0.3*0.8 - 0.3) / 0.7 = 0.62857
        // Opacity=0.3 (Fill=1.0) => 0.5 + 0.3 * (1.0 - 0.5) = 0.65
        let hm_fill = blend_rgb([0.5; 3], [0.8; 3], BlendMode::HardMix, 1.0, 0.3);
        let hm_op = blend_rgb([0.5; 3], [0.8; 3], BlendMode::HardMix, 0.3, 1.0);
        assert!((hm_fill[0] - (0.44 / 0.7)).abs() < 1e-5);
        assert!((hm_fill[0] - hm_op[0]).abs() > 0.01);

        // VividLight at Fill=0.4 vs Opacity=0.4
        let vl_fill = blend_rgb([0.6; 3], [0.85; 3], BlendMode::VividLight, 1.0, 0.4);
        let vl_op = blend_rgb([0.6; 3], [0.85; 3], BlendMode::VividLight, 0.4, 1.0);
        assert!((vl_fill[0] - vl_op[0]).abs() > 0.02);

        // LinearLight at Fill=0.5 vs Opacity=0.5 on bright base
        let ll_fill = blend_rgb([0.8; 3], [0.9; 3], BlendMode::LinearLight, 1.0, 0.5);
        let ll_op = blend_rgb([0.8; 3], [0.9; 3], BlendMode::LinearLight, 0.5, 1.0);
        assert!((ll_fill[0] - 1.0).abs() < 1e-5);
        assert!((ll_op[0] - 0.9).abs() < 1e-5);
    }

    #[test]
    fn spatial_optics_angular_radius_matches_across_resolutions() {
        // Build identical synthetic HDR scenes with a bright circular disc (radius = 4% of height)
        // at 512x384 (below 1024), 1024x768 (at 1024), and 2048x1536 (above 1024).
        let run_scene = |w: u32, h: u32| -> f32 {
            let mut buf = vec![[0.10_f32, 0.10, 0.10]; (w * h) as usize];
            for y in 0..h {
                let v = (y as f32 + 0.5) / h as f32;
                for x in 0..w {
                    let u = (x as f32 + 0.5) / w as f32;
                    let dx = (u - 0.5) * (w as f32 / h as f32);
                    let dy = v - 0.5;
                    if dx.hypot(dy) < 0.04 {
                        buf[(y * w + x) as usize] = [4.0, 3.5, 3.0];
                    }
                }
            }
            let halation = CreativeLayer::new(
                "hal",
                "Halation",
                CreativeLayerKind::Halation {
                    amount: 0.9,
                    threshold: 1.0,
                    radius: 0.8,
                    scatter: 0.5,
                    red_shift: 0.7,
                    tint: [1.0, 0.28, 0.10],
                },
            );
            evaluate_creative_pre_tonemap_cpu(&mut buf, w, h, &[halation], 1);
            // Sample halo glow at fixed angular offset (+4.2% of width from center, right outside the 3% disc edge).
            let sx = ((0.542 * w as f32) as u32).min(w - 1) as usize;
            let sy = (h / 2) as usize;
            buf[sy * w as usize + sx][0] - 0.10
        };

        let g_512 = run_scene(512, 384);
        let g_1024 = run_scene(1024, 768);
        let g_2048 = run_scene(2048, 1536);

        assert!(
            g_1024 > 0.05,
            "expected visible halation glow, got {g_1024}"
        );
        assert!(
            (g_2048 - g_1024).abs() / g_1024.max(1e-4) < 0.06,
            "2048px halation ({g_2048:.4}) drifted from 1024px ({g_1024:.4})"
        );
        assert!(
            (g_512 - g_1024).abs() / g_1024.max(1e-4) < 0.15,
            "512px halation ({g_512:.4}) drifted from 1024px ({g_1024:.4})"
        );
    }

    #[test]
    fn aspect_correct_border_has_equal_pixel_width_on_3_by_2_frame() {
        let w = 1500u32;
        let h = 1000u32;
        let bw = 0.05_f32; // 5% of short edge = 50 pixels on ALL 4 sides!

        // At 45px from left edge (inside border) and 55px from left edge (inside photo):
        let left_in = eval_procedural_border(
            [45.0 / w as f32, 0.5],
            w,
            h,
            BorderStyle::CleanFrame,
            bw,
            0.0,
            0.0,
            0.0,
            0.0,
            1,
        );
        let left_out = eval_procedural_border(
            [55.0 / w as f32, 0.5],
            w,
            h,
            BorderStyle::CleanFrame,
            bw,
            0.0,
            0.0,
            0.0,
            0.0,
            1,
        );
        // At 45px from top edge (inside border) and 55px from top edge (inside photo):
        let top_in = eval_procedural_border(
            [0.5, 45.0 / h as f32],
            w,
            h,
            BorderStyle::CleanFrame,
            bw,
            0.0,
            0.0,
            0.0,
            0.0,
            1,
        );
        let top_out = eval_procedural_border(
            [0.5, 55.0 / h as f32],
            w,
            h,
            BorderStyle::CleanFrame,
            bw,
            0.0,
            0.0,
            0.0,
            0.0,
            1,
        );
        assert!(left_in.coverage > 0.99 && left_out.coverage < 0.01);
        assert!(top_in.coverage > 0.99 && top_out.coverage < 0.01);
    }

    #[test]
    fn row_chunk_evaluators_and_pre_tonemap_blend_if_and_raster_mask_match() {
        let w = 64u32;
        let h = 48u32;
        let mut raster_bytes = vec![0u8; 16 * 16];
        for y in 0..16 {
            for x in 8..16 {
                raster_bytes[y * 16 + x] = 255;
            }
        }
        let mask_item = LayerMaskItem {
            enabled: true,
            inverted: false,
            op: crate::MaskCombineOp::Add,
            shape: MaskShape::from_raster_u8(16, 16, &raster_bytes),
            feather: 0.0,
            source: None,
        };

        // Pre-decoded raster mask matches point evaluator identically.
        let prepared = PreparedLayerMasks::prepare(std::slice::from_ref(&mask_item), false);
        for (u, v) in [(0.1, 0.5), (0.5, 0.5), (0.9, 0.5)] {
            let a = prepared.evaluate(u, v, 0.5);
            let b =
                evaluate_creative_layer_mask(std::slice::from_ref(&mask_item), false, u, v, 0.5);
            assert!((a - b).abs() < 1e-6);
        }

        // Pre-tonemap Blend-If gates dark pixels when black_lo/black_hi exclude shadows.
        let mut dark_lin = vec![[0.02_f32, 0.02, 0.02]; (w * h) as usize];
        dark_lin[(h as usize / 2) * w as usize + (w as usize / 2)] = [5.0, 4.0, 3.0];
        let mut hal_gated = CreativeLayer::new(
            "hal",
            "Halation",
            CreativeLayerKind::Halation {
                amount: 1.0,
                threshold: 1.0,
                radius: 0.7,
                scatter: 0.6,
                red_shift: 0.7,
                tint: [1.0, 0.3, 0.1],
            },
        );
        hal_gated.blend_if_underlying = Some(BlendIfRange::new(0.25, 0.35, 1.0, 1.0));
        let mut gated_buf = dark_lin.clone();
        evaluate_creative_pre_tonemap_cpu(&mut gated_buf, w, h, &[hal_gated], 1);
        // Nearby dark pixel (luma_reinhard ~= 0.02 < 0.25) must receive ZERO halation glow.
        let near = (h as usize / 2) * w as usize + (w as usize / 2) + 2;
        assert!((gated_buf[near][0] - 0.02).abs() < 1e-6);

        // Row-chunked post-tonemap evaluation matches full-frame evaluation bit-for-bit.
        let mut grain_layer = CreativeLayer::new(
            "g",
            "Grain",
            CreativeLayerKind::AnalogGrain {
                amount: 0.35,
                size: 0.4,
                roughness: 0.5,
                color_chroma: 0.2,
                shadow_weight: 0.5,
                highlight_rolloff: 0.5,
            },
        );
        grain_layer.masks.push(mask_item);
        let bank = TextureBank::new();
        let base_srgb = vec![[0.45_f32, 0.42, 0.38]; (w * h) as usize];
        let mut full = base_srgb.clone();
        evaluate_creative_post_tonemap_cpu(
            &mut full,
            w,
            h,
            std::slice::from_ref(&grain_layer),
            77,
            &bank,
            None,
        );

        let mut chunked = base_srgb;
        let stack =
            PreparedPostCreativeStack::prepare(std::slice::from_ref(&grain_layer), 77, &bank, None);
        let rows_per_chunk = 12usize;
        for (chunk_idx, chunk) in chunked.chunks_mut(w as usize * rows_per_chunk).enumerate() {
            stack.evaluate_rows(chunk, w, h, (chunk_idx * rows_per_chunk) as u32);
        }
        assert_eq!(full, chunked);
    }
}
