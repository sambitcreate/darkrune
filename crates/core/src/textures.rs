//! Built-in seamless analog texture bank, pure-procedural textures, and safe local user
//! texture loading (`~/.config/darkrune/textures/`).
//!
//! All 14 built-in tiles follow the `BUILTIN_TEXTURE_SIZE` square `R8Unorm` seamless tile contract under
//! `assets/textures/`. When an asset PNG is present at compile time, `build.rs` embeds it
//! directly via `include_bytes!`. When absent (e.g. during parallel development before assets
//! are merged), a deterministic seamless fallback tile of the same size matching the same statistical
//! profile (mean, std, anisotropy) is synthesized in memory.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};

use crate::CoreError;
use crate::creative_math::{hash_u32_2d, hash_u32_to_f32, pcg_hash_u32};
use crate::session::atomic_write_bytes;

include!(concat!(env!("OUT_DIR"), "/embedded_textures.rs"));

/// Canonical edge resolution for built-in and procedural seamless texture tiles.
pub const BUILTIN_TEXTURE_SIZE: u32 = 1024;

/// Maximum width or height accepted for decoded user texture PNGs (`2048×2048`).
pub const MAX_TEXTURE_DIM: u32 = 2048;

/// Maximum raw PNG file size accepted for user textures (`8 MiB`).
pub const MAX_USER_TEXTURE_BYTES: usize = 8 * 1024 * 1024;

/// Prefix for user-imported textures stored under `~/.config/darkrune/textures/`.
pub const USER_TEXTURE_PREFIX: &str = "user:";

/// Prefix for pure-procedural seamless textures generated analytically.
pub const PROCEDURAL_TEXTURE_PREFIX: &str = "proc:";

/// Organizational category for built-in and procedural textures.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextureCategory {
    Paper,
    Fiber,
    Grain,
    Grit,
    BaseSubstrate,
    Procedural,
    User,
}

impl TextureCategory {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Paper => "paper",
            Self::Fiber => "fiber",
            Self::Grain => "grain",
            Self::Grit => "grit",
            Self::BaseSubstrate => "base_substrate",
            Self::Procedural => "procedural",
            Self::User => "user",
        }
    }
}

/// Luminance class guiding blend routing (Screen/Difference vs Soft Light vs Color Burn).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextureLuminanceClass {
    /// Low-mean dark-base tile (mean ~15..65/255): ideal for `Screen` + `Difference` stacks.
    DarkBase,
    /// Midtone substrate tile (mean ~80..120/255): ideal for `Color Burn` / `PaperBurn` / `SoftWeave`.
    Midtone,
    /// Neutral-50% gray tile (mean ~124..132/255): zero-exposure-shift `Soft Light` base foundation.
    Neutral50,
    /// Bright paper highlight tile (mean ~160..210/255): ideal for `Multiply` / `Color Burn` / matte cotton.
    BrightPaper,
}

/// Static descriptor for a built-in or procedural texture tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BuiltinTextureSpec {
    pub id: &'static str,
    pub filename: &'static str,
    pub name: &'static str,
    pub category: TextureCategory,
    pub luma_class: TextureLuminanceClass,
    pub mean_u8: u8,
    pub std_u8: u8,
    pub description: &'static str,
}

/// JSON-serializable descriptor for CLI / MCP / GUI texture pickers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextureDescriptor {
    pub id: String,
    pub name: String,
    pub category: TextureCategory,
    pub luma_class: TextureLuminanceClass,
    pub mean_u8: u8,
    pub std_u8: u8,
    pub embedded: bool,
    /// Fraction of the photo's short edge one tile covers at `scale = 1.0`.
    #[serde(default = "default_tile_span")]
    pub tile_span: f32,
    pub description: String,
}

fn default_tile_span() -> f32 {
    texture_sampling("").tile_span
}

/// Exact 14 built-in seamless `R8Unorm` texture contracts (`assets/textures/<filename>`).
pub const BUILTIN_TEXTURE_SPECS: &[BuiltinTextureSpec] = &[
    BuiltinTextureSpec {
        id: "paper_cotton_rag",
        filename: "paper_cotton_rag.png",
        name: "Cotton Rag Paper",
        category: TextureCategory::Paper,
        luma_class: TextureLuminanceClass::BrightPaper,
        mean_u8: 180,
        std_u8: 24,
        description: "Bright cold-pressed cotton rag with pebbled felt marks and matted fibres.",
    },
    BuiltinTextureSpec {
        id: "paper_baryta_tooth",
        filename: "paper_baryta_tooth.png",
        name: "Baryta Paper Tooth",
        category: TextureCategory::Paper,
        luma_class: TextureLuminanceClass::Midtone,
        mean_u8: 102,
        std_u8: 16,
        description: "Midtone silver-gelatin baryta surface with a fine, smooth pearl stipple.",
    },
    BuiltinTextureSpec {
        id: "paper_mottled_pulp",
        filename: "paper_mottled_pulp.png",
        name: "Mottled Pulp Wash",
        category: TextureCategory::Paper,
        luma_class: TextureLuminanceClass::Midtone,
        mean_u8: 100,
        std_u8: 17,
        description: "Handmade paper with cloudy pulp flocs, long bast fibres and bark flecks.",
    },
    BuiltinTextureSpec {
        id: "paper_laid_vertical",
        filename: "paper_laid_vertical.png",
        name: "Archival Laid Vertical",
        category: TextureCategory::Paper,
        luma_class: TextureLuminanceClass::DarkBase,
        mean_u8: 36,
        std_u8: 12,
        description: "Laid paper with vertical wire marks crossed by widely spaced chain lines.",
    },
    BuiltinTextureSpec {
        id: "fiber_brushed_horizontal",
        filename: "fiber_brushed_horizontal.png",
        name: "Brushed Horizontal Fiber",
        category: TextureCategory::Fiber,
        luma_class: TextureLuminanceClass::DarkBase,
        mean_u8: 40,
        std_u8: 15,
        description: "Combed horizontal fibres with crisp individual hairlines.",
    },
    BuiltinTextureSpec {
        id: "fiber_ribbed_micro",
        filename: "fiber_ribbed_micro.png",
        name: "Micro Ribbed Fiber",
        category: TextureCategory::Fiber,
        luma_class: TextureLuminanceClass::DarkBase,
        mean_u8: 24,
        std_u8: 14,
        description: "Fine vertical ribbed cloth with a twisted yarn and sparse bright lint.",
    },
    BuiltinTextureSpec {
        id: "grain_fine_35mm",
        filename: "grain_fine_35mm.png",
        name: "Fine 35mm Grain",
        category: TextureCategory::Grain,
        luma_class: TextureLuminanceClass::DarkBase,
        mean_u8: 26,
        std_u8: 12,
        description: "Fine, even 35mm silver grain on a dark base.",
    },
    BuiltinTextureSpec {
        id: "grain_high_iso",
        filename: "grain_high_iso.png",
        name: "High-ISO Negative Grain",
        category: TextureCategory::Grain,
        luma_class: TextureLuminanceClass::DarkBase,
        mean_u8: 42,
        std_u8: 24,
        description: "Pushed high-ISO colour negative grain with overlapping dye clouds.",
    },
    BuiltinTextureSpec {
        id: "grain_velvet_matte",
        filename: "grain_velvet_matte.png",
        name: "Velvet Matte Haze",
        category: TextureCategory::Grain,
        luma_class: TextureLuminanceClass::DarkBase,
        mean_u8: 26,
        std_u8: 9,
        description: "Soft matte lacquer nap with tiny scattered glints.",
    },
    BuiltinTextureSpec {
        id: "grain_heavy_emulsion",
        filename: "grain_heavy_emulsion.png",
        name: "Heavy Emulsion Grain",
        category: TextureCategory::Grain,
        luma_class: TextureLuminanceClass::DarkBase,
        mean_u8: 60,
        std_u8: 28,
        description: "Coarse silver grain gathered into clumps with open voids.",
    },
    BuiltinTextureSpec {
        id: "grit_xerox_reticulation",
        filename: "grit_xerox_reticulation.png",
        name: "Xerox Reticulation Grit",
        category: TextureCategory::Grit,
        luma_class: TextureLuminanceClass::DarkBase,
        mean_u8: 44,
        std_u8: 38,
        description: "Reticulated emulsion: toner and silver collected along a network of wrinkles.",
    },
    BuiltinTextureSpec {
        id: "grit_scratched_print",
        filename: "grit_scratched_print.png",
        name: "Scratched Print Grit",
        category: TextureCategory::Grit,
        luma_class: TextureLuminanceClass::Midtone,
        mean_u8: 82,
        std_u8: 42,
        description: "Handled print with skipping horizontal hairline scratches, scuffs, chips and dust.",
    },
    BuiltinTextureSpec {
        id: "base_organic_grain",
        filename: "base_organic_grain.png",
        name: "Base Organic Grain (50%)",
        category: TextureCategory::BaseSubstrate,
        luma_class: TextureLuminanceClass::Neutral50,
        mean_u8: 128,
        std_u8: 20,
        description: "Neutral-50% gray soft-light film grain that lightens and darkens equally, with zero exposure shift.",
    },
    BuiltinTextureSpec {
        id: "base_halftone_screen",
        filename: "base_halftone_screen.png",
        name: "Base Halftone Screen (50%)",
        category: TextureCategory::BaseSubstrate,
        luma_class: TextureLuminanceClass::Neutral50,
        mean_u8: 128,
        std_u8: 32,
        description: "Neutral-50% gray soft-light 45-degree halftone of round, slightly uneven ink dots.",
    },
];

/// Pure-procedural seamless texture IDs that never require raster files on disk.
pub const PROCEDURAL_TEXTURE_SPECS: &[BuiltinTextureSpec] = &[
    BuiltinTextureSpec {
        id: "proc:cotton_rag",
        filename: "",
        name: "Procedural Cotton Rag",
        category: TextureCategory::Procedural,
        luma_class: TextureLuminanceClass::BrightPaper,
        mean_u8: 180,
        std_u8: 24,
        description: "Procedural cotton rag with pebbled felt marks and matted fibres.",
    },
    BuiltinTextureSpec {
        id: "proc:brushed_fiber",
        filename: "",
        name: "Procedural Brushed Fiber",
        category: TextureCategory::Procedural,
        luma_class: TextureLuminanceClass::DarkBase,
        mean_u8: 40,
        std_u8: 15,
        description: "Procedural combed horizontal fibres with crisp hairlines.",
    },
    BuiltinTextureSpec {
        id: "proc:organic_grain",
        filename: "",
        name: "Procedural Organic Grain",
        category: TextureCategory::Procedural,
        luma_class: TextureLuminanceClass::Neutral50,
        mean_u8: 128,
        std_u8: 20,
        description: "Procedural neutral-50% soft-light silver grain.",
    },
    BuiltinTextureSpec {
        id: "proc:halftone_dot",
        filename: "",
        name: "Procedural Halftone Dot",
        category: TextureCategory::Procedural,
        luma_class: TextureLuminanceClass::Neutral50,
        mean_u8: 128,
        std_u8: 32,
        description: "Procedural neutral-50% 45-degree halftone of round ink dots.",
    },
    BuiltinTextureSpec {
        id: "proc:mottled_pulp",
        filename: "",
        name: "Procedural Mottled Pulp",
        category: TextureCategory::Procedural,
        luma_class: TextureLuminanceClass::Midtone,
        mean_u8: 100,
        std_u8: 17,
        description: "Procedural handmade paper with cloudy flocs, fibres and flecks.",
    },
    BuiltinTextureSpec {
        id: "proc:xerox_grit",
        filename: "",
        name: "Procedural Xerox Grit",
        category: TextureCategory::Procedural,
        luma_class: TextureLuminanceClass::DarkBase,
        mean_u8: 44,
        std_u8: 36,
        description: "Procedural reticulated emulsion with toner collected along wrinkles.",
    },
];

/// Decoded single-channel `R8Unorm` seamless texture tile shared between CPU export and GPU upload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextureTile {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl TextureTile {
    /// Returns the arithmetic mean luminance in `0.0..=255.0`.
    pub fn mean_u8(&self) -> f32 {
        if self.data.is_empty() {
            return 0.0;
        }
        let sum: u64 = self.data.iter().map(|&v| u64::from(v)).sum();
        sum as f32 / self.data.len() as f32
    }

    /// Returns the population standard deviation in `0.0..=255.0`.
    pub fn std_u8(&self) -> f32 {
        if self.data.is_empty() {
            return 0.0;
        }
        let mean = f64::from(self.mean_u8());
        let var: f64 = self
            .data
            .iter()
            .map(|&v| {
                let d = f64::from(v) - mean;
                d * d
            })
            .sum::<f64>()
            / self.data.len() as f64;
        var.sqrt() as f32
    }
}

/// Samples a [`TextureTile`] with periodic repeat wrap and bilinear filtering in `0.0..=1.0`,
/// matching WGSL `AddressMode::Repeat` + `FilterMode::Linear` texel-center addressing.
#[inline]
pub fn sample_tile_repeat_bilinear(tile: &TextureTile, u: f32, v: f32) -> f32 {
    if tile.width == 0 || tile.height == 0 || tile.data.is_empty() {
        return 0.5;
    }
    let w = tile.width as usize;
    let h = tile.height as usize;
    let u_wrap = if u.is_finite() {
        u.rem_euclid(1.0)
    } else {
        0.0
    };
    let v_wrap = if v.is_finite() {
        v.rem_euclid(1.0)
    } else {
        0.0
    };

    // Texel-center convention matching GPU linear repeat samplers:
    // fx = u * W - 0.5, wrapped modulo W.
    let fx = (u_wrap * w as f32 - 0.5).rem_euclid(w as f32);
    let fy = (v_wrap * h as f32 - 0.5).rem_euclid(h as f32);

    let x0 = (fx.floor() as usize) % w;
    let y0 = (fy.floor() as usize) % h;
    let x1 = (x0 + 1) % w;
    let y1 = (y0 + 1) % h;
    let tx = fx - fx.floor();
    let ty = fy - fy.floor();

    let read = |x: usize, y: usize| -> f32 { tile.data[y * w + x] as f32 * (1.0 / 255.0) };
    let p00 = read(x0, y0);
    let p10 = read(x1, y0);
    let p01 = read(x0, y1);
    let p11 = read(x1, y1);
    let top = p00 + (p10 - p00) * tx;
    let bot = p01 + (p11 - p01) * tx;
    (top + (bot - top) * ty).clamp(0.0, 1.0)
}

// ── Pattern Size, Mip Chain & Repeat-Free Sampling ──────────────────────────

/// How [`sample_texture_pattern`] hides the tile repeat.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextureTiling {
    /// Plain repeat: one sample per pass.
    Regular,
    /// Randomly offset hexagonal patches in both axes.
    Free,
    /// Patches offset only along horizontal fibers, so streaks stay aligned.
    AlongX,
}

impl TextureTiling {
    /// Stable discriminant matching the WGSL `TILING_*` constants.
    pub const fn to_uniform_u32(self) -> u32 {
        match self {
            Self::Regular => 0,
            Self::Free => 1,
            Self::AlongX => 2,
        }
    }
}

/// Physical size and tiling behaviour of a texture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextureSampling {
    /// Fraction of the photo's short edge that one tile covers at `scale = 1.0`.
    pub tile_span: f32,
    pub tiling: TextureTiling,
}

/// Returns the [`TextureSampling`] for any texture ID.
///
/// Spans keep tile texels near or below one output pixel on a ~4000px short edge: grain is
/// finest, paper and fiber are larger so their structure still reads at screen size. Built-in
/// values match `tile_span` in `assets/textures/manifest.json`.
pub fn texture_sampling(id: &str) -> TextureSampling {
    let key = id.trim();
    // Only tiles with landmarks the eye can pick out need the extra samples; the others look the
    // same either way, and offsets would break the lines of periodic or imported weaves.
    let tiling = match key {
        "paper_mottled_pulp" | "proc:mottled_pulp" => TextureTiling::Free,
        "grit_scratched_print" => TextureTiling::AlongX,
        _ => TextureTiling::Regular,
    };
    let tile_span = match key {
        "grain_fine_35mm" => 0.25,
        "grain_high_iso" | "base_organic_grain" | "proc:organic_grain" => 0.28,
        "paper_baryta_tooth"
        | "grain_velvet_matte"
        | "base_halftone_screen"
        | "proc:halftone_dot" => 0.30,
        "grain_heavy_emulsion" => 0.33,
        "fiber_ribbed_micro" => 0.35,
        "paper_laid_vertical" => 0.45,
        "paper_mottled_pulp" | "grit_scratched_print" | "proc:mottled_pulp" => 0.50,
        // Cotton rag, brushed fiber, xerox grit and user textures.
        _ => 0.40,
    };
    TextureSampling { tile_span, tiling }
}

/// Converts a pre-v2 `scale` (tiles per short edge) of `texture_id` into the current one
/// (apparent pattern size), so the pattern keeps its size. Clamped to the `0.25..=8.0` range.
pub fn migrate_legacy_texture_scale(old: f32, texture_id: &str) -> f32 {
    if !old.is_finite() || old <= 0.0 {
        return 1.0;
    }
    let tiles_per_short_edge = old.clamp(0.25, 8.0);
    (1.0 / (tiles_per_short_edge * texture_sampling(texture_id).tile_span)).clamp(0.25, 8.0)
}

/// Hexagonal patches per tile edge.
const HEX_PATCHES_PER_TILE: f32 = 2.0;
/// Barycentric weight below which a patch is skipped; keeps blend seams narrow and means most
/// pixels need only one or two texture reads.
const HEX_WEIGHT_FLOOR: f32 = 0.2;
/// RMS amplitude (`0.0..=1.0`) every texture is steered towards.
const PATTERN_TARGET_STD: f32 = 0.085;

/// A tile at `BUILTIN_TEXTURE_SIZE` with its full mip chain and statistics.
///
/// Built once on the CPU; the GPU uploads these exact bytes, so both paths filter alike.
#[derive(Clone, Debug, PartialEq)]
pub struct MippedTexture {
    /// Level 0 (`BUILTIN_TEXTURE_SIZE`) down to `1×1`.
    pub levels: Vec<TextureTile>,
    /// Mean of level 0 in `0.0..=1.0`: the pattern's neutral value.
    pub mean: f32,
    /// Multiplier evening out tile contrast. A faint tile is raised and a harsh one lowered,
    /// while their order from subtle to heavy is kept.
    pub gain: f32,
    /// Share of the variance that lies between rows, which patches offset along X have in common.
    row_share: f32,
}

impl MippedTexture {
    pub fn from_tile(tile: &TextureTile) -> Self {
        let base = resample_tile_bilinear(tile, BUILTIN_TEXTURE_SIZE, BUILTIN_TEXTURE_SIZE);
        let n = BUILTIN_TEXTURE_SIZE as usize;
        let mean = base.mean_u8() / 255.0;
        let std = (base.std_u8() / 255.0).max(1.0 / 512.0);
        let target = PATTERN_TARGET_STD * (std / PATTERN_TARGET_STD).powf(0.4);

        let row_variance = base
            .data
            .chunks_exact(n)
            .map(|row| {
                let sum: u32 = row.iter().map(|&v| u32::from(v)).sum();
                (sum as f32 / (255 * n) as f32 - mean).powi(2)
            })
            .sum::<f32>()
            / n as f32;

        // Average in f32 and quantize per level, so rounding never accumulates down the chain.
        let mut level: Vec<f32> = base.data.iter().map(|&v| f32::from(v)).collect();
        let mut size = n;
        let mut levels = vec![base];
        while size > 1 {
            let half = size / 2;
            level = (0..half * half)
                .map(|i| {
                    let (x, y) = (i % half * 2, i / half * 2);
                    let at = |dx: usize, dy: usize| level[(y + dy) * size + x + dx];
                    (at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1)) * 0.25
                })
                .collect();
            size = half;
            levels.push(TextureTile {
                width: size as u32,
                height: size as u32,
                data: level.iter().map(|v| v.round() as u8).collect(),
            });
        }
        Self {
            levels,
            mean,
            gain: target / std,
            row_share: (row_variance / (std * std)).clamp(0.0, 1.0),
        }
    }

    /// Correlation between neighbouring patches for the variance-preserving blend.
    pub fn patch_correlation(&self, tiling: TextureTiling) -> f32 {
        match tiling {
            TextureTiling::Regular | TextureTiling::Free => 0.0,
            TextureTiling::AlongX => self.row_share,
        }
    }

    /// Trilinear repeat sample, matching WGSL `textureSampleLevel`.
    #[inline]
    pub fn sample_lod(&self, u: f32, v: f32, lod: f32) -> f32 {
        let top = (self.levels.len() - 1) as f32;
        let lod = lod.clamp(0.0, top);
        let i = lod.floor() as usize;
        let t = lod - lod.floor();
        let a = sample_tile_repeat_bilinear(&self.levels[i], u, v);
        if t <= 0.0 {
            return a;
        }
        let b = sample_tile_repeat_bilinear(&self.levels[i + 1], u, v);
        a + (b - a) * t
    }
}

/// `log2` of the tile texels crossing the short edge at `tiles_per_short_edge`. Subtract
/// `log2` of the short edge in output pixels to get the mip level.
#[inline]
pub fn pattern_lod_base(tiles_per_short_edge: f32) -> f32 {
    (BUILTIN_TEXTURE_SIZE as f32 * tiles_per_short_edge).log2()
}

/// Trilinear filtering of a box-filtered mip blurs more than an output pixel does, so sampling
/// half a level sharper keeps small exports as crisp as a downsampled large one.
const LOD_SHARPEN: f32 = 0.5;
/// GPU samplers keep only a few fractional LOD bits, so snap the level alike on both paths.
const LOD_STEPS: f32 = 16.0;

/// Mip level for an output pixel, given the short edge in output pixels.
#[inline]
pub fn pattern_lod(lod_base: f32, short_edge_px: f32) -> f32 {
    let lod = (lod_base - LOD_SHARPEN - short_edge_px.max(1.0).log2()).max(0.0);
    (lod * LOD_STEPS).round() / LOD_STEPS
}

/// Samples the texture as a zero-mean pattern without a visible tile repeat.
///
/// Follows Mikkelsen, "Practical Real-Time Hex-Tiling" (JCGT 2022), and Burley, "On
/// Histogram-Preserving Blending for Randomized Texture Tiling" (JCGT 2019): three randomly
/// offset hexagonal patches are blended with sharpened weights, then rescaled so blended areas
/// keep the contrast of unblended ones. Mirrors WGSL `sample_texture_pattern`.
#[inline]
pub fn sample_texture_pattern(
    tex: &MippedTexture,
    uv: [f32; 2],
    lod: f32,
    tiling: TextureTiling,
    correlation: f32,
    seed: u32,
) -> f32 {
    if tiling == TextureTiling::Regular {
        return (tex.sample_lod(uv[0], uv[1], lod) - tex.mean) * tex.gain;
    }
    let px = uv[0] * HEX_PATCHES_PER_TILE;
    let py = uv[1] * HEX_PATCHES_PER_TILE;
    let sx = px - py * 0.577_350_26;
    let sy = py * 1.154_700_5;
    let (bx, by) = (sx.floor(), sy.floor());
    let (fx, fy) = (sx - bx, sy - by);
    let (ix, iy) = (bx as i32, by as i32);
    let rest = 1.0 - fx - fy;
    let patches = if rest > 0.0 {
        [(ix, iy, rest), (ix, iy + 1, fy), (ix + 1, iy, fx)]
    } else {
        [
            (ix + 1, iy + 1, -rest),
            (ix + 1, iy, 1.0 - fy),
            (ix, iy + 1, 1.0 - fx),
        ]
    };

    let mut sum = 0.0_f32;
    let mut weight = 0.0_f32;
    let mut weight_sq = 0.0_f32;
    for (vx, vy, bary) in patches {
        let edge = bary - HEX_WEIGHT_FLOOR;
        if edge <= 0.0 {
            continue;
        }
        let w = edge * edge;
        let h = hash_u32_2d(vx as u32, vy as u32, seed);
        let mut off = [
            hash_u32_to_f32(h),
            hash_u32_to_f32(pcg_hash_u32(h ^ 0x9E37_79B9)),
        ];
        match tiling {
            TextureTiling::AlongX => off[1] = 0.0,
            TextureTiling::Regular | TextureTiling::Free => {}
        }
        sum += w * (tex.sample_lod(uv[0] + off[0], uv[1] + off[1], lod) - tex.mean);
        weight += w;
        weight_sq += w * w;
    }
    let norm = (weight_sq * (1.0 - correlation) + weight * weight * correlation)
        .max(1e-12)
        .sqrt();
    sum / norm * tex.gain
}

/// Validates and converts a user texture name into a traversal-safe `[a-z0-9_-]` filename stem.
pub fn sanitize_texture_slug(name: &str) -> Result<String, CoreError> {
    let trimmed = name
        .trim()
        .strip_prefix(USER_TEXTURE_PREFIX)
        .unwrap_or(name.trim());
    if trimmed.is_empty() {
        return Err(CoreError::Validation(
            "Texture name cannot be empty".to_owned(),
        ));
    }
    if trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
        || trimmed.starts_with('.')
    {
        return Err(CoreError::Validation(format!(
            "Invalid texture name '{name}': path separators, leading dots, and '..' are forbidden"
        )));
    }

    let mut slug = String::with_capacity(trimmed.len().min(64));
    let mut prev_sep = false;
    for ch in trimmed.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            slug.push(lower);
            prev_sep = false;
        } else if (lower == '-' || lower == '_' || lower.is_ascii_whitespace())
            && !prev_sep
            && !slug.is_empty()
        {
            slug.push(if lower == '-' { '-' } else { '_' });
            prev_sep = true;
        }
        if slug.len() >= 64 {
            break;
        }
    }
    while slug.ends_with('_') || slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        return Err(CoreError::Validation(format!(
            "Texture name '{name}' contains no valid alphanumeric characters"
        )));
    }
    Ok(slug)
}

/// Returns the default user textures directory (`~/.config/darkrune/textures`).
pub fn default_textures_dir() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("darkrune").join("textures");
    }
    if let Some(home) = std::env::var_os("HOME")
        && !home.is_empty()
    {
        return PathBuf::from(home)
            .join(".config")
            .join("darkrune")
            .join("textures");
    }
    PathBuf::from(".darkrune-textures")
}

/// Returns the static spec for a built-in or procedural texture ID, if recognized.
pub fn find_builtin_texture_spec(id: &str) -> Option<&'static BuiltinTextureSpec> {
    let norm = id.trim();
    BUILTIN_TEXTURE_SPECS
        .iter()
        .chain(PROCEDURAL_TEXTURE_SPECS.iter())
        .find(|s| s.id == norm)
}

/// Returns `true` if `id` is a valid built-in, procedural, or syntactically valid `user:<slug>` texture ID.
pub fn is_valid_texture_id(id: &str) -> bool {
    let norm = id.trim();
    if find_builtin_texture_spec(norm).is_some() {
        return true;
    }
    if let Some(rest) = norm.strip_prefix(USER_TEXTURE_PREFIX) {
        return sanitize_texture_slug(rest).is_ok();
    }
    false
}

/// Lists all built-in + pure-procedural texture descriptors.
pub fn list_builtin_textures() -> Vec<TextureDescriptor> {
    BUILTIN_TEXTURE_SPECS
        .iter()
        .chain(PROCEDURAL_TEXTURE_SPECS.iter())
        .map(|s| TextureDescriptor {
            id: s.id.to_owned(),
            name: s.name.to_owned(),
            category: s.category,
            luma_class: s.luma_class,
            mean_u8: s.mean_u8,
            std_u8: s.std_u8,
            embedded: embedded_texture_png_bytes(s.id).is_some(),
            tile_span: texture_sampling(s.id).tile_span,
            description: s.description.to_owned(),
        })
        .collect()
}

/// Lists valid user-imported textures under `dir` (without decoding full pixels).
pub fn list_user_textures_in_dir(dir: &Path) -> Result<Vec<TextureDescriptor>, CoreError> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if fname.starts_with('.') || !fname.to_ascii_lowercase().ends_with(".png") {
            continue;
        }
        let Some(stem) = fname
            .strip_suffix(".png")
            .or_else(|| fname.strip_suffix(".PNG"))
        else {
            continue;
        };
        let Ok(slug) = sanitize_texture_slug(stem) else {
            continue;
        };
        out.push(TextureDescriptor {
            id: format!("{USER_TEXTURE_PREFIX}{slug}"),
            name: slug.replace(['_', '-'], " "),
            category: TextureCategory::User,
            luma_class: TextureLuminanceClass::Midtone,
            mean_u8: 128,
            std_u8: 24,
            embedded: false,
            tile_span: default_tile_span(),
            description: format!("User PNG texture ({fname})"),
        });
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

/// Bilinearly resamples `tile` (periodic wrap) to `target_w × target_h` `R8` so CPU and GPU
/// texture banks sample identical dimensions even for arbitrary user imports.
pub fn resample_tile_bilinear(tile: &TextureTile, target_w: u32, target_h: u32) -> TextureTile {
    let tw = target_w.max(1);
    let th = target_h.max(1);
    if tile.width == tw && tile.height == th && tile.data.len() == (tw as usize) * (th as usize) {
        return tile.clone();
    }
    let mut out = Vec::with_capacity((tw as usize) * (th as usize));
    for y in 0..th {
        let v = (y as f32 + 0.5) / th as f32;
        for x in 0..tw {
            let u = (x as f32 + 0.5) / tw as f32;
            let s = sample_tile_repeat_bilinear(tile, u, v);
            out.push((s * 255.0).round().clamp(0.0, 255.0) as u8);
        }
    }
    TextureTile {
        width: tw,
        height: th,
        data: out,
    }
}

/// Encodes an `R8` [`TextureTile`] into a compact standard 8-bit grayscale PNG.
pub fn encode_r8_png(tile: &TextureTile) -> Vec<u8> {
    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFF_u32;
        for &b in data {
            crc ^= u32::from(b);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }
    fn push_chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(tag);
        out.extend_from_slice(payload);
        let crc = crc32(&out[start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    }

    let w = tile.width.max(1);
    let h = tile.height.max(1);
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    // 8-bit grayscale (color_type = 0), deflate, standard filter, non-interlaced
    ihdr.extend_from_slice(&[8, 0, 0, 0, 0]);
    push_chunk(&mut png, b"IHDR", &ihdr);

    let row_len = w as usize;
    let mut raw = Vec::with_capacity((row_len + 1) * (h as usize));
    for y in 0..h as usize {
        raw.push(0); // filter type None
        let start = y * row_len;
        let end = (start + row_len).min(tile.data.len());
        if start < end {
            raw.extend_from_slice(&tile.data[start..end]);
            if end - start < row_len {
                raw.resize(raw.len() + (row_len - (end - start)), 128);
            }
        } else {
            raw.resize(raw.len() + row_len, 128);
        }
    }
    let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
    push_chunk(&mut png, b"IDAT", &compressed);
    push_chunk(&mut png, b"IEND", &[]);
    png
}

/// Loads a user texture by ID (`"user:<slug>"` or `"<slug>"`) from `dir`, normalizing any
/// other size bilinearly to `BUILTIN_TEXTURE_SIZE` `R8` so CPU and GPU always sample identical tiles.
pub fn load_user_texture_from_dir(dir: &Path, id_or_slug: &str) -> Result<TextureTile, CoreError> {
    let slug = sanitize_texture_slug(id_or_slug)?;
    let path = dir.join(format!("{slug}.png"));
    if path.parent() != Some(dir) {
        return Err(CoreError::Validation(format!(
            "Refusing texture path outside textures directory: '{id_or_slug}'"
        )));
    }
    if !path.is_file() {
        return Err(CoreError::UnknownPreset(id_or_slug.to_owned()));
    }
    let meta = std::fs::metadata(&path)?;
    if meta.len() as usize > MAX_USER_TEXTURE_BYTES {
        return Err(CoreError::Validation(format!(
            "User texture exceeds maximum size of {} bytes",
            MAX_USER_TEXTURE_BYTES
        )));
    }
    let bytes = std::fs::read(&path)?;
    let decoded = decode_png_to_r8(&bytes, MAX_TEXTURE_DIM)?;
    Ok(resample_tile_bilinear(
        &decoded,
        BUILTIN_TEXTURE_SIZE,
        BUILTIN_TEXTURE_SIZE,
    ))
}

/// Atomically imports a validated PNG texture into `dir/<slug>.png`, normalizing other sizes
/// bilinearly to `BUILTIN_TEXTURE_SIZE` `R8` PNG so CPU and GPU always sample identical dimensions.
/// Returns `("user:<slug>", saved_path)`.
pub fn import_user_texture_in_dir(
    dir: &Path,
    name: &str,
    png_bytes: &[u8],
) -> Result<(String, PathBuf), CoreError> {
    if png_bytes.len() > MAX_USER_TEXTURE_BYTES {
        return Err(CoreError::Validation(format!(
            "User texture exceeds maximum size of {} bytes",
            MAX_USER_TEXTURE_BYTES
        )));
    }
    // Validate PNG decodes cleanly and fits within dimension caps, then normalize to the bank size.
    let decoded = decode_png_to_r8(png_bytes, MAX_TEXTURE_DIM)?;
    let normalized = resample_tile_bilinear(&decoded, BUILTIN_TEXTURE_SIZE, BUILTIN_TEXTURE_SIZE);
    let out_bytes = if decoded.width == BUILTIN_TEXTURE_SIZE
        && decoded.height == BUILTIN_TEXTURE_SIZE
        && png_bytes.len() <= MAX_USER_TEXTURE_BYTES
    {
        png_bytes.to_vec()
    } else {
        encode_r8_png(&normalized)
    };
    let slug = sanitize_texture_slug(name)?;
    let path = dir.join(format!("{slug}.png"));
    if path.parent() != Some(dir) {
        return Err(CoreError::Validation(format!(
            "Refusing texture path outside textures directory: '{name}'"
        )));
    }
    std::fs::create_dir_all(dir)?;
    atomic_write_bytes(&path, &out_bytes)?;
    Ok((format!("{USER_TEXTURE_PREFIX}{slug}"), path))
}

/// Mip chains kept by [`TextureBank`], enough for two full 12-layer stacks of distinct papers.
const MAX_CACHED_MIP_CHAINS: usize = 24;

/// Maximum dynamic user-loaded texture tiles retained in [`TextureBank`]'s LRU cache.
pub const MAX_CACHED_USER_TEXTURES: usize = 32;

struct TextureBankCache {
    /// Fixed built-in and procedural seamless tiles (max 20 entries).
    builtins: HashMap<String, Arc<TextureTile>>,
    /// Bounded LRU cache for user-loaded `user:*` textures.
    user_entries: HashMap<String, Arc<TextureTile>>,
    user_order: VecDeque<String>,
    /// Mip chains in least-recently-used order, holding only textures in active use.
    mipped: VecDeque<(String, Arc<MippedTexture>)>,
}

impl TextureBankCache {
    fn new() -> Self {
        Self {
            builtins: HashMap::new(),
            user_entries: HashMap::new(),
            user_order: VecDeque::new(),
            mipped: VecDeque::new(),
        }
    }

    fn get(&mut self, cache_key: &str, is_user: bool) -> Option<Arc<TextureTile>> {
        if !is_user {
            return self.builtins.get(cache_key).map(Arc::clone);
        }
        let tile = self.user_entries.get(cache_key).map(Arc::clone)?;
        if let Some(pos) = self.user_order.iter().position(|k| k == cache_key) {
            self.user_order.remove(pos);
        }
        self.user_order.push_back(cache_key.to_owned());
        Some(tile)
    }

    fn insert(&mut self, cache_key: String, tile: Arc<TextureTile>, is_user: bool) {
        if !is_user {
            self.builtins.insert(cache_key, tile);
            return;
        }
        if let Some(pos) = self.user_order.iter().position(|k| k == &cache_key) {
            self.user_order.remove(pos);
        } else {
            while self.user_entries.len() >= MAX_CACHED_USER_TEXTURES {
                if let Some(oldest) = self.user_order.pop_front() {
                    self.user_entries.remove(&oldest);
                } else {
                    self.user_entries.clear();
                    break;
                }
            }
        }
        self.user_order.push_back(cache_key.clone());
        self.user_entries.insert(cache_key, tile);
    }
}

/// Thread-safe cached bank of decoded `R8Unorm` seamless texture tiles.
pub struct TextureBank {
    cache: Mutex<TextureBankCache>,
}

impl Default for TextureBank {
    fn default() -> Self {
        Self::new()
    }
}

impl TextureBank {
    pub fn new() -> Self {
        Self {
            cache: Mutex::new(TextureBankCache::new()),
        }
    }

    /// Returns the process-wide shared texture bank singleton.
    pub fn global() -> &'static Self {
        static BANK: OnceLock<TextureBank> = OnceLock::new();
        BANK.get_or_init(TextureBank::new)
    }

    /// Resolves a built-in, procedural (`proc:*`), or user (`user:*` under default dir) texture tile.
    pub fn resolve(&self, id: &str) -> Option<Arc<TextureTile>> {
        self.resolve_with_user_dir(id, None)
    }

    /// Resolves a texture tile, checking `user_dir` (or [`default_textures_dir`]) for `user:*` IDs.
    pub fn resolve_with_user_dir(
        &self,
        id: &str,
        user_dir: Option<&Path>,
    ) -> Option<Arc<TextureTile>> {
        let key = id.trim();
        if key.is_empty() {
            return None;
        }
        let is_user = key.starts_with(USER_TEXTURE_PREFIX);
        // Only cache non-user or default-dir keys globally to avoid cross-dir test aliasing.
        let cache_key = if let Some(dir) = user_dir
            && is_user
        {
            format!("{}|{}", dir.display(), key)
        } else {
            key.to_owned()
        };

        if let Ok(mut guard) = self.cache.lock()
            && let Some(tile) = guard.get(&cache_key, is_user)
        {
            return Some(tile);
        }

        let loaded = self.load_uncached(key, user_dir)?;
        let arc = Arc::new(loaded);
        if let Ok(mut guard) = self.cache.lock() {
            guard.insert(cache_key, Arc::clone(&arc), is_user);
        }
        Some(arc)
    }

    /// Resolves a texture as a render-ready mip chain.
    pub fn resolve_mipped(&self, id: &str) -> Option<Arc<MippedTexture>> {
        let key = id.trim();
        if key.is_empty() {
            return None;
        }
        if let Ok(mut guard) = self.cache.lock()
            && let Some(pos) = guard.mipped.iter().position(|(k, _)| k == key)
            && let Some(entry) = guard.mipped.remove(pos)
        {
            let tex = Arc::clone(&entry.1);
            guard.mipped.push_back(entry);
            return Some(tex);
        }
        let tex = Arc::new(MippedTexture::from_tile(&self.load_uncached(key, None)?));
        if let Ok(mut guard) = self.cache.lock() {
            if guard.mipped.len() >= MAX_CACHED_MIP_CHAINS {
                guard.mipped.pop_front();
            }
            guard.mipped.push_back((key.to_owned(), Arc::clone(&tex)));
        }
        Some(tex)
    }

    fn load_uncached(&self, key: &str, user_dir: Option<&Path>) -> Option<TextureTile> {
        // 1. User texture under ~/.config/darkrune/textures/<slug>.png
        if let Some(rest) = key.strip_prefix(USER_TEXTURE_PREFIX) {
            let dir = user_dir
                .map(PathBuf::from)
                .unwrap_or_else(default_textures_dir);
            return load_user_texture_from_dir(&dir, rest).ok();
        }

        // 2. Embedded PNG bytes from `assets/textures/<filename>` if present at build time
        if let Some(png_bytes) = embedded_texture_png_bytes(key)
            && let Ok(tile) = decode_png_to_r8(png_bytes, MAX_TEXTURE_DIM)
        {
            return Some(tile);
        }

        // 3. Pure-procedural (`proc:*`) or deterministic fallback matching the 14 built-in specs
        if find_builtin_texture_spec(key).is_some() {
            return Some(synthesize_seamless_tile(key, BUILTIN_TEXTURE_SIZE));
        }

        None
    }
}

// ── Minimal Pure-Rust Bounded PNG Decoder (zero extra deps) ──────────────────

/// Decodes a non-interlaced 8-bit or 16-bit PNG (Grayscale, Gray+Alpha, RGB, RGBA) into
/// a single-channel `R8` [`TextureTile`], enforcing `max_dim` and bounded zlib inflate limits.
pub fn decode_png_to_r8(bytes: &[u8], max_dim: u32) -> Result<TextureTile, CoreError> {
    const PNG_SIG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if bytes.len() < 33 || &bytes[0..8] != PNG_SIG {
        return Err(CoreError::Validation("Invalid PNG signature".to_owned()));
    }

    let mut pos = 8usize;
    let mut width = 0u32;
    let mut height = 0u32;
    let mut bit_depth = 0u8;
    let mut color_type = 0u8;
    let mut saw_ihdr = false;
    let mut idat = Vec::new();

    while pos + 12 <= bytes.len() {
        let len = u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
            as usize;
        let chunk_type = &bytes[pos + 4..pos + 8];
        let data_start = pos + 8;
        let data_end = data_start
            .checked_add(len)
            .and_then(|e| e.checked_add(4))
            .ok_or_else(|| CoreError::Validation("PNG chunk length overflow".to_owned()))?;
        if data_end > bytes.len() {
            return Err(CoreError::Validation("Truncated PNG chunk".to_owned()));
        }
        let chunk_data = &bytes[data_start..data_start + len];

        match chunk_type {
            b"IHDR" => {
                if len != 13 {
                    return Err(CoreError::Validation("Invalid PNG IHDR length".to_owned()));
                }
                width = u32::from_be_bytes([
                    chunk_data[0],
                    chunk_data[1],
                    chunk_data[2],
                    chunk_data[3],
                ]);
                height = u32::from_be_bytes([
                    chunk_data[4],
                    chunk_data[5],
                    chunk_data[6],
                    chunk_data[7],
                ]);
                bit_depth = chunk_data[8];
                color_type = chunk_data[9];
                let compression = chunk_data[10];
                let filter = chunk_data[11];
                let interlace = chunk_data[12];

                if width == 0 || height == 0 || width > max_dim || height > max_dim {
                    return Err(CoreError::Validation(format!(
                        "PNG dimensions {width}x{height} out of bounds (1..={max_dim})"
                    )));
                }
                if compression != 0 || filter != 0 || interlace != 0 {
                    return Err(CoreError::Validation(
                        "Unsupported PNG compression/filter/interlace mode".to_owned(),
                    ));
                }
                if bit_depth != 8 && bit_depth != 16 {
                    return Err(CoreError::Validation(format!(
                        "Unsupported PNG bit depth {bit_depth} (expected 8 or 16)"
                    )));
                }
                if !matches!(color_type, 0 | 2 | 4 | 6) {
                    return Err(CoreError::Validation(format!(
                        "Unsupported PNG color type {color_type} (expected 0/2/4/6)"
                    )));
                }
                saw_ihdr = true;
            }
            b"IDAT" => {
                if idat.len().saturating_add(len) > MAX_USER_TEXTURE_BYTES {
                    return Err(CoreError::Validation(
                        "PNG IDAT payload exceeds size limit".to_owned(),
                    ));
                }
                idat.extend_from_slice(chunk_data);
            }
            b"IEND" => break,
            _ => {}
        }

        pos = data_end;
    }

    if !saw_ihdr || idat.is_empty() {
        return Err(CoreError::Validation(
            "PNG missing IHDR or IDAT data".to_owned(),
        ));
    }

    let channels: usize = match color_type {
        0 => 1,
        2 => 3,
        4 => 2,
        6 => 4,
        _ => unreachable!(),
    };
    let bytes_per_sample = (bit_depth as usize) / 8;
    let bpp = channels * bytes_per_sample;
    let stride = (width as usize)
        .checked_mul(bpp)
        .ok_or_else(|| CoreError::Validation("PNG stride overflow".to_owned()))?;
    let raw_expected = (stride + 1)
        .checked_mul(height as usize)
        .ok_or_else(|| CoreError::Validation("PNG raw buffer overflow".to_owned()))?;

    let inflated = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&idat, raw_expected)
        .map_err(|e| CoreError::Validation(format!("PNG zlib inflate failed: {e:?}")))?;
    if inflated.len() < raw_expected {
        return Err(CoreError::Validation(
            "PNG decompressed data shorter than expected".to_owned(),
        ));
    }

    let mut prev_row = vec![0u8; stride];
    let mut cur_row = vec![0u8; stride];
    let mut out = Vec::with_capacity((width as usize) * (height as usize));

    for y in 0..height as usize {
        let row_start = y * (stride + 1);
        let filter_type = inflated[row_start];
        let src = &inflated[row_start + 1..row_start + 1 + stride];

        match filter_type {
            0 => cur_row.copy_from_slice(src),
            1 => {
                for i in 0..stride {
                    let left = if i >= bpp { cur_row[i - bpp] } else { 0 };
                    cur_row[i] = src[i].wrapping_add(left);
                }
            }
            2 => {
                for i in 0..stride {
                    cur_row[i] = src[i].wrapping_add(prev_row[i]);
                }
            }
            3 => {
                for i in 0..stride {
                    let left = if i >= bpp {
                        u16::from(cur_row[i - bpp])
                    } else {
                        0
                    };
                    let up = u16::from(prev_row[i]);
                    cur_row[i] = src[i].wrapping_add(((left + up) >> 1) as u8);
                }
            }
            4 => {
                for i in 0..stride {
                    let a = if i >= bpp { cur_row[i - bpp] } else { 0 };
                    let b = prev_row[i];
                    let c = if i >= bpp { prev_row[i - bpp] } else { 0 };
                    cur_row[i] = src[i].wrapping_add(paeth_predictor(a, b, c));
                }
            }
            _ => {
                return Err(CoreError::Validation(format!(
                    "Invalid PNG scanline filter type {filter_type}"
                )));
            }
        }

        // Convert scanline pixels to R8 luminance.
        for x in 0..width as usize {
            let px = x * bpp;
            let sample_u8 = |ch: usize| -> u8 { cur_row[px + ch * bytes_per_sample] };
            let gray = match color_type {
                0 | 4 => sample_u8(0),
                2 | 6 => {
                    let r = f32::from(sample_u8(0));
                    let g = f32::from(sample_u8(1));
                    let b = f32::from(sample_u8(2));
                    (0.2126 * r + 0.7152 * g + 0.0722 * b)
                        .round()
                        .clamp(0.0, 255.0) as u8
                }
                _ => 0,
            };
            out.push(gray);
        }

        std::mem::swap(&mut prev_row, &mut cur_row);
    }

    Ok(TextureTile {
        width,
        height,
        data: out,
    })
}

#[inline]
fn paeth_predictor(a: u8, b: u8, c: u8) -> u8 {
    let a = i32::from(a);
    let b = i32::from(b);
    let c = i32::from(c);
    let p = a + b - c;
    let pa = (p - a).abs();
    let pb = (p - b).abs();
    let pc = (p - c).abs();
    if pa <= pb && pa <= pc {
        a as u8
    } else if pb <= pc {
        b as u8
    } else {
        c as u8
    }
}

// ── Deterministic Seamless Procedural & Fallback Tile Synthesis ──────────────

#[inline]
fn hash_u32(mut v: u32) -> u32 {
    v = v.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let shift = (v >> 28).wrapping_add(4);
    let word = ((v >> shift) ^ v).wrapping_mul(277_803_737);
    (word >> 22) ^ word
}

/// Deterministic uniform generator for scattering grains, fibres and specks.
struct TileRng(u32);

impl TileRng {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9);
        (hash_u32(self.0) >> 8) as f32 * (1.0 / 16_777_216.0)
    }

    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next()
    }

    /// Roughly normal, bounded to ±3 (sum of uniforms).
    fn bell(&mut self) -> f32 {
        2.0 * (self.next() + self.next() + self.next() - 1.5)
    }
}

/// Periodic gradient noise, roughly `-1.0..=1.0`. Unlike value noise it carries almost no energy
/// below its lattice frequency, so tiles built from it do not show repeating blobs.
fn gradient_noise(u: f32, v: f32, freq_x: u32, freq_y: u32, seed: u32) -> f32 {
    let (fx, fy) = (u * freq_x as f32, v * freq_y as f32);
    let (x0, y0) = (fx.floor() as u32, fy.floor() as u32);
    let (tx, ty) = (fx.fract(), fy.fract());
    let corner = |ox: u32, oy: u32| {
        let h = hash_u32(((x0 + ox) % freq_x) ^ hash_u32(((y0 + oy) % freq_y) ^ (seed << 12)));
        let (gx, gy) = [
            (1.0, 0.0),
            (0.707, 0.707),
            (0.0, 1.0),
            (-0.707, 0.707),
            (-1.0, 0.0),
            (-0.707, -0.707),
            (0.0, -1.0),
            (0.707, -0.707),
        ][(h >> 13) as usize & 7];
        gx * (tx - ox as f32) + gy * (ty - oy as f32)
    };
    let fade = |t: f32| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let (sx, sy) = (fade(tx), fade(ty));
    let top = corner(0, 0) + (corner(1, 0) - corner(0, 0)) * sx;
    let bot = corner(0, 1) + (corner(1, 1) - corner(0, 1)) * sx;
    1.5 * (top + (bot - top) * sy)
}

/// Sum of an axis-aligned and a 45°-rotated lattice, which hides the grid of either one.
fn isotropic_noise(u: f32, v: f32, freq: u32, seed: u32) -> f32 {
    let diagonal = (freq as f32 * std::f32::consts::FRAC_1_SQRT_2).round() as u32;
    0.72 * (gradient_noise(u, v, freq, freq, seed)
        + gradient_noise(u + v, u - v + 1.0, diagonal, diagonal, seed + 1))
}

/// Square scalar field on the torus, with lengths given in texels of a 1024 px tile.
struct TileField {
    n: usize,
    data: Vec<f32>,
}

impl TileField {
    fn new(n: usize) -> Self {
        Self {
            n,
            data: vec![0.0; n * n],
        }
    }

    /// Fills a field from `f(u, v, index)`.
    fn from_fn(n: usize, mut f: impl FnMut(f32, f32, usize) -> f32) -> Self {
        let inv = 1.0 / n as f32;
        let data = (0..n * n)
            .map(|i| f((i % n) as f32 * inv, (i / n) as f32 * inv, i))
            .collect();
        Self { n, data }
    }

    /// Adds an anti-aliased dot, wrapping at the edges.
    fn stamp(&mut self, x: f32, y: f32, radius: f32, amp: f32) {
        let n = self.n as i32;
        let k = self.n as f32 / 1024.0;
        let (cx, cy, r) = (x * k, y * k, (radius * k).max(0.35));
        let reach = (r + 1.0).ceil() as i32;
        let (ix, iy) = (cx.floor() as i32, cy.floor() as i32);
        for py in iy - reach..=iy + reach {
            let row = py.rem_euclid(n) as usize * self.n;
            for px in ix - reach..=ix + reach {
                let d = (px as f32 + 0.5 - cx).hypot(py as f32 + 0.5 - cy);
                let cover = (r + 0.5 - d).clamp(0.0, 1.0);
                if cover > 0.0 {
                    self.data[row + px.rem_euclid(n) as usize] += amp * cover;
                }
            }
        }
    }

    /// Boolean-model grain: Poisson-scattered dots of varied radius, thinned out by `density`.
    fn scatter(
        &mut self,
        rng: &mut TileRng,
        coverage: f32,
        radius: f32,
        density: Option<&TileField>,
    ) {
        let count = coverage * 1024.0 * 1024.0 / (std::f32::consts::PI * radius * radius * 1.12);
        for _ in 0..count as usize {
            let (u, v) = (rng.next(), rng.next());
            let r = radius * (0.34 * rng.bell()).exp();
            let keep = density.is_none_or(|d| {
                let at = |t: f32| ((t * d.n as f32) as usize).min(d.n - 1);
                rng.next() < d.data[at(v) * d.n + at(u)]
            });
            if keep {
                self.stamp(u * 1024.0, v * 1024.0, r, 1.0);
            }
        }
    }

    /// Tapered, gently curling fibres around the horizontal (`spread` in radians).
    fn strands(
        &mut self,
        rng: &mut TileRng,
        count: usize,
        length: (f32, f32),
        amp: (f32, f32),
        spread: f32,
        curl: f32,
    ) {
        for i in 0..count as u32 {
            // R2 low-discrepancy starts (in 0.32 fixed point) keep the coverage even.
            let spread_evenly =
                |step: u32| i.wrapping_mul(step) as f32 * (1024.0 / 4_294_967_296.0);
            let mut x = spread_evenly(3_242_174_889) + rng.range(0.0, 24.0);
            let mut y = spread_evenly(2_447_445_414) + rng.range(0.0, 24.0);
            let steps = length.0 + (length.1 - length.0) * rng.next().powi(2);
            let mut angle = spread * rng.bell();
            let bend = curl * rng.bell();
            let radius = rng.range(0.4, 1.0);
            let strength = rng.range(amp.0, amp.1);
            for s in 0..steps as usize {
                let t = s as f32 / steps;
                let taper = (6.0 * t).min(6.0 * (1.0 - t)).min(1.0);
                self.stamp(x, y, radius, strength * taper);
                angle += bend;
                x = (x + angle.cos()).rem_euclid(1024.0);
                y = (y + angle.sin()).rem_euclid(1024.0);
            }
        }
    }

    /// Relief shading: the slope of the field towards the upper left.
    fn relief(&self) -> Self {
        let n = self.n;
        let data = (0..n * n)
            .map(|i| {
                let (x, y) = (i % n, i / n);
                let a = self.data[(y + n - 1) % n * n + (x + n - 1) % n];
                let b = self.data[(y + 1) % n * n + (x + 1) % n];
                b - a
            })
            .collect();
        Self { n, data }
    }

    /// Subtracts every Fourier mode below 4 cycles per tile: broad blobs are what make a tile's
    /// repetition visible.
    fn without_low_frequencies(mut self) -> Self {
        let n = self.n;
        let basis: Vec<(i32, Vec<f32>)> = (0..7_i32)
            .map(|b| {
                let k = (b + 1) / 2;
                let shift = if b > 0 && b % 2 == 0 { 0.25 } else { 0.0 };
                let wave = |i: usize| {
                    let turns = (k as usize * i % n) as f32 / n as f32 - shift;
                    (std::f32::consts::TAU * turns).cos()
                };
                (k, (0..n).map(wave).collect())
            })
            .collect();
        let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
        for (kx, across) in &basis {
            let column: Vec<f32> = self.data.chunks(n).map(|row| dot(row, across)).collect();
            let mut low = vec![0.0_f32; n];
            for (ky, down) in basis.iter().filter(|(ky, _)| kx * kx + ky * ky < 16) {
                let doubled = (1 + i32::from(*kx > 0)) * (1 + i32::from(*ky > 0));
                let c = dot(&column, down) * doubled as f32 / (n * n) as f32;
                low.iter_mut().zip(down).for_each(|(l, d)| *l += c * d);
            }
            for (row, l) in self.data.chunks_mut(n).zip(&low) {
                row.iter_mut().zip(across).for_each(|(v, a)| *v -= l * a);
            }
        }
        self
    }

    /// Zero mean, unit standard deviation.
    fn normalized(mut self) -> Self {
        let count = self.data.len() as f64;
        let mean = self.data.iter().map(|&v| f64::from(v)).sum::<f64>() / count;
        let var = self
            .data
            .iter()
            .map(|&v| (f64::from(v) - mean).powi(2))
            .sum::<f64>()
            / count;
        let inv = 1.0 / var.sqrt().max(1e-9);
        for v in &mut self.data {
            *v = ((f64::from(*v) - mean) * inv) as f32;
        }
        self
    }

    /// Maps to 8 bits with the requested mean and std, rolling off towards 0 and 255 through a
    /// soft knee instead of clipping.
    fn into_tile(self, mean: f32, std: f32) -> TextureTile {
        const BINS: usize = 4096;
        let field = self.without_low_frequencies().normalized();
        let (lo, hi) = field
            .data
            .iter()
            .fold((f32::MAX, f32::MIN), |(l, h), &v| (l.min(v), h.max(v)));
        let step = (hi - lo).max(1e-6) / (BINS - 1) as f32;
        let bin = |v: f32| (((v - lo) / step + 0.5) as usize).min(BINS - 1);
        let mut counts = vec![0u32; BINS];
        for &v in &field.data {
            counts[bin(v)] += 1;
        }
        let knee_lo = (0.5 * mean).min(24.0);
        let curve = |y: f32| {
            if y > 215.0 {
                215.0 + 39.0 * ((y - 215.0) / 39.0).tanh()
            } else if y < knee_lo {
                knee_lo - (knee_lo - 1.0) * ((knee_lo - y) / (knee_lo - 1.0)).tanh()
            } else {
                y
            }
        };
        let total = field.data.len() as f64;
        let (mut scale, mut offset) = (std, mean);
        let mut levels = vec![0.0_f32; BINS];
        for _ in 0..60 {
            for (i, level) in levels.iter_mut().enumerate() {
                *level = curve(offset + scale * (lo + i as f32 * step));
            }
            let moment = |f: &dyn Fn(f64) -> f64| {
                let sum: f64 = levels
                    .iter()
                    .zip(&counts)
                    .map(|(&l, &c)| f(f64::from(l)) * f64::from(c))
                    .sum();
                sum / total
            };
            let m = moment(&|l| l);
            let s = moment(&|l| (l - m).powi(2)).sqrt();
            scale *= 1.0 + 0.7 * (std / s as f32 - 1.0);
            offset += 0.8 * (mean - m as f32);
        }
        TextureTile {
            width: field.n as u32,
            height: field.n as u32,
            data: field
                .data
                .iter()
                .map(|&v| levels[bin(v)].round() as u8)
                .collect(),
        }
    }
}

/// Synthesizes a seamless `size × size` `R8` tile for any built-in or `proc:*` ID, hitting the
/// mean and std of its spec. The six `proc:*` materials follow the same physical recipes as
/// `scripts/generate_textures.py`; built-in IDs map to the closest one and are only used when
/// their PNG was not embedded.
pub fn synthesize_seamless_tile(id: &str, size: u32) -> TextureTile {
    let n = size.clamp(16, MAX_TEXTURE_DIM) as usize;
    let (mean, std) = find_builtin_texture_spec(id)
        .map(|s| (f32::from(s.mean_u8), f32::from(s.std_u8)))
        .unwrap_or((128.0, 18.0));
    let seed = id.bytes().fold(0x5EED, |h, b| hash_u32(h ^ u32::from(b)));
    let mut rng = TileRng(seed);

    let field = match id {
        "proc:cotton_rag" | "paper_cotton_rag" | "paper_baryta_tooth" => cotton_field(n, &mut rng),
        "proc:mottled_pulp" | "paper_mottled_pulp" => pulp_field(n, &mut rng),
        "proc:brushed_fiber" | "fiber_brushed_horizontal" | "grit_scratched_print" => {
            brushed_field(n, &mut rng)
        }
        "paper_laid_vertical" | "fiber_ribbed_micro" => {
            let f = brushed_field(n, &mut rng);
            let data = (0..n * n).map(|i| f.data[i % n * n + i / n]).collect();
            TileField { n, data }
        }
        "proc:halftone_dot" | "base_halftone_screen" => halftone_field(n, seed),
        "proc:xerox_grit" | "grit_xerox_reticulation" => reticulation_field(n, &mut rng),
        _ => grain_field(n, &mut rng),
    };
    field.into_tile(mean, std)
}

/// Pebbled felt marks and matted fibres under raking light.
fn cotton_field(n: usize, rng: &mut TileRng) -> TileField {
    let mut fibers = TileField::new(n);
    fibers.strands(rng, 9000, (24.0, 170.0), (0.3, 1.0), 1.6, 0.010);
    let height = TileField::from_fn(n, |u, v, i| {
        // Felt leaves rounded bumps separated by narrow valleys.
        let pebble = isotropic_noise(u, v, 40, 11) + 0.6 * isotropic_noise(u, v, 78, 23);
        let tooth = 0.45 * isotropic_noise(u, v, 170, 37);
        0.34 * (fibers.data[i] * 0.5).tanh() - (-2.0 * pebble.abs()).exp() + tooth
    });
    let lit = height.relief().normalized();
    let height = height.normalized();
    TileField::from_fn(n, |_, _, i| lit.data[i] + 0.5 * height.data[i])
}

/// Cloudy flocs, long fibres and bark flecks.
fn pulp_field(n: usize, rng: &mut TileRng) -> TileField {
    let mut light = TileField::new(n);
    light.strands(rng, 900, (90.0, 420.0), (0.4, 1.1), 1.6, 0.004);
    light.strands(rng, 6000, (16.0, 80.0), (0.15, 0.5), 1.6, 0.014);
    let mut dark = TileField::new(n);
    dark.strands(rng, 130, (30.0, 200.0), (0.3, 0.8), 1.6, 0.008);
    dark.scatter(rng, 0.003, 1.3, None);
    TileField::from_fn(n, |u, v, i| {
        let floc = isotropic_noise(u, v, 17, 67)
            + 0.8 * isotropic_noise(u, v, 33, 71)
            + 0.5 * isotropic_noise(u, v, 66, 73);
        let fuzz = isotropic_noise(u, v, 130, 79) + isotropic_noise(u, v, 260, 83);
        0.7 * (1.1 * floc).tanh() + 0.7 * fuzz + 1.0 * light.data[i].tanh()
            - 2.0 * dark.data[i].tanh()
    })
}

/// Thousands of nearly parallel hairlines, a few catching the light.
fn brushed_field(n: usize, rng: &mut TileRng) -> TileField {
    let mut strands = TileField::new(n);
    strands.strands(rng, 5200, (90.0, 620.0), (0.15, 0.7), 0.012, 0.0002);
    strands.strands(rng, 900, (120.0, 700.0), (0.6, 1.6), 0.016, 0.0003);
    strands.strands(rng, 420, (20.0, 90.0), (0.4, 1.1), 0.16, 0.004);
    TileField::from_fn(n, |u, v, i| {
        let tooth = gradient_noise(u, v, 60, 260, 109);
        (0.9 * strands.data[i].ln_1p() + 0.25 * tooth).exp()
    })
}

/// Two independent silver layers subtracted, so the grain lightens and darkens equally.
fn grain_field(n: usize, rng: &mut TileRng) -> TileField {
    let mut a = TileField::new(n);
    let mut b = TileField::new(n);
    for layer in [&mut a, &mut b] {
        layer.scatter(rng, 0.8, 1.35, None);
        layer.scatter(rng, 0.3, 0.9, None);
    }
    for (a, b) in a.data.iter_mut().zip(&b.data) {
        *a -= b;
    }
    a
}

/// Toner and silver collected along a network of gelatin wrinkles.
fn reticulation_field(n: usize, rng: &mut TileRng) -> TileField {
    let wrinkle = TileField::from_fn(n, |u, v, _| {
        isotropic_noise(u, v, 58, 277) + 0.5 * isotropic_noise(u, v, 117, 281)
    });
    let k = n as f32 / 1024.0;
    let density = TileField::from_fn(n, |_, _, i| {
        let (x, y) = (i % n, i / n);
        let w = &wrinkle.data;
        let gx = w[y * n + (x + 1) % n] - w[y * n + (x + n - 1) % n];
        let gy = w[(y + 1) % n * n + x] - w[(y + n - 1) % n * n + x];
        // Dividing by the gradient gives every wrinkle the same width.
        let slope_sq = 0.25 * k * k * (gx * gx + gy * gy);
        0.035 + 0.9 * (-w[i] * w[i] / (3.2 * slope_sq + 1e-5)).exp()
    });
    let mut toner = TileField::new(n);
    toner.scatter(rng, 5.0, 0.95, Some(&density));
    let mut specks = TileField::new(n);
    specks.scatter(rng, 0.06, 1.3, Some(&density));
    specks.scatter(rng, 0.006, 1.4, None);
    TileField::from_fn(n, |_, _, i| {
        1.0 - (-0.34 * toner.data[i]).exp() + 0.75 * specks.data[i].tanh() + 0.12 * density.data[i]
    })
}

/// 45° dot screen of separate round dots with ink gain, uneven size and ragged rims.
fn halftone_field(n: usize, seed: u32) -> TileField {
    const CELLS: u32 = 56;
    TileField::from_fn(n, |u, v, _| {
        let p = CELLS as f32 * (u + v);
        let q = CELLS as f32 * (u - v + 1.0);
        let (ip, iq) = (p as u32, q as u32);
        // Keyed by dot centre so the jitter wraps with the tile.
        let key = (ip + iq) % (2 * CELLS) * 4096 + (ip + 2 * CELLS - iq) % (2 * CELLS);
        let mut dot = TileRng(hash_u32(key ^ seed));
        let (size, ox, oy) = (0.018 * dot.bell(), 0.028 * dot.bell(), 0.028 * dot.bell());
        let ink = dot.range(0.88, 1.0);
        let r = (p.fract() - 0.5 + ox).hypot(q.fract() - 0.5 + oy);
        let paper = isotropic_noise(u, v, 190, 389);
        let radius = 0.355 + size + 0.04 * isotropic_noise(u, v, 210, 397);
        let cover = 0.5 - 0.5 * ((r - radius) / 0.055).tanh();
        let rim = 0.14 * (-((r - radius + 0.06) / 0.07).powi(2)).exp();
        0.12 * paper - cover * ink * (1.0 + rim)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_14_builtin_and_6_procedural_textures_resolve_and_are_seamless() {
        let bank = TextureBank::new();
        assert_eq!(BUILTIN_TEXTURE_SPECS.len(), 14);
        assert_eq!(PROCEDURAL_TEXTURE_SPECS.len(), 6);

        for spec in BUILTIN_TEXTURE_SPECS
            .iter()
            .chain(PROCEDURAL_TEXTURE_SPECS.iter())
        {
            let tile = bank
                .resolve(spec.id)
                .unwrap_or_else(|| panic!("texture '{}' must resolve", spec.id));
            assert_eq!(tile.width, BUILTIN_TEXTURE_SIZE);
            assert_eq!(tile.height, BUILTIN_TEXTURE_SIZE);
            assert_eq!(
                tile.data.len(),
                (BUILTIN_TEXTURE_SIZE * BUILTIN_TEXTURE_SIZE) as usize
            );

            // Check repeat sampling is deterministic and wraps cleanly across boundaries.
            let a = sample_tile_repeat_bilinear(&tile, 0.0, 0.25);
            let b = sample_tile_repeat_bilinear(&tile, 1.0, 0.25);
            let c = sample_tile_repeat_bilinear(&tile, -1.0, 1.25);
            assert!((a - b).abs() < 1e-6);
            assert!((a - c).abs() < 1e-6);
        }
    }

    /// The quality contract also enforced by `scripts/generate_textures.py --verify-only`,
    /// checked here for the embedded PNGs and the Rust-synthesized `proc:*` tiles alike.
    #[test]
    fn every_tile_matches_its_spec_and_hides_its_repetition() {
        let bank = TextureBank::new();
        for spec in BUILTIN_TEXTURE_SPECS
            .iter()
            .chain(PROCEDURAL_TEXTURE_SPECS.iter())
        {
            let id = spec.id;
            let tile = bank.resolve(id).unwrap();
            let n = tile.width as usize;
            assert!(
                (tile.mean_u8() - f32::from(spec.mean_u8)).abs() <= 0.6,
                "{id}: mean {}",
                tile.mean_u8()
            );
            assert!(
                (tile.std_u8() - f32::from(spec.std_u8)).abs() <= 0.6,
                "{id}: std {}",
                tile.std_u8()
            );
            assert!(spec.std_u8 >= 8, "{id}: nearly flat");
            let clipped = tile.data.iter().filter(|v| matches!(v, 0 | 255)).count();
            assert!(clipped * 200 <= tile.data.len(), "{id}: {clipped} clipped");

            // Wrap-edge gradient against the distribution of interior gradients.
            for (axis, along, across) in [("x", n, 1), ("y", 1, n)] {
                let diffs: Vec<f64> = (0..n)
                    .map(|i| {
                        let next = (i + 1) % n;
                        let sum: u64 = (0..n)
                            .map(|j| {
                                let a = tile.data[j * along + i * across];
                                let b = tile.data[j * along + next * across];
                                u64::from(a.abs_diff(b))
                            })
                            .sum();
                        sum as f64 / n as f64
                    })
                    .collect();
                let inner = &diffs[..n - 1];
                let mean = inner.iter().sum::<f64>() / inner.len() as f64;
                let var = inner.iter().map(|d| (d - mean).powi(2)).sum::<f64>();
                let z = (diffs[n - 1] - mean) / (var / inner.len() as f64).sqrt();
                assert!(z.abs() <= 3.0, "{id}: {axis} seam z {z}");
            }

            // Variance in modes below 4 cycles per tile, measured on 16 px block means.
            let m = n / 16;
            let mean = f64::from(tile.mean_u8());
            let mut blocks = vec![0.0_f64; m * m];
            for (i, &v) in tile.data.iter().enumerate() {
                blocks[i / n / 16 * m + i % n / 16] += (f64::from(v) - mean) / 256.0;
            }
            let mut low = 0.0;
            for ky in -3_i32..=3 {
                for kx in -3_i32..=3 {
                    if kx * kx + ky * ky >= 16 {
                        continue;
                    }
                    let (mut re, mut im) = (0.0, 0.0);
                    for (i, b) in blocks.iter().enumerate() {
                        let phase = std::f64::consts::TAU
                            * (kx as f64 * (i % m) as f64 + ky as f64 * (i / m) as f64)
                            / m as f64;
                        re += b * phase.cos();
                        im += b * phase.sin();
                    }
                    low += (re * re + im * im) / (m * m).pow(2) as f64;
                }
            }
            let share = low / f64::from(tile.std_u8()).powi(2);
            assert!(share <= 0.01, "{id}: low-frequency share {share}");
        }
    }

    #[test]
    fn tile_spans_match_the_asset_manifest() {
        let manifest: serde_json::Value =
            serde_json::from_str(include_str!("../../../assets/textures/manifest.json")).unwrap();
        let entries = manifest["textures"].as_array().unwrap();
        assert_eq!(entries.len(), BUILTIN_TEXTURE_SPECS.len());
        for entry in entries {
            let id = entry["id"].as_str().unwrap();
            let span = entry["tile_span"].as_f64().unwrap() as f32;
            assert_eq!(texture_sampling(id).tile_span, span, "{id}");
        }
    }

    #[test]
    fn sanitize_texture_slug_blocks_traversal() {
        assert_eq!(sanitize_texture_slug("My Paper 01").unwrap(), "my_paper_01");
        assert_eq!(
            sanitize_texture_slug("user:cotton-rag").unwrap(),
            "cotton-rag"
        );
        assert!(sanitize_texture_slug("../secret").is_err());
        assert!(sanitize_texture_slug("a/b").is_err());
        assert!(sanitize_texture_slug(".hidden").is_err());
        assert!(sanitize_texture_slug("").is_err());
    }

    /// Minimal valid 2x2 grayscale PNG test verifying our pure-Rust PNG decoder.
    #[test]
    fn decode_png_to_r8_decodes_valid_grayscale_png() {
        fn crc32(data: &[u8]) -> u32 {
            let mut crc = 0xFFFF_FFFF_u32;
            for &b in data {
                crc ^= u32::from(b);
                for _ in 0..8 {
                    let mask = (crc & 1).wrapping_neg();
                    crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
                }
            }
            !crc
        }
        fn push_chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
            out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
            let start = out.len();
            out.extend_from_slice(tag);
            out.extend_from_slice(payload);
            let crc = crc32(&out[start..]);
            out.extend_from_slice(&crc.to_be_bytes());
        }

        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        // IHDR: 2x2, 8-bit grayscale (color_type=0)
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&2u32.to_be_bytes());
        ihdr.extend_from_slice(&2u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 0, 0, 0, 0]);
        push_chunk(&mut png, b"IHDR", &ihdr);

        // Scanlines: row0 = None [10, 200], row1 = Up [5, 10] -> [15, 210]
        let raw_scanlines = [0u8, 10, 200, 2u8, 5, 10];
        let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&raw_scanlines, 6);
        push_chunk(&mut png, b"IDAT", &compressed);
        push_chunk(&mut png, b"IEND", &[]);

        let tile = decode_png_to_r8(&png, 64).expect("decode valid 2x2 PNG");
        assert_eq!(tile.width, 2);
        assert_eq!(tile.height, 2);
        assert_eq!(tile.data, vec![10, 200, 15, 210]);

        // Importing a non-1024x1024 user PNG normalizes it to 1024x1024 R8 on disk and on load.
        let tmp = std::env::temp_dir().join(format!("rune_tex_norm_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let (id, saved_path) =
            import_user_texture_in_dir(&tmp, "Tiny Paper", &png).expect("import tiny png");
        assert_eq!(id, "user:tiny_paper");
        let saved_bytes = std::fs::read(&saved_path).unwrap();
        let on_disk = decode_png_to_r8(&saved_bytes, MAX_TEXTURE_DIM).unwrap();
        assert_eq!(on_disk.width, BUILTIN_TEXTURE_SIZE);
        assert_eq!(on_disk.height, BUILTIN_TEXTURE_SIZE);

        // Legacy un-normalized PNG dropped directly into dir is also normalized on load.
        std::fs::write(tmp.join("legacy.png"), &png).unwrap();
        let loaded = load_user_texture_from_dir(&tmp, "user:legacy").unwrap();
        assert_eq!(loaded.width, BUILTIN_TEXTURE_SIZE);
        assert_eq!(loaded.height, BUILTIN_TEXTURE_SIZE);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn user_texture_cache_enforces_lru_cap() {
        let bank = TextureBank::new();
        let tile = Arc::new(TextureTile {
            width: 2,
            height: 2,
            data: vec![128; 4],
        });
        {
            let mut guard = bank.cache.lock().unwrap();
            for i in 0..(MAX_CACHED_USER_TEXTURES + 8) {
                guard.insert(format!("user:tex_{i:02}"), Arc::clone(&tile), true);
            }
            assert_eq!(guard.user_entries.len(), MAX_CACHED_USER_TEXTURES);
            assert_eq!(guard.user_order.len(), MAX_CACHED_USER_TEXTURES);
            // Oldest 8 entries should have been evicted.
            assert!(guard.get("user:tex_00", true).is_none());
            assert!(guard.get("user:tex_07", true).is_none());
            // Touch tex_08 so it becomes most recently used, then insert one more.
            assert!(guard.get("user:tex_08", true).is_some());
            guard.insert("user:tex_extra".to_owned(), Arc::clone(&tile), true);
            assert_eq!(guard.user_entries.len(), MAX_CACHED_USER_TEXTURES);
            // tex_08 survives because it was touched; tex_09 is evicted instead.
            assert!(guard.get("user:tex_08", true).is_some());
            assert!(guard.get("user:tex_09", true).is_none());
        }
    }
}
