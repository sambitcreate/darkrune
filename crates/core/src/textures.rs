//! Built-in seamless analog texture bank, pure-procedural textures, and safe local user
//! texture loading (`~/.config/rune-darkroom/textures/`).
//!
//! All 14 built-in tiles follow the `512×512` `R8Unorm` seamless tile contract under
//! `assets/textures/`. When an asset PNG is present at compile time, `build.rs` embeds it
//! directly via `include_bytes!`. When absent (e.g. during parallel development before assets
//! are merged), a deterministic seamless `512×512` fallback tile matching the same statistical
//! profile (mean, std, anisotropy) is synthesized in memory.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};

use crate::CoreError;
use crate::session::atomic_write_bytes;

include!(concat!(env!("OUT_DIR"), "/embedded_textures.rs"));

/// Canonical edge resolution for built-in and procedural seamless texture tiles.
pub const BUILTIN_TEXTURE_SIZE: u32 = 512;

/// Maximum width or height accepted for decoded user texture PNGs (`2048×2048`).
pub const MAX_TEXTURE_DIM: u32 = 2048;

/// Maximum raw PNG file size accepted for user textures (`8 MiB`).
pub const MAX_USER_TEXTURE_BYTES: usize = 8 * 1024 * 1024;

/// Prefix for user-imported textures stored under `~/.config/rune-darkroom/textures/`.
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
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextureDescriptor {
    pub id: String,
    pub name: String,
    pub category: TextureCategory,
    pub luma_class: TextureLuminanceClass,
    pub mean_u8: u8,
    pub std_u8: u8,
    pub embedded: bool,
    pub description: String,
}

/// Exact 14 built-in seamless 512×512 `R8Unorm` texture contracts (`assets/textures/<filename>`).
pub const BUILTIN_TEXTURE_SPECS: &[BuiltinTextureSpec] = &[
    BuiltinTextureSpec {
        id: "paper_cotton_rag",
        filename: "paper_cotton_rag.png",
        name: "Cotton Rag Paper",
        category: TextureCategory::Paper,
        luma_class: TextureLuminanceClass::BrightPaper,
        mean_u8: 180,
        std_u8: 26,
        description: "Bright textured fine-art cotton rag paper with subtle horizontal fiber anisotropy and organic tooth.",
    },
    BuiltinTextureSpec {
        id: "paper_baryta_tooth",
        filename: "paper_baryta_tooth.png",
        name: "Baryta Paper Tooth",
        category: TextureCategory::Paper,
        luma_class: TextureLuminanceClass::Midtone,
        mean_u8: 102,
        std_u8: 14,
        description: "Midtone silver-gelatin baryta darkroom paper with gentle horizontal fiber and fine tooth.",
    },
    BuiltinTextureSpec {
        id: "paper_mottled_pulp",
        filename: "paper_mottled_pulp.png",
        name: "Mottled Pulp Wash",
        category: TextureCategory::Paper,
        luma_class: TextureLuminanceClass::Midtone,
        mean_u8: 100,
        std_u8: 17,
        description: "Coarse handmade mottled pulp and darkroom wash clouds with rich multi-scale low and mid frequency structure.",
    },
    BuiltinTextureSpec {
        id: "paper_laid_vertical",
        filename: "paper_laid_vertical.png",
        name: "Archival Laid Vertical",
        category: TextureCategory::Paper,
        luma_class: TextureLuminanceClass::DarkBase,
        mean_u8: 34,
        std_u8: 6,
        description: "Subtle vertically laid and roller-textured archival print paper with vertical fiber anisotropy.",
    },
    BuiltinTextureSpec {
        id: "fiber_brushed_horizontal",
        filename: "fiber_brushed_horizontal.png",
        name: "Brushed Horizontal Fiber",
        category: TextureCategory::Fiber,
        luma_class: TextureLuminanceClass::DarkBase,
        mean_u8: 38,
        std_u8: 8,
        description: "Brushed horizontal organic paper and flatbed scanner fibers with strong horizontal streak autocorrelation.",
    },
    BuiltinTextureSpec {
        id: "fiber_ribbed_micro",
        filename: "fiber_ribbed_micro.png",
        name: "Micro Ribbed Fiber",
        category: TextureCategory::Fiber,
        luma_class: TextureLuminanceClass::DarkBase,
        mean_u8: 20,
        std_u8: 10,
        description: "Fine vertical micro-ribbing with sparse bright paper flecks.",
    },
    BuiltinTextureSpec {
        id: "grain_fine_35mm",
        filename: "grain_fine_35mm.png",
        name: "Fine 35mm Grain",
        category: TextureCategory::Grain,
        luma_class: TextureLuminanceClass::DarkBase,
        mean_u8: 20,
        std_u8: 6,
        description: "Clean classic fine isotropic 35mm dark-base film grain with smooth clumps and no harsh spikes.",
    },
    BuiltinTextureSpec {
        id: "grain_high_iso",
        filename: "grain_high_iso.png",
        name: "High-ISO Negative Grain",
        category: TextureCategory::Grain,
        luma_class: TextureLuminanceClass::DarkBase,
        mean_u8: 42,
        std_u8: 24,
        description: "Crisp high-ISO color negative grain with sharp Gaussian micro-structure.",
    },
    BuiltinTextureSpec {
        id: "grain_velvet_matte",
        filename: "grain_velvet_matte.png",
        name: "Velvet Matte Haze",
        category: TextureCategory::Grain,
        luma_class: TextureLuminanceClass::DarkBase,
        mean_u8: 23,
        std_u8: 4,
        description: "Ultra-subtle dark matte film haze with fine low-amplitude velvety noise.",
    },
    BuiltinTextureSpec {
        id: "grain_heavy_emulsion",
        filename: "grain_heavy_emulsion.png",
        name: "Heavy Emulsion Grain",
        category: TextureCategory::Grain,
        luma_class: TextureLuminanceClass::DarkBase,
        mean_u8: 60,
        std_u8: 22,
        description: "Gritty coarse analog emulsion grain with dual-scale fine grit and soft macro patina.",
    },
    BuiltinTextureSpec {
        id: "grit_xerox_reticulation",
        filename: "grit_xerox_reticulation.png",
        name: "Xerox Reticulation Grit",
        category: TextureCategory::Grit,
        luma_class: TextureLuminanceClass::DarkBase,
        mean_u8: 44,
        std_u8: 38,
        description: "Heavy darkroom reticulation and Xerox toner grit with high kurtosis micro-texture.",
    },
    BuiltinTextureSpec {
        id: "grit_scratched_print",
        filename: "grit_scratched_print.png",
        name: "Scratched Print Grit",
        category: TextureCategory::Grit,
        luma_class: TextureLuminanceClass::Midtone,
        mean_u8: 82,
        std_u8: 55,
        description: "Distressed horizontal scratched print grit with strong horizontal wear and high contrast.",
    },
    BuiltinTextureSpec {
        id: "base_organic_grain",
        filename: "base_organic_grain.png",
        name: "Base Organic Grain (50%)",
        category: TextureCategory::BaseSubstrate,
        luma_class: TextureLuminanceClass::Neutral50,
        mean_u8: 128,
        std_u8: 17,
        description: "Neutral-50% gray soft-light organic film grain with isotropic soft clumps and zero exposure shift.",
    },
    BuiltinTextureSpec {
        id: "base_halftone_screen",
        filename: "base_halftone_screen.png",
        name: "Base Halftone Screen (50%)",
        category: TextureCategory::BaseSubstrate,
        luma_class: TextureLuminanceClass::Neutral50,
        mean_u8: 124,
        std_u8: 22,
        description: "Neutral-50% gray soft-light periodic 45-degree offset halftone dot screen.",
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
        std_u8: 26,
        description: "Pure-procedural multi-octave cotton rag paper substrate.",
    },
    BuiltinTextureSpec {
        id: "proc:brushed_fiber",
        filename: "",
        name: "Procedural Brushed Fiber",
        category: TextureCategory::Procedural,
        luma_class: TextureLuminanceClass::DarkBase,
        mean_u8: 38,
        std_u8: 9,
        description: "Pure-procedural anisotropic horizontal brushed fiber texture.",
    },
    BuiltinTextureSpec {
        id: "proc:organic_grain",
        filename: "",
        name: "Procedural Organic Grain",
        category: TextureCategory::Procedural,
        luma_class: TextureLuminanceClass::Neutral50,
        mean_u8: 128,
        std_u8: 17,
        description: "Pure-procedural neutral-50% soft-light organic film grain.",
    },
    BuiltinTextureSpec {
        id: "proc:halftone_dot",
        filename: "",
        name: "Procedural Halftone Dot",
        category: TextureCategory::Procedural,
        luma_class: TextureLuminanceClass::Neutral50,
        mean_u8: 124,
        std_u8: 22,
        description: "Pure-procedural neutral-50% 45-degree halftone dot screen.",
    },
    BuiltinTextureSpec {
        id: "proc:mottled_pulp",
        filename: "",
        name: "Procedural Mottled Pulp",
        category: TextureCategory::Procedural,
        luma_class: TextureLuminanceClass::Midtone,
        mean_u8: 100,
        std_u8: 17,
        description: "Pure-procedural multi-scale darkroom mottled pulp clouds.",
    },
    BuiltinTextureSpec {
        id: "proc:xerox_grit",
        filename: "",
        name: "Procedural Xerox Grit",
        category: TextureCategory::Procedural,
        luma_class: TextureLuminanceClass::DarkBase,
        mean_u8: 44,
        std_u8: 36,
        description: "Pure-procedural high-kurtosis Xerox toner reticulation grit.",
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

/// Returns the default user textures directory (`~/.config/rune-darkroom/textures`).
pub fn default_textures_dir() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("rune-darkroom").join("textures");
    }
    if let Some(home) = std::env::var_os("HOME")
        && !home.is_empty()
    {
        return PathBuf::from(home)
            .join(".config")
            .join("rune-darkroom")
            .join("textures");
    }
    PathBuf::from(".rune-darkroom-textures")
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
            description: format!("User PNG texture ({fname})"),
        });
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

/// Bilinearly resamples `tile` (periodic wrap) to `target_w × target_h` `R8` so CPU and GPU
/// texture banks sample identical `512×512` dimensions even for arbitrary user imports.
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
/// non-`512×512` PNG bilinearly to `512×512` `R8` so CPU and GPU always sample identical tiles.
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

/// Atomically imports a validated PNG texture into `dir/<slug>.png`, normalizing non-`512×512`
/// inputs bilinearly to `512×512` `R8` PNG so CPU and GPU always sample identical dimensions.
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
    // Validate PNG decodes cleanly and fits within dimension caps, then normalize to 512x512 R8.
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

/// Maximum dynamic user-loaded texture tiles retained in [`TextureBank`]'s LRU cache.
pub const MAX_CACHED_USER_TEXTURES: usize = 32;

struct TextureBankCache {
    /// Fixed built-in and procedural seamless tiles (max 20 entries).
    builtins: HashMap<String, Arc<TextureTile>>,
    /// Bounded LRU cache for user-loaded `user:*` textures.
    user_entries: HashMap<String, Arc<TextureTile>>,
    user_order: VecDeque<String>,
}

impl TextureBankCache {
    fn new() -> Self {
        Self {
            builtins: HashMap::new(),
            user_entries: HashMap::new(),
            user_order: VecDeque::new(),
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

    fn load_uncached(&self, key: &str, user_dir: Option<&Path>) -> Option<TextureTile> {
        // 1. User texture under ~/.config/rune-darkroom/textures/<slug>.png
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

#[inline]
fn hash_periodic(x: u32, y: u32, px: u32, py: u32, seed: u32) -> f32 {
    let wx = x % px.max(1);
    let wy = y % py.max(1);
    let h = hash_u32(wx ^ hash_u32(wy.wrapping_add(seed.wrapping_mul(0x9E37_79B9))));
    (h >> 8) as f32 * (1.0 / 16_777_216.0)
}

#[inline]
fn periodic_value_noise(u: f32, v: f32, freq_x: u32, freq_y: u32, seed: u32) -> f32 {
    let fx = u * freq_x as f32;
    let fy = v * freq_y as f32;
    let x0 = fx.floor() as u32;
    let y0 = fy.floor() as u32;
    let tx = fx - fx.floor();
    let ty = fy - fy.floor();
    let sx = tx * tx * (3.0 - 2.0 * tx);
    let sy = ty * ty * (3.0 - 2.0 * ty);

    let v00 = hash_periodic(x0, y0, freq_x, freq_y, seed);
    let v10 = hash_periodic(x0 + 1, y0, freq_x, freq_y, seed);
    let v01 = hash_periodic(x0, y0 + 1, freq_x, freq_y, seed);
    let v11 = hash_periodic(x0 + 1, y0 + 1, freq_x, freq_y, seed);
    let a = v00 + (v10 - v00) * sx;
    let b = v01 + (v11 - v01) * sx;
    a + (b - a) * sy
}

#[inline]
fn periodic_fbm(u: f32, v: f32, base_fx: u32, base_fy: u32, octaves: u32, seed: u32) -> f32 {
    let mut sum = 0.0_f32;
    let mut amp = 0.5_f32;
    let mut norm = 0.0_f32;
    let mut fx = base_fx.max(1);
    let mut fy = base_fy.max(1);
    for oct in 0..octaves {
        sum += periodic_value_noise(u, v, fx, fy, seed.wrapping_add(oct * 101)) * amp;
        norm += amp;
        amp *= 0.5;
        fx = fx.saturating_mul(2);
        fy = fy.saturating_mul(2);
    }
    if norm > 0.0 { sum / norm } else { 0.5 }
}

/// Synthesizes a mathematically seamless `size × size` `R8` texture tile matching the
/// statistical profile of any of the 14 built-in IDs or 6 `proc:*` IDs.
pub fn synthesize_seamless_tile(id: &str, size: u32) -> TextureTile {
    let n = size.clamp(16, MAX_TEXTURE_DIM) as usize;
    let inv = 1.0 / n as f32;
    let mut raw = vec![0.0_f32; n * n];

    let canonical = match id {
        "proc:cotton_rag" => "paper_cotton_rag",
        "proc:brushed_fiber" => "fiber_brushed_horizontal",
        "proc:organic_grain" => "base_organic_grain",
        "proc:halftone_dot" => "base_halftone_screen",
        "proc:mottled_pulp" => "paper_mottled_pulp",
        "proc:xerox_grit" => "grit_xerox_reticulation",
        other => other,
    };

    let (target_mean, target_std) = find_builtin_texture_spec(id)
        .map(|s| (f32::from(s.mean_u8), f32::from(s.std_u8)))
        .unwrap_or((128.0, 18.0));

    for y in 0..n {
        let v = y as f32 * inv;
        for x in 0..n {
            let u = x as f32 * inv;
            let val = match canonical {
                "paper_cotton_rag" => {
                    let macro_tooth = periodic_fbm(u, v, 8, 8, 4, 11);
                    let horiz_fiber = periodic_fbm(u, v, 12, 64, 3, 23);
                    let micro = periodic_value_noise(u, v, 128, 128, 37);
                    0.45 * macro_tooth + 0.35 * horiz_fiber + 0.20 * micro
                }
                "paper_baryta_tooth" => {
                    let soft = periodic_fbm(u, v, 16, 24, 4, 41);
                    let fine = periodic_value_noise(u, v, 128, 192, 53);
                    0.6 * soft + 0.4 * fine
                }
                "paper_mottled_pulp" => {
                    let clouds = periodic_fbm(u, v, 4, 4, 5, 67);
                    let flecks = periodic_value_noise(u, v, 64, 64, 79);
                    0.78 * clouds + 0.22 * flecks
                }
                "paper_laid_vertical" => {
                    let vert_lines = periodic_fbm(u, v, 64, 6, 3, 89);
                    let roller = ((u * 48.0 * std::f32::consts::TAU).sin() * 0.5 + 0.5) * 0.35;
                    let tooth = periodic_value_noise(u, v, 128, 64, 97);
                    0.50 * vert_lines + 0.30 * roller + 0.20 * tooth
                }
                "fiber_brushed_horizontal" => {
                    let streaks = periodic_fbm(u, v, 6, 96, 4, 109);
                    let fine = periodic_value_noise(u, v, 24, 256, 127);
                    0.70 * streaks + 0.30 * fine
                }
                "fiber_ribbed_micro" => {
                    let ribs = (u * 96.0 * std::f32::consts::TAU).sin() * 0.5 + 0.5;
                    let fine = periodic_fbm(u, v, 128, 16, 3, 139);
                    let h = hash_periodic(x as u32, y as u32, n as u32, n as u32, 149);
                    let fleck = if h > 0.992 { 1.4 } else { 0.0 };
                    0.45 * ribs + 0.55 * fine + fleck
                }
                "grain_fine_35mm" => {
                    let g1 = periodic_value_noise(u, v, 128, 128, 163);
                    let g2 = periodic_value_noise(u, v, 256, 256, 179);
                    0.55 * g1 + 0.45 * g2
                }
                "grain_high_iso" => {
                    let g1 = hash_periodic(x as u32, y as u32, n as u32, n as u32, 193);
                    let g2 = hash_periodic(x as u32, y as u32, n as u32, n as u32, 199);
                    let clump = periodic_value_noise(u, v, 192, 192, 211);
                    0.35 * g1 + 0.35 * g2 + 0.30 * clump
                }
                "grain_velvet_matte" => {
                    let haze = periodic_fbm(u, v, 16, 16, 3, 223);
                    let velvet = periodic_value_noise(u, v, 192, 192, 229);
                    0.5 * haze + 0.5 * velvet
                }
                "grain_heavy_emulsion" => {
                    let patina = periodic_fbm(u, v, 6, 6, 4, 241);
                    let coarse = periodic_value_noise(u, v, 128, 128, 251);
                    let grit = hash_periodic(x as u32, y as u32, n as u32, n as u32, 263);
                    0.35 * patina + 0.40 * coarse + 0.25 * grit
                }
                "grit_xerox_reticulation" => {
                    let base = periodic_fbm(u, v, 32, 32, 4, 277);
                    let sharp = hash_periodic(x as u32, y as u32, n as u32, n as u32, 283);
                    let combined = 0.55 * base + 0.45 * sharp;
                    // High-kurtosis S-push for crisp dark/bright toner grit
                    let centered = combined - 0.5;
                    0.5 + centered.signum() * centered.abs().powf(0.65)
                }
                "grit_scratched_print" => {
                    let distress = periodic_fbm(u, v, 4, 128, 4, 307);
                    let h = periodic_value_noise(u, v, 8, 256, 313);
                    let scratch = if h > 0.88 { (h - 0.88) * 8.0 } else { 0.0 };
                    let grit = hash_periodic(x as u32, y as u32, n as u32, n as u32, 331);
                    0.45 * distress + 0.25 * grit + 0.30 * scratch
                }
                "base_organic_grain" => {
                    let c1 = periodic_value_noise(u, v, 96, 96, 349);
                    let c2 = periodic_value_noise(u, v, 192, 192, 359);
                    let c3 = periodic_value_noise(u, v, 384, 384, 373);
                    0.40 * c1 + 0.40 * c2 + 0.20 * c3
                }
                "base_halftone_screen" => {
                    // Exact periodic 45-degree rotated dot screen:
                    // integer frequency M ensures sin(2*pi*M*(u+v)) and sin(2*pi*M*(u-v)) wrap seamlessly.
                    let m = 48.0_f32;
                    let a = (u + v) * m * std::f32::consts::TAU;
                    let b = (u - v) * m * std::f32::consts::TAU;
                    let dot = 0.5 + 0.25 * (a.cos() + b.cos());
                    let paper = periodic_value_noise(u, v, 64, 64, 389);
                    0.82 * dot + 0.18 * paper
                }
                _ => periodic_fbm(u, v, 32, 32, 4, 401),
            };
            raw[y * n + x] = val;
        }
    }

    // Normalize raw field to exact target mean & std while clamping cleanly to 0..=255.
    let count = raw.len() as f64;
    let mean = raw.iter().map(|&v| f64::from(v)).sum::<f64>() / count;
    let var = raw
        .iter()
        .map(|&v| {
            let d = f64::from(v) - mean;
            d * d
        })
        .sum::<f64>()
        / count;
    let std = var.sqrt().max(1e-5);

    let data: Vec<u8> = raw
        .into_iter()
        .map(|v| {
            let z = (f64::from(v) - mean) / std;
            let mapped = f64::from(target_mean) + z * f64::from(target_std);
            mapped.round().clamp(0.0, 255.0) as u8
        })
        .collect();

    TextureTile {
        width: n as u32,
        height: n as u32,
        data,
    }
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

        // Importing a non-512x512 user PNG normalizes it to 512x512 R8 on disk and on load.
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
