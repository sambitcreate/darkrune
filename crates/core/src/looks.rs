//! First-class repeatable Creative Looks (`.rlook.json`) combining pre-grade
//! `RecipePatch` conditioning, ordered `CreativeLayer` analog stacks, deterministic
//! per-photo seed policies, macro controls, remixing, variation, and atomic persistence.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::creative::{
    ActiveLookMeta, BlendMode, BorderStyle, CreativeLayer, CreativeLayerKind, GradientStop,
    HalftonePattern, LightLeakStyle, MAX_CREATIVE_LAYERS, TextureStackMode,
};
use crate::creative_math::{hash_u32_to_f32, pcg_hash_u32, splitmix64_step};
use crate::patch::{
    BwPatch, ColorWheelPatch, CurveChannelPatch, HslBandId, HslBandPatch, RecipePatch, ScalarOp,
    ToneCurvesPatch, blend_recipes, recipe_to_sparse_patch,
};
use crate::session::atomic_write_bytes;
use crate::{CoreError, DevelopRecipe, WbPreset};

/// Schema version tag embedded in `.rlook.json` files.
pub const LOOK_SCHEMA_VERSION: u32 = 1;

/// Maximum serialized `.rlook.json` size accepted when loading or importing (`1 MiB`).
pub const MAX_LOOK_BYTES: usize = 1024 * 1024;

/// File extension for persisted repeatable Creative Looks.
pub const LOOK_FILE_EXTENSION: &str = ".rlook.json";

const fn default_look_schema_version() -> u32 {
    LOOK_SCHEMA_VERSION
}

fn default_author() -> String {
    "Rune Darkroom".to_owned()
}

/// Controls how `DevelopRecipe.look_seed` is computed when applying a [`CreativeLook`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum SeedPolicy {
    /// Always sets the exact same `look_seed` on every frame.
    Locked { seed: u64 },
    /// Deterministically hashes `(photo_key, salt)` so every photo in a batch receives unique,
    /// repeatable grain/dust/texture placement.
    PerPhotoDeterministic { salt: u64 },
}

impl Default for SeedPolicy {
    fn default() -> Self {
        Self::PerPhotoDeterministic {
            salt: 0x5255_4E45_4C4F_4F4B,
        }
    }
}

/// Structured lineage & aesthetic taxonomy for a [`CreativeLook`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LookDna {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stock_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub substrate_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub process_ids: Vec<String>,
    #[serde(default)]
    pub aesthetic_family: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parent_looks: Vec<String>,
}

/// Semantic macro slider target exposed in GUI / CLI / MCP Look cards.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LookMacroTarget {
    TextureStrength,
    GrainAmount,
    HalationBloom,
    MatteLift,
    BorderWidth,
    ColorStrength,
}

/// High-level macro control bundled with a [`CreativeLook`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LookMacro {
    pub id: String,
    pub label: String,
    pub description: String,
    pub target: LookMacroTarget,
    pub default_value: f32,
    pub min: f32,
    pub max: f32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub affected_layer_ids: Vec<String>,
}

/// Repeat-pliable Creative Look persisted as `.rlook.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CreativeLook {
    #[serde(default = "default_look_schema_version")]
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_author")]
    pub author: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub mood: Vec<String>,
    #[serde(default)]
    pub dna: LookDna,
    #[serde(default)]
    pub seed_policy: SeedPolicy,
    #[serde(default)]
    pub recipe_patch: RecipePatch,
    #[serde(default)]
    pub creative_layers: Vec<CreativeLayer>,
    #[serde(default)]
    pub macros: Vec<LookMacro>,
}

impl CreativeLook {
    /// Returns a sanitized copy with bounded layers and clean metadata.
    pub fn sanitized(&self) -> Self {
        let mut out = self.clone();
        out.schema_version = LOOK_SCHEMA_VERSION;
        out.id = sanitize_look_slug(&out.id).unwrap_or_else(|_| "custom_look".to_owned());
        out.name = if out.name.trim().is_empty() {
            out.id.replace(['_', '-'], " ")
        } else {
            out.name.trim().to_owned()
        };
        // Never allow embedded Looks to overwrite user crop/geometry.
        out.recipe_patch.geometry = None;
        out.creative_layers = out
            .creative_layers
            .iter()
            .take(MAX_CREATIVE_LAYERS)
            .map(CreativeLayer::sanitized)
            .collect();
        out
    }

    pub fn slug(&self) -> Result<String, CoreError> {
        sanitize_look_slug(&self.id)
    }
}

/// Randomization intensity mode for [`randomize_look_variation`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VariationMode {
    /// Only rerolls deterministic seeds (new grain/dust/paper orientation, zero tone shift).
    #[default]
    SeedOnly,
    /// Rerolls seeds plus subtle `±12%` opacity/fill/scale variation.
    Subtle,
    /// Rerolls seeds plus bolder `±30%` opacity/scale/contrast/tint variation.
    Wild,
}

impl VariationMode {
    pub fn from_cli_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "seed" | "seed_only" | "reroll" => Some(Self::SeedOnly),
            "subtle" | "mild" => Some(Self::Subtle),
            "wild" | "bold" | "experimental" => Some(Self::Wild),
            _ => None,
        }
    }
}

/// Computes a deterministic 64-bit photo seed from `(photo_key, salt)` via FNV-1a + SplitMix64.
pub fn compute_photo_seed(photo_key: Option<&str>, salt: u64) -> u64 {
    let mut hash: u64 = 0xCBF2_9CE4_8422_2325 ^ salt;
    if let Some(key) = photo_key {
        for &b in key.as_bytes() {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
        }
    }
    splitmix64_step(&mut hash)
}

/// Validates and converts a Look ID or name into a traversal-safe `[a-z0-9_-]` filename stem.
pub fn sanitize_look_slug(name: &str) -> Result<String, CoreError> {
    let trimmed = name
        .trim()
        .strip_suffix(LOOK_FILE_EXTENSION)
        .unwrap_or(name.trim());
    if trimmed.is_empty() {
        return Err(CoreError::Validation(
            "Look name/id cannot be empty".to_owned(),
        ));
    }
    if trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
        || trimmed.starts_with('.')
    {
        return Err(CoreError::Validation(format!(
            "Invalid look id '{name}': path separators, leading dots, and '..' are forbidden"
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
            "Look id '{name}' contains no valid alphanumeric characters"
        )));
    }
    Ok(slug)
}

/// Returns the default user Looks directory (`~/.config/rune-darkroom/looks`).
pub fn default_looks_dir() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("rune-darkroom").join("looks");
    }
    if let Some(home) = std::env::var_os("HOME")
        && !home.is_empty()
    {
        return PathBuf::from(home)
            .join(".config")
            .join("rune-darkroom")
            .join("looks");
    }
    PathBuf::from(".rune-darkroom-looks")
}

fn look_path_in_dir(dir: &Path, id_or_name: &str) -> Result<PathBuf, CoreError> {
    let slug = sanitize_look_slug(id_or_name)?;
    let path = dir.join(format!("{slug}{LOOK_FILE_EXTENSION}"));
    if path.parent() != Some(dir) {
        return Err(CoreError::Validation(format!(
            "Refusing look path outside looks directory: '{id_or_name}'"
        )));
    }
    Ok(path)
}

/// Atomically saves `look` under `~/.config/rune-darkroom/looks/<slug>.rlook.json`.
pub fn save_user_look(look: &CreativeLook) -> Result<PathBuf, CoreError> {
    save_user_look_in_dir(&default_looks_dir(), look)
}

/// Atomically saves `look` under `dir/<slug>.rlook.json` via temp-dotfile + `sync_all` + `rename`.
pub fn save_user_look_in_dir(dir: &Path, look: &CreativeLook) -> Result<PathBuf, CoreError> {
    let clean = look.sanitized();
    let path = look_path_in_dir(dir, &clean.id)?;
    let json = serde_json::to_string_pretty(&clean)?;
    if json.len() > MAX_LOOK_BYTES {
        return Err(CoreError::Validation(format!(
            "Serialized look exceeds maximum size of {MAX_LOOK_BYTES} bytes"
        )));
    }
    std::fs::create_dir_all(dir)?;
    atomic_write_bytes(&path, json.as_bytes())?;
    Ok(path)
}

/// Loads a user look by ID or name from `~/.config/rune-darkroom/looks`.
pub fn load_user_look(id_or_name: &str) -> Result<CreativeLook, CoreError> {
    load_user_look_in_dir(&default_looks_dir(), id_or_name)
}

/// Loads a user look by ID or name from `dir`, enforcing [`MAX_LOOK_BYTES`].
pub fn load_user_look_in_dir(dir: &Path, id_or_name: &str) -> Result<CreativeLook, CoreError> {
    let path = look_path_in_dir(dir, id_or_name)?;
    if !path.is_file() {
        return Err(CoreError::UnknownPreset(id_or_name.to_owned()));
    }
    import_look_from_path(&path)
}

/// Lists all valid user `.rlook.json` files saved in `~/.config/rune-darkroom/looks`.
pub fn list_user_looks() -> Result<Vec<CreativeLook>, CoreError> {
    list_user_looks_in_dir(&default_looks_dir())
}

/// Lists all valid user `.rlook.json` files saved in `dir`, sorted by name.
pub fn list_user_looks_in_dir(dir: &Path) -> Result<Vec<CreativeLook>, CoreError> {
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
        if fname.starts_with('.') || !fname.ends_with(LOOK_FILE_EXTENSION) {
            continue;
        }
        if let Ok(look) = import_look_from_path(&path) {
            out.push(look);
        }
    }
    out.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(out)
}

/// Deletes a user look from `~/.config/rune-darkroom/looks`.
pub fn delete_user_look(id_or_name: &str) -> Result<bool, CoreError> {
    delete_user_look_in_dir(&default_looks_dir(), id_or_name)
}

/// Deletes a user look from `dir`. Returns `Ok(true)` if removed.
pub fn delete_user_look_in_dir(dir: &Path, id_or_name: &str) -> Result<bool, CoreError> {
    let path = look_path_in_dir(dir, id_or_name)?;
    if !path.exists() {
        return Ok(false);
    }
    std::fs::remove_file(&path)?;
    Ok(true)
}

/// Atomically exports `look` to an arbitrary `.rlook.json` / `.json` file path.
pub fn export_look_to_path(look: &CreativeLook, path: &Path) -> Result<(), CoreError> {
    let clean = look.sanitized();
    let json = serde_json::to_string_pretty(&clean)?;
    if json.len() > MAX_LOOK_BYTES {
        return Err(CoreError::Validation(format!(
            "Serialized look exceeds maximum size of {MAX_LOOK_BYTES} bytes"
        )));
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    atomic_write_bytes(path, json.as_bytes())
}

/// Imports and validates a [`CreativeLook`] from `path`, enforcing [`MAX_LOOK_BYTES`].
pub fn import_look_from_path(path: &Path) -> Result<CreativeLook, CoreError> {
    let meta = std::fs::metadata(path)?;
    if meta.len() as usize > MAX_LOOK_BYTES {
        return Err(CoreError::Validation(format!(
            "Look file '{}' exceeds maximum size of {MAX_LOOK_BYTES} bytes",
            path.display()
        )));
    }
    let text = std::fs::read_to_string(path)?;
    let parsed: CreativeLook = serde_json::from_str(&text)?;
    Ok(parsed.sanitized())
}

/// Resolves a built-in OR user [`CreativeLook`] by ID or display name.
pub fn resolve_look(id_or_name: &str, user_dir: Option<&Path>) -> Result<CreativeLook, CoreError> {
    let trimmed = id_or_name.trim();
    let slug = sanitize_look_slug(trimmed).unwrap_or_default();

    if let Some(found) = builtin_looks().into_iter().find(|l| {
        l.id == slug || l.id.eq_ignore_ascii_case(trimmed) || l.name.eq_ignore_ascii_case(trimmed)
    }) {
        return Ok(found);
    }

    let dir = user_dir
        .map(PathBuf::from)
        .unwrap_or_else(default_looks_dir);
    if let Ok(user_look) = load_user_look_in_dir(&dir, trimmed) {
        return Ok(user_look);
    }

    Err(CoreError::UnknownPreset(id_or_name.to_owned()))
}

/// Applies `look` onto `target` at `intensity` (`0.0..=1.0`), ALWAYS preserving `target.geometry`
/// (and optionally preserving white balance when `preserve_wb == true`).
pub fn apply_look_to_recipe(
    target: &mut DevelopRecipe,
    look: &CreativeLook,
    intensity: f32,
    photo_key: Option<&str>,
    preserve_wb: bool,
) -> Result<(), CoreError> {
    let s = if intensity.is_finite() {
        intensity.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let clean_look = look.sanitized();
    let saved_geometry = target.geometry;
    let saved_wb = (target.wb_preset, target.temperature, target.tint);

    // 1. Build target develop grade from clean default + look.recipe_patch (preserving geometry).
    let mut look_recipe = DevelopRecipe {
        geometry: saved_geometry,
        ..DevelopRecipe::default()
    };
    clean_look.recipe_patch.apply_to(&mut look_recipe, None)?;
    look_recipe.geometry = saved_geometry;

    let mut blended = blend_recipes(target, &look_recipe, s);
    blended.geometry = saved_geometry;
    if preserve_wb {
        blended.wb_preset = saved_wb.0;
        blended.temperature = saved_wb.1;
        blended.tint = saved_wb.2;
    }

    // 2. Scale creative layers by intensity while preserving stack order.
    blended.creative_layers = clean_look
        .creative_layers
        .iter()
        .take(MAX_CREATIVE_LAYERS)
        .map(|l| {
            let mut scaled = l.sanitized();
            // Keep physical BorderFrame opaque unless intensity is near zero.
            if !matches!(scaled.kind, CreativeLayerKind::BorderFrame { .. }) {
                scaled.opacity = (scaled.opacity * s).clamp(0.0, 1.0);
            } else if s <= 1e-4 {
                scaled.opacity = 0.0;
            }
            scaled
        })
        .collect();

    // 3. Resolve deterministic look_seed from SeedPolicy.
    blended.look_seed = match clean_look.seed_policy {
        SeedPolicy::Locked { seed } => seed,
        SeedPolicy::PerPhotoDeterministic { salt } => compute_photo_seed(photo_key, salt),
    };

    blended.active_look = Some(ActiveLookMeta {
        id: clean_look.id.clone(),
        name: clean_look.name.clone(),
        intensity: s,
        remixed_from: clean_look.dna.parent_looks.clone(),
    });
    blended.preset_name = None;

    *target = blended.sanitized();
    Ok(())
}

/// Remixes two [`CreativeLook`]s at `mix` (`0.0` = all `look_a`, `1.0` = all `look_b`),
/// blending develop patches, interleaving creative stacks while respecting stage order,
/// and recording `dna.parent_looks`.
pub fn remix_looks(
    look_a: &CreativeLook,
    look_b: &CreativeLook,
    mix: f32,
    new_id: Option<&str>,
    new_name: Option<&str>,
) -> CreativeLook {
    let t = if mix.is_finite() {
        mix.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let a = look_a.sanitized();
    let b = look_b.sanitized();

    let mut rec_a = DevelopRecipe::default();
    let _ = a.recipe_patch.apply_to(&mut rec_a, None);
    let mut rec_b = DevelopRecipe::default();
    let _ = b.recipe_patch.apply_to(&mut rec_b, None);
    let blended_rec = blend_recipes(&rec_a, &rec_b, t);
    let mut mixed_patch = recipe_to_sparse_patch(&blended_rec);
    mixed_patch.geometry = None;
    mixed_patch.creative_layers = None;
    mixed_patch.look_seed = None;

    // Interleave layers from A (scaled by 1-t) and B (scaled by t), preserving PreTonemap
    // optics first, middle display layers, FilmLut near end, and BorderFrame last.
    let mut combined: Vec<CreativeLayer> = Vec::new();
    for (idx, l) in a.creative_layers.iter().enumerate() {
        let w = 1.0 - t;
        if w > 0.08 {
            let mut copy = l.clone();
            copy.id = format!("a_{}_{}", idx, copy.id);
            if !matches!(copy.kind, CreativeLayerKind::BorderFrame { .. }) {
                copy.opacity = (copy.opacity * w).clamp(0.0, 1.0);
            }
            combined.push(copy);
        }
    }
    for (idx, l) in b.creative_layers.iter().enumerate() {
        if t > 0.08 {
            let mut copy = l.clone();
            copy.id = format!("b_{}_{}", idx, copy.id);
            if !matches!(copy.kind, CreativeLayerKind::BorderFrame { .. }) {
                copy.opacity = (copy.opacity * t).clamp(0.0, 1.0);
            }
            // Avoid double border frames: keep dominant side's border only.
            if matches!(copy.kind, CreativeLayerKind::BorderFrame { .. })
                && combined
                    .iter()
                    .any(|x| matches!(x.kind, CreativeLayerKind::BorderFrame { .. }))
            {
                if t >= 0.5 {
                    combined.retain(|x| !matches!(x.kind, CreativeLayerKind::BorderFrame { .. }));
                    combined.push(copy);
                }
                continue;
            }
            combined.push(copy);
        }
    }

    // Order cleanly: PreTonemap -> Headroom -> BaseSubstrate -> Textures/Grain/Optics -> FilmLut -> BorderFrame
    combined.sort_by_key(|l| match l.kind {
        CreativeLayerKind::Halation { .. }
        | CreativeLayerKind::Bloom { .. }
        | CreativeLayerKind::LensBlur { .. }
        | CreativeLayerKind::ChromaticDispersion { .. } => 0u8,
        CreativeLayerKind::TonalHeadroom { .. } => 1,
        CreativeLayerKind::BaseSubstrate { .. } => 2,
        CreativeLayerKind::TextureStack { .. }
        | CreativeLayerKind::AnalogGrain { .. }
        | CreativeLayerKind::DustAndScratches { .. }
        | CreativeLayerKind::LightLeak { .. }
        | CreativeLayerKind::GradientMap { .. }
        | CreativeLayerKind::Halftone { .. } => 3,
        CreativeLayerKind::FilmLut { .. } => 4,
        CreativeLayerKind::BorderFrame { .. } => 5,
    });
    combined.truncate(MAX_CREATIVE_LAYERS);

    let mut tags = a.tags.clone();
    for tag in &b.tags {
        if !tags.contains(tag) {
            tags.push(tag.clone());
        }
    }
    let mut mood = a.mood.clone();
    for m in &b.mood {
        if !mood.contains(m) {
            mood.push(m.clone());
        }
    }

    let id = new_id
        .and_then(|s| sanitize_look_slug(s).ok())
        .unwrap_or_else(|| {
            sanitize_look_slug(&format!("remix_{}_{}", a.id, b.id))
                .unwrap_or_else(|_| "remix_look".to_owned())
        });
    let name = new_name
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{} × {}", a.name, b.name));

    let salt = compute_photo_seed(Some(&id), 0x5245_4D49_5800_0001);

    CreativeLook {
        schema_version: LOOK_SCHEMA_VERSION,
        id,
        name,
        description: format!(
            "Remix of {} ({:.0}%) and {} ({:.0}%).",
            a.name,
            (1.0 - t) * 100.0,
            b.name,
            t * 100.0
        ),
        author: "Remix".to_owned(),
        tags,
        mood,
        dna: LookDna {
            stock_id: if t < 0.5 {
                a.dna.stock_id
            } else {
                b.dna.stock_id
            },
            substrate_id: if t < 0.5 {
                a.dna.substrate_id
            } else {
                b.dna.substrate_id
            },
            process_ids: {
                let mut p = a.dna.process_ids;
                for item in b.dna.process_ids {
                    if !p.contains(&item) {
                        p.push(item);
                    }
                }
                p
            },
            aesthetic_family: "Remix".to_owned(),
            parent_looks: vec![a.id, b.id],
        },
        seed_policy: SeedPolicy::PerPhotoDeterministic { salt },
        recipe_patch: mixed_patch,
        creative_layers: combined,
        macros: a.macros,
    }
    .sanitized()
}

/// Produces a deterministic randomized variation of `look` under `mode` and `seed`.
pub fn randomize_look_variation(
    look: &CreativeLook,
    mode: VariationMode,
    seed: u64,
) -> CreativeLook {
    let mut out = look.sanitized();
    let mut st = seed ^ 0xA5A5_5A5A_F0F0_0F0F;
    let next_seed = splitmix64_step(&mut st);

    out.seed_policy = match out.seed_policy {
        SeedPolicy::Locked { .. } => SeedPolicy::Locked { seed: next_seed },
        SeedPolicy::PerPhotoDeterministic { .. } => {
            SeedPolicy::PerPhotoDeterministic { salt: next_seed }
        }
    };

    let jitter_amp = match mode {
        VariationMode::SeedOnly => 0.0_f32,
        VariationMode::Subtle => 0.12_f32,
        VariationMode::Wild => 0.30_f32,
    };

    for (idx, layer) in out.creative_layers.iter_mut().enumerate() {
        let lseed = splitmix64_step(&mut st);
        layer.seed = lseed;
        if jitter_amp <= 0.0 {
            continue;
        }
        let h0 = pcg_hash_u32((lseed as u32) ^ (idx as u32));
        let h1 = pcg_hash_u32(h0 ^ 0x9E37_79B9);
        let h2 = pcg_hash_u32(h1 ^ 0x85EB_CA6B);
        let d0 = (hash_u32_to_f32(h0) * 2.0 - 1.0) * jitter_amp;
        let d1 = (hash_u32_to_f32(h1) * 2.0 - 1.0) * jitter_amp;
        let d2 = (hash_u32_to_f32(h2) * 2.0 - 1.0) * jitter_amp;

        if !matches!(layer.kind, CreativeLayerKind::BorderFrame { .. }) {
            layer.opacity = (layer.opacity * (1.0 + d0)).clamp(0.1, 1.0);
            if layer.blend_mode.is_special_eight() {
                layer.fill_opacity = (layer.fill_opacity * (1.0 + d1)).clamp(0.1, 1.0);
            }
        }
        match &mut layer.kind {
            CreativeLayerKind::TextureStack {
                scale,
                contrast,
                tint,
                ..
            } => {
                *scale = (*scale * (1.0 + d1)).clamp(0.4, 4.0);
                *contrast = (*contrast + d2 * 0.4).clamp(-0.6, 0.8);
                if mode == VariationMode::Wild {
                    tint[0] = (tint[0] + d0 * 0.08).clamp(0.8, 1.0);
                    tint[2] = (tint[2] - d0 * 0.08).clamp(0.8, 1.0);
                }
            }
            CreativeLayerKind::AnalogGrain { amount, size, .. } => {
                *amount = (*amount * (1.0 + d0)).clamp(0.05, 0.85);
                *size = (*size + d1 * 0.25).clamp(0.1, 0.95);
            }
            CreativeLayerKind::LightLeak {
                position,
                angle_deg,
                ..
            } => {
                position[0] = (position[0] + d0 * 0.35).clamp(0.0, 1.0);
                position[1] = (position[1] + d1 * 0.35).clamp(0.0, 1.0);
                *angle_deg = (*angle_deg + d2 * 90.0).clamp(-180.0, 180.0);
            }
            CreativeLayerKind::FilmLut {
                shadow_toe_crush,
                matte_white_cap,
                ..
            } => {
                *shadow_toe_crush = (*shadow_toe_crush + d0 * 0.04).clamp(0.0, 0.16);
                *matte_white_cap = (*matte_white_cap + d1 * 0.03).clamp(0.84, 0.99);
            }
            _ => {}
        }
        *layer = layer.sanitized();
    }

    out
}

/// Captures the current develop grade (excluding crop/geometry) and creative layer stack
/// from `recipe` into a repeatable `.rlook.json` [`CreativeLook`].
pub fn extract_look_from_recipe(
    id: &str,
    name: &str,
    description: &str,
    recipe: &DevelopRecipe,
) -> Result<CreativeLook, CoreError> {
    let slug = sanitize_look_slug(id)?;
    let clean = recipe.clone().sanitized();
    let mut patch = recipe_to_sparse_patch(&clean);
    patch.geometry = None;
    patch.creative_layers = None;
    patch.look_seed = None;

    let salt = if clean.look_seed != 0 {
        clean.look_seed
    } else {
        compute_photo_seed(Some(&slug), 0x4558_5452_4143_5401)
    };

    Ok(CreativeLook {
        schema_version: LOOK_SCHEMA_VERSION,
        id: slug,
        name: if name.trim().is_empty() {
            id.trim().to_owned()
        } else {
            name.trim().to_owned()
        },
        description: description.trim().to_owned(),
        author: "User".to_owned(),
        tags: vec!["custom".to_owned()],
        mood: vec!["custom".to_owned()],
        dna: LookDna {
            stock_id: None,
            substrate_id: None,
            process_ids: Vec::new(),
            aesthetic_family: "Custom".to_owned(),
            parent_looks: clean
                .active_look
                .as_ref()
                .map(|m| vec![m.id.clone()])
                .unwrap_or_default(),
        },
        seed_policy: SeedPolicy::PerPhotoDeterministic { salt },
        recipe_patch: patch,
        creative_layers: clean.creative_layers,
        macros: default_standard_macros(),
    }
    .sanitized())
}

fn default_standard_macros() -> Vec<LookMacro> {
    vec![
        LookMacro {
            id: "texture".to_owned(),
            label: "Texture".to_owned(),
            description: "Scales substrate and texture interference opacity.".to_owned(),
            target: LookMacroTarget::TextureStrength,
            default_value: 1.0,
            min: 0.0,
            max: 1.5,
            affected_layer_ids: Vec::new(),
        },
        LookMacro {
            id: "grain".to_owned(),
            label: "Grain".to_owned(),
            description: "Scales analog film grain intensity.".to_owned(),
            target: LookMacroTarget::GrainAmount,
            default_value: 1.0,
            min: 0.0,
            max: 1.5,
            affected_layer_ids: Vec::new(),
        },
        LookMacro {
            id: "matte".to_owned(),
            label: "Matte Finish".to_owned(),
            description: "Adjusts post-texture matte toe and paper white cap.".to_owned(),
            target: LookMacroTarget::MatteLift,
            default_value: 1.0,
            min: 0.0,
            max: 1.5,
            affected_layer_ids: Vec::new(),
        },
    ]
}

fn headroom_layer(shadow_lift: f32, highlight_pull: f32) -> CreativeLayer {
    CreativeLayer::new(
        "headroom",
        "Tonal Headroom Guard",
        CreativeLayerKind::TonalHeadroom {
            shadow_lift,
            shadow_range_lo: 0.0,
            shadow_range_hi: 71.0 / 255.0,
            highlight_pull,
            highlight_range_lo: 61.0 / 255.0,
            highlight_range_hi: 1.0,
        },
    )
}

fn base_substrate_layer(
    paper: &str,
    grain_op: f32,
    halftone_op: f32,
    paper_op: f32,
) -> CreativeLayer {
    CreativeLayer::new(
        "base_substrate",
        "Base Substrate (50% Soft Light)",
        CreativeLayerKind::BaseSubstrate {
            grain_texture_id: "base_organic_grain".to_owned(),
            grain_opacity: grain_op,
            halftone_texture_id: "base_halftone_screen".to_owned(),
            halftone_opacity: halftone_op,
            paper_texture_id: paper.to_owned(),
            paper_opacity: paper_op,
            scale: 1.0,
            orthogonal_weave: true,
        },
    )
}

/// Returns all 14 curated built-in repeatable Creative Looks spanning 7 aesthetic families
/// plus pre-tonemap optical halation/bloom/dispersion and physical print/border showcases.
pub fn builtin_looks() -> Vec<CreativeLook> {
    let s = |v: &str| v.to_owned();
    let sv = |items: &[&str]| items.iter().map(|i| (*i).to_owned()).collect::<Vec<_>>();

    vec![
        // 1. Warm Editorial — Portra 400 on Cotton Rag
        CreativeLook {
            schema_version: LOOK_SCHEMA_VERSION,
            id: s("portra_400_cotton"),
            name: s("Portra 400 Cotton Print"),
            description: s(
                "Warm golden editorial negative on archival cotton rag with coupled tonal headroom, dual-scale base substrate, and post-texture matte Portra LUT.",
            ),
            author: default_author(),
            tags: sv(&["editorial", "portrait", "film", "cotton", "warm"]),
            mood: sv(&["warm", "editorial", "soft", "golden", "refined"]),
            dna: LookDna {
                stock_id: Some(s("portra_400")),
                substrate_id: Some(s("cotton_rag_fine_art")),
                process_ids: sv(&["pull_minus_1"]),
                aesthetic_family: s("Warm Editorial"),
                parent_looks: Vec::new(),
            },
            seed_policy: SeedPolicy::PerPhotoDeterministic { salt: 1001 },
            recipe_patch: RecipePatch {
                exposure: Some(ScalarOp::Set(0.12)),
                contrast: Some(ScalarOp::Set(0.08)),
                highlights: Some(ScalarOp::Set(-0.28)),
                shadows: Some(ScalarOp::Set(0.20)),
                wb_preset: Some(WbPreset::Custom),
                temperature: Some(ScalarOp::Set(0.14)),
                tint: Some(ScalarOp::Set(0.04)),
                vibrance: Some(ScalarOp::Set(0.12)),
                saturation: Some(ScalarOp::Set(-0.04)),
                ..RecipePatch::default()
            },
            creative_layers: vec![
                headroom_layer(0.20, 0.16),
                base_substrate_layer("paper_cotton_rag", 0.36, 0.08, 0.24),
                {
                    let mut l = CreativeLayer::new(
                        "cotton_stack",
                        "Cotton Rag Paper Burn",
                        CreativeLayerKind::TextureStack {
                            texture_id: s("paper_cotton_rag"),
                            secondary_texture_id: Some(s("grain_fine_35mm")),
                            mode: TextureStackMode::PaperBurn,
                            pass_count: 2,
                            scale: 1.0,
                            contrast: 0.05,
                            randomize_passes: true,
                            tint: [1.0, 0.97, 0.92],
                            tint_strength: 0.18,
                        },
                    );
                    l.opacity = 0.42;
                    l.fill_opacity = 0.65;
                    l
                },
                CreativeLayer::new(
                    "film_lut",
                    "Post-Texture Portra 400 LUT",
                    CreativeLayerKind::FilmLut {
                        profile_id: s("warm_portra"),
                        strength: 0.85,
                        shadow_toe_crush: 0.04,
                        matte_white_cap: 0.95,
                        dither: 0.004,
                    },
                ),
            ],
            macros: default_standard_macros(),
        },
        // 2. Nocturnal Neon — CineStill 800T Halation
        CreativeLook {
            schema_version: LOOK_SCHEMA_VERSION,
            id: s("cinestill_800t_halation"),
            name: s("CineStill 800T Halation"),
            description: s(
                "Tungsten motion-picture night stock with pre-tonemap HDR red/orange backing halation, subtle mist bloom, high-ISO negative grain, and teal-shadow cinema LUT.",
            ),
            author: default_author(),
            tags: sv(&["night", "neon", "halation", "cinema", "tungsten"]),
            mood: sv(&["nocturnal", "neon", "cinematic", "moody", "cool"]),
            dna: LookDna {
                stock_id: Some(s("cinestill_800t")),
                substrate_id: Some(s("high_iso_negative_base")),
                process_ids: sv(&["promist_halation", "push_plus_2"]),
                aesthetic_family: s("Nocturnal Cinema"),
                parent_looks: Vec::new(),
            },
            seed_policy: SeedPolicy::PerPhotoDeterministic { salt: 2002 },
            recipe_patch: RecipePatch {
                contrast: Some(ScalarOp::Set(0.20)),
                highlights: Some(ScalarOp::Set(-0.22)),
                shadows: Some(ScalarOp::Set(0.10)),
                wb_preset: Some(WbPreset::Custom),
                temperature: Some(ScalarOp::Set(-0.18)),
                tint: Some(ScalarOp::Set(0.03)),
                shadows_wheel: Some(ColorWheelPatch {
                    hue_x: Some(ScalarOp::Set(-0.14)),
                    hue_y: Some(ScalarOp::Set(-0.08)),
                    luma: None,
                    reset: None,
                }),
                ..RecipePatch::default()
            },
            creative_layers: vec![
                CreativeLayer::new(
                    "halation",
                    "Backing Red Halation",
                    CreativeLayerKind::Halation {
                        amount: 0.82,
                        threshold: 1.05,
                        radius: 0.65,
                        scatter: 0.60,
                        red_shift: 0.78,
                        tint: [1.0, 0.24, 0.08],
                    },
                ),
                CreativeLayer::new(
                    "bloom",
                    "Pro-Mist Specular Bloom",
                    CreativeLayerKind::Bloom {
                        amount: 0.35,
                        threshold: 1.15,
                        radius: 0.50,
                        warmth: 0.15,
                        contrast_preserve: 0.65,
                    },
                ),
                headroom_layer(0.18, 0.12),
                {
                    let mut l = CreativeLayer::new(
                        "iso800_stack",
                        "High-ISO Screen+Diff Grain",
                        CreativeLayerKind::TextureStack {
                            texture_id: s("grain_high_iso"),
                            secondary_texture_id: Some(s("grain_fine_35mm")),
                            mode: TextureStackMode::ScreenDiff,
                            pass_count: 3,
                            scale: 1.2,
                            contrast: 0.12,
                            randomize_passes: true,
                            tint: [0.90, 0.97, 1.0],
                            tint_strength: 0.16,
                        },
                    );
                    l.opacity = 0.45;
                    l.fill_opacity = 0.55;
                    l
                },
                CreativeLayer::new(
                    "film_lut",
                    "Tungsten Cinema LUT",
                    CreativeLayerKind::FilmLut {
                        profile_id: s("tungsten_cine"),
                        strength: 0.88,
                        shadow_toe_crush: 0.07,
                        matte_white_cap: 0.96,
                        dither: 0.004,
                    },
                ),
            ],
            macros: default_standard_macros(),
        },
        // 3. Silver-Gelatin B&W — Ilford HP5+ on Baryta
        CreativeLook {
            schema_version: LOOK_SCHEMA_VERSION,
            id: s("ilford_hp5_baryta"),
            name: s("HP5+ Silver Baryta"),
            description: s(
                "Classic silver-gelatin monochrome printed on warm baryta fiber paper with orthogonal tooth and anchored darkroom blacks.",
            ),
            author: default_author(),
            tags: sv(&["bw", "monochrome", "baryta", "darkroom", "classic"]),
            mood: sv(&["classic", "bw", "timeless", "editorial", "silver-gelatin"]),
            dna: LookDna {
                stock_id: Some(s("hp5_plus_400")),
                substrate_id: Some(s("silver_gelatin_baryta")),
                process_ids: sv(&["ortho_green_filter"]),
                aesthetic_family: s("Silver-Gelatin B&W"),
                parent_looks: Vec::new(),
            },
            seed_policy: SeedPolicy::PerPhotoDeterministic { salt: 3003 },
            recipe_patch: RecipePatch {
                contrast: Some(ScalarOp::Set(0.24)),
                highlights: Some(ScalarOp::Set(-0.25)),
                shadows: Some(ScalarOp::Set(0.12)),
                bw: Some(BwPatch {
                    enabled: Some(true),
                    red: Some(ScalarOp::Set(0.18)),
                    yellow: Some(ScalarOp::Set(0.14)),
                    blue: Some(ScalarOp::Set(-0.32)),
                    ..BwPatch::default()
                }),
                ..RecipePatch::default()
            },
            creative_layers: vec![
                headroom_layer(0.22, 0.16),
                base_substrate_layer("paper_baryta_tooth", 0.44, 0.06, 0.34),
                {
                    let mut l = CreativeLayer::new(
                        "baryta_stack",
                        "Baryta Fiber Paper Burn",
                        CreativeLayerKind::TextureStack {
                            texture_id: s("paper_baryta_tooth"),
                            secondary_texture_id: Some(s("grain_fine_35mm")),
                            mode: TextureStackMode::PaperBurn,
                            pass_count: 2,
                            scale: 1.0,
                            contrast: 0.12,
                            randomize_passes: true,
                            tint: [0.99, 0.96, 0.93],
                            tint_strength: 0.14,
                        },
                    );
                    l.opacity = 0.45;
                    l.fill_opacity = 0.60;
                    l
                },
                CreativeLayer::new(
                    "film_lut",
                    "Acros Silver-Gelatin LUT",
                    CreativeLayerKind::FilmLut {
                        profile_id: s("acros_mono"),
                        strength: 0.90,
                        shadow_toe_crush: 0.08,
                        matte_white_cap: 0.94,
                        dither: 0.004,
                    },
                ),
            ],
            macros: default_standard_macros(),
        },
        // 4. Gritty Zine — Tri-X 400 Xerox Reticulation
        CreativeLook {
            schema_version: LOOK_SCHEMA_VERSION,
            id: s("trix_400_xerox_zine"),
            name: s("Tri-X Xerox Zine"),
            description: s(
                "Pushed underground photocopier zine aesthetic pairing Xerox toner reticulation, Screen+Difference grit, subtle offset halftone, and crushed monochrome blacks.",
            ),
            author: default_author(),
            tags: sv(&["bw", "zine", "xerox", "gritty", "halftone", "punk"]),
            mood: sv(&["gritty", "raw", "zine", "high-contrast", "bw"]),
            dna: LookDna {
                stock_id: Some(s("trix_400")),
                substrate_id: Some(s("xerox_toner_zine")),
                process_ids: sv(&["xerox_zine", "push_plus_2"]),
                aesthetic_family: s("Gritty Zine"),
                parent_looks: Vec::new(),
            },
            seed_policy: SeedPolicy::PerPhotoDeterministic { salt: 4004 },
            recipe_patch: RecipePatch {
                contrast: Some(ScalarOp::Set(0.42)),
                clarity: Some(ScalarOp::Set(0.32)),
                structure: Some(ScalarOp::Set(0.28)),
                bw: Some(BwPatch {
                    enabled: Some(true),
                    red: Some(ScalarOp::Set(0.25)),
                    blue: Some(ScalarOp::Set(-0.40)),
                    ..BwPatch::default()
                }),
                ..RecipePatch::default()
            },
            creative_layers: vec![
                headroom_layer(0.30, 0.22),
                {
                    let mut l = CreativeLayer::new(
                        "xerox_stack",
                        "Xerox Reticulation Stack",
                        CreativeLayerKind::TextureStack {
                            texture_id: s("grit_xerox_reticulation"),
                            secondary_texture_id: Some(s("grain_heavy_emulsion")),
                            mode: TextureStackMode::ScreenDiff,
                            pass_count: 3,
                            scale: 1.1,
                            contrast: 0.35,
                            randomize_passes: true,
                            tint: [0.98, 0.96, 0.92],
                            tint_strength: 0.12,
                        },
                    );
                    l.opacity = 0.65;
                    l.fill_opacity = 0.72;
                    l
                },
                {
                    let mut l = CreativeLayer::new(
                        "halftone",
                        "Offset Zine Halftone",
                        CreativeLayerKind::Halftone {
                            pattern: HalftonePattern::Dot,
                            frequency: 135.0,
                            angle_deg: 45.0,
                            contrast: 0.55,
                            dot_gain: 0.08,
                            ink_color: [0.05, 0.05, 0.06],
                            paper_color: [0.95, 0.93, 0.89],
                            color_mix: 0.25,
                        },
                    );
                    l.blend_mode = BlendMode::SoftLight;
                    l.opacity = 0.32;
                    l
                },
                CreativeLayer::new(
                    "film_lut",
                    "Crushed Zine Toe LUT",
                    CreativeLayerKind::FilmLut {
                        profile_id: s("acros_mono"),
                        strength: 0.92,
                        shadow_toe_crush: 0.13,
                        matte_white_cap: 0.91,
                        dither: 0.005,
                    },
                ),
            ],
            macros: default_standard_macros(),
        },
        // 5. Nostalgic Golden — Kodak Gold 200 Sunburst
        CreativeLook {
            schema_version: LOOK_SCHEMA_VERSION,
            id: s("kodak_gold_sunburst"),
            name: s("Kodak Gold Sunburst"),
            description: s(
                "Sun-drenched 35mm travel negative with warm highlight bloom, organic corner light leak, fine 35mm grain, and golden-amber film print color.",
            ),
            author: default_author(),
            tags: sv(&["warm", "gold", "nostalgic", "light-leak", "summer"]),
            mood: sv(&["nostalgic", "warm", "sunny", "retro", "summer"]),
            dna: LookDna {
                stock_id: Some(s("gold_200")),
                substrate_id: Some(s("fine_35mm_emulsion")),
                process_ids: sv(&["sun_bleached_high_key"]),
                aesthetic_family: s("Nostalgic Golden"),
                parent_looks: Vec::new(),
            },
            seed_policy: SeedPolicy::PerPhotoDeterministic { salt: 5005 },
            recipe_patch: RecipePatch {
                exposure: Some(ScalarOp::Set(0.15)),
                contrast: Some(ScalarOp::Set(0.14)),
                highlights: Some(ScalarOp::Set(-0.24)),
                wb_preset: Some(WbPreset::Custom),
                temperature: Some(ScalarOp::Set(0.24)),
                tint: Some(ScalarOp::Set(0.02)),
                vibrance: Some(ScalarOp::Set(0.18)),
                ..RecipePatch::default()
            },
            creative_layers: vec![
                CreativeLayer::new(
                    "bloom",
                    "Sunlit Warm Bloom",
                    CreativeLayerKind::Bloom {
                        amount: 0.36,
                        threshold: 0.95,
                        radius: 0.55,
                        warmth: 0.55,
                        contrast_preserve: 0.55,
                    },
                ),
                headroom_layer(0.16, 0.14),
                {
                    let mut l = CreativeLayer::new(
                        "gold_grain",
                        "Fine 35mm Emulsion Stack",
                        CreativeLayerKind::TextureStack {
                            texture_id: s("grain_fine_35mm"),
                            secondary_texture_id: None,
                            mode: TextureStackMode::ScreenDiff,
                            pass_count: 2,
                            scale: 1.15,
                            contrast: 0.08,
                            randomize_passes: true,
                            tint: [1.0, 0.95, 0.85],
                            tint_strength: 0.20,
                        },
                    );
                    l.opacity = 0.42;
                    l.fill_opacity = 0.55;
                    l
                },
                {
                    let mut l = CreativeLayer::new(
                        "leak",
                        "Corner Amber Light Leak",
                        CreativeLayerKind::LightLeak {
                            style: LightLeakStyle::CornerGlow,
                            amount: 0.42,
                            position: [0.06, 0.12],
                            angle_deg: 22.0,
                            spread: 0.55,
                            color_a: [1.0, 0.34, 0.06],
                            color_b: [1.0, 0.74, 0.18],
                        },
                    );
                    l.blend_mode = BlendMode::Screen;
                    l.opacity = 0.55;
                    l
                },
                CreativeLayer::new(
                    "film_lut",
                    "Golden Print LUT",
                    CreativeLayerKind::FilmLut {
                        profile_id: s("warm_portra"),
                        strength: 0.82,
                        shadow_toe_crush: 0.04,
                        matte_white_cap: 0.96,
                        dither: 0.004,
                    },
                ),
            ],
            macros: default_standard_macros(),
        },
        // 6. Vivid Slide — Velvia 50 Slide Chrome + Film Rebate
        CreativeLook {
            schema_version: LOOK_SCHEMA_VERSION,
            id: s("velvia_50_slide_chrome"),
            name: s("Velvia 50 Slide Chrome"),
            description: s(
                "High-impact reversal slide emulsion with subtle prismatic glass dispersion, velvet matte micro-haze, jewel-toned Velvia LUT, and 35mm film rebate.",
            ),
            author: default_author(),
            tags: sv(&["slide", "vivid", "landscape", "velvia", "rebate"]),
            mood: sv(&["vivid", "dramatic", "landscape", "bold", "crisp"]),
            dna: LookDna {
                stock_id: Some(s("velvia_50")),
                substrate_id: Some(s("velvet_matte_haze")),
                process_ids: sv(&["cross_process"]),
                aesthetic_family: s("Vivid Slide"),
                parent_looks: Vec::new(),
            },
            seed_policy: SeedPolicy::PerPhotoDeterministic { salt: 6006 },
            recipe_patch: RecipePatch {
                contrast: Some(ScalarOp::Set(0.24)),
                blacks: Some(ScalarOp::Set(-0.12)),
                vibrance: Some(ScalarOp::Set(0.24)),
                clarity: Some(ScalarOp::Set(0.14)),
                ..RecipePatch::default()
            },
            creative_layers: vec![
                CreativeLayer::new(
                    "dispersion",
                    "Vintage Prismatic Dispersion",
                    CreativeLayerKind::ChromaticDispersion {
                        amount: 0.24,
                        radial_falloff: 0.75,
                        angle_deg: 0.0,
                        cyan_red_balance: 0.1,
                    },
                ),
                {
                    let mut l = CreativeLayer::new(
                        "velvet_haze",
                        "Velvet Matte Micro-Grain",
                        CreativeLayerKind::TextureStack {
                            texture_id: s("grain_velvet_matte"),
                            secondary_texture_id: None,
                            mode: TextureStackMode::Single,
                            pass_count: 1,
                            scale: 1.0,
                            contrast: 0.0,
                            randomize_passes: true,
                            tint: [1.0, 1.0, 1.0],
                            tint_strength: 0.0,
                        },
                    );
                    l.opacity = 0.28;
                    l
                },
                CreativeLayer::new(
                    "film_lut",
                    "Vivid Velvia Slide LUT",
                    CreativeLayerKind::FilmLut {
                        profile_id: s("vivid_velvia"),
                        strength: 0.90,
                        shadow_toe_crush: 0.06,
                        matte_white_cap: 0.98,
                        dither: 0.003,
                    },
                ),
                CreativeLayer::new(
                    "rebate",
                    "35mm Film Rebate",
                    CreativeLayerKind::BorderFrame {
                        style: BorderStyle::FilmRebate,
                        width: 0.042,
                        aspect_inner: 0.0,
                        roughness: 0.15,
                        corner_radius: 0.004,
                        color: [0.05, 0.05, 0.06],
                        inner_shadow: 0.12,
                    },
                ),
            ],
            macros: default_standard_macros(),
        },
        // 7. Instant Film — Polaroid SX-70 Instant Mount
        CreativeLook {
            schema_version: LOOK_SCHEMA_VERSION,
            id: s("polaroid_sx70_instant"),
            name: s("Polaroid SX-70 Instant"),
            description: s(
                "Dreamy integral instant film with creamy highlight bloom, mottled pulp soft-weave, subtle emulsion dust, matte faded toe, and signature Polaroid border.",
            ),
            author: default_author(),
            tags: sv(&["instant", "polaroid", "border", "dreamy", "nostalgic"]),
            mood: sv(&["instant", "nostalgic", "dreamy", "warm", "lo-fi"]),
            dna: LookDna {
                stock_id: Some(s("polaroid_sx70")),
                substrate_id: Some(s("handmade_mottled_pulp")),
                process_ids: sv(&["expired_fog"]),
                aesthetic_family: s("Instant Film"),
                parent_looks: Vec::new(),
            },
            seed_policy: SeedPolicy::PerPhotoDeterministic { salt: 7007 },
            recipe_patch: RecipePatch {
                contrast: Some(ScalarOp::Set(-0.08)),
                shadows: Some(ScalarOp::Set(0.18)),
                wb_preset: Some(WbPreset::Custom),
                temperature: Some(ScalarOp::Set(0.16)),
                tint: Some(ScalarOp::Set(-0.06)),
                saturation: Some(ScalarOp::Set(-0.14)),
                curves: Some(ToneCurvesPatch {
                    luma: Some(CurveChannelPatch::Set(vec![
                        [0.0, 0.05],
                        [0.3, 0.28],
                        [0.75, 0.78],
                        [1.0, 0.94],
                    ])),
                    ..ToneCurvesPatch::default()
                }),
                ..RecipePatch::default()
            },
            creative_layers: vec![
                CreativeLayer::new(
                    "bloom",
                    "Creamy Instant Bloom",
                    CreativeLayerKind::Bloom {
                        amount: 0.40,
                        threshold: 0.85,
                        radius: 0.60,
                        warmth: 0.35,
                        contrast_preserve: 0.40,
                    },
                ),
                {
                    let mut l = CreativeLayer::new(
                        "pulp_weave",
                        "Mottled Pulp Soft Weave",
                        CreativeLayerKind::TextureStack {
                            texture_id: s("paper_mottled_pulp"),
                            secondary_texture_id: Some(s("paper_cotton_rag")),
                            mode: TextureStackMode::SoftWeave,
                            pass_count: 2,
                            scale: 0.9,
                            contrast: 0.05,
                            randomize_passes: true,
                            tint: [1.0, 0.96, 0.88],
                            tint_strength: 0.22,
                        },
                    );
                    l.opacity = 0.40;
                    l
                },
                {
                    let mut l = CreativeLayer::new(
                        "dust",
                        "Subtle Instant Dust",
                        CreativeLayerKind::DustAndScratches {
                            dust_density: 0.22,
                            hair_density: 0.08,
                            scratch_density: 0.05,
                            brightness: 0.85,
                            size: 0.45,
                            contrast: 0.5,
                        },
                    );
                    l.opacity = 0.35;
                    l
                },
                CreativeLayer::new(
                    "film_lut",
                    "Editorial Matte Instant LUT",
                    CreativeLayerKind::FilmLut {
                        profile_id: s("editorial_neutral"),
                        strength: 0.78,
                        shadow_toe_crush: 0.03,
                        matte_white_cap: 0.92,
                        dither: 0.004,
                    },
                ),
                CreativeLayer::new(
                    "polaroid_frame",
                    "Polaroid Mount",
                    CreativeLayerKind::BorderFrame {
                        style: BorderStyle::Polaroid,
                        width: 0.055,
                        aspect_inner: 1.0,
                        roughness: 0.12,
                        corner_radius: 0.003,
                        color: [0.95, 0.94, 0.90],
                        inner_shadow: 0.28,
                    },
                ),
            ],
            macros: default_standard_macros(),
        },
        // 8. Documentary — Classic Chrome on Archival Laid Paper
        CreativeLook {
            schema_version: LOOK_SCHEMA_VERSION,
            id: s("classic_chrome_editorial"),
            name: s("Classic Chrome Laid Print"),
            description: s(
                "Restrained documentary slide look with slate-cyan shadows, vertical archival laid paper cross-weave, fine organic grain, and Classic Chrome post-LUT.",
            ),
            author: default_author(),
            tags: sv(&["documentary", "chrome", "laid-paper", "editorial", "street"]),
            mood: sv(&[
                "documentary",
                "archival",
                "editorial",
                "restrained",
                "classic",
            ]),
            dna: LookDna {
                stock_id: Some(s("kodachrome_64")),
                substrate_id: Some(s("archival_laid_roller")),
                process_ids: Vec::new(),
                aesthetic_family: s("Documentary Print"),
                parent_looks: Vec::new(),
            },
            seed_policy: SeedPolicy::PerPhotoDeterministic { salt: 8008 },
            recipe_patch: RecipePatch {
                contrast: Some(ScalarOp::Set(0.18)),
                highlights: Some(ScalarOp::Set(-0.32)),
                saturation: Some(ScalarOp::Set(-0.14)),
                clarity: Some(ScalarOp::Set(0.14)),
                hsl: Some(
                    [(
                        HslBandId::Blue,
                        HslBandPatch {
                            hue: Some(ScalarOp::Set(-0.08)),
                            saturation: Some(ScalarOp::Set(-0.26)),
                            luminance: Some(ScalarOp::Set(-0.08)),
                        },
                    )]
                    .into_iter()
                    .collect(),
                ),
                ..RecipePatch::default()
            },
            creative_layers: vec![
                headroom_layer(0.18, 0.16),
                {
                    let mut l = CreativeLayer::new(
                        "laid_stack",
                        "Archival Laid Cross-Weave",
                        CreativeLayerKind::TextureStack {
                            texture_id: s("paper_laid_vertical"),
                            secondary_texture_id: Some(s("fiber_brushed_horizontal")),
                            mode: TextureStackMode::ScreenDiff,
                            pass_count: 3,
                            scale: 1.0,
                            contrast: 0.10,
                            randomize_passes: true,
                            tint: [0.97, 0.98, 0.99],
                            tint_strength: 0.12,
                        },
                    );
                    l.opacity = 0.44;
                    l.fill_opacity = 0.58;
                    l
                },
                {
                    let mut l = CreativeLayer::new(
                        "grain",
                        "Fine Archival Grain",
                        CreativeLayerKind::AnalogGrain {
                            amount: 0.24,
                            size: 0.35,
                            roughness: 0.45,
                            color_chroma: 0.18,
                            shadow_weight: 0.55,
                            highlight_rolloff: 0.60,
                        },
                    );
                    l.opacity = 0.55;
                    l
                },
                CreativeLayer::new(
                    "film_lut",
                    "Classic Chrome Post-LUT",
                    CreativeLayerKind::FilmLut {
                        profile_id: s("classic_chrome"),
                        strength: 0.88,
                        shadow_toe_crush: 0.06,
                        matte_white_cap: 0.95,
                        dither: 0.004,
                    },
                ),
            ],
            macros: default_standard_macros(),
        },
        // 9. Ethereal Pastel — Pro-Mist 1/4 + Soft Astia
        CreativeLook {
            schema_version: LOOK_SCHEMA_VERSION,
            id: s("dreamy_promist_pastel"),
            name: s("Pro-Mist Pastel Astia"),
            description: s(
                "Luminous airy fashion look combining Black Pro-Mist highlight bloom, delicate optical edge blur, cotton paper base substrate, and pastel Soft Astia LUT.",
            ),
            author: default_author(),
            tags: sv(&["pastel", "bloom", "promist", "portrait", "ethereal"]),
            mood: sv(&["ethereal", "pastel", "airy", "soft", "dreamy"]),
            dna: LookDna {
                stock_id: Some(s("pro_400h")),
                substrate_id: Some(s("cotton_rag_fine_art")),
                process_ids: sv(&["promist_halation", "pull_minus_1"]),
                aesthetic_family: s("Ethereal Pastel"),
                parent_looks: Vec::new(),
            },
            seed_policy: SeedPolicy::PerPhotoDeterministic { salt: 9009 },
            recipe_patch: RecipePatch {
                exposure: Some(ScalarOp::Set(0.22)),
                contrast: Some(ScalarOp::Set(-0.08)),
                highlights: Some(ScalarOp::Set(-0.20)),
                shadows: Some(ScalarOp::Set(0.26)),
                vibrance: Some(ScalarOp::Set(0.08)),
                ..RecipePatch::default()
            },
            creative_layers: vec![
                CreativeLayer::new(
                    "promist",
                    "Black Pro-Mist 1/4 Bloom",
                    CreativeLayerKind::Bloom {
                        amount: 0.62,
                        threshold: 0.82,
                        radius: 0.72,
                        warmth: 0.18,
                        contrast_preserve: 0.50,
                    },
                ),
                {
                    let mut l = CreativeLayer::new(
                        "soft_lens",
                        "Vintage Edge Falloff Blur",
                        CreativeLayerKind::LensBlur {
                            amount: 0.28,
                            focus_center: [0.5, 0.48],
                            focus_radius: 0.42,
                            feather: 0.45,
                            tilt_deg: 0.0,
                            linear_band: false,
                        },
                    );
                    l.opacity = 0.65;
                    l
                },
                base_substrate_layer("paper_cotton_rag", 0.26, 0.0, 0.22),
                CreativeLayer::new(
                    "film_lut",
                    "Soft Astia Pastel LUT",
                    CreativeLayerKind::FilmLut {
                        profile_id: s("soft_astia"),
                        strength: 0.85,
                        shadow_toe_crush: 0.02,
                        matte_white_cap: 0.96,
                        dither: 0.004,
                    },
                ),
            ],
            macros: default_standard_macros(),
        },
        // 10. Graphic Print — 2-Ink Risograph Duotone
        CreativeLook {
            schema_version: LOOK_SCHEMA_VERSION,
            id: s("risograph_duotone_print"),
            name: s("Risograph 2-Ink Print"),
            description: s(
                "Tactile soy-ink Risograph stencil press combining indigo-coral duotone gradient map, rotated dot halftone, mottled uncoated pulp, and deckled paper frame.",
            ),
            author: default_author(),
            tags: sv(&["risograph", "duotone", "halftone", "graphic", "print"]),
            mood: sv(&["graphic", "bold", "print", "art", "editorial"]),
            dna: LookDna {
                stock_id: Some(s("warm_editorial_print")),
                substrate_id: Some(s("handmade_mottled_pulp")),
                process_ids: sv(&["risograph_2ink"]),
                aesthetic_family: s("Graphic Print"),
                parent_looks: Vec::new(),
            },
            seed_policy: SeedPolicy::PerPhotoDeterministic { salt: 1010 },
            recipe_patch: RecipePatch {
                contrast: Some(ScalarOp::Set(0.26)),
                clarity: Some(ScalarOp::Set(0.18)),
                ..RecipePatch::default()
            },
            creative_layers: vec![
                headroom_layer(0.20, 0.16),
                {
                    let mut l = CreativeLayer::new(
                        "riso_map",
                        "Indigo & Coral Ink Map",
                        CreativeLayerKind::GradientMap {
                            stops: vec![
                                GradientStop::new(0.0, [0.08, 0.12, 0.36]),
                                GradientStop::new(0.45, [0.82, 0.28, 0.30]),
                                GradientStop::new(0.80, [0.96, 0.68, 0.56]),
                                GradientStop::new(1.0, [0.97, 0.94, 0.88]),
                            ],
                            preserve_luma: 0.18,
                        },
                    );
                    l.opacity = 0.85;
                    l
                },
                {
                    let mut l = CreativeLayer::new(
                        "riso_halftone",
                        "Soy-Ink Halftone Screen",
                        CreativeLayerKind::Halftone {
                            pattern: HalftonePattern::Dot,
                            frequency: 110.0,
                            angle_deg: 30.0,
                            contrast: 0.52,
                            dot_gain: 0.06,
                            ink_color: [0.09, 0.13, 0.38],
                            paper_color: [0.97, 0.94, 0.88],
                            color_mix: 0.68,
                        },
                    );
                    l.blend_mode = BlendMode::Multiply;
                    l.opacity = 0.42;
                    l
                },
                {
                    let mut l = CreativeLayer::new(
                        "pulp_tooth",
                        "Uncoated Pulp Weave",
                        CreativeLayerKind::TextureStack {
                            texture_id: s("paper_mottled_pulp"),
                            secondary_texture_id: None,
                            mode: TextureStackMode::SoftWeave,
                            pass_count: 2,
                            scale: 1.0,
                            contrast: 0.15,
                            randomize_passes: true,
                            tint: [0.99, 0.95, 0.88],
                            tint_strength: 0.24,
                        },
                    );
                    l.opacity = 0.45;
                    l
                },
                CreativeLayer::new(
                    "deckled",
                    "Deckled Print Border",
                    CreativeLayerKind::BorderFrame {
                        style: BorderStyle::DeckledPaper,
                        width: 0.048,
                        aspect_inner: 0.0,
                        roughness: 0.55,
                        corner_radius: 0.0,
                        color: [0.96, 0.93, 0.87],
                        inner_shadow: 0.14,
                    },
                ),
            ],
            macros: default_standard_macros(),
        },
        // 11. Cinema Noir — Bleach Bypass Cine Green Noir
        CreativeLook {
            schema_version: LOOK_SCHEMA_VERSION,
            id: s("bleached_cine_noir"),
            name: s("Bleached Cine Noir"),
            description: s(
                "Silver-retention bleach-bypass motion print with restrained red halation, brushed horizontal emulsion fibers, heavy grain, and emerald-slate shadows.",
            ),
            author: default_author(),
            tags: sv(&["cinema", "noir", "bleach-bypass", "moody", "halation"]),
            mood: sv(&["cinema", "noir", "moody", "gritty", "green"]),
            dna: LookDna {
                stock_id: Some(s("cine_green_noir")),
                substrate_id: Some(s("brushed_scanner_fiber")),
                process_ids: sv(&["bleach_bypass", "promist_halation"]),
                aesthetic_family: s("Nocturnal Cinema"),
                parent_looks: Vec::new(),
            },
            seed_policy: SeedPolicy::PerPhotoDeterministic { salt: 1111 },
            recipe_patch: RecipePatch {
                contrast: Some(ScalarOp::Set(0.32)),
                saturation: Some(ScalarOp::Set(-0.34)),
                clarity: Some(ScalarOp::Set(0.22)),
                shadows_wheel: Some(ColorWheelPatch {
                    hue_x: Some(ScalarOp::Set(-0.14)),
                    hue_y: Some(ScalarOp::Set(0.10)),
                    luma: Some(ScalarOp::Set(-0.04)),
                    reset: None,
                }),
                ..RecipePatch::default()
            },
            creative_layers: vec![
                CreativeLayer::new(
                    "halation",
                    "Subtle Noir Halation",
                    CreativeLayerKind::Halation {
                        amount: 0.45,
                        threshold: 1.15,
                        radius: 0.50,
                        scatter: 0.45,
                        red_shift: 0.65,
                        tint: [1.0, 0.32, 0.12],
                    },
                ),
                headroom_layer(0.24, 0.16),
                {
                    let mut l = CreativeLayer::new(
                        "brushed_stack",
                        "Brushed Fiber + Emulsion Stack",
                        CreativeLayerKind::TextureStack {
                            texture_id: s("fiber_brushed_horizontal"),
                            secondary_texture_id: Some(s("grain_heavy_emulsion")),
                            mode: TextureStackMode::ScreenDiff,
                            pass_count: 3,
                            scale: 1.05,
                            contrast: 0.18,
                            randomize_passes: true,
                            tint: [0.88, 0.98, 0.93],
                            tint_strength: 0.22,
                        },
                    );
                    l.opacity = 0.48;
                    l.fill_opacity = 0.62;
                    l
                },
                CreativeLayer::new(
                    "film_lut",
                    "Bleached Cinema LUT",
                    CreativeLayerKind::FilmLut {
                        profile_id: s("tungsten_cine"),
                        strength: 0.85,
                        shadow_toe_crush: 0.09,
                        matte_white_cap: 0.93,
                        dither: 0.004,
                    },
                ),
            ],
            macros: default_standard_macros(),
        },
        // 12. Archival Darkroom — Distressed Contact Print
        CreativeLook {
            schema_version: LOOK_SCHEMA_VERSION,
            id: s("distressed_darkroom_print"),
            name: s("Distressed Contact Print"),
            description: s(
                "Weathered darkroom proof combining scratched print grit, non-tiling emulsion dust & hairs, matte monochrome curve, and black film rebate border.",
            ),
            author: default_author(),
            tags: sv(&["archival", "scratched", "dust", "contact-sheet", "bw"]),
            mood: sv(&["distressed", "archival", "vintage", "raw", "bw"]),
            dna: LookDna {
                stock_id: Some(s("delta_3200")),
                substrate_id: Some(s("distressed_contact_sheet")),
                process_ids: sv(&["wet_plate_collodion"]),
                aesthetic_family: s("Silver-Gelatin B&W"),
                parent_looks: Vec::new(),
            },
            seed_policy: SeedPolicy::PerPhotoDeterministic { salt: 1212 },
            recipe_patch: RecipePatch {
                contrast: Some(ScalarOp::Set(0.22)),
                bw: Some(BwPatch {
                    enabled: Some(true),
                    red: Some(ScalarOp::Set(0.10)),
                    green: Some(ScalarOp::Set(0.08)),
                    blue: Some(ScalarOp::Set(-0.24)),
                    split_shadow_hue: Some(ScalarOp::Set(38.0)),
                    split_shadow_sat: Some(ScalarOp::Set(0.14)),
                    ..BwPatch::default()
                }),
                ..RecipePatch::default()
            },
            creative_layers: vec![
                headroom_layer(0.26, 0.18),
                {
                    let mut l = CreativeLayer::new(
                        "scratched_stack",
                        "Scratched Print PaperBurn",
                        CreativeLayerKind::TextureStack {
                            texture_id: s("grit_scratched_print"),
                            secondary_texture_id: Some(s("paper_baryta_tooth")),
                            mode: TextureStackMode::PaperBurn,
                            pass_count: 2,
                            scale: 0.95,
                            contrast: 0.20,
                            randomize_passes: true,
                            tint: [0.98, 0.95, 0.89],
                            tint_strength: 0.18,
                        },
                    );
                    l.opacity = 0.50;
                    l.fill_opacity = 0.52;
                    l
                },
                {
                    let mut l = CreativeLayer::new(
                        "dust_hairs",
                        "Emulsion Dust & Scratches",
                        CreativeLayerKind::DustAndScratches {
                            dust_density: 0.36,
                            hair_density: 0.16,
                            scratch_density: 0.24,
                            brightness: 0.92,
                            size: 0.55,
                            contrast: 0.60,
                        },
                    );
                    l.opacity = 0.60;
                    l
                },
                CreativeLayer::new(
                    "film_lut",
                    "Darkroom Matte LUT",
                    CreativeLayerKind::FilmLut {
                        profile_id: s("acros_mono"),
                        strength: 0.85,
                        shadow_toe_crush: 0.08,
                        matte_white_cap: 0.92,
                        dither: 0.004,
                    },
                ),
                CreativeLayer::new(
                    "rebate",
                    "Contact Rebate Frame",
                    CreativeLayerKind::BorderFrame {
                        style: BorderStyle::FilmRebate,
                        width: 0.045,
                        aspect_inner: 0.0,
                        roughness: 0.30,
                        corner_radius: 0.002,
                        color: [0.06, 0.06, 0.06],
                        inner_shadow: 0.16,
                    },
                ),
            ],
            macros: default_standard_macros(),
        },
        // 13. Alternative Process — Prussian Blue Cyanotype
        CreativeLook {
            schema_version: LOOK_SCHEMA_VERSION,
            id: s("cyanotype_sunprint"),
            name: s("Prussian Blue Cyanotype"),
            description: s(
                "Hand-coated 19th-century UV iron-salt sunprint with deep Prussian blue tonal gradient map, cotton rag paper tooth, and rough deckled border.",
            ),
            author: default_author(),
            tags: sv(&["cyanotype", "alternative", "blue", "cotton", "deckled"]),
            mood: sv(&["alternative", "art", "blue", "botanical", "tactile"]),
            dna: LookDna {
                stock_id: Some(s("ortho_80_bw")),
                substrate_id: Some(s("cotton_rag_fine_art")),
                process_ids: sv(&["cyanotype_sunprint"]),
                aesthetic_family: s("Graphic Print"),
                parent_looks: Vec::new(),
            },
            seed_policy: SeedPolicy::PerPhotoDeterministic { salt: 1313 },
            recipe_patch: RecipePatch {
                contrast: Some(ScalarOp::Set(0.20)),
                clarity: Some(ScalarOp::Set(0.14)),
                ..RecipePatch::default()
            },
            creative_layers: vec![
                headroom_layer(0.20, 0.16),
                CreativeLayer::new(
                    "prussian_map",
                    "Prussian Blue Gradient Map",
                    CreativeLayerKind::GradientMap {
                        stops: vec![
                            GradientStop::new(0.0, [0.03, 0.09, 0.22]),
                            GradientStop::new(0.35, [0.07, 0.24, 0.48]),
                            GradientStop::new(0.72, [0.36, 0.58, 0.76]),
                            GradientStop::new(1.0, [0.94, 0.93, 0.89]),
                        ],
                        preserve_luma: 0.08,
                    },
                ),
                {
                    let mut l = CreativeLayer::new(
                        "cotton_rag",
                        "Hand-Coated Cotton Rag",
                        CreativeLayerKind::TextureStack {
                            texture_id: s("paper_cotton_rag"),
                            secondary_texture_id: Some(s("paper_mottled_pulp")),
                            mode: TextureStackMode::SoftWeave,
                            pass_count: 2,
                            scale: 0.95,
                            contrast: 0.14,
                            randomize_passes: true,
                            tint: [0.95, 0.96, 0.99],
                            tint_strength: 0.15,
                        },
                    );
                    l.opacity = 0.52;
                    l
                },
                CreativeLayer::new(
                    "deckled",
                    "Deckled Cotton Edge",
                    CreativeLayerKind::BorderFrame {
                        style: BorderStyle::DeckledPaper,
                        width: 0.052,
                        aspect_inner: 0.0,
                        roughness: 0.65,
                        corner_radius: 0.0,
                        color: [0.95, 0.94, 0.90],
                        inner_shadow: 0.15,
                    },
                ),
            ],
            macros: default_standard_macros(),
        },
        // 14. Lo-Fi Analog — Expired 1998 Foggy 35mm
        CreativeLook {
            schema_version: LOOK_SCHEMA_VERSION,
            id: s("expired_fog_35mm"),
            name: s("Expired 1998 35mm Fog"),
            description: s(
                "Heat-aged color negative roll with prismatic edge dispersion, vertical micro-ribbed emulsion patina, dramatic edge-streak light leak, and fogged matte toe.",
            ),
            author: default_author(),
            tags: sv(&["expired", "lofi", "light-leak", "dispersion", "analog"]),
            mood: sv(&["lo-fi", "expired", "nostalgic", "dreamy", "vintage"]),
            dna: LookDna {
                stock_id: Some(s("superia_400")),
                substrate_id: Some(s("micro_ribbed_fleck")),
                process_ids: sv(&["expired_fog"]),
                aesthetic_family: s("Nostalgic Golden"),
                parent_looks: Vec::new(),
            },
            seed_policy: SeedPolicy::PerPhotoDeterministic { salt: 1414 },
            recipe_patch: RecipePatch {
                contrast: Some(ScalarOp::Set(-0.06)),
                shadows: Some(ScalarOp::Set(0.24)),
                wb_preset: Some(WbPreset::Custom),
                temperature: Some(ScalarOp::Set(0.10)),
                tint: Some(ScalarOp::Set(0.12)),
                saturation: Some(ScalarOp::Set(-0.12)),
                ..RecipePatch::default()
            },
            creative_layers: vec![
                CreativeLayer::new(
                    "dispersion",
                    "Plastic Lens Dispersion",
                    CreativeLayerKind::ChromaticDispersion {
                        amount: 0.34,
                        radial_falloff: 0.80,
                        angle_deg: 0.0,
                        cyan_red_balance: -0.15,
                    },
                ),
                headroom_layer(0.28, 0.18),
                {
                    let mut l = CreativeLayer::new(
                        "expired_stack",
                        "Micro-Ribbed + Heavy Emulsion",
                        CreativeLayerKind::TextureStack {
                            texture_id: s("fiber_ribbed_micro"),
                            secondary_texture_id: Some(s("grain_heavy_emulsion")),
                            mode: TextureStackMode::ScreenDiff,
                            pass_count: 3,
                            scale: 1.0,
                            contrast: 0.14,
                            randomize_passes: true,
                            tint: [1.0, 0.91, 0.84],
                            tint_strength: 0.25,
                        },
                    );
                    l.opacity = 0.48;
                    l.fill_opacity = 0.60;
                    l
                },
                {
                    let mut l = CreativeLayer::new(
                        "edge_leak",
                        "Film-Back Edge Streak",
                        CreativeLayerKind::LightLeak {
                            style: LightLeakStyle::EdgeStreak,
                            amount: 0.52,
                            position: [0.92, 0.50],
                            angle_deg: -8.0,
                            spread: 0.42,
                            color_a: [1.0, 0.24, 0.14],
                            color_b: [1.0, 0.62, 0.12],
                        },
                    );
                    l.blend_mode = BlendMode::Screen;
                    l.opacity = 0.58;
                    l
                },
                CreativeLayer::new(
                    "film_lut",
                    "Fogged Matte Print LUT",
                    CreativeLayerKind::FilmLut {
                        profile_id: s("editorial_neutral"),
                        strength: 0.80,
                        shadow_toe_crush: 0.02,
                        matte_white_cap: 0.90,
                        dither: 0.005,
                    },
                ),
            ],
            macros: default_standard_macros(),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CropAspect;

    #[test]
    fn all_14_builtin_looks_are_valid_and_unique() {
        let looks = builtin_looks();
        assert_eq!(looks.len(), 14);
        let mut ids = std::collections::HashSet::new();
        for look in &looks {
            assert!(ids.insert(look.id.clone()), "duplicate look id {}", look.id);
            assert_eq!(look.schema_version, LOOK_SCHEMA_VERSION);
            assert!(!look.creative_layers.is_empty());
            assert!(look.creative_layers.len() <= MAX_CREATIVE_LAYERS);
            assert!(look.recipe_patch.geometry.is_none());

            // Verify every look applies cleanly to a default recipe.
            let mut r = DevelopRecipe::default();
            apply_look_to_recipe(&mut r, look, 1.0, Some("photo_001.dng"), false)
                .unwrap_or_else(|e| panic!("look '{}' failed to apply: {e}", look.id));
            assert_eq!(
                r.active_look.as_ref().map(|m| m.id.as_str()),
                Some(look.id.as_str())
            );
            assert_eq!(r.creative_layers.len(), look.creative_layers.len());
        }
    }

    #[test]
    fn apply_look_always_preserves_geometry_and_optional_wb() {
        let look = resolve_look("portra_400_cotton", None).expect("resolve portra look");
        let mut r = DevelopRecipe::default();
        r.geometry.crop = [0.1, 0.1, 0.8, 0.8];
        r.geometry.rotate_90 = 1;
        r.geometry.aspect_preset = CropAspect::FourFive;
        r.wb_preset = WbPreset::Tungsten;
        r.temperature = -0.35;
        r.tint = 0.08;

        apply_look_to_recipe(&mut r, &look, 0.8, Some("frame_a.arw"), true).unwrap();
        assert_eq!(r.geometry.crop, [0.1, 0.1, 0.8, 0.8]);
        assert_eq!(r.geometry.rotate_90, 1);
        assert_eq!(r.geometry.aspect_preset, CropAspect::FourFive);
        assert_eq!(r.wb_preset, WbPreset::Tungsten);
        assert!((r.temperature + 0.35).abs() < 1e-6);

        // Deterministic per-photo seed differs across photo keys and repeats for same key.
        let seed_a1 = r.look_seed;
        let mut r2 = DevelopRecipe::default();
        apply_look_to_recipe(&mut r2, &look, 0.8, Some("frame_a.arw"), false).unwrap();
        assert_eq!(seed_a1, r2.look_seed);
        let mut r3 = DevelopRecipe::default();
        apply_look_to_recipe(&mut r3, &look, 0.8, Some("frame_b.arw"), false).unwrap();
        assert_ne!(seed_a1, r3.look_seed);
    }

    #[test]
    fn remix_randomize_and_extract_roundtrip() {
        let a = resolve_look("portra_400_cotton", None).unwrap();
        let b = resolve_look("cinestill_800t_halation", None).unwrap();
        let remixed = remix_looks(&a, &b, 0.5, None, None);
        assert_eq!(
            remixed.dna.parent_looks,
            vec![
                "portra_400_cotton".to_owned(),
                "cinestill_800t_halation".to_owned()
            ]
        );
        assert!(!remixed.creative_layers.is_empty());
        assert!(remixed.creative_layers.len() <= MAX_CREATIVE_LAYERS);

        let varied_seed = randomize_look_variation(&a, VariationMode::SeedOnly, 999);
        assert_ne!(varied_seed.seed_policy, a.seed_policy);
        assert_eq!(
            varied_seed.creative_layers[0].opacity,
            a.creative_layers[0].opacity
        );

        let varied_wild = randomize_look_variation(&a, VariationMode::Wild, 999);
        assert_ne!(varied_wild.seed_policy, a.seed_policy);

        // Apply, then extract back into a repeatable look
        let mut rec = DevelopRecipe::default();
        rec.geometry.flip_h = true;
        apply_look_to_recipe(&mut rec, &remixed, 1.0, Some("test.raf"), false).unwrap();
        let extracted =
            extract_look_from_recipe("my_remix", "My Remix", "Captured look", &rec).unwrap();
        assert!(extracted.recipe_patch.geometry.is_none());
        assert_eq!(extracted.creative_layers.len(), rec.creative_layers.len());
    }

    #[test]
    fn atomic_user_look_persistence_and_traversal_guard() {
        assert!(sanitize_look_slug("../evil").is_err());
        assert!(sanitize_look_slug(".hidden").is_err());
        assert!(sanitize_look_slug("a/b").is_err());

        let tmp = std::env::temp_dir().join(format!("rune_looks_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);

        let look = resolve_look("polaroid_sx70_instant", None).unwrap();
        let mut custom = look.clone();
        custom.id = "studio_instant_v1".to_owned();
        custom.name = "Studio Instant v1".to_owned();

        let saved_path = save_user_look_in_dir(&tmp, &custom).expect("save look");
        assert!(saved_path.ends_with("studio_instant_v1.rlook.json"));
        let loaded = load_user_look_in_dir(&tmp, "studio_instant_v1").expect("load look");
        assert_eq!(loaded.id, "studio_instant_v1");
        assert_eq!(loaded.creative_layers.len(), custom.creative_layers.len());

        let listed = list_user_looks_in_dir(&tmp).expect("list looks");
        assert_eq!(listed.len(), 1);
        assert!(delete_user_look_in_dir(&tmp, "studio_instant_v1").expect("delete look"));
        assert!(
            list_user_looks_in_dir(&tmp)
                .expect("list after delete")
                .is_empty()
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
