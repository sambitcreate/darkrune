//! Shared creative pipeline mathematics, bit-exact integer PRNGs, Adobe Special-8
//! blend modes, 5-level Karis spatial pyramid, procedural analog generators, and
//! complete CPU creative stack evaluation matching future WGSL shaders 1:1.

use std::path::Path;
use std::sync::Arc;

use crate::creative::{
    BlendIfRange, BlendMode, BorderStyle, CreativeLayer, CreativeLayerKind, CreativeStage,
    GradientStop, HalftonePattern, LightLeakStyle, MAX_CREATIVE_LAYERS, MAX_TEXTURE_PASSES,
    TexturePassSpec, TextureStackMode,
};
use crate::layers::{LayerMaskItem, MaskShape, evaluate_spatial_mask_shape, luma_range_mask};
use crate::profile_io::resolve_profile_lut;
use crate::profiles::ProfileLut3D;
use crate::textures::{TextureBank, TextureTile, sample_tile_repeat_bilinear};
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
    pub scale: f32,
    pub rot_90: u8,
    pub flip_x: bool,
    pub flip_y: bool,
    pub angle_rad: f32,
}

/// Derives a deterministic UV transform for a texture pass.
///
/// When `randomize` is `true`, derives UV phase offset, dihedral orientation (0/90/180/270 + flip),
/// and subtle `±8%` micro-scale jitter from `(look_seed, layer_seed, pass_index)`.
/// When `force_orthogonal` is `true` and `pass_index % 2 == 1`, guarantees a 90° cross-weave
/// relative to even passes so fibers never self-align into moiré.
pub fn derive_pass_uv_transform(
    look_seed: u64,
    layer_seed: u64,
    pass_index: u32,
    base_scale: f32,
    base_rot_deg: f32,
    randomize: bool,
    force_orthogonal: bool,
) -> PassUvTransform {
    let s = base_scale.clamp(0.25, 8.0);
    if !randomize {
        let extra_rot = if force_orthogonal && (pass_index % 2 == 1) {
            1
        } else {
            0
        };
        return PassUvTransform {
            offset: [0.0, 0.0],
            scale: s,
            rot_90: extra_rot,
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
    let mut rot_90 = (h3 & 3) as u8;
    if force_orthogonal {
        // Keep even passes horizontal-family (0 or 2) and odd passes vertical-family (1 or 3).
        let parity = (pass_index & 1) as u8;
        rot_90 = (rot_90 & 2) | parity;
    }
    let flip_x = ((h3 >> 2) & 1) != 0;
    let flip_y = ((h3 >> 3) & 1) != 0;

    PassUvTransform {
        offset: [ox, oy],
        scale: (s * jitter).clamp(0.2, 10.0),
        rot_90,
        flip_x,
        flip_y,
        angle_rad: base_rot_deg.to_radians(),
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
#[allow(clippy::too_many_arguments)]
pub fn resolve_texture_stack_passes(
    texture_id: &str,
    secondary_texture_id: Option<&str>,
    mode: &TextureStackMode,
    pass_count: u8,
    scale: f32,
    contrast: f32,
    layer_fill_opacity: f32,
) -> Vec<TexturePassSpec> {
    let count = (pass_count as usize).clamp(1, MAX_TEXTURE_PASSES);
    let primary = texture_id.to_owned();
    let secondary = secondary_texture_id
        .map(str::to_owned)
        .unwrap_or_else(|| primary.clone());

    match mode {
        TextureStackMode::Custom { passes } => passes
            .iter()
            .take(MAX_TEXTURE_PASSES)
            .map(TexturePassSpec::sanitized)
            .collect(),
        TextureStackMode::Single => vec![TexturePassSpec {
            texture_id: primary,
            blend_mode: BlendMode::Screen,
            opacity: 1.0,
            fill_opacity: layer_fill_opacity,
            scale,
            rotation_deg: 0.0,
            flip_x: false,
            flip_y: false,
            invert: false,
            contrast,
            exposure_bias: 0.0,
        }],
        TextureStackMode::SoftWeave => {
            let mut out = Vec::with_capacity(count.min(2));
            out.push(TexturePassSpec {
                texture_id: primary,
                blend_mode: BlendMode::SoftLight,
                opacity: 0.72,
                fill_opacity: 1.0,
                scale,
                rotation_deg: 0.0,
                flip_x: false,
                flip_y: false,
                invert: false,
                contrast,
                exposure_bias: 0.0,
            });
            if count >= 2 {
                out.push(TexturePassSpec {
                    texture_id: secondary,
                    blend_mode: BlendMode::SoftLight,
                    opacity: 0.55,
                    fill_opacity: 1.0,
                    scale: scale * 1.15,
                    rotation_deg: 90.0,
                    flip_x: true,
                    flip_y: false,
                    invert: false,
                    contrast,
                    exposure_bias: 0.0,
                });
            }
            out
        }
        TextureStackMode::PaperBurn => {
            let mut out = Vec::with_capacity(count.min(3));
            out.push(TexturePassSpec {
                texture_id: primary.clone(),
                blend_mode: BlendMode::Screen,
                opacity: 0.55,
                fill_opacity: 1.0,
                scale,
                rotation_deg: 0.0,
                flip_x: false,
                flip_y: false,
                invert: false,
                contrast,
                exposure_bias: -0.05,
            });
            if count >= 2 {
                out.push(TexturePassSpec {
                    texture_id: secondary,
                    blend_mode: BlendMode::ColorBurn,
                    opacity: 0.85,
                    fill_opacity: (layer_fill_opacity * 0.42).clamp(0.05, 1.0),
                    scale: scale * 1.12,
                    rotation_deg: 90.0,
                    flip_x: true,
                    flip_y: false,
                    invert: false,
                    contrast: (contrast + 0.15).clamp(-1.0, 1.0),
                    exposure_bias: 0.12,
                });
            }
            if count >= 3 {
                out.push(TexturePassSpec {
                    texture_id: primary,
                    blend_mode: BlendMode::SoftLight,
                    opacity: 0.35,
                    fill_opacity: 1.0,
                    scale: scale * 1.45,
                    rotation_deg: 180.0,
                    flip_x: false,
                    flip_y: true,
                    invert: false,
                    contrast,
                    exposure_bias: 0.0,
                });
            }
            out
        }
        TextureStackMode::ScreenDiff => {
            // Coupled PSB multi-angle Screen (x1..3) + cross-rotated Special-8 Difference pass.
            let mut out = Vec::with_capacity(count);
            let screen_passes = count.saturating_sub(1).max(1);
            for i in 0..screen_passes {
                out.push(TexturePassSpec {
                    texture_id: primary.clone(),
                    blend_mode: BlendMode::Screen,
                    opacity: (0.72 / (1.0 + 0.35 * i as f32)).clamp(0.2, 0.85),
                    fill_opacity: 1.0,
                    scale: scale * (1.0 + 0.22 * i as f32),
                    rotation_deg: (i as f32) * 90.0,
                    flip_x: (i & 1) != 0,
                    flip_y: (i & 2) != 0,
                    invert: false,
                    contrast,
                    exposure_bias: 0.0,
                });
            }
            if count >= 2 {
                out.push(TexturePassSpec {
                    texture_id: secondary,
                    blend_mode: BlendMode::Difference,
                    opacity: 0.90,
                    fill_opacity: (layer_fill_opacity * 0.28).clamp(0.04, 0.85),
                    scale: scale * 1.18,
                    rotation_deg: 90.0,
                    flip_x: true,
                    flip_y: true,
                    invert: false,
                    contrast: (contrast + 0.10).clamp(-1.0, 1.0),
                    exposure_bias: 0.0,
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

/// Resolution-independent multi-octave organic film grain centered around `0.5`
/// (zero mean bias for SoftLight / Overlay compositing).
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
    // Size in [0, 1] maps cell frequency from 720 (ultra-fine) to 180 (coarse 3200 ISO).
    let freq = 720.0 - size.clamp(0.0, 1.0) * 540.0;
    let rough = roughness.clamp(0.0, 1.0);
    let chroma = color_chroma.clamp(0.0, 1.0);

    let g_coarse = value_noise_2d_u32(p[0] * freq, p[1] * freq, seed) - 0.5;
    let g_fine = value_noise_2d_u32(
        p[0] * freq * 2.03,
        p[1] * freq * 2.03,
        seed.wrapping_add(17),
    ) - 0.5;
    let luma_grain = g_coarse * (0.65 - 0.25 * rough) + g_fine * (0.35 + 0.35 * rough);

    if chroma <= 1e-4 {
        let v = (0.5 + luma_grain).clamp(0.0, 1.0);
        return [v, v, v];
    }

    let cr = value_noise_2d_u32(
        p[0] * freq * 0.85,
        p[1] * freq * 0.85,
        seed.wrapping_add(101),
    ) - 0.5;
    let cg = value_noise_2d_u32(
        p[0] * freq * 0.85,
        p[1] * freq * 0.85,
        seed.wrapping_add(211),
    ) - 0.5;
    let cb = value_noise_2d_u32(
        p[0] * freq * 0.85,
        p[1] * freq * 0.85,
        seed.wrapping_add(307),
    ) - 0.5;

    [
        (0.5 + luma_grain + cr * chroma * 0.55).clamp(0.0, 1.0),
        (0.5 + luma_grain + cg * chroma * 0.55).clamp(0.0, 1.0),
        (0.5 + luma_grain + cb * chroma * 0.55).clamp(0.0, 1.0),
    ]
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
    let p = short_edge_coords(uv, width, height);
    let (sa, ca) = angle_deg.to_radians().sin_cos();
    let rx = (p[0] * ca - p[1] * sa) * frequency;
    let ry = (p[0] * sa + p[1] * ca) * frequency;

    let screen = match pattern {
        HalftonePattern::Dot => {
            let fx = rx - rx.floor() - 0.5;
            let fy = ry - ry.floor() - 0.5;
            // Smooth radial cell function in [0, 1]
            let r = (fx * fx + fy * fy).sqrt() * std::f32::consts::SQRT_2;
            (1.0 - r).clamp(0.0, 1.0)
        }
        HalftonePattern::Line => {
            let fy = (ry - ry.floor() - 0.5).abs() * 2.0;
            (1.0 - fy).clamp(0.0, 1.0)
        }
        HalftonePattern::Crosshatch => {
            let a = (rx - rx.floor() - 0.5).abs() * 2.0;
            let b = (ry - ry.floor() - 0.5).abs() * 2.0;
            (1.0 - a.min(b)).clamp(0.0, 1.0)
        }
    };

    let target = (luma - dot_gain * 0.35).clamp(0.0, 1.0);
    let softness = (0.35 - contrast.clamp(0.0, 1.0) * 0.31).max(0.02);
    let edge0 = (screen - softness).clamp(0.0, 1.0);
    let edge1 = (screen + softness).clamp(edge0 + 1e-4, 1.0);
    let t = ((target - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Non-tiling procedural sparse SDF dust specks, curved emulsion hairs, and micro-scratches.
/// Returns artifact intensity in `0.0..=1.0`.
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
    let sz = size.clamp(0.1, 2.0);
    let mut acc = 0.0_f32;

    // 1. Sparse dust specks on a 24-cell short-edge grid (never tiles across the frame).
    if dust_density > 1e-4 {
        let grid = 24.0_f32;
        let gx = (p[0] * grid).floor() as i32;
        let gy = (p[1] * grid).floor() as i32;
        let fx = p[0] * grid - gx as f32;
        let fy = p[1] * grid - gy as f32;

        let h0 = hash_u32_2d(gx as u32, gy as u32, seed);
        if hash_u32_to_f32(h0) < dust_density * 0.38 {
            let h1 = pcg_hash_u32(h0 ^ 0x1357_9BDF);
            let h2 = pcg_hash_u32(h1 ^ 0x2468_ACE0);
            let cx = 0.15 + 0.70 * hash_u32_to_f32(h1);
            let cy = 0.15 + 0.70 * hash_u32_to_f32(h2);
            let rad = (0.025 + 0.055 * hash_u32_to_f32(pcg_hash_u32(h2))) * sz;
            let dx = fx - cx;
            let dy = fy - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist < rad {
                let fall = 1.0 - dist / rad;
                acc = acc.max(fall * fall);
            }
        }
    }

    // 2. Curved emulsion hairs on an 8-cell grid using segment distance.
    if hair_density > 1e-4 {
        let grid = 8.0_f32;
        let gx = (p[0] * grid).floor() as i32;
        let gy = (p[1] * grid).floor() as i32;
        let fx = p[0] * grid - gx as f32;
        let fy = p[1] * grid - gy as f32;

        let h0 = hash_u32_2d(gx as u32, gy as u32, seed.wrapping_add(701));
        if hash_u32_to_f32(h0) < hair_density * 0.25 {
            let h1 = pcg_hash_u32(h0 ^ 0x9E37_79B9);
            let h2 = pcg_hash_u32(h1 ^ 0x85EB_CA6B);
            let h3 = pcg_hash_u32(h2 ^ 0xC2B2_AE35);
            let ax = 0.1 + 0.8 * hash_u32_to_f32(h1);
            let ay = 0.1 + 0.8 * hash_u32_to_f32(h2);
            let ang = hash_u32_to_f32(h3) * std::f32::consts::TAU;
            let len = (0.18 + 0.30 * hash_u32_to_f32(pcg_hash_u32(h3))) * sz.min(1.4);
            let bx = ax + ang.cos() * len;
            let by = ay + ang.sin() * len;

            // Curve slightly orthogonal to segment midpoint
            let vx = bx - ax;
            let vy = by - ay;
            let denom = (vx * vx + vy * vy).max(1e-6);
            let t = (((fx - ax) * vx + (fy - ay) * vy) / denom).clamp(0.0, 1.0);
            let bend = (t * (1.0 - t)) * 0.16 * (hash_u32_to_f32(h0 ^ h3) - 0.5);
            let px = ax + vx * t - vy * bend;
            let py = ay + vy * t + vx * bend;
            let dist = ((fx - px) * (fx - px) + (fy - py) * (fy - py)).sqrt();
            let thickness = 0.012 * sz;
            if dist < thickness {
                let taper = (t * (1.0 - t) * 4.0).clamp(0.0, 1.0);
                acc = acc.max((1.0 - dist / thickness) * taper * 0.85);
            }
        }
    }

    // 3. Sparse vertical/diagonal film transport scratches.
    if scratch_density > 1e-4 {
        let cols = 48.0_f32;
        let col = (p[0] * cols).floor() as i32;
        let fx = p[0] * cols - col as f32;
        let h0 = pcg_hash_u32((col as u32) ^ seed.wrapping_mul(31).wrapping_add(1337));
        if hash_u32_to_f32(h0) < scratch_density * 0.22 {
            let cx = 0.2 + 0.6 * hash_u32_to_f32(pcg_hash_u32(h0));
            let wobble =
                (value_noise_2d_u32(col as f32, p[1] * 6.0, seed.wrapping_add(99)) - 0.5) * 0.12;
            let dist = (fx - (cx + wobble)).abs();
            let width_px = 0.055 * sz;
            if dist < width_px {
                let seg_mask =
                    value_noise_2d_u32(col as f32 * 3.1, p[1] * 3.5, seed.wrapping_add(409));
                if seg_mask > 0.35 {
                    let s_val = (1.0 - dist / width_px) * ((seg_mask - 0.35) / 0.65);
                    acc = acc.max(s_val * 0.78);
                }
            }
        }
    }

    acc.clamp(0.0, 1.0)
}

/// Non-tiling procedural film-back light leak returning additive/screen RGB in `[0, 1]`.
#[allow(clippy::too_many_arguments)]
pub fn eval_procedural_light_leak(
    uv: [f32; 2],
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
    let dx = uv[0] - position[0];
    let dy = uv[1] - position[1];
    let rx = dx * ca - dy * sa;
    let ry = dx * sa + dy * ca;

    // Subtle organic wave distortion from integer value noise (no tiling).
    let organic = value_noise_2d_u32(uv[0] * 3.2, uv[1] * 3.2, seed) * 0.25 + 0.875;

    let (intensity, grad_t) = match style {
        LightLeakStyle::CornerGlow => {
            let dist = (rx * rx + (ry * 0.75) * (ry * 0.75)).sqrt();
            let g = (-(dist * dist) / (sp * sp * 0.42).max(1e-4)).exp();
            (g * organic, (dist / sp.max(0.1)).clamp(0.0, 1.0))
        }
        LightLeakStyle::EdgeStreak => {
            let band = (-(rx * rx) / (sp * sp * 0.14).max(1e-4)).exp();
            let along = (-(ry * ry) / (sp * sp * 1.4).max(1e-4)).exp();
            let g = band * (0.35 + 0.65 * along);
            (g * organic, ((ry + 0.5) * 0.5).clamp(0.0, 1.0))
        }
        LightLeakStyle::DualEdge => {
            let left = (-uv[0] * uv[0] / (sp * sp * 0.16).max(1e-4)).exp();
            let right = (-(1.0 - uv[0]) * (1.0 - uv[0]) / (sp * sp * 0.12).max(1e-4)).exp();
            let g = (left + 0.7 * right).min(1.0);
            (g * organic, uv[0].clamp(0.0, 1.0))
        }
        LightLeakStyle::BurnStrip => {
            let strip = (-(rx * rx) / (sp * sp * 0.06).max(1e-4)).exp();
            let flicker = value_noise_2d_u32(uv[0] * 9.0, uv[1] * 2.5, seed.wrapping_add(59));
            let g = strip * (0.5 + 0.5 * flicker);
            (g, (rx.abs() / (sp * 0.4).max(0.05)).clamp(0.0, 1.0))
        }
    };

    let t = grad_t.clamp(0.0, 1.0);
    [
        ((color_a[0] + (color_b[0] - color_a[0]) * t) * intensity).clamp(0.0, 1.0),
        ((color_a[1] + (color_b[1] - color_a[1]) * t) * intensity).clamp(0.0, 1.0),
        ((color_a[2] + (color_b[2] - color_a[2]) * t) * intensity).clamp(0.0, 1.0),
    ]
}

/// Evaluates a physical border/frame at `uv`, returning `(border_coverage, inner_shadow_mul)`.
/// `border_coverage == 1.0` inside the paper/rebate border, `0.0` inside the photo window.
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
) -> (f32, f32) {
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

    // Organic edge roughness for DeckledPaper or FilmRebate in short-edge units.
    let rough_amp = match style {
        BorderStyle::DeckledPaper => roughness * 0.016,
        BorderStyle::FilmRebate => roughness * 0.004,
        _ => roughness * 0.002,
    };
    let edge_jitter = if rough_amp > 1e-5 {
        let p = [px - 0.5 * span_x, py - 0.5 * span_y];
        let n1 = value_noise_2d_u32(p[0] * 36.0, p[1] * 36.0, seed) - 0.5;
        let n2 = value_noise_2d_u32(p[0] * 96.0, p[1] * 96.0, seed.wrapping_add(47)) - 0.5;
        (0.7 * n1 + 0.3 * n2) * rough_amp
    } else {
        0.0
    };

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
    let sd = outside + inside - r + edge_jitter;

    let aa = (1.2 / short).max(0.0012);
    let mut border_cov = ((sd + aa * 0.5) / aa).clamp(0.0, 1.0);

    // Subtle 35mm sprocket cutouts inside FilmRebate top/bottom margins at constant physical pitch.
    if style == BorderStyle::FilmRebate && border_cov > 0.5 {
        let in_top_band = py > top * 0.22 && py < top * 0.78;
        let in_bot_band = py > span_y - bottom * 0.78 && py < span_y - bottom * 0.22;
        if in_top_band || in_bot_band {
            let phase = (px * 10.0).fract();
            if phase > 0.22 && phase < 0.78 {
                // Slightly brighten sprocket hole cutout hint
                border_cov = 0.82;
            }
        }
    }

    // Soft inner shadow just inside the photo window (short-edge units).
    let shadow_mul = if inner_shadow > 1e-4 && sd < 0.0 {
        let dist_in = -sd;
        let band = 0.018;
        let t = (dist_in / band).clamp(0.0, 1.0);
        1.0 - inner_shadow * 0.35 * (1.0 - t) * (1.0 - t)
    } else {
        1.0
    };

    (border_cov, shadow_mul)
}

// ── 5-Level Karis Downsample + 9-Tap Tent Upsample CPU Spatial Pyramid ──────

/// Canonical reference long-edge resolution for the 5-level optical spatial pyramid
/// (`1024 -> 512 -> 256 -> 128 -> 64`).
///
/// Anchoring the spatial pyramid to a fixed reference long edge guarantees identical angular
/// halation, optical bloom, and lens-blur radii across 40×40 unit tests, 2048px GUI viewports,
/// and 60MP (`9500×6333`) full-resolution exports. Both CPU (`creative_math.rs`) and GPU
/// (`creative_gpu.rs` / `creative_spatial.wgsl`) share [`spatial_pyramid_dims`],
/// [`spatial_pyramid_level_for_radius`], and [`spatial_pyramid_level_weights`] 1:1.
pub const SPATIAL_PYRAMID_REF_LONG_EDGE: u32 = 1024;

/// Computes the exact level-0 pyramid dimensions `(pyr_w, pyr_h)` for an image of `(width, height)`.
///
/// - When `max(width, height) <= SPATIAL_PYRAMID_REF_LONG_EDGE`, returns `(width.max(1), height.max(1))`.
/// - When `max(width, height) > SPATIAL_PYRAMID_REF_LONG_EDGE`, scales down to fit within
///   `SPATIAL_PYRAMID_REF_LONG_EDGE` while preserving exact aspect ratio.
pub fn spatial_pyramid_dims(width: u32, height: u32) -> (u32, u32) {
    let w = width.max(1);
    let h = height.max(1);
    let long = w.max(h);
    if long <= SPATIAL_PYRAMID_REF_LONG_EDGE {
        return (w, h);
    }
    if w >= h {
        let ph = ((f64::from(h) * f64::from(SPATIAL_PYRAMID_REF_LONG_EDGE)) / f64::from(w))
            .round()
            .max(1.0) as u32;
        (SPATIAL_PYRAMID_REF_LONG_EDGE, ph)
    } else {
        let pw = ((f64::from(w) * f64::from(SPATIAL_PYRAMID_REF_LONG_EDGE)) / f64::from(h))
            .round()
            .max(1.0) as u32;
        (pw, SPATIAL_PYRAMID_REF_LONG_EDGE)
    }
}

/// Computes the effective continuous pyramid mip level in `0.0..=4.0` for `radius` (`0.05..=2.0`)
/// given level-0 pyramid dimensions `(pyr_w, pyr_h)`.
///
/// At reference resolution (`max(pyr_w, pyr_h) == 1024`), `shift = 0.0` and `radius` maps across
/// levels `1.0..=4.0` (`512..=64` px). For smaller inputs (`max(pyr_w, pyr_h) < 1024`),
/// `shift = log2(1024 / max(pyr_w, pyr_h))` shifts the lookup down toward level `0` so angular
/// blur radii stay constant as a fraction of the image edge.
pub fn spatial_pyramid_level_for_radius(radius: f32, pyr_w: u32, pyr_h: u32) -> f32 {
    let r = radius.clamp(0.05, 2.0);
    let long = pyr_w.max(pyr_h).max(1) as f32;
    let shift = (SPATIAL_PYRAMID_REF_LONG_EDGE as f32 / long)
        .max(1.0)
        .log2();
    let ref_level = 1.0 + ((r - 0.05) / 1.95) * 3.0;
    (ref_level - shift).clamp(0.0, 4.0)
}

/// Computes the 5-level tent-blur blending weights `[w0, w1, w2, w3, w4]` for levels `0..=4`
/// of a pyramid whose level 0 has dimensions `(pyr_w, pyr_h)`.
///
/// - When `max(pyr_w, pyr_h) == SPATIAL_PYRAMID_REF_LONG_EDGE` (`1024`), `shift == 0.0`,
///   `w0 == 0.0`, and `w1..=w4` blend the `512 / 256 / 128 / 64` px mip levels.
/// - When `max(pyr_w, pyr_h) < 1024`, each reference level `k ∈ 1..=4` is shifted by
///   `-log2(1024 / long)` and linearly distributed across adjacent levels in `0..=4` so the
///   physical angular blur footprint remains resolution-independent.
pub fn spatial_pyramid_level_weights(radius: f32, pyr_w: u32, pyr_h: u32) -> [f32; 5] {
    let r = radius.clamp(0.05, 2.0);
    let ref_weights = [
        (1.0 - (r - 0.25).abs() * 0.6).clamp(0.15, 1.0),
        0.5 + 0.5 * (r * 1.1).min(1.0),
        (r * 0.85).clamp(0.05, 1.0),
        ((r - 0.2) * 0.95).clamp(0.0, 1.0),
    ];
    let long = pyr_w.max(pyr_h).max(1) as f32;
    let shift = (SPATIAL_PYRAMID_REF_LONG_EDGE as f32 / long)
        .max(1.0)
        .log2();

    let mut out = [0.0_f32; 5];
    for (i, &w) in ref_weights.iter().enumerate() {
        if w <= 1e-5 {
            continue;
        }
        let target = ((i + 1) as f32 - shift).clamp(0.0, 4.0);
        let lo = target.floor() as usize;
        let hi = (lo + 1).min(4);
        let frac = target - lo as f32;
        out[lo] += w * (1.0 - frac);
        out[hi] += w * frac;
    }
    out
}

/// Single mip level inside [`SpatialPyramidCpu`].
#[derive(Clone, Debug)]
pub struct PyramidLevelCpu {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[f32; 3]>,
}

/// 5-level HDR linear spatial pyramid anchored to [`SPATIAL_PYRAMID_REF_LONG_EDGE`] (`1024`)
/// built with Karis luminance-weighted downsampling (eliminating sub-pixel specular fireflies)
/// matching the WGSL Pass 2 pyramid 1:1.
#[derive(Clone, Debug)]
pub struct SpatialPyramidCpu {
    pub levels: Vec<PyramidLevelCpu>,
}

#[inline]
fn sample_level_clamped(level: &PyramidLevelCpu, x: i32, y: i32) -> [f32; 3] {
    let cx = x.clamp(0, level.width as i32 - 1) as usize;
    let cy = y.clamp(0, level.height as i32 - 1) as usize;
    level.pixels[cy * level.width as usize + cx]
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

/// Builds a 5-level Karis-weighted spatial pyramid directly from a per-source-pixel extractor,
/// box-averaging into [`spatial_pyramid_dims(width, height)`] so 60MP exports never allocate a
/// full-resolution intermediate bright buffer and always match the `1024px` reference pyramid.
fn build_spatial_pyramid_from_fn<F>(
    src: &[[f32; 3]],
    width: u32,
    height: u32,
    use_karis_first_mip: bool,
    mut extract: F,
) -> SpatialPyramidCpu
where
    F: FnMut([f32; 3]) -> [f32; 3],
{
    let sw = width.max(1) as usize;
    let sh = height.max(1) as usize;
    let (pw, ph) = spatial_pyramid_dims(width, height);
    let pw_u = pw as usize;
    let ph_u = ph as usize;

    let base_pixels = if pw_u == sw && ph_u == sh {
        src.iter().take(sw * sh).map(|&px| extract(px)).collect()
    } else {
        // Energy-conserving area/box downsample directly into `(pw, ph)` in O(sw * sh).
        let mut accum = vec![[0.0_f64; 3]; pw_u * ph_u];
        let mut counts = vec![0u32; pw_u * ph_u];
        for sy in 0..sh {
            let dy = (sy * ph_u) / sh;
            let src_row = sy * sw;
            let dst_row = dy * pw_u;
            for sx in 0..sw {
                let dx = (sx * pw_u) / sw;
                let c = extract(src[src_row + sx]);
                let di = dst_row + dx;
                accum[di][0] += f64::from(c[0]);
                accum[di][1] += f64::from(c[1]);
                accum[di][2] += f64::from(c[2]);
                counts[di] += 1;
            }
        }
        accum
            .into_iter()
            .zip(counts)
            .map(|(sum, cnt)| {
                if cnt > 0 {
                    let inv = 1.0 / f64::from(cnt);
                    [
                        (sum[0] * inv) as f32,
                        (sum[1] * inv) as f32,
                        (sum[2] * inv) as f32,
                    ]
                } else {
                    [0.0; 3]
                }
            })
            .collect()
    };

    let mut levels = Vec::with_capacity(5);
    levels.push(PyramidLevelCpu {
        width: pw,
        height: ph,
        pixels: base_pixels,
    });

    for mip in 1..5 {
        let prev = &levels[mip - 1];
        let nw = prev.width.div_ceil(2).max(1);
        let nh = prev.height.div_ceil(2).max(1);
        let mut next = vec![[0.0_f32; 3]; (nw as usize) * (nh as usize)];
        let karis = use_karis_first_mip && mip == 1;

        for y in 0..nh as i32 {
            for x in 0..nw as i32 {
                let sx = x * 2;
                let sy = y * 2;
                // 3x3 weighted box / Karis downsample matching CoD/Jimenez 2014 anti-firefly filter.
                let mut sum = [0.0_f32; 3];
                let mut w_sum = 0.0_f32;
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let base_w = match (dx == 0, dy == 0) {
                            (true, true) => 4.0_f32,
                            (true, false) | (false, true) => 2.0_f32,
                            (false, false) => 1.0_f32,
                        };
                        let c = sample_level_clamped(prev, sx + dx, sy + dy);
                        let kw = if karis {
                            let peak = c[0].max(c[1]).max(c[2]).max(0.0);
                            base_w / (1.0 + peak)
                        } else {
                            base_w
                        };
                        sum[0] += c[0] * kw;
                        sum[1] += c[1] * kw;
                        sum[2] += c[2] * kw;
                        w_sum += kw;
                    }
                }
                let inv = if w_sum > 1e-6 { 1.0 / w_sum } else { 0.0 };
                next[(y as usize) * (nw as usize) + (x as usize)] =
                    [sum[0] * inv, sum[1] * inv, sum[2] * inv];
            }
        }
        levels.push(PyramidLevelCpu {
            width: nw,
            height: nh,
            pixels: next,
        });
    }

    SpatialPyramidCpu { levels }
}

/// Builds a 5-level (level 0 anchored to [`SPATIAL_PYRAMID_REF_LONG_EDGE`] + 4 downsampled mips)
/// Karis-weighted spatial pyramid from linear RGB.
pub fn build_spatial_pyramid_cpu(
    src: &[[f32; 3]],
    width: u32,
    height: u32,
    use_karis_first_mip: bool,
) -> SpatialPyramidCpu {
    build_spatial_pyramid_from_fn(src, width, height, use_karis_first_mip, |px| px)
}

/// 9-tap tent upsample of a pyramid onto normalized `(u, v)`, blended across levels `0..=4`
/// using [`spatial_pyramid_level_weights`] for resolution-independent angular radius.
pub fn sample_pyramid_tent_blur(
    pyramid: &SpatialPyramidCpu,
    u: f32,
    v: f32,
    radius: f32,
) -> [f32; 3] {
    let Some(lvl0) = pyramid.levels.first() else {
        return [0.0; 3];
    };
    let weights = spatial_pyramid_level_weights(radius, lvl0.width, lvl0.height);
    let mut sum = [0.0_f32; 3];
    let mut w_tot = 0.0_f32;
    for (lvl_idx, &w) in weights.iter().enumerate() {
        if lvl_idx >= pyramid.levels.len() || w <= 1e-4 {
            continue;
        }
        let lvl = &pyramid.levels[lvl_idx];
        let du = 1.0 / lvl.width.max(1) as f32;
        let dv = 1.0 / lvl.height.max(1) as f32;
        // 9-tap tent filter (1/16 corners, 2/16 edges, 4/16 center)
        let mut tent = [0.0_f32; 3];
        for (oy, ky) in [(-dv, 1.0_f32), (0.0, 2.0), (dv, 1.0)] {
            for (ox, kx) in [(-du, 1.0_f32), (0.0, 2.0), (du, 1.0)] {
                let k = kx * ky * (1.0 / 16.0);
                let s = sample_pyramid_level_bilinear(lvl, u + ox, v + oy);
                tent[0] += s[0] * k;
                tent[1] += s[1] * k;
                tent[2] += s[2] * k;
            }
        }
        sum[0] += tent[0] * w;
        sum[1] += tent[1] * w;
        sum[2] += tent[2] * w;
        w_tot += w;
    }
    if w_tot > 1e-6 {
        [sum[0] / w_tot, sum[1] / w_tot, sum[2] / w_tot]
    } else {
        [0.0; 3]
    }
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
    Halation {
        pyr: SpatialPyramidCpu,
        radius: f32,
        gain: f32,
        tint: [f32; 3],
    },
    Bloom {
        pyr: SpatialPyramidCpu,
        radius: f32,
        gain: f32,
        tint: [f32; 3],
        contrast_preserve: f32,
    },
    LensBlur {
        pyr: SpatialPyramidCpu,
        amount: f32,
        focus_center: [f32; 2],
        focus_radius: f32,
        feather: f32,
        sin_tilt: f32,
        cos_tilt: f32,
        linear_band: bool,
        op: f32,
    },
    ChromaticDispersion {
        snapshot: PyramidLevelCpu,
        max_shift: f32,
        radial_falloff: f32,
        angle_deg: f32,
        sin_angle: f32,
        cos_angle: f32,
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
    pub fn prepare(
        layer: &CreativeLayer,
        linear_buf: &[[f32; 3]],
        width: u32,
        height: u32,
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
                let thresh = threshold.max(0.1);
                let red_sh = *red_shift;
                let pyr = build_spatial_pyramid_from_fn(linear_buf, width, height, true, |px| {
                    let y = 0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2];
                    let knee = thresh * 0.25;
                    let soft = ((y - thresh + knee) / (2.0 * knee).max(1e-4)).clamp(0.0, 1.0);
                    let excess = (y - thresh).max(0.0) + soft * soft * knee * 0.5;
                    if excess > 1e-5 {
                        let scale = excess / y.max(1e-4);
                        [
                            px[0] * scale * (1.0 + 0.8 * red_sh),
                            px[1] * scale * (0.45 + 0.35 * (1.0 - red_sh)),
                            px[2] * scale * 0.15,
                        ]
                    } else {
                        [0.0; 3]
                    }
                });
                PreparedPreKind::Halation {
                    pyr,
                    radius: *radius,
                    gain: *amount * op * (0.65 + 0.7 * scatter),
                    tint: *tint,
                }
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
                let thresh = threshold.max(0.05);
                let pyr = build_spatial_pyramid_from_fn(linear_buf, width, height, true, |px| {
                    let y = 0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2];
                    let knee = thresh * 0.35;
                    let soft = ((y - thresh + knee) / (2.0 * knee).max(1e-4)).clamp(0.0, 1.0);
                    let excess = (y - thresh).max(0.0) + soft * soft * knee * 0.5;
                    if excess > 1e-5 {
                        let scale = excess / y.max(1e-4);
                        [px[0] * scale, px[1] * scale, px[2] * scale]
                    } else {
                        [0.0; 3]
                    }
                });
                let tint = [
                    1.0 + warmth.max(0.0) * 0.22 - (-warmth).max(0.0) * 0.12,
                    1.0 + warmth * 0.04,
                    1.0 - warmth.max(0.0) * 0.16 + (-warmth).max(0.0) * 0.22,
                ];
                PreparedPreKind::Bloom {
                    pyr,
                    radius: *radius,
                    gain: *amount * op * 0.6,
                    tint,
                    contrast_preserve: *contrast_preserve,
                }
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
                let pyr = build_spatial_pyramid_cpu(&linear_buf[..w * h], width, height, false);
                let (sin_tilt, cos_tilt) = tilt_deg.to_radians().sin_cos();
                PreparedPreKind::LensBlur {
                    pyr,
                    amount: *amount,
                    focus_center: *focus_center,
                    focus_radius: *focus_radius,
                    feather: feather.max(0.02),
                    sin_tilt,
                    cos_tilt,
                    linear_band: *linear_band,
                    op,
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
                let snapshot = PyramidLevelCpu {
                    width,
                    height,
                    pixels: linear_buf[..w * h].to_vec(),
                };
                let (sin_angle, cos_angle) = angle_deg.to_radians().sin_cos();
                PreparedPreKind::ChromaticDispersion {
                    snapshot,
                    max_shift: *amount * 0.012 * op,
                    radial_falloff: *radial_falloff,
                    angle_deg: *angle_deg,
                    sin_angle,
                    cos_angle,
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
            PreparedPreKind::Halation {
                pyr,
                radius,
                gain,
                tint,
            } => {
                for local_y in 0..row_count {
                    let y = y_start as usize + local_y;
                    let v = (y as f32 + 0.5) * inv_h;
                    let row = &mut rows[local_y * w..(local_y + 1) * w];
                    for (x, px_slot) in row.iter_mut().enumerate() {
                        let u = (x as f32 + 0.5) * inv_w;
                        let px = *px_slot;
                        let y_lin = 0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2];
                        let luma_tone = linear_to_srgb(y_lin.clamp(0.0, 1.0));
                        let m = self.masks.evaluate(u, v, luma_tone)
                            * eval_blend_if(self.blend_if, pre_tonemap_blend_if_luma(px));
                        if m <= 1e-5 {
                            continue;
                        }
                        let glow = sample_pyramid_tent_blur(pyr, u, v, *radius);
                        let g = *gain * m;
                        *px_slot = [
                            (px[0] + glow[0] * tint[0] * g).max(0.0),
                            (px[1] + glow[1] * tint[1] * g).max(0.0),
                            (px[2] + glow[2] * tint[2] * g).max(0.0),
                        ];
                    }
                }
            }
            PreparedPreKind::Bloom {
                pyr,
                radius,
                gain,
                tint,
                contrast_preserve,
            } => {
                for local_y in 0..row_count {
                    let y = y_start as usize + local_y;
                    let v = (y as f32 + 0.5) * inv_h;
                    let row = &mut rows[local_y * w..(local_y + 1) * w];
                    for (x, px_slot) in row.iter_mut().enumerate() {
                        let u = (x as f32 + 0.5) * inv_w;
                        let px = *px_slot;
                        let y_lin = 0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2];
                        let m = self
                            .masks
                            .evaluate(u, v, linear_to_srgb(y_lin.clamp(0.0, 1.0)))
                            * eval_blend_if(self.blend_if, pre_tonemap_blend_if_luma(px));
                        if m <= 1e-5 {
                            continue;
                        }
                        let glow = sample_pyramid_tent_blur(pyr, u, v, *radius);
                        let shadow_guard =
                            1.0 - *contrast_preserve * (1.0 - (y_lin * 4.0).clamp(0.0, 1.0));
                        let g = *gain * m * shadow_guard;
                        *px_slot = [
                            (px[0] + glow[0] * tint[0] * g).max(0.0),
                            (px[1] + glow[1] * tint[1] * g).max(0.0),
                            (px[2] + glow[2] * tint[2] * g).max(0.0),
                        ];
                    }
                }
            }
            PreparedPreKind::LensBlur {
                pyr,
                amount,
                focus_center,
                focus_radius,
                feather,
                sin_tilt,
                cos_tilt,
                linear_band,
                op,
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
                        let px = *px_slot;
                        let y_lin = 0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2];
                        let m = self
                            .masks
                            .evaluate(u, v, linear_to_srgb(y_lin.clamp(0.0, 1.0)))
                            * eval_blend_if(self.blend_if, pre_tonemap_blend_if_luma(px));
                        let mix = (smooth * *amount * *op * m).clamp(0.0, 1.0);
                        if mix <= 1e-4 {
                            continue;
                        }
                        let blurred = sample_pyramid_tent_blur(pyr, u, v, 0.4 + 1.4 * mix);
                        *px_slot = [
                            px[0] + (blurred[0] - px[0]) * mix,
                            px[1] + (blurred[1] - px[1]) * mix,
                            px[2] + (blurred[2] - px[2]) * mix,
                        ];
                    }
                }
            }
            PreparedPreKind::ChromaticDispersion {
                snapshot,
                max_shift,
                radial_falloff,
                angle_deg,
                sin_angle,
                cos_angle,
                r_scale,
                b_scale,
            } => {
                let use_angle = angle_deg.abs() > 1e-4;
                for local_y in 0..row_count {
                    let y = y_start as usize + local_y;
                    let v = (y as f32 + 0.5) * inv_h;
                    let dy = v - 0.5;
                    let row = &mut rows[local_y * w..(local_y + 1) * w];
                    for (x, px_slot) in row.iter_mut().enumerate() {
                        let u = (x as f32 + 0.5) * inv_w;
                        let dx = u - 0.5;
                        let r = dx.hypot(dy) * std::f32::consts::SQRT_2;
                        let fall = (1.0 - *radial_falloff) + *radial_falloff * r * r;
                        let dir_x = if use_angle { *cos_angle * 0.5 } else { dx };
                        let dir_y = if use_angle { *sin_angle * 0.5 } else { dy };
                        let px = *px_slot;
                        let y_lin = 0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2];
                        let m = self
                            .masks
                            .evaluate(u, v, linear_to_srgb(y_lin.clamp(0.0, 1.0)))
                            * eval_blend_if(self.blend_if, pre_tonemap_blend_if_luma(px));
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

#[inline]
fn adjust_texture_sample(raw: f32, contrast: f32, exposure_bias: f32, invert: bool) -> f32 {
    let mut v = if invert { 1.0 - raw } else { raw };
    if contrast.abs() > 1e-5 {
        let factor = if contrast >= 0.0 {
            1.0 + contrast * 2.0
        } else {
            1.0 / (1.0 - contrast * 2.0)
        };
        v = ((v - 0.5) * factor + 0.5).clamp(0.0, 1.0);
    }
    (v + exposure_bias).clamp(0.0, 1.0)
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
        g_tile: Option<Arc<TextureTile>>,
        grain_opacity: f32,
        g_xf: PassUvTransform,
        h_tile: Option<Arc<TextureTile>>,
        halftone_opacity: f32,
        h_xf: PassUvTransform,
        p_tile: Option<Arc<TextureTile>>,
        paper_opacity: f32,
        p_xf_a: PassUvTransform,
        p_xf_b: PassUvTransform,
        p_mean: f32,
        orthogonal_weave: bool,
    },
    TextureStack {
        passes: Vec<(TexturePassSpec, Arc<TextureTile>, PassUvTransform)>,
        tint: [f32; 3],
        tint_strength: f32,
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
                    let g_tile = (*grain_opacity > 1e-4)
                        .then(|| textures.resolve(grain_texture_id))
                        .flatten();
                    let h_tile = (*halftone_opacity > 1e-4)
                        .then(|| textures.resolve(halftone_texture_id))
                        .flatten();
                    let p_tile = (*paper_opacity > 1e-4)
                        .then(|| textures.resolve(paper_texture_id))
                        .flatten();
                    let p_mean = p_tile
                        .as_ref()
                        .map(|t| t.mean_u8() * (1.0 / 255.0))
                        .unwrap_or(0.5);
                    PreparedPostKind::BaseSubstrate {
                        g_tile,
                        grain_opacity: *grain_opacity,
                        g_xf: derive_pass_uv_transform(
                            look_seed,
                            layer.seed,
                            0,
                            *scale * 1.6,
                            0.0,
                            true,
                            false,
                        ),
                        h_tile,
                        halftone_opacity: *halftone_opacity,
                        h_xf: derive_pass_uv_transform(
                            look_seed,
                            layer.seed,
                            1,
                            *scale * 1.25,
                            0.0,
                            true,
                            false,
                        ),
                        p_tile,
                        paper_opacity: *paper_opacity,
                        p_xf_a: derive_pass_uv_transform(
                            look_seed,
                            layer.seed,
                            2,
                            *scale,
                            0.0,
                            true,
                            *orthogonal_weave,
                        ),
                        p_xf_b: derive_pass_uv_transform(
                            look_seed,
                            layer.seed,
                            3,
                            *scale * 1.12,
                            0.0,
                            true,
                            *orthogonal_weave,
                        ),
                        p_mean,
                        orthogonal_weave: *orthogonal_weave,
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
                    );
                    let resolved: Vec<_> = passes
                        .into_iter()
                        .enumerate()
                        .filter_map(|(i, spec)| {
                            let tile = textures.resolve(&spec.texture_id)?;
                            let xf = derive_pass_uv_transform(
                                look_seed,
                                layer.seed,
                                i as u32,
                                spec.scale,
                                spec.rotation_deg,
                                *randomize_passes,
                                true,
                            );
                            Some((spec, tile, xf))
                        })
                        .collect();
                    if resolved.is_empty() {
                        continue;
                    }
                    PreparedPostKind::TextureStack {
                        passes: resolved,
                        tint: *tint,
                        tint_strength: tint_strength.clamp(0.0, 1.0),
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
                    g_tile,
                    grain_opacity,
                    g_xf,
                    h_tile,
                    halftone_opacity,
                    h_xf,
                    p_tile,
                    paper_opacity,
                    p_xf_a,
                    p_xf_b,
                    p_mean,
                    orthogonal_weave,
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
                            if let Some(tile) = g_tile {
                                let suv = transform_pass_uv([u, v], width, height, *g_xf);
                                let g = sample_tile_repeat_bilinear(tile, suv[0], suv[1]);
                                cur = blend_rgb(
                                    cur,
                                    [g, g, g],
                                    BlendMode::SoftLight,
                                    *grain_opacity * layer_op * mask,
                                    layer_fill,
                                );
                            }
                            if let Some(tile) = h_tile {
                                let suv = transform_pass_uv([u, v], width, height, *h_xf);
                                let ht = sample_tile_repeat_bilinear(tile, suv[0], suv[1]);
                                cur = blend_rgb(
                                    cur,
                                    [ht, ht, ht],
                                    BlendMode::SoftLight,
                                    *halftone_opacity * layer_op * mask,
                                    layer_fill,
                                );
                            }
                            if let Some(tile) = p_tile {
                                let suv_a = transform_pass_uv([u, v], width, height, *p_xf_a);
                                let mut p = sample_tile_repeat_bilinear(tile, suv_a[0], suv_a[1]);
                                if *orthogonal_weave {
                                    let suv_b = transform_pass_uv([u, v], width, height, *p_xf_b);
                                    let pb = sample_tile_repeat_bilinear(tile, suv_b[0], suv_b[1]);
                                    p = 0.5 * (p + pb);
                                }
                                let centered = (0.5 + (p - *p_mean)).clamp(0.0, 1.0);
                                cur = blend_rgb(
                                    cur,
                                    [centered, centered, centered],
                                    BlendMode::SoftLight,
                                    *paper_opacity * layer_op * mask,
                                    layer_fill,
                                );
                            }
                            *px_slot = cur;
                        }
                    }
                }
                PreparedPostKind::TextureStack {
                    passes,
                    tint,
                    tint_strength,
                } => {
                    let ts = *tint_strength;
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
                            for (spec, tile, xf) in passes {
                                let mut suv = transform_pass_uv([u, v], width, height, *xf);
                                if spec.flip_x {
                                    suv[0] = 1.0 - suv[0];
                                }
                                if spec.flip_y {
                                    suv[1] = 1.0 - suv[1];
                                }
                                let raw = sample_tile_repeat_bilinear(tile, suv[0], suv[1]);
                                let val = adjust_texture_sample(
                                    raw,
                                    spec.contrast,
                                    spec.exposure_bias,
                                    spec.invert,
                                );
                                let tinted = [
                                    val * (1.0 - ts + ts * tint[0]),
                                    val * (1.0 - ts + ts * tint[1]),
                                    val * (1.0 - ts + ts * tint[2]),
                                ];
                                cur = blend_rgb(
                                    cur,
                                    tinted,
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
                            let shaped = raw.powf(gamma);
                            let val = (shaped * *brightness).clamp(0.0, 1.0);
                            *px_slot = blend_rgb(
                                base,
                                [val, val, val],
                                layer.blend_mode,
                                layer_op * mask,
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
                                *style,
                                *position,
                                *angle_deg,
                                *spread,
                                *color_a,
                                *color_b,
                                layer_seed_u32,
                            );
                            let scaled = [
                                (leak[0] * *amount).clamp(0.0, 1.0),
                                (leak[1] * *amount).clamp(0.0, 1.0),
                                (leak[2] * *amount).clamp(0.0, 1.0),
                            ];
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
                            let (cov, shadow_mul) = eval_procedural_border(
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
                            if cov <= 1e-4 && (1.0 - shadow_mul) <= 1e-5 {
                                continue;
                            }
                            let shadowed = [
                                base[0] * shadow_mul,
                                base[1] * shadow_mul,
                                base[2] * shadow_mul,
                            ];
                            let framed = if cov <= 1e-4 {
                                shadowed
                            } else {
                                [
                                    shadowed[0] + (color[0] - shadowed[0]) * cov,
                                    shadowed[1] + (color[1] - shadowed[1]) * cov,
                                    shadowed[2] + (color[2] - shadowed[2]) * cov,
                                ]
                            };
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
        let a = derive_pass_uv_transform(12345, 7, 0, 1.0, 0.0, true, true);
        let b = derive_pass_uv_transform(12345, 7, 1, 1.0, 0.0, true, true);
        assert_eq!(a.rot_90 % 2, 0);
        assert_eq!(b.rot_90 % 2, 1);
        assert_eq!(
            a,
            derive_pass_uv_transform(12345, 7, 0, 1.0, 0.0, true, true)
        );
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
        let (left_in, _) = eval_procedural_border(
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
        let (left_out, _) = eval_procedural_border(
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
        let (top_in, _) = eval_procedural_border(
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
        let (top_out, _) = eval_procedural_border(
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
        assert!(left_in > 0.99 && left_out < 0.01);
        assert!(top_in > 0.99 && top_out < 0.01);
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
