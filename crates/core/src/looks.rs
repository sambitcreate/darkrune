//! First-class repeatable Creative Looks (`.drlook.json`) combining pre-grade
//! `RecipePatch` conditioning, ordered `CreativeLayer` analog stacks, deterministic
//! per-photo seed policies, macro controls, remixing, variation, and atomic persistence.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::creative::{
    ActiveLookMeta, BlendIfRange, BlendMode, BorderStyle, CreativeLayer, CreativeLayerKind,
    GradientStop, HalftonePattern, LightLeakStyle, MAX_CREATIVE_LAYERS,
    TEXTURE_SCALE_SCHEMA_VERSION, TextureStackMode, dedupe_creative_layer_ids,
    migrate_legacy_texture_layers,
};
use crate::creative_math::{hash_u32_to_f32, pcg_hash_u32, splitmix64_step};
use crate::patch::{
    BwPatch, ColorWheelPatch, CurveChannelPatch, HslBandId, HslBandPatch, RecipePatch, ScalarOp,
    ToneCurvesPatch, blend_recipes, recipe_to_sparse_patch,
};
use crate::session::atomic_write_bytes;
use crate::textures::{TextureCategory, USER_TEXTURE_PREFIX, find_builtin_texture_spec};
use crate::{CoreError, DevelopRecipe, FilmCurve, WbPreset};

/// Schema version tag embedded in `.drlook.json` files.
///
/// Version 2 redefined texture `scale` as pattern size; older files are converted on load.
pub const LOOK_SCHEMA_VERSION: u32 = 2;

/// Maximum serialized `.drlook.json` size accepted when loading or importing (`1 MiB`).
pub const MAX_LOOK_BYTES: usize = 1024 * 1024;

/// File extension for persisted repeatable Creative Looks.
pub const LOOK_FILE_EXTENSION: &str = ".drlook.json";

const fn default_look_schema_version() -> u32 {
    LOOK_SCHEMA_VERSION
}

fn default_author() -> String {
    "Darkrune".to_owned()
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

impl LookMacroTarget {
    pub const ALL: [Self; 6] = [
        Self::TextureStrength,
        Self::GrainAmount,
        Self::HalationBloom,
        Self::MatteLift,
        Self::BorderWidth,
        Self::ColorStrength,
    ];

    pub const fn cli_slug(self) -> &'static str {
        match self {
            Self::TextureStrength => "texture_strength",
            Self::GrainAmount => "grain_amount",
            Self::HalationBloom => "halation_bloom",
            Self::MatteLift => "matte_lift",
            Self::BorderWidth => "border_width",
            Self::ColorStrength => "color_strength",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::TextureStrength => "Texture",
            Self::GrainAmount => "Grain",
            Self::HalationBloom => "Halation & Bloom",
            Self::MatteLift => "Matte Finish",
            Self::BorderWidth => "Border Width",
            Self::ColorStrength => "Color Strength",
        }
    }

    pub fn from_cli_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "texture" | "texture_strength" => Some(Self::TextureStrength),
            "grain" | "grain_amount" => Some(Self::GrainAmount),
            "halation" | "bloom" | "halation_bloom" | "glow" => Some(Self::HalationBloom),
            "matte" | "matte_lift" | "matte_finish" => Some(Self::MatteLift),
            "border" | "border_width" | "frame" => Some(Self::BorderWidth),
            "color" | "color_strength" | "lut" | "ink" => Some(Self::ColorStrength),
            _ => None,
        }
    }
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

impl LookMacro {
    /// Returns a sanitized macro guaranteeing finite bounds, `min < max`, and
    /// `default_value ∈ [min, max]` so callers never panic on `clamp`.
    pub fn sanitized(&self) -> Self {
        let min = if self.min.is_finite() {
            self.min.clamp(0.0, 9.0)
        } else {
            0.0
        };
        let raw_max = if self.max.is_finite() {
            self.max.clamp(0.0, 10.0)
        } else {
            1.5
        };
        let max = if raw_max <= min + 1e-4 {
            (min + 1.0).min(10.0)
        } else {
            raw_max
        };
        let default_value = if self.default_value.is_finite() {
            self.default_value.clamp(min, max)
        } else {
            1.0_f32.clamp(min, max)
        };
        let id = self.id.trim();
        let label = self.label.trim();
        Self {
            id: if id.is_empty() {
                self.target.cli_slug().to_owned()
            } else {
                id.to_owned()
            },
            label: if label.is_empty() {
                self.target.label().to_owned()
            } else {
                label.to_owned()
            },
            description: self.description.trim().to_owned(),
            target: self.target,
            default_value,
            min,
            max,
            affected_layer_ids: self
                .affected_layer_ids
                .iter()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .take(MAX_CREATIVE_LAYERS)
                .collect(),
        }
    }
}

/// Repeat-pliable Creative Look persisted as `.drlook.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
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

impl Serialize for CreativeLook {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        Self::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for CreativeLook {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut look = Self::deserialize(deserializer)?;
        if look.schema_version < TEXTURE_SCALE_SCHEMA_VERSION {
            migrate_legacy_texture_layers(&mut look.creative_layers);
            if let Some(layers) = &mut look.recipe_patch.creative_layers {
                migrate_legacy_texture_layers(layers);
            }
        }
        look.schema_version = look.schema_version.max(LOOK_SCHEMA_VERSION);
        Ok(look)
    }
}

/// Strips photo-specific correction fields from a [`RecipePatch`] so repeatable Looks carry
/// ONLY creative grading deltas (`curves`, `hsl`, color wheels, `advanced_color`, `skin_tone`,
/// `levels`, `bw`, `vibrance`, `saturation`, `contrast`, `dehaze`, `film_curve`, `vignette`,
/// `grain`, and opt-in `wb`) and never overwrite or leak base photo corrections (`geometry`,
/// `exposure`/`highlights`/`shadows`/`whites`/`blacks`, `detail`, `lens`, `heal_spots`,
/// local `layers`, `film_negative`, `processing_mode`, `camera_profile`).
pub fn strip_non_creative_patch_fields(patch: &mut RecipePatch) {
    patch.processing_mode = None;
    patch.film_negative = None;
    patch.camera_profile = None;
    patch.profile_strength = None;
    patch.exposure = None;
    patch.brightness = None;
    patch.highlights = None;
    patch.highlight_recovery = None;
    patch.shadows = None;
    patch.whites = None;
    patch.blacks = None;
    patch.clarity = None;
    patch.clarity_method = None;
    patch.structure = None;
    patch.sharpen = None;
    patch.sharpen_radius = None;
    patch.sharpen_threshold = None;
    patch.sharpen_halo = None;
    patch.noise_reduction = None;
    patch.nr_color = None;
    patch.nr_details = None;
    patch.nr_single_pixel = None;
    patch.moire_amount = None;
    patch.moire_pattern = None;
    patch.lens = None;
    patch.geometry = None;
    patch.layers = None;
    patch.heal_spots = None;
    patch.look_seed = None;
    patch.creative_layers = None;
    patch.creative_ops = None;
}

/// Explicit seed override policy for [`apply_look_with_seed`] so GUI, CLI, and MCP
/// share identical deterministic seed semantics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum SeedOverride {
    /// Respect the look's embedded [`SeedPolicy`].
    #[default]
    UsePolicy,
    /// Force the exact `look_seed` on every photo regardless of filename.
    Locked(u64),
    /// Use a custom salt mixed deterministically with the photo's canonical seed key.
    Salt(u64),
}

/// Computes the canonical, path-independent photo seed key from a file path using ONLY
/// the normalized lowercase file name (`stem.ext`), so relative paths, absolute paths,
/// and moved folders always hash identically across GUI, CLI, and MCP.
pub fn photo_seed_key(path: &Path) -> String {
    if let Some(fname) = path.file_name().and_then(|s| s.to_str()) {
        let trimmed = fname.trim();
        if !trimmed.is_empty() {
            return trimmed
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(trimmed)
                .trim()
                .to_ascii_lowercase();
        }
    }
    let lossy = path.to_string_lossy();
    lossy
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(lossy.as_ref())
        .trim()
        .to_ascii_lowercase()
}

/// Resolves the final deterministic `look_seed` from a look's [`SeedPolicy`], optional
/// canonical `photo_key`, and [`SeedOverride`].
pub fn resolve_look_seed(
    policy: SeedPolicy,
    photo_key: Option<&str>,
    seed_override: SeedOverride,
) -> u64 {
    match seed_override {
        SeedOverride::Locked(seed) => seed,
        SeedOverride::Salt(salt) => compute_photo_seed(photo_key, salt),
        SeedOverride::UsePolicy => match policy {
            SeedPolicy::Locked { seed } => seed,
            SeedPolicy::PerPhotoDeterministic { salt } => compute_photo_seed(photo_key, salt),
        },
    }
}

impl CreativeLook {
    /// Returns a sanitized copy with bounded layers, deduplicated layer ids, stripped
    /// non-creative correction fields, and clean metadata.
    pub fn sanitized(&self) -> Self {
        let mut out = self.clone();
        out.schema_version = LOOK_SCHEMA_VERSION;
        out.id = sanitize_look_slug(&out.id).unwrap_or_else(|_| "custom_look".to_owned());
        out.name = if out.name.trim().is_empty() {
            out.id.replace(['_', '-'], " ")
        } else {
            out.name.trim().to_owned()
        };
        // Strip photo-specific correction groups so Looks never wipe base develop work.
        strip_non_creative_patch_fields(&mut out.recipe_patch);
        out.creative_layers = out
            .creative_layers
            .iter()
            .take(MAX_CREATIVE_LAYERS)
            .map(CreativeLayer::sanitized)
            .collect();
        dedupe_creative_layer_ids(&mut out.creative_layers);
        out.macros = out.macros.iter().map(LookMacro::sanitized).collect();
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

/// Returns the default user Looks directory (`~/.config/darkrune/looks`).
pub fn default_looks_dir() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("darkrune").join("looks");
    }
    if let Some(home) = std::env::var_os("HOME")
        && !home.is_empty()
    {
        return PathBuf::from(home)
            .join(".config")
            .join("darkrune")
            .join("looks");
    }
    PathBuf::from(".darkrune-looks")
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

/// Returns `true` if `id` matches any reserved built-in [`CreativeLook`] identifier.
pub fn is_builtin_look_id(id: &str) -> bool {
    let trimmed = id.trim();
    if trimmed.is_empty() {
        return false;
    }
    let slug = sanitize_look_slug(trimmed).unwrap_or_default();
    builtin_looks_ref()
        .iter()
        .any(|l| l.id == slug || l.id.eq_ignore_ascii_case(trimmed))
}

/// Computes a non-colliding user look slug inside `dir` (avoiding both built-in IDs and
/// existing `.drlook.json` files in `dir`).
pub fn unique_user_look_id_in_dir(dir: &Path, base_id: &str) -> Result<String, CoreError> {
    let base = sanitize_look_slug(base_id)?;
    let exists_or_reserved = |cand: &str| -> bool {
        is_builtin_look_id(cand) || look_path_in_dir(dir, cand).is_ok_and(|p| p.exists())
    };
    if !exists_or_reserved(&base) {
        return Ok(base);
    }
    if is_builtin_look_id(&base) {
        let custom = format!("{base}_custom");
        if let Ok(slug) = sanitize_look_slug(&custom)
            && !exists_or_reserved(&slug)
        {
            return Ok(slug);
        }
    }
    for n in 2..=999usize {
        let cand = format!("{base}_{n}");
        if let Ok(slug) = sanitize_look_slug(&cand)
            && !exists_or_reserved(&slug)
        {
            return Ok(slug);
        }
    }
    Err(CoreError::Validation(format!(
        "Unable to allocate unique user look id for '{base_id}'"
    )))
}

/// Atomically saves `look` under `~/.config/darkrune/looks/<slug>.drlook.json`.
pub fn save_user_look(look: &CreativeLook) -> Result<PathBuf, CoreError> {
    save_user_look_in_dir(&default_looks_dir(), look)
}

/// Atomically saves `look` under `dir/<slug>.drlook.json` via temp-dotfile + `sync_all` + `rename`.
///
/// Rejects saving under a reserved built-in look ID so user looks are never shadowed by
/// [`resolve_look`].
pub fn save_user_look_in_dir(dir: &Path, look: &CreativeLook) -> Result<PathBuf, CoreError> {
    let clean = look.sanitized();
    if is_builtin_look_id(&clean.id) {
        return Err(CoreError::Validation(format!(
            "Cannot save user look under reserved built-in look id '{}'; choose a distinct id (e.g. '{}_custom')",
            clean.id, clean.id
        )));
    }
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

/// Loads a user look by ID or name from `~/.config/darkrune/looks`.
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

/// Lists all valid user `.drlook.json` files saved in `~/.config/darkrune/looks`.
pub fn list_user_looks() -> Result<Vec<CreativeLook>, CoreError> {
    list_user_looks_in_dir(&default_looks_dir())
}

/// Lists all valid user `.drlook.json` files saved in `dir`, sorted by name.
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

/// Deletes a user look from `~/.config/darkrune/looks`.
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

/// Atomically exports `look` to an arbitrary `.drlook.json` / `.json` file path.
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

    if let Some(found) = builtin_looks_ref().iter().find(|l| {
        l.id == slug || l.id.eq_ignore_ascii_case(trimmed) || l.name.eq_ignore_ascii_case(trimmed)
    }) {
        return Ok(found.clone());
    }

    let dir = user_dir
        .map(PathBuf::from)
        .unwrap_or_else(default_looks_dir);
    if let Ok(user_look) = load_user_look_in_dir(&dir, trimmed) {
        return Ok(user_look);
    }

    Err(CoreError::UnknownPreset(id_or_name.to_owned()))
}

/// Applies `look` onto `target` at `intensity` (`0.0..=1.0`) as a creative grade delta OVER
/// `target`, ALWAYS preserving base photo corrections (`geometry`, `exposure`/`highlights`/
/// `shadows`/`whites`/`blacks`, `detail`, `lens`, `heal_spots`, local `layers`, `film_negative`,
/// `processing_mode`, `camera_profile`) and preserving white balance unless `preserve_wb == false`
/// AND the look's `recipe_patch` explicitly sets WB.
pub fn apply_look_to_recipe(
    target: &mut DevelopRecipe,
    look: &CreativeLook,
    intensity: f32,
    photo_key: Option<&str>,
    preserve_wb: bool,
) -> Result<(), CoreError> {
    apply_look_with_seed(
        target,
        look,
        intensity,
        photo_key,
        preserve_wb,
        SeedOverride::UsePolicy,
    )
}

/// Applies `look` onto `target` at `intensity` (`0.0..=1.0`) with an explicit [`SeedOverride`],
/// applying the look's stripped creative grade delta OVER `target` so unrelated base develop
/// corrections are never wiped.
pub fn apply_look_with_seed(
    target: &mut DevelopRecipe,
    look: &CreativeLook,
    intensity: f32,
    photo_key: Option<&str>,
    preserve_wb: bool,
    seed_override: SeedOverride,
) -> Result<(), CoreError> {
    let s = if intensity.is_finite() {
        intensity.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let clean_look = look.sanitized();
    let saved_geometry = target.geometry;
    let saved_wb = (target.wb_preset, target.temperature, target.tint);

    // 1. Apply the look's creative grade patch OVER `target` (never resetting from Default!).
    //    `clean_look.recipe_patch` already stripped all photo-specific correction groups.
    let mut grade_patch = clean_look.recipe_patch.clone();
    let patch_sets_wb = grade_patch.wb_preset.is_some()
        || grade_patch.temperature.is_some()
        || grade_patch.tint.is_some();
    if preserve_wb || !patch_sets_wb {
        grade_patch.wb_preset = None;
        grade_patch.temperature = None;
        grade_patch.tint = None;
    }

    let mut graded = target.clone();
    grade_patch.apply_to(&mut graded, None)?;
    graded.geometry = saved_geometry;
    if preserve_wb || !patch_sets_wb {
        graded.wb_preset = saved_wb.0;
        graded.temperature = saved_wb.1;
        graded.tint = saved_wb.2;
    }

    let mut blended = blend_recipes(target, &graded, s);
    blended.geometry = saved_geometry;
    if preserve_wb || !patch_sets_wb {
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

    // 3. Resolve deterministic look_seed from SeedPolicy + SeedOverride.
    blended.look_seed = resolve_look_seed(clean_look.seed_policy, photo_key, seed_override);

    let mut meta = ActiveLookMeta::new(
        clean_look.id.clone(),
        clean_look.name.clone(),
        s,
        clean_look.dna.parent_looks.clone(),
    );
    meta.macro_values = clean_look
        .macros
        .iter()
        .map(|m| (m.target.cli_slug().to_owned(), m.default_value))
        .collect();
    blended.active_look = Some(meta);
    blended.preset_name = None;

    *target = blended.sanitized();
    Ok(())
}

/// Returns `true` when `texture_id` refers to a grain or grit texture asset (built-in or procedural).
fn is_grain_or_grit_texture(texture_id: &str) -> bool {
    let norm = texture_id.trim();
    if let Some(spec) = find_builtin_texture_spec(norm) {
        return matches!(
            spec.category,
            TextureCategory::Grain | TextureCategory::Grit
        ) || matches!(spec.id, "proc:organic_grain" | "proc:xerox_grit");
    }
    let lower = norm.to_ascii_lowercase();
    lower.contains("grain") || lower.contains("grit")
}

/// Returns `true` when `texture_id` is strictly a pure grain texture (not paper/fiber/grit).
fn is_pure_grain_texture(texture_id: &str) -> bool {
    let norm = texture_id.trim();
    if let Some(spec) = find_builtin_texture_spec(norm) {
        return spec.category == TextureCategory::Grain || spec.id == "proc:organic_grain";
    }
    norm.to_ascii_lowercase().contains("grain")
}

fn find_baseline_layer<'a>(
    baseline: &'a [CreativeLayer],
    layer: &CreativeLayer,
    idx: usize,
) -> Option<&'a CreativeLayer> {
    baseline
        .iter()
        .find(|b| {
            b.id == layer.id
                && std::mem::discriminant(&b.kind) == std::mem::discriminant(&layer.kind)
        })
        .or_else(|| {
            baseline
                .get(idx)
                .filter(|b| std::mem::discriminant(&b.kind) == std::mem::discriminant(&layer.kind))
        })
}

/// Evaluates a semantic [`LookMacroTarget`] on `recipe.creative_layers` relative to
/// `baseline_layers`, shared 1:1 across GUI Studio, `dr look macro`, and MCP `darkrune_looks`.
///
/// Semantics:
/// - `TextureStrength`: scales paper/fiber/grit `TextureStack` opacity, `BaseSubstrate`
///   `paper_opacity` & `halftone_opacity`, and `Halftone` opacity.
/// - `GrainAmount`: scales `AnalogGrain.amount`, `BaseSubstrate.grain_opacity`,
///   `DustAndScratches` opacity, and any `TextureStack` whose primary or secondary texture has
///   category `Grain` or `Grit`.
/// - `HalationBloom`: scales `Halation.amount`, `Bloom.amount`, and `LightLeak.amount`.
/// - `MatteLift`: drives ONLY `FilmLut` (`shadow_toe_crush` and `matte_white_cap`) and NEVER
///   touches or disables `TonalHeadroom`.
/// - `BorderWidth`: scales `BorderFrame.width`.
/// - `ColorStrength`: scales `FilmLut.strength` and `GradientMap` opacity.
pub fn apply_look_macro(
    recipe: &mut DevelopRecipe,
    baseline_layers: &[CreativeLayer],
    target: LookMacroTarget,
    value: f32,
) {
    let scale = if value.is_finite() {
        value.clamp(0.0, 2.0)
    } else {
        1.0
    };

    for (idx, layer) in recipe.creative_layers.iter_mut().enumerate() {
        let base_layer = find_baseline_layer(baseline_layers, layer, idx);
        match target {
            LookMacroTarget::TextureStrength => match &mut layer.kind {
                CreativeLayerKind::TextureStack { texture_id, .. }
                    if !is_pure_grain_texture(texture_id) =>
                {
                    let base_op = base_layer.map_or(0.50, |b| b.opacity);
                    layer.opacity = (base_op * scale).clamp(0.0, 1.0);
                }
                CreativeLayerKind::BaseSubstrate {
                    paper_opacity,
                    halftone_opacity,
                    ..
                } => {
                    if let Some(CreativeLayerKind::BaseSubstrate {
                        paper_opacity: bp,
                        halftone_opacity: bh,
                        ..
                    }) = base_layer.map(|b| &b.kind)
                    {
                        *paper_opacity = (*bp * scale).clamp(0.0, 1.0);
                        *halftone_opacity = (*bh * scale).clamp(0.0, 1.0);
                    } else {
                        let base_op = base_layer.map_or(0.85, |b| b.opacity);
                        layer.opacity = (base_op * scale).clamp(0.0, 1.0);
                    }
                }
                CreativeLayerKind::Halftone { .. } => {
                    let base_op = base_layer.map_or(0.35, |b| b.opacity);
                    layer.opacity = (base_op * scale).clamp(0.0, 1.0);
                }
                _ => {}
            },
            LookMacroTarget::GrainAmount => match &mut layer.kind {
                CreativeLayerKind::AnalogGrain { amount, .. } => {
                    let base_amt = match base_layer.map(|b| &b.kind) {
                        Some(CreativeLayerKind::AnalogGrain { amount: ba, .. }) => *ba,
                        _ => 0.30,
                    };
                    *amount = (base_amt * scale).clamp(0.0, 1.0);
                }
                CreativeLayerKind::BaseSubstrate { grain_opacity, .. } => {
                    let base_op = match base_layer.map(|b| &b.kind) {
                        Some(CreativeLayerKind::BaseSubstrate {
                            grain_opacity: bg, ..
                        }) => *bg,
                        _ => 0.42,
                    };
                    *grain_opacity = (base_op * scale).clamp(0.0, 1.0);
                }
                CreativeLayerKind::DustAndScratches { .. } => {
                    let base_op = base_layer.map_or(0.45, |b| b.opacity);
                    layer.opacity = (base_op * scale).clamp(0.0, 1.0);
                }
                CreativeLayerKind::TextureStack {
                    texture_id,
                    secondary_texture_id,
                    ..
                } if is_grain_or_grit_texture(texture_id)
                    || secondary_texture_id
                        .as_deref()
                        .is_some_and(is_grain_or_grit_texture) =>
                {
                    let base_op = base_layer.map_or(0.45, |b| b.opacity);
                    layer.opacity = (base_op * scale).clamp(0.0, 1.0);
                }
                _ => {}
            },
            LookMacroTarget::HalationBloom => match &mut layer.kind {
                CreativeLayerKind::Halation { amount, .. } => {
                    let base_amt = match base_layer.map(|b| &b.kind) {
                        Some(CreativeLayerKind::Halation { amount: ba, .. }) => *ba,
                        _ => 0.60,
                    };
                    *amount = (base_amt * scale).clamp(0.0, 2.0);
                }
                CreativeLayerKind::Bloom { amount, .. } => {
                    let base_amt = match base_layer.map(|b| &b.kind) {
                        Some(CreativeLayerKind::Bloom { amount: ba, .. }) => *ba,
                        _ => 0.45,
                    };
                    *amount = (base_amt * scale).clamp(0.0, 2.0);
                }
                CreativeLayerKind::LightLeak { amount, .. } => {
                    let base_amt = match base_layer.map(|b| &b.kind) {
                        Some(CreativeLayerKind::LightLeak { amount: ba, .. }) => *ba,
                        _ => 0.45,
                    };
                    *amount = (base_amt * scale).clamp(0.0, 1.5);
                }
                _ => {}
            },
            LookMacroTarget::MatteLift => {
                // Drive ONLY FilmLut shadow_toe_crush & matte_white_cap; NEVER disable TonalHeadroom.
                if let CreativeLayerKind::FilmLut {
                    shadow_toe_crush,
                    matte_white_cap,
                    ..
                } = &mut layer.kind
                {
                    let (base_toe, base_cap) = match base_layer.map(|b| &b.kind) {
                        Some(CreativeLayerKind::FilmLut {
                            shadow_toe_crush: bt,
                            matte_white_cap: bc,
                            ..
                        }) => (*bt, *bc),
                        _ => (0.06, 0.95),
                    };
                    *shadow_toe_crush = (base_toe * scale).clamp(0.0, 0.25);
                    let cap_drop = (1.0 - base_cap) * scale;
                    *matte_white_cap = (1.0 - cap_drop).clamp(0.75, 1.0);
                }
            }
            LookMacroTarget::BorderWidth => {
                if let CreativeLayerKind::BorderFrame { width, .. } = &mut layer.kind {
                    let base_w = match base_layer.map(|b| &b.kind) {
                        Some(CreativeLayerKind::BorderFrame { width: bw, .. }) => *bw,
                        _ => 0.045,
                    };
                    *width = (base_w * scale).clamp(0.005, 0.25);
                }
            }
            LookMacroTarget::ColorStrength => {
                if let CreativeLayerKind::FilmLut { strength, .. } = &mut layer.kind {
                    let base_s = match base_layer.map(|b| &b.kind) {
                        Some(CreativeLayerKind::FilmLut { strength: bs, .. }) => *bs,
                        _ => 0.85,
                    };
                    *strength = (base_s * scale).clamp(0.0, 1.0);
                } else if matches!(layer.kind, CreativeLayerKind::GradientMap { .. }) {
                    let base_op = base_layer.map_or(0.85, |b| b.opacity);
                    layer.opacity = (base_op * scale).clamp(0.0, 1.0);
                }
            }
        }
    }

    if let Some(meta) = recipe.active_look.as_mut() {
        let key = target.cli_slug();
        if let Some(entry) = meta.macro_values.iter_mut().find(|(k, _)| k == key) {
            entry.1 = scale;
        } else {
            meta.macro_values.push((key.to_owned(), scale));
        }
    }
}

/// Computes the current macro scale value directly from `current` vs `baseline` layers so UI
/// sliders and CLI/MCP inspectors always reflect actual stack state (never stale cached arrays).
pub fn compute_macro_value_from_layers(
    current: &[CreativeLayer],
    baseline: &[CreativeLayer],
    target: LookMacroTarget,
) -> f32 {
    let mut sum = 0.0_f32;
    let mut count = 0u32;
    let mut push_ratio = |cur: f32, base: f32| {
        if base > 1e-4 {
            sum += (cur / base).clamp(0.0, 2.0);
            count += 1;
        }
    };

    for (idx, layer) in current.iter().enumerate() {
        let Some(base_layer) = find_baseline_layer(baseline, layer, idx) else {
            continue;
        };
        match target {
            LookMacroTarget::TextureStrength => match (&layer.kind, &base_layer.kind) {
                (
                    CreativeLayerKind::TextureStack { texture_id, .. },
                    CreativeLayerKind::TextureStack { .. },
                ) if !is_pure_grain_texture(texture_id) => {
                    push_ratio(layer.opacity, base_layer.opacity);
                }
                (
                    CreativeLayerKind::BaseSubstrate {
                        paper_opacity: cp,
                        halftone_opacity: ch,
                        ..
                    },
                    CreativeLayerKind::BaseSubstrate {
                        paper_opacity: bp,
                        halftone_opacity: bh,
                        ..
                    },
                ) => {
                    push_ratio(*cp, *bp);
                    push_ratio(*ch, *bh);
                }
                (CreativeLayerKind::Halftone { .. }, CreativeLayerKind::Halftone { .. }) => {
                    push_ratio(layer.opacity, base_layer.opacity);
                }
                _ => {}
            },
            LookMacroTarget::GrainAmount => match (&layer.kind, &base_layer.kind) {
                (
                    CreativeLayerKind::AnalogGrain { amount: ca, .. },
                    CreativeLayerKind::AnalogGrain { amount: ba, .. },
                ) => push_ratio(*ca, *ba),
                (
                    CreativeLayerKind::BaseSubstrate {
                        grain_opacity: cg, ..
                    },
                    CreativeLayerKind::BaseSubstrate {
                        grain_opacity: bg, ..
                    },
                ) => push_ratio(*cg, *bg),
                (
                    CreativeLayerKind::DustAndScratches { .. },
                    CreativeLayerKind::DustAndScratches { .. },
                ) => push_ratio(layer.opacity, base_layer.opacity),
                (
                    CreativeLayerKind::TextureStack {
                        texture_id,
                        secondary_texture_id,
                        ..
                    },
                    CreativeLayerKind::TextureStack { .. },
                ) if is_grain_or_grit_texture(texture_id)
                    || secondary_texture_id
                        .as_deref()
                        .is_some_and(is_grain_or_grit_texture) =>
                {
                    push_ratio(layer.opacity, base_layer.opacity);
                }
                _ => {}
            },
            LookMacroTarget::HalationBloom => match (&layer.kind, &base_layer.kind) {
                (
                    CreativeLayerKind::Halation { amount: ca, .. },
                    CreativeLayerKind::Halation { amount: ba, .. },
                ) => push_ratio(*ca, *ba),
                (
                    CreativeLayerKind::Bloom { amount: ca, .. },
                    CreativeLayerKind::Bloom { amount: ba, .. },
                ) => push_ratio(*ca, *ba),
                (
                    CreativeLayerKind::LightLeak { amount: ca, .. },
                    CreativeLayerKind::LightLeak { amount: ba, .. },
                ) => push_ratio(*ca, *ba),
                _ => {}
            },
            LookMacroTarget::MatteLift => {
                if let (
                    CreativeLayerKind::FilmLut {
                        shadow_toe_crush: ct,
                        matte_white_cap: cc,
                        ..
                    },
                    CreativeLayerKind::FilmLut {
                        shadow_toe_crush: bt,
                        matte_white_cap: bc,
                        ..
                    },
                ) = (&layer.kind, &base_layer.kind)
                {
                    push_ratio(*ct, *bt);
                    push_ratio(1.0 - *cc, 1.0 - *bc);
                }
            }
            LookMacroTarget::BorderWidth => {
                if let (
                    CreativeLayerKind::BorderFrame { width: cw, .. },
                    CreativeLayerKind::BorderFrame { width: bw, .. },
                ) = (&layer.kind, &base_layer.kind)
                {
                    push_ratio(*cw, *bw);
                }
            }
            LookMacroTarget::ColorStrength => match (&layer.kind, &base_layer.kind) {
                (
                    CreativeLayerKind::FilmLut { strength: cs, .. },
                    CreativeLayerKind::FilmLut { strength: bs, .. },
                ) => push_ratio(*cs, *bs),
                (CreativeLayerKind::GradientMap { .. }, CreativeLayerKind::GradientMap { .. }) => {
                    push_ratio(layer.opacity, base_layer.opacity);
                }
                _ => {}
            },
        }
    }

    if count > 0 {
        (sum / count as f32).clamp(0.0, 2.0)
    } else {
        1.0
    }
}

/// Lists all unique, sorted `user:*` custom texture IDs referenced by `look` so exported
/// `.drlook.json` bundles can surface or package external user texture dependencies cleanly.
pub fn look_user_texture_dependencies(look: &CreativeLook) -> Vec<String> {
    let mut deps = std::collections::BTreeSet::new();
    let mut maybe_push = |id: &str| {
        let trimmed = id.trim();
        if trimmed.starts_with(USER_TEXTURE_PREFIX) {
            deps.insert(trimmed.to_owned());
        }
    };
    for layer in &look.creative_layers {
        match &layer.kind {
            CreativeLayerKind::BaseSubstrate {
                grain_texture_id,
                halftone_texture_id,
                paper_texture_id,
                ..
            } => {
                maybe_push(grain_texture_id);
                maybe_push(halftone_texture_id);
                maybe_push(paper_texture_id);
            }
            CreativeLayerKind::TextureStack {
                texture_id,
                secondary_texture_id,
                mode,
                ..
            } => {
                maybe_push(texture_id);
                if let Some(sec) = secondary_texture_id {
                    maybe_push(sec);
                }
                if let TextureStackMode::Custom { passes } = mode {
                    for p in passes {
                        maybe_push(&p.texture_id);
                    }
                }
            }
            _ => {}
        }
    }
    deps.into_iter().collect()
}

/// Clears ONLY creative state (`creative_layers`, `look_seed`, `active_look`) on `recipe`,
/// and when `base_recipe` is provided, restores ONLY the pre-look creative grading fields
/// (`curves`, `hsl`, wheels, `advanced_color`, `skin_tone`, `levels`, `bw`, `contrast`,
/// `vibrance`, `saturation`, `dehaze`, `film_curve`, `wb`, `vignette`, `grain`) so unrelated
/// develop work (`exposure`, `highlights`/`shadows`, `detail`, `lens`, `geometry`, `heal_spots`,
/// local `layers`, `film_negative`, `processing_mode`, `camera_profile`) is NEVER wiped.
pub fn reset_creative_look(recipe: &mut DevelopRecipe, base_recipe: Option<&DevelopRecipe>) {
    recipe.creative_layers.clear();
    recipe.look_seed = 0;
    recipe.active_look = None;
    if let Some(base) = base_recipe {
        recipe.film_curve = base.film_curve;
        recipe.contrast = base.contrast;
        recipe.wb_preset = base.wb_preset;
        recipe.temperature = base.temperature;
        recipe.tint = base.tint;
        recipe.vibrance = base.vibrance;
        recipe.saturation = base.saturation;
        recipe.dehaze = base.dehaze;
        recipe.vignette = base.vignette;
        recipe.vignette_method = base.vignette_method;
        recipe.grain = base.grain;
        recipe.grain_type = base.grain_type;
        recipe.grain_size = base.grain_size;
        recipe.shadows_wheel = base.shadows_wheel;
        recipe.midtones_wheel = base.midtones_wheel;
        recipe.highlights_wheel = base.highlights_wheel;
        recipe.master_wheel = base.master_wheel;
        recipe.curves = base.curves.clone();
        recipe.hsl = base.hsl;
        recipe.advanced_color = base.advanced_color;
        recipe.skin_tone = base.skin_tone;
        recipe.levels = base.levels;
        recipe.bw = base.bw;
    }
    *recipe = recipe.clone().sanitized();
}

/// Strips repeated `a_`, `b_`, `a_<digits>_`, `b_<digits>_` remix prefixes so repeated remixes
/// never accumulate unbounded layer ids like `a_0_a_3_b_1_cotton_stack`.
fn normalize_remix_layer_id(side: char, raw_id: &str) -> String {
    let mut s = raw_id.trim();
    while let Some(rest) = s.strip_prefix("a_").or_else(|| s.strip_prefix("b_")) {
        // Also strip optional numeric index segment `<digits>_`
        if let Some((digits, tail)) = rest.split_once('_')
            && !digits.is_empty()
            && digits.chars().all(|c| c.is_ascii_digit())
        {
            s = tail;
        } else {
            s = rest;
        }
    }
    let clean = if s.is_empty() { "layer" } else { s };
    let mut out = format!("{side}_{clean}");
    if out.len() > 40 {
        out.truncate(40);
        while out.ends_with('_') {
            out.pop();
        }
    }
    out
}

#[inline]
fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
fn lerp_rgb(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        lerp_f32(a[0], b[0], t),
        lerp_f32(a[1], b[1], t),
        lerp_f32(a[2], b[2], t),
    ]
}

fn merge_tonal_headroom(
    a: Option<&CreativeLayer>,
    b: Option<&CreativeLayer>,
    t: f32,
) -> Option<CreativeLayer> {
    let wa = 1.0 - t;
    match (a, b) {
        (Some(la), Some(lb)) => {
            if let (
                CreativeLayerKind::TonalHeadroom {
                    shadow_lift: sa,
                    shadow_range_lo: slo_a,
                    shadow_range_hi: shi_a,
                    highlight_pull: ha,
                    highlight_range_lo: hlo_a,
                    highlight_range_hi: hhi_a,
                },
                CreativeLayerKind::TonalHeadroom {
                    shadow_lift: sb,
                    shadow_range_lo: slo_b,
                    shadow_range_hi: shi_b,
                    highlight_pull: hb,
                    highlight_range_lo: hlo_b,
                    highlight_range_hi: hhi_b,
                },
            ) = (&la.kind, &lb.kind)
            {
                let mut merged = if t < 0.5 { la.clone() } else { lb.clone() };
                merged.id = "headroom".to_owned();
                merged.name = "Shadow & Highlight Room".to_owned();
                merged.opacity = lerp_f32(la.opacity, lb.opacity, t);
                merged.fill_opacity = lerp_f32(la.fill_opacity, lb.fill_opacity, t);
                merged.kind = CreativeLayerKind::TonalHeadroom {
                    shadow_lift: lerp_f32(*sa, *sb, t),
                    shadow_range_lo: lerp_f32(*slo_a, *slo_b, t),
                    shadow_range_hi: lerp_f32(*shi_a, *shi_b, t),
                    highlight_pull: lerp_f32(*ha, *hb, t),
                    highlight_range_lo: lerp_f32(*hlo_a, *hlo_b, t),
                    highlight_range_hi: lerp_f32(*hhi_a, *hhi_b, t),
                };
                Some(merged.sanitized())
            } else {
                None
            }
        }
        (Some(la), None) if wa > 0.08 => {
            let mut out = la.clone();
            out.id = "headroom".to_owned();
            if let CreativeLayerKind::TonalHeadroom {
                shadow_lift,
                highlight_pull,
                ..
            } = &mut out.kind
            {
                *shadow_lift *= wa;
                *highlight_pull *= wa;
            }
            Some(out.sanitized())
        }
        (None, Some(lb)) if t > 0.08 => {
            let mut out = lb.clone();
            out.id = "headroom".to_owned();
            if let CreativeLayerKind::TonalHeadroom {
                shadow_lift,
                highlight_pull,
                ..
            } = &mut out.kind
            {
                *shadow_lift *= t;
                *highlight_pull *= t;
            }
            Some(out.sanitized())
        }
        _ => None,
    }
}

fn merge_base_substrate(
    a: Option<&CreativeLayer>,
    b: Option<&CreativeLayer>,
    t: f32,
) -> Option<CreativeLayer> {
    let wa = 1.0 - t;
    match (a, b) {
        (Some(la), Some(lb)) => {
            if let (
                CreativeLayerKind::BaseSubstrate {
                    grain_texture_id: gt_a,
                    grain_opacity: go_a,
                    halftone_texture_id: ht_a,
                    halftone_opacity: ho_a,
                    paper_texture_id: pt_a,
                    paper_opacity: po_a,
                    scale: sc_a,
                    orthogonal_weave: ow_a,
                },
                CreativeLayerKind::BaseSubstrate {
                    grain_texture_id: gt_b,
                    grain_opacity: go_b,
                    halftone_texture_id: ht_b,
                    halftone_opacity: ho_b,
                    paper_texture_id: pt_b,
                    paper_opacity: po_b,
                    scale: sc_b,
                    orthogonal_weave: ow_b,
                },
            ) = (&la.kind, &lb.kind)
            {
                let mut merged = if t < 0.5 { la.clone() } else { lb.clone() };
                merged.id = "base_substrate".to_owned();
                merged.name = "Paper & Grain Base".to_owned();
                merged.opacity = lerp_f32(la.opacity, lb.opacity, t);
                merged.fill_opacity = lerp_f32(la.fill_opacity, lb.fill_opacity, t);
                merged.kind = CreativeLayerKind::BaseSubstrate {
                    grain_texture_id: if t < 0.5 { gt_a.clone() } else { gt_b.clone() },
                    grain_opacity: lerp_f32(*go_a, *go_b, t),
                    halftone_texture_id: if t < 0.5 { ht_a.clone() } else { ht_b.clone() },
                    halftone_opacity: lerp_f32(*ho_a, *ho_b, t),
                    paper_texture_id: if t < 0.5 { pt_a.clone() } else { pt_b.clone() },
                    paper_opacity: lerp_f32(*po_a, *po_b, t),
                    scale: lerp_f32(*sc_a, *sc_b, t),
                    orthogonal_weave: *ow_a || *ow_b,
                };
                Some(merged.sanitized())
            } else {
                None
            }
        }
        (Some(la), None) if wa > 0.08 => {
            let mut out = la.clone();
            out.id = "base_substrate".to_owned();
            if let CreativeLayerKind::BaseSubstrate {
                grain_opacity,
                halftone_opacity,
                paper_opacity,
                ..
            } = &mut out.kind
            {
                *grain_opacity *= wa;
                *halftone_opacity *= wa;
                *paper_opacity *= wa;
            }
            Some(out.sanitized())
        }
        (None, Some(lb)) if t > 0.08 => {
            let mut out = lb.clone();
            out.id = "base_substrate".to_owned();
            if let CreativeLayerKind::BaseSubstrate {
                grain_opacity,
                halftone_opacity,
                paper_opacity,
                ..
            } = &mut out.kind
            {
                *grain_opacity *= t;
                *halftone_opacity *= t;
                *paper_opacity *= t;
            }
            Some(out.sanitized())
        }
        _ => None,
    }
}

fn merge_film_lut(
    a: Option<&CreativeLayer>,
    b: Option<&CreativeLayer>,
    t: f32,
) -> Option<CreativeLayer> {
    let wa = 1.0 - t;
    match (a, b) {
        (Some(la), Some(lb)) => {
            if let (
                CreativeLayerKind::FilmLut {
                    profile_id: pa,
                    strength: sa,
                    shadow_toe_crush: ta,
                    matte_white_cap: ca,
                    dither: da,
                },
                CreativeLayerKind::FilmLut {
                    profile_id: pb,
                    strength: sb,
                    shadow_toe_crush: tb,
                    matte_white_cap: cb,
                    dither: db,
                },
            ) = (&la.kind, &lb.kind)
            {
                let mut merged = if t < 0.5 { la.clone() } else { lb.clone() };
                merged.id = "film_lut".to_owned();
                merged.opacity = lerp_f32(la.opacity, lb.opacity, t);
                merged.fill_opacity = lerp_f32(la.fill_opacity, lb.fill_opacity, t);
                merged.kind = CreativeLayerKind::FilmLut {
                    profile_id: if t < 0.5 { pa.clone() } else { pb.clone() },
                    strength: lerp_f32(*sa, *sb, t),
                    shadow_toe_crush: lerp_f32(*ta, *tb, t),
                    matte_white_cap: lerp_f32(*ca, *cb, t),
                    dither: lerp_f32(*da, *db, t),
                };
                Some(merged.sanitized())
            } else {
                None
            }
        }
        (Some(la), None) if wa > 0.08 => {
            let mut out = la.clone();
            out.id = "film_lut".to_owned();
            if let CreativeLayerKind::FilmLut { strength, .. } = &mut out.kind {
                *strength *= wa;
            }
            Some(out.sanitized())
        }
        (None, Some(lb)) if t > 0.08 => {
            let mut out = lb.clone();
            out.id = "film_lut".to_owned();
            if let CreativeLayerKind::FilmLut { strength, .. } = &mut out.kind {
                *strength *= t;
            }
            Some(out.sanitized())
        }
        _ => None,
    }
}

fn merge_border_frame(
    a: Option<&CreativeLayer>,
    b: Option<&CreativeLayer>,
    t: f32,
) -> Option<CreativeLayer> {
    let wa = 1.0 - t;
    match (a, b) {
        (Some(la), Some(lb)) => {
            if let (
                CreativeLayerKind::BorderFrame {
                    style: st_a,
                    width: w_a,
                    aspect_inner: ai_a,
                    roughness: r_a,
                    corner_radius: cr_a,
                    color: c_a,
                    inner_shadow: is_a,
                },
                CreativeLayerKind::BorderFrame {
                    style: st_b,
                    width: w_b,
                    aspect_inner: ai_b,
                    roughness: r_b,
                    corner_radius: cr_b,
                    color: c_b,
                    inner_shadow: is_b,
                },
            ) = (&la.kind, &lb.kind)
            {
                let mut merged = if t < 0.5 { la.clone() } else { lb.clone() };
                merged.id = "border_frame".to_owned();
                merged.kind = CreativeLayerKind::BorderFrame {
                    style: if t < 0.5 { *st_a } else { *st_b },
                    width: lerp_f32(*w_a, *w_b, t),
                    aspect_inner: if t < 0.5 { *ai_a } else { *ai_b },
                    roughness: lerp_f32(*r_a, *r_b, t),
                    corner_radius: lerp_f32(*cr_a, *cr_b, t),
                    color: lerp_rgb(*c_a, *c_b, t),
                    inner_shadow: lerp_f32(*is_a, *is_b, t),
                };
                Some(merged.sanitized())
            } else {
                None
            }
        }
        (Some(la), None) if wa > 0.08 => {
            let mut out = la.clone();
            out.id = "border_frame".to_owned();
            Some(out.sanitized())
        }
        (None, Some(lb)) if t > 0.08 => {
            let mut out = lb.clone();
            out.id = "border_frame".to_owned();
            Some(out.sanitized())
        }
        _ => None,
    }
}

/// Drops the lowest-opacity entries from `items` until `items.len() <= max_len`, preserving
/// the original relative order of the retained entries.
fn keep_highest_weight_layers(items: &mut Vec<CreativeLayer>, max_len: usize) {
    while items.len() > max_len {
        if let Some((min_idx, _)) = items
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| a.opacity.total_cmp(&b.opacity))
        {
            items.remove(min_idx);
        } else {
            break;
        }
    }
}

/// Remixes two [`CreativeLook`]s at `mix` (`0.0` = all `look_a`, `1.0` = all `look_b`),
/// blending develop patches, merging singleton-by-kind layers (`TonalHeadroom`, `BaseSubstrate`,
/// `FilmLut`, `BorderFrame`) by parameter interpolation instead of stacking duplicates,
/// preserving `FilmLut` and `BorderFrame` under the `MAX_CREATIVE_LAYERS` cap, and recording
/// `dna.parent_looks`.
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
    let wa = 1.0 - t;
    let a = look_a.sanitized();
    let b = look_b.sanitized();

    let mut rec_a = DevelopRecipe::default();
    let _ = a.recipe_patch.apply_to(&mut rec_a, None);
    let mut rec_b = DevelopRecipe::default();
    let _ = b.recipe_patch.apply_to(&mut rec_b, None);
    let blended_rec = blend_recipes(&rec_a, &rec_b, t);
    let mut mixed_patch = recipe_to_sparse_patch(&blended_rec);
    strip_non_creative_patch_fields(&mut mixed_patch);

    // 1. Merge singleton-by-kind layers instead of double-applying two in sequence.
    let headroom = merge_tonal_headroom(
        a.creative_layers
            .iter()
            .find(|l| matches!(l.kind, CreativeLayerKind::TonalHeadroom { .. })),
        b.creative_layers
            .iter()
            .find(|l| matches!(l.kind, CreativeLayerKind::TonalHeadroom { .. })),
        t,
    );
    let substrate = merge_base_substrate(
        a.creative_layers
            .iter()
            .find(|l| matches!(l.kind, CreativeLayerKind::BaseSubstrate { .. })),
        b.creative_layers
            .iter()
            .find(|l| matches!(l.kind, CreativeLayerKind::BaseSubstrate { .. })),
        t,
    );
    let film_lut = merge_film_lut(
        a.creative_layers
            .iter()
            .find(|l| matches!(l.kind, CreativeLayerKind::FilmLut { .. })),
        b.creative_layers
            .iter()
            .find(|l| matches!(l.kind, CreativeLayerKind::FilmLut { .. })),
        t,
    );
    let border = merge_border_frame(
        a.creative_layers
            .iter()
            .find(|l| matches!(l.kind, CreativeLayerKind::BorderFrame { .. })),
        b.creative_layers
            .iter()
            .find(|l| matches!(l.kind, CreativeLayerKind::BorderFrame { .. })),
        t,
    );

    // 2. Collect non-singleton PreTonemap and middle Texture/Artifact layers with normalized ids.
    let mut pre_layers: Vec<CreativeLayer> = Vec::new();
    let mut mid_layers: Vec<CreativeLayer> = Vec::new();

    let mut collect_side = |layers: &[CreativeLayer], side: char, weight: f32| {
        if weight <= 0.08 {
            return;
        }
        for l in layers {
            match l.kind {
                CreativeLayerKind::TonalHeadroom { .. }
                | CreativeLayerKind::BaseSubstrate { .. }
                | CreativeLayerKind::FilmLut { .. }
                | CreativeLayerKind::BorderFrame { .. } => continue,
                CreativeLayerKind::Halation { .. }
                | CreativeLayerKind::Bloom { .. }
                | CreativeLayerKind::LensBlur { .. }
                | CreativeLayerKind::ChromaticDispersion { .. } => {
                    let mut copy = l.clone();
                    copy.id = normalize_remix_layer_id(side, &copy.id);
                    copy.opacity = (copy.opacity * weight).clamp(0.0, 1.0);
                    pre_layers.push(copy);
                }
                _ => {
                    let mut copy = l.clone();
                    copy.id = normalize_remix_layer_id(side, &copy.id);
                    copy.opacity = (copy.opacity * weight).clamp(0.0, 1.0);
                    mid_layers.push(copy);
                }
            }
        }
    };
    collect_side(&a.creative_layers, 'a', wa);
    collect_side(&b.creative_layers, 'b', t);

    // 3. Enforce MAX_CREATIVE_LAYERS WITHOUT EVER dropping FilmLut, BorderFrame,
    //    TonalHeadroom, or BaseSubstrate: drop lowest-weight middle layers first.
    let essential_count = usize::from(headroom.is_some())
        + usize::from(substrate.is_some())
        + usize::from(film_lut.is_some())
        + usize::from(border.is_some());
    let dynamic_budget = MAX_CREATIVE_LAYERS.saturating_sub(essential_count);
    if pre_layers.len() + mid_layers.len() > dynamic_budget {
        let max_mid = dynamic_budget.saturating_sub(pre_layers.len());
        keep_highest_weight_layers(&mut mid_layers, max_mid);
        if pre_layers.len() + mid_layers.len() > dynamic_budget {
            let max_pre = dynamic_budget.saturating_sub(mid_layers.len());
            keep_highest_weight_layers(&mut pre_layers, max_pre);
        }
    }

    let mut combined = Vec::with_capacity(MAX_CREATIVE_LAYERS);
    combined.extend(pre_layers);
    if let Some(h) = headroom {
        combined.push(h);
    }
    if let Some(sub) = substrate {
        combined.push(sub);
    }
    combined.extend(mid_layers);
    if let Some(lut) = film_lut {
        combined.push(lut);
    }
    if let Some(bdr) = border {
        combined.push(bdr);
    }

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

    let short_a_name = a.name.split(" × ").next().unwrap_or(&a.name).trim();
    let short_b_name = b.name.split(" × ").next().unwrap_or(&b.name).trim();
    let short_a_id = a.id.strip_prefix("remix_").unwrap_or(&a.id);
    let short_b_id = b.id.strip_prefix("remix_").unwrap_or(&b.id);

    let id = new_id
        .and_then(|s| sanitize_look_slug(s).ok())
        .unwrap_or_else(|| {
            sanitize_look_slug(&format!("remix_{short_a_id}_{short_b_id}"))
                .unwrap_or_else(|_| "remix_look".to_owned())
        });
    let name = new_name
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{short_a_name} × {short_b_name}"));

    // Combine macros from both parents (dominant first, deduplicated by target, max 3).
    let (dom_macros, sec_macros) = if t < 0.5 {
        (&a.macros, &b.macros)
    } else {
        (&b.macros, &a.macros)
    };
    let mut merged_macros: Vec<LookMacro> = Vec::new();
    for m in dom_macros.iter().chain(sec_macros.iter()) {
        if merged_macros.len() >= 3 {
            break;
        }
        if !merged_macros.iter().any(|x| x.target == m.target) {
            merged_macros.push(m.clone());
        }
    }
    if merged_macros.is_empty() {
        merged_macros = default_standard_macros();
    }

    let salt = compute_photo_seed(Some(&id), 0x5245_4D49_5800_0001);

    CreativeLook {
        schema_version: LOOK_SCHEMA_VERSION,
        id,
        name,
        description: format!(
            "Remix of {} ({:.0}%) and {} ({:.0}%).",
            short_a_name,
            wa * 100.0,
            short_b_name,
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
        macros: merged_macros,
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

/// Captures the creative grading delta (stripping photo-specific corrections like crop/geometry,
/// exposure, detail, lens, heal spots, local layers, film-negative, and camera profile) and
/// creative layer stack from `recipe` into a repeatable `.drlook.json` [`CreativeLook`].
pub fn extract_look_from_recipe(
    id: &str,
    name: &str,
    description: &str,
    recipe: &DevelopRecipe,
) -> Result<CreativeLook, CoreError> {
    let slug = sanitize_look_slug(id)?;
    let clean = recipe.clone().sanitized();
    let mut patch = recipe_to_sparse_patch(&clean);
    strip_non_creative_patch_fields(&mut patch);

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

fn macro_spec(id: &str, label: &str, description: &str, target: LookMacroTarget) -> LookMacro {
    LookMacro {
        id: id.to_owned(),
        label: label.to_owned(),
        description: description.to_owned(),
        target,
        default_value: 1.0,
        min: 0.0,
        max: 1.5,
        affected_layer_ids: Vec::new(),
    }
}

fn default_standard_macros() -> Vec<LookMacro> {
    vec![
        macro_spec(
            "texture",
            "Texture",
            "Scales substrate and texture interference opacity.",
            LookMacroTarget::TextureStrength,
        ),
        macro_spec(
            "grain",
            "Grain",
            "Scales analog film grain and emulsion grit intensity.",
            LookMacroTarget::GrainAmount,
        ),
        macro_spec(
            "matte",
            "Matte Finish",
            "Adjusts post-texture matte toe and paper white cap.",
            LookMacroTarget::MatteLift,
        ),
    ]
}

fn headroom_layer(shadow_lift: f32, highlight_pull: f32) -> CreativeLayer {
    CreativeLayer::new(
        "headroom",
        "Shadow & Highlight Room",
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
        "Paper & Grain Base",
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

/// Returns a zero-allocation static slice of all 14 curated built-in repeatable Creative Looks.
///
/// Backed by a process-wide [`OnceLock`] so repeated UI/CLI/MCP lookups never re-construct
/// or clone the built-in look catalog.
pub fn builtin_looks_ref() -> &'static [CreativeLook] {
    static BUILTIN_LOOKS: OnceLock<Vec<CreativeLook>> = OnceLock::new();
    BUILTIN_LOOKS.get_or_init(build_builtin_looks).as_slice()
}

/// Returns all 14 curated built-in repeatable Creative Looks spanning 7 aesthetic families
/// plus pre-tonemap optical halation/bloom/dispersion and physical print/border showcases.
///
/// Every built-in Look carries a pure creative grading `recipe_patch` (never touching base
/// exposure/detail/lens/geometry), characteristic per-look macros, Blend-If shadow/specular
/// protection on grit/grain/paper layers, varied stage ordering, and distinct LUT profiles.
pub fn builtin_looks() -> Vec<CreativeLook> {
    builtin_looks_ref().to_vec()
}

fn build_builtin_looks() -> Vec<CreativeLook> {
    let s = |v: &str| v.to_owned();
    let sv = |items: &[&str]| items.iter().map(|i| (*i).to_owned()).collect::<Vec<_>>();

    vec![
        // 1. Warm Editorial — Portra 400 on Cotton Rag
        CreativeLook {
            schema_version: LOOK_SCHEMA_VERSION,
            id: s("portra_400_cotton"),
            name: s("Portra 400 Cotton Print"),
            description: s(
                "Warm golden editorial negative on archival cotton rag with coupled tonal headroom, Blend-If protected cotton tooth, and post-texture matte Portra LUT.",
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
                contrast: Some(ScalarOp::Set(0.08)),
                wb_preset: Some(WbPreset::Custom),
                temperature: Some(ScalarOp::Set(0.14)),
                tint: Some(ScalarOp::Set(0.04)),
                vibrance: Some(ScalarOp::Set(0.12)),
                saturation: Some(ScalarOp::Set(-0.04)),
                curves: Some(ToneCurvesPatch {
                    luma: Some(CurveChannelPatch::Set(vec![
                        [0.0, 0.02],
                        [0.25, 0.27],
                        [0.75, 0.74],
                        [1.0, 0.96],
                    ])),
                    ..ToneCurvesPatch::default()
                }),
                ..RecipePatch::default()
            },
            creative_layers: vec![
                headroom_layer(0.20, 0.16),
                base_substrate_layer("paper_cotton_rag", 0.36, 0.08, 0.24),
                {
                    let mut l = CreativeLayer::new(
                        "cotton_stack",
                        "Cotton Rag Paper",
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
                    l.opacity = 0.40;
                    l.fill_opacity = 0.65;
                    l.blend_if_underlying = Some(BlendIfRange::new(0.03, 0.14, 0.86, 0.98));
                    l
                },
                CreativeLayer::new(
                    "film_lut",
                    "Portra 400 Color Grade",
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
                "Tungsten motion-picture night stock with pre-tonemap HDR red/orange backing halation, Pro-Mist specular bloom, Blend-If protected high-ISO grain, and teal-shadow cinema LUT.",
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
                        "High-ISO Film Grain",
                        CreativeLayerKind::TextureStack {
                            texture_id: s("grain_high_iso"),
                            secondary_texture_id: Some(s("grain_fine_35mm")),
                            mode: TextureStackMode::ScreenDiff,
                            pass_count: 3,
                            scale: 0.83,
                            contrast: 0.12,
                            randomize_passes: true,
                            tint: [0.90, 0.97, 1.0],
                            tint_strength: 0.16,
                        },
                    );
                    l.opacity = 0.45;
                    l.fill_opacity = 0.55;
                    l.blend_if_underlying = Some(BlendIfRange::new(0.02, 0.12, 0.85, 0.98));
                    l
                },
                CreativeLayer::new(
                    "film_lut",
                    "Tungsten Cinema Grade",
                    CreativeLayerKind::FilmLut {
                        profile_id: s("tungsten_cine"),
                        strength: 0.88,
                        shadow_toe_crush: 0.07,
                        matte_white_cap: 0.96,
                        dither: 0.004,
                    },
                ),
            ],
            macros: vec![
                macro_spec(
                    "halation",
                    "Halation & Bloom",
                    "Scales pre-tonemap red backing halation and specular bloom.",
                    LookMacroTarget::HalationBloom,
                ),
                macro_spec(
                    "grain",
                    "High-ISO Grain",
                    "Scales 800T negative emulsion grain density.",
                    LookMacroTarget::GrainAmount,
                ),
                macro_spec(
                    "color",
                    "Tungsten Color",
                    "Scales post-texture tungsten cinema LUT strength.",
                    LookMacroTarget::ColorStrength,
                ),
            ],
        },
        // 3. Silver-Gelatin B&W — Ilford HP5+ on Baryta (print-through grain after LUT)
        CreativeLook {
            schema_version: LOOK_SCHEMA_VERSION,
            id: s("ilford_hp5_baryta"),
            name: s("HP5+ Silver Baryta"),
            description: s(
                "Classic silver-gelatin monochrome printed on warm baryta fiber paper with Blend-If shadow protection, anchored darkroom blacks, and post-LUT print-through grain.",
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
                base_substrate_layer("paper_baryta_tooth", 0.36, 0.06, 0.34),
                {
                    let mut l = CreativeLayer::new(
                        "baryta_stack",
                        "Baryta Fiber Paper",
                        CreativeLayerKind::TextureStack {
                            texture_id: s("paper_baryta_tooth"),
                            secondary_texture_id: None,
                            mode: TextureStackMode::PaperBurn,
                            pass_count: 2,
                            scale: 1.0,
                            contrast: 0.12,
                            randomize_passes: true,
                            tint: [0.99, 0.96, 0.93],
                            tint_strength: 0.14,
                        },
                    );
                    l.opacity = 0.44;
                    l.fill_opacity = 0.60;
                    l.blend_if_underlying = Some(BlendIfRange::new(0.04, 0.16, 0.88, 0.99));
                    l
                },
                CreativeLayer::new(
                    "film_lut",
                    "Acros Silver-Gelatin Grade",
                    CreativeLayerKind::FilmLut {
                        profile_id: s("acros_mono"),
                        strength: 0.90,
                        shadow_toe_crush: 0.08,
                        matte_white_cap: 0.94,
                        dither: 0.004,
                    },
                ),
                {
                    let mut l = CreativeLayer::new(
                        "baryta_grain",
                        "Silver-Gelatin Print Grain",
                        CreativeLayerKind::AnalogGrain {
                            amount: 0.28,
                            size: 0.42,
                            roughness: 0.55,
                            color_chroma: 0.0,
                            shadow_weight: 0.65,
                            highlight_rolloff: 0.55,
                        },
                    );
                    l.opacity = 0.65;
                    l
                },
            ],
            macros: default_standard_macros(),
        },
        // 4. Gritty Zine — Tri-X 400 Xerox Reticulation (uses Special-8 Hard Mix!)
        CreativeLook {
            schema_version: LOOK_SCHEMA_VERSION,
            id: s("trix_400_xerox_zine"),
            name: s("Tri-X Xerox Zine"),
            description: s(
                "Pushed underground photocopier zine aesthetic pairing Xerox toner reticulation, Special-8 Hard Mix offset halftone at 30% fill, and crushed monochrome blacks.",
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
                dehaze: Some(ScalarOp::Set(0.18)),
                bw: Some(BwPatch {
                    enabled: Some(true),
                    red: Some(ScalarOp::Set(0.25)),
                    blue: Some(ScalarOp::Set(-0.40)),
                    ..BwPatch::default()
                }),
                curves: Some(ToneCurvesPatch {
                    luma: Some(CurveChannelPatch::Set(vec![
                        [0.0, 0.0],
                        [0.22, 0.14],
                        [0.78, 0.86],
                        [1.0, 1.0],
                    ])),
                    ..ToneCurvesPatch::default()
                }),
                ..RecipePatch::default()
            },
            creative_layers: vec![
                headroom_layer(0.30, 0.22),
                {
                    let mut l = CreativeLayer::new(
                        "xerox_stack",
                        "Xerox Toner Grit",
                        CreativeLayerKind::TextureStack {
                            texture_id: s("grit_xerox_reticulation"),
                            secondary_texture_id: Some(s("grain_heavy_emulsion")),
                            mode: TextureStackMode::ScreenDiff,
                            pass_count: 3,
                            scale: 0.91,
                            contrast: 0.35,
                            randomize_passes: true,
                            tint: [0.98, 0.96, 0.92],
                            tint_strength: 0.12,
                        },
                    );
                    l.opacity = 0.65;
                    l.fill_opacity = 0.72;
                    l.blend_if_underlying = Some(BlendIfRange::new(0.05, 0.18, 0.85, 0.97));
                    l
                },
                {
                    let mut l = CreativeLayer::new(
                        "halftone",
                        "Zine Halftone Dots",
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
                    l.blend_mode = BlendMode::HardMix;
                    l.fill_opacity = 0.30;
                    l.opacity = 0.45;
                    l
                },
                CreativeLayer::new(
                    "film_lut",
                    "High-Contrast Zine Grade",
                    CreativeLayerKind::FilmLut {
                        profile_id: s("acros_mono"),
                        strength: 0.92,
                        shadow_toe_crush: 0.13,
                        matte_white_cap: 0.91,
                        dither: 0.005,
                    },
                ),
            ],
            macros: vec![
                macro_spec(
                    "texture",
                    "Xerox Grit",
                    "Scales reticulation grit and offset halftone screen.",
                    LookMacroTarget::TextureStrength,
                ),
                macro_spec(
                    "grain",
                    "Emulsion Grain",
                    "Scales pushed Tri-X coarse emulsion grain.",
                    LookMacroTarget::GrainAmount,
                ),
                macro_spec(
                    "matte",
                    "Ink Crush",
                    "Adjusts darkroom shadow toe crush and paper cap.",
                    LookMacroTarget::MatteLift,
                ),
            ],
        },
        // 5. Nostalgic Golden — Kodak Gold 200 Sunburst (portrait_natural + post-LUT light leak)
        CreativeLook {
            schema_version: LOOK_SCHEMA_VERSION,
            id: s("kodak_gold_sunburst"),
            name: s("Kodak Gold Sunburst"),
            description: s(
                "Sun-drenched 35mm travel negative with warm highlight bloom, fine 35mm grain, golden AgX-curved print color, and post-LUT corner amber light leak.",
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
                film_curve: Some(FilmCurve::FilmExtraShadow),
                contrast: Some(ScalarOp::Set(0.14)),
                wb_preset: Some(WbPreset::Custom),
                temperature: Some(ScalarOp::Set(0.24)),
                tint: Some(ScalarOp::Set(0.02)),
                vibrance: Some(ScalarOp::Set(0.18)),
                highlights_wheel: Some(ColorWheelPatch {
                    hue_x: Some(ScalarOp::Set(0.12)),
                    hue_y: Some(ScalarOp::Set(0.06)),
                    luma: None,
                    reset: None,
                }),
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
                        "Fine 35mm Film Grain",
                        CreativeLayerKind::TextureStack {
                            texture_id: s("grain_fine_35mm"),
                            secondary_texture_id: None,
                            mode: TextureStackMode::ScreenDiff,
                            pass_count: 2,
                            scale: 0.87,
                            contrast: 0.08,
                            randomize_passes: true,
                            tint: [1.0, 0.95, 0.85],
                            tint_strength: 0.20,
                        },
                    );
                    l.opacity = 0.42;
                    l.fill_opacity = 0.55;
                    l.blend_if_underlying = Some(BlendIfRange::new(0.02, 0.12, 0.84, 0.98));
                    l
                },
                CreativeLayer::new(
                    "film_lut",
                    "Golden Print Grade",
                    CreativeLayerKind::FilmLut {
                        profile_id: s("portrait_natural"),
                        strength: 0.84,
                        shadow_toe_crush: 0.04,
                        matte_white_cap: 0.96,
                        dither: 0.004,
                    },
                ),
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
            ],
            macros: vec![
                macro_spec(
                    "bloom_leak",
                    "Bloom & Leak",
                    "Scales sunlit warm bloom and corner amber light leak.",
                    LookMacroTarget::HalationBloom,
                ),
                macro_spec(
                    "grain",
                    "35mm Grain",
                    "Scales fine 35mm color negative grain.",
                    LookMacroTarget::GrainAmount,
                ),
                macro_spec(
                    "color",
                    "Golden Print",
                    "Scales post-texture film LUT strength.",
                    LookMacroTarget::ColorStrength,
                ),
            ],
        },
        // 6. Vivid Slide — Velvia 50 Slide Chrome + Film Rebate (LUT before micro-grain!)
        CreativeLook {
            schema_version: LOOK_SCHEMA_VERSION,
            id: s("velvia_50_slide_chrome"),
            name: s("Velvia 50 Slide Chrome"),
            description: s(
                "High-impact reversal slide emulsion with prismatic glass dispersion, jewel-toned Velvia LUT, Blend-If protected velvet micro-grain, and aspect-correct 35mm film rebate.",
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
                vibrance: Some(ScalarOp::Set(0.24)),
                dehaze: Some(ScalarOp::Set(0.12)),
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
                CreativeLayer::new(
                    "film_lut",
                    "Vivid Velvia Color Grade",
                    CreativeLayerKind::FilmLut {
                        profile_id: s("vivid_velvia"),
                        strength: 0.90,
                        shadow_toe_crush: 0.06,
                        matte_white_cap: 0.98,
                        dither: 0.003,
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
                    l.blend_if_underlying = Some(BlendIfRange::new(0.04, 0.14, 0.88, 0.99));
                    l
                },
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
            macros: vec![
                macro_spec(
                    "color",
                    "Slide Punch",
                    "Scales Velvia 50 reversal slide LUT strength.",
                    LookMacroTarget::ColorStrength,
                ),
                macro_spec(
                    "grain",
                    "Velvet Grain",
                    "Scales ultra-fine slide micro-grain.",
                    LookMacroTarget::GrainAmount,
                ),
                macro_spec(
                    "border",
                    "Rebate Width",
                    "Adjusts 35mm film rebate border width.",
                    LookMacroTarget::BorderWidth,
                ),
            ],
        },
        // 7. Instant Film — Polaroid SX-70 Instant Mount
        CreativeLook {
            schema_version: LOOK_SCHEMA_VERSION,
            id: s("polaroid_sx70_instant"),
            name: s("Polaroid SX-70 Instant"),
            description: s(
                "Dreamy integral instant film with creamy highlight bloom, Blend-If mottled pulp soft-weave, subtle emulsion dust, matte faded toe, and signature Polaroid border.",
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
                            scale: 1.1,
                            contrast: 0.05,
                            randomize_passes: true,
                            tint: [1.0, 0.96, 0.88],
                            tint_strength: 0.22,
                        },
                    );
                    l.opacity = 0.40;
                    l.blend_if_underlying = Some(BlendIfRange::new(0.04, 0.15, 0.86, 0.98));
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
                    "Instant Matte Color Grade",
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
            macros: vec![
                macro_spec(
                    "bloom",
                    "Instant Bloom",
                    "Scales creamy highlight diffusion bloom.",
                    LookMacroTarget::HalationBloom,
                ),
                macro_spec(
                    "matte",
                    "Matte Fade",
                    "Adjusts instant print shadow toe and white cap.",
                    LookMacroTarget::MatteLift,
                ),
                macro_spec(
                    "border",
                    "Mount Width",
                    "Adjusts Polaroid instant frame border width.",
                    LookMacroTarget::BorderWidth,
                ),
            ],
        },
        // 8. Documentary — Classic Chrome on Archival Laid Paper (grain after LUT)
        CreativeLook {
            schema_version: LOOK_SCHEMA_VERSION,
            id: s("classic_chrome_editorial"),
            name: s("Classic Chrome Laid Print"),
            description: s(
                "Restrained documentary slide look with slate-cyan shadows, Blend-If protected archival laid cross-weave, Classic Chrome LUT, and post-LUT archival grain.",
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
                saturation: Some(ScalarOp::Set(-0.14)),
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
                    l.blend_if_underlying = Some(BlendIfRange::new(0.03, 0.15, 0.86, 0.98));
                    l
                },
                CreativeLayer::new(
                    "film_lut",
                    "Classic Chrome Color Grade",
                    CreativeLayerKind::FilmLut {
                        profile_id: s("classic_chrome"),
                        strength: 0.88,
                        shadow_toe_crush: 0.06,
                        matte_white_cap: 0.95,
                        dither: 0.004,
                    },
                ),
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
            ],
            macros: vec![
                macro_spec(
                    "texture",
                    "Laid Paper",
                    "Scales archival laid paper cross-weave.",
                    LookMacroTarget::TextureStrength,
                ),
                macro_spec(
                    "grain",
                    "Archival Grain",
                    "Scales fine documentary grain.",
                    LookMacroTarget::GrainAmount,
                ),
                macro_spec(
                    "color",
                    "Chrome Color",
                    "Scales Classic Chrome color grading intensity.",
                    LookMacroTarget::ColorStrength,
                ),
            ],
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
                contrast: Some(ScalarOp::Set(-0.08)),
                vibrance: Some(ScalarOp::Set(0.08)),
                curves: Some(ToneCurvesPatch {
                    luma: Some(CurveChannelPatch::Set(vec![
                        [0.0, 0.03],
                        [0.30, 0.34],
                        [0.72, 0.74],
                        [1.0, 0.97],
                    ])),
                    ..ToneCurvesPatch::default()
                }),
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
                    "Soft Astia Pastel Grade",
                    CreativeLayerKind::FilmLut {
                        profile_id: s("soft_astia"),
                        strength: 0.85,
                        shadow_toe_crush: 0.02,
                        matte_white_cap: 0.96,
                        dither: 0.004,
                    },
                ),
            ],
            macros: vec![
                macro_spec(
                    "promist",
                    "Pro-Mist Bloom",
                    "Scales Black Pro-Mist highlight diffusion.",
                    LookMacroTarget::HalationBloom,
                ),
                macro_spec(
                    "texture",
                    "Cotton Substrate",
                    "Scales soft-light cotton rag paper tooth.",
                    LookMacroTarget::TextureStrength,
                ),
                macro_spec(
                    "matte",
                    "Airy Matte",
                    "Adjusts pastel shadow toe and soft paper white cap.",
                    LookMacroTarget::MatteLift,
                ),
            ],
        },
        // 10. Graphic Print — 2-Ink Risograph Duotone
        CreativeLook {
            schema_version: LOOK_SCHEMA_VERSION,
            id: s("risograph_duotone_print"),
            name: s("Risograph 2-Ink Print"),
            description: s(
                "Tactile soy-ink Risograph stencil press combining indigo-coral duotone gradient map, rotated dot halftone, Blend-If mottled uncoated pulp, and deckled paper frame.",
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
                    l.blend_if_underlying = Some(BlendIfRange::new(0.04, 0.16, 0.88, 0.99));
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
            macros: vec![
                macro_spec(
                    "color",
                    "Ink Strength",
                    "Scales indigo-coral Risograph gradient map intensity.",
                    LookMacroTarget::ColorStrength,
                ),
                macro_spec(
                    "texture",
                    "Paper & Halftone",
                    "Scales uncoated pulp weave and dot screen opacity.",
                    LookMacroTarget::TextureStrength,
                ),
                macro_spec(
                    "border",
                    "Deckled Edge",
                    "Adjusts deckled print border width.",
                    LookMacroTarget::BorderWidth,
                ),
            ],
        },
        // 11. Cinema Noir — Bleach Bypass Cine Green Noir (landscape_crisp + emerald wheel)
        CreativeLook {
            schema_version: LOOK_SCHEMA_VERSION,
            id: s("bleached_cine_noir"),
            name: s("Bleached Cine Noir"),
            description: s(
                "Silver-retention bleach-bypass motion print with restrained red halation, Blend-If brushed horizontal fibers, heavy emulsion grain, and emerald-slate shadows.",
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
                dehaze: Some(ScalarOp::Set(0.14)),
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
                        "Brushed Fiber & Grain",
                        CreativeLayerKind::TextureStack {
                            texture_id: s("fiber_brushed_horizontal"),
                            secondary_texture_id: Some(s("grain_heavy_emulsion")),
                            mode: TextureStackMode::ScreenDiff,
                            pass_count: 3,
                            scale: 0.95,
                            contrast: 0.18,
                            randomize_passes: true,
                            tint: [0.88, 0.98, 0.93],
                            tint_strength: 0.22,
                        },
                    );
                    l.opacity = 0.48;
                    l.fill_opacity = 0.62;
                    l.blend_if_underlying = Some(BlendIfRange::new(0.03, 0.14, 0.84, 0.96));
                    l
                },
                CreativeLayer::new(
                    "film_lut",
                    "Bleached Cinema Grade",
                    CreativeLayerKind::FilmLut {
                        profile_id: s("landscape_crisp"),
                        strength: 0.82,
                        shadow_toe_crush: 0.09,
                        matte_white_cap: 0.93,
                        dither: 0.004,
                    },
                ),
            ],
            macros: vec![
                macro_spec(
                    "halation",
                    "Noir Halation",
                    "Scales restrained silver-retention backing halation.",
                    LookMacroTarget::HalationBloom,
                ),
                macro_spec(
                    "grain",
                    "Emulsion Grain",
                    "Scales brushed fiber and heavy emulsion grain.",
                    LookMacroTarget::GrainAmount,
                ),
                macro_spec(
                    "matte",
                    "Silver Matte",
                    "Adjusts bleach-bypass shadow crush and matte white cap.",
                    LookMacroTarget::MatteLift,
                ),
            ],
        },
        // 12. Archival Darkroom — Distressed Contact Print (pro_standard + B&W split tone)
        CreativeLook {
            schema_version: LOOK_SCHEMA_VERSION,
            id: s("distressed_darkroom_print"),
            name: s("Distressed Contact Print"),
            description: s(
                "Weathered darkroom proof combining Blend-If scratched print grit, non-tiling emulsion dust & hairs, sepia-shadow monochrome split-tone, and black film rebate border.",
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
                        "Scratched Print Texture",
                        CreativeLayerKind::TextureStack {
                            texture_id: s("grit_scratched_print"),
                            secondary_texture_id: Some(s("paper_baryta_tooth")),
                            mode: TextureStackMode::PaperBurn,
                            pass_count: 2,
                            scale: 1.05,
                            contrast: 0.20,
                            randomize_passes: true,
                            tint: [0.98, 0.95, 0.89],
                            tint_strength: 0.18,
                        },
                    );
                    l.opacity = 0.50;
                    l.fill_opacity = 0.52;
                    l.blend_if_underlying = Some(BlendIfRange::new(0.05, 0.18, 0.86, 0.98));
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
                    "Darkroom Matte Grade",
                    CreativeLayerKind::FilmLut {
                        profile_id: s("pro_standard"),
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
            macros: vec![
                macro_spec(
                    "texture",
                    "Print Wear",
                    "Scales scratched darkroom print patina.",
                    LookMacroTarget::TextureStrength,
                ),
                macro_spec(
                    "grain",
                    "Dust & Grit",
                    "Scales emulsion dust specks, hairs, and grit.",
                    LookMacroTarget::GrainAmount,
                ),
                macro_spec(
                    "border",
                    "Rebate Width",
                    "Adjusts black contact-sheet rebate border width.",
                    LookMacroTarget::BorderWidth,
                ),
            ],
        },
        // 13. Alternative Process — Prussian Blue Cyanotype
        CreativeLook {
            schema_version: LOOK_SCHEMA_VERSION,
            id: s("cyanotype_sunprint"),
            name: s("Prussian Blue Cyanotype"),
            description: s(
                "Hand-coated 19th-century UV iron-salt sunprint with deep Prussian blue tonal gradient map, Blend-If cotton rag tooth, and rough deckled border.",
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
                            scale: 1.05,
                            contrast: 0.14,
                            randomize_passes: true,
                            tint: [0.95, 0.96, 0.99],
                            tint_strength: 0.15,
                        },
                    );
                    l.opacity = 0.52;
                    l.blend_if_underlying = Some(BlendIfRange::new(0.04, 0.15, 0.88, 0.99));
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
            macros: vec![
                macro_spec(
                    "color",
                    "Prussian Ink",
                    "Scales Prussian blue cyanotype gradient map opacity.",
                    LookMacroTarget::ColorStrength,
                ),
                macro_spec(
                    "texture",
                    "Cotton Paper",
                    "Scales hand-coated cotton rag paper tooth.",
                    LookMacroTarget::TextureStrength,
                ),
                macro_spec(
                    "border",
                    "Deckled Edge",
                    "Adjusts rough deckled cotton border width.",
                    LookMacroTarget::BorderWidth,
                ),
            ],
        },
        // 14. Lo-Fi Analog — Expired 1998 Foggy 35mm (edge streak after LUT)
        CreativeLook {
            schema_version: LOOK_SCHEMA_VERSION,
            id: s("expired_fog_35mm"),
            name: s("Expired 1998 35mm Fog"),
            description: s(
                "Heat-aged color negative roll with prismatic edge dispersion, Blend-If micro-ribbed emulsion patina, fogged matte toe, and post-LUT film-back edge streak light leak.",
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
                wb_preset: Some(WbPreset::Custom),
                temperature: Some(ScalarOp::Set(0.10)),
                tint: Some(ScalarOp::Set(0.12)),
                saturation: Some(ScalarOp::Set(-0.12)),
                curves: Some(ToneCurvesPatch {
                    luma: Some(CurveChannelPatch::Set(vec![
                        [0.0, 0.06],
                        [0.35, 0.36],
                        [0.75, 0.76],
                        [1.0, 0.93],
                    ])),
                    ..ToneCurvesPatch::default()
                }),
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
                    l.blend_if_underlying = Some(BlendIfRange::new(0.04, 0.16, 0.85, 0.97));
                    l
                },
                CreativeLayer::new(
                    "film_lut",
                    "Fogged Matte Color Grade",
                    CreativeLayerKind::FilmLut {
                        profile_id: s("editorial_neutral"),
                        strength: 0.80,
                        shadow_toe_crush: 0.02,
                        matte_white_cap: 0.90,
                        dither: 0.005,
                    },
                ),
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
            ],
            macros: vec![
                macro_spec(
                    "leak",
                    "Edge Leak",
                    "Scales film-back edge streak light leak intensity.",
                    LookMacroTarget::HalationBloom,
                ),
                macro_spec(
                    "grain",
                    "Expired Grain",
                    "Scales aged heavy emulsion grain and micro-ribbing.",
                    LookMacroTarget::GrainAmount,
                ),
                macro_spec(
                    "matte",
                    "Fogged Matte",
                    "Adjusts fogged shadow toe and matte paper white cap.",
                    LookMacroTarget::MatteLift,
                ),
            ],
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

        let tmp = std::env::temp_dir().join(format!("darkrune_looks_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);

        let look = resolve_look("polaroid_sx70_instant", None).unwrap();
        let mut custom = look.clone();
        custom.id = "studio_instant_v1".to_owned();
        custom.name = "Studio Instant v1".to_owned();

        let saved_path = save_user_look_in_dir(&tmp, &custom).expect("save look");
        assert!(saved_path.ends_with("studio_instant_v1.drlook.json"));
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

    #[test]
    fn apply_look_and_reset_preserve_base_develop_corrections() {
        let look = resolve_look("portra_400_cotton", None).unwrap();
        let mut base = DevelopRecipe {
            exposure: 0.85,
            highlights: -0.45,
            shadows: 0.35,
            whites: 0.12,
            blacks: -0.18,
            sharpen: 0.55,
            noise_reduction: 0.30,
            camera_profile: "pro_standard".to_owned(),
            processing_mode: crate::ProcessingMode::FilmNegative,
            wb_preset: WbPreset::Daylight,
            temperature: -0.12,
            tint: 0.05,
            ..DevelopRecipe::default()
        };
        base.lens.distortion = -0.20;
        base.geometry.crop = [0.05, 0.05, 0.9, 0.9];
        base.heal_spots.push(crate::HealSpot {
            id: "spot_1".to_owned(),
            target: [0.5, 0.5],
            source: [0.6, 0.5],
            radius: 0.02,
            feather: 0.4,
            opacity: 1.0,
            mode: crate::HealMode::Heal,
        });
        base.layers
            .push(crate::AdjustmentLayer::new("sky", "Sky Mask"));

        let mut working = base.clone();
        apply_look_to_recipe(&mut working, &look, 1.0, Some("img.arw"), true).unwrap();

        // All photo-specific base corrections must remain intact.
        assert!((working.exposure - 0.85).abs() < 1e-6);
        assert!((working.highlights + 0.45).abs() < 1e-6);
        assert!((working.shadows - 0.35).abs() < 1e-6);
        assert!((working.whites - 0.12).abs() < 1e-6);
        assert!((working.blacks + 0.18).abs() < 1e-6);
        assert!((working.sharpen - 0.55).abs() < 1e-6);
        assert!((working.noise_reduction - 0.30).abs() < 1e-6);
        assert_eq!(working.camera_profile, "pro_standard");
        assert_eq!(working.processing_mode, crate::ProcessingMode::FilmNegative);
        assert!((working.lens.distortion + 0.20).abs() < 1e-6);
        assert_eq!(working.geometry.crop, [0.05, 0.05, 0.9, 0.9]);
        assert_eq!(working.heal_spots.len(), 1);
        assert_eq!(working.layers.len(), 1);

        // Extracting a look from this recipe strips all base corrections & photo-specific state.
        let extracted = extract_look_from_recipe("my_grade", "My Grade", "", &working).unwrap();
        assert!(extracted.recipe_patch.exposure.is_none());
        assert!(extracted.recipe_patch.highlights.is_none());
        assert!(extracted.recipe_patch.sharpen.is_none());
        assert!(extracted.recipe_patch.lens.is_none());
        assert!(extracted.recipe_patch.geometry.is_none());
        assert!(extracted.recipe_patch.heal_spots.is_none());
        assert!(extracted.recipe_patch.layers.is_none());
        assert!(extracted.recipe_patch.camera_profile.is_none());
        assert!(extracted.recipe_patch.processing_mode.is_none());

        // Post-look exposure tweak survives reset_creative_look while look state is cleared.
        working.exposure = 1.10;
        reset_creative_look(&mut working, Some(&base));
        assert!(working.creative_layers.is_empty());
        assert_eq!(working.look_seed, 0);
        assert!(working.active_look.is_none());
        assert!((working.exposure - 1.10).abs() < 1e-6);
        assert!((working.contrast - base.contrast).abs() < 1e-6);
        assert_eq!(working.heal_spots.len(), 1);
    }

    #[test]
    fn remix_merges_singletons_preserves_lut_and_border_and_keeps_ids_bounded() {
        let mut a = resolve_look("polaroid_sx70_instant", None).unwrap();
        let mut b = resolve_look("velvia_50_slide_chrome", None).unwrap();
        // Pad both looks with many middle texture layers so combined raw count exceeds MAX_CREATIVE_LAYERS.
        for i in 0..7 {
            let mut l = CreativeLayer::new(
                format!("extra_a_{i}"),
                format!("Extra A {i}"),
                CreativeLayerKind::AnalogGrain {
                    amount: 0.2,
                    size: 0.4,
                    roughness: 0.5,
                    color_chroma: 0.2,
                    shadow_weight: 0.5,
                    highlight_rolloff: 0.5,
                },
            );
            l.opacity = 0.2 + i as f32 * 0.05;
            let mut lb = l.clone();
            a.creative_layers.push(l);
            lb.id = format!("extra_b_{i}");
            b.creative_layers.push(lb);
        }

        let r1 = remix_looks(&a, &b, 0.5, None, None);
        assert!(r1.creative_layers.len() <= MAX_CREATIVE_LAYERS);
        // Exactly 1 FilmLut and 1 BorderFrame must survive capping (never dropped or duplicated).
        assert_eq!(
            r1.creative_layers
                .iter()
                .filter(|l| matches!(l.kind, CreativeLayerKind::FilmLut { .. }))
                .count(),
            1
        );
        assert_eq!(
            r1.creative_layers
                .iter()
                .filter(|l| matches!(l.kind, CreativeLayerKind::BorderFrame { .. }))
                .count(),
            1
        );

        // Repeated remix must not grow unbounded `a_0_a_3_` prefixes or `A × B × C` names.
        let c = resolve_look("portra_400_cotton", None).unwrap();
        let r2 = remix_looks(&r1, &c, 0.5, None, None);
        assert_eq!(r2.name.matches(" × ").count(), 1);
        for l in &r2.creative_layers {
            assert!(l.id.len() <= 44, "layer id grew too long: {}", l.id);
            assert!(!l.id.starts_with("a_a_"), "repeated prefix: {}", l.id);
            assert!(!l.id.starts_with("b_a_"), "repeated prefix: {}", l.id);
            assert!(!l.id.starts_with("a_b_"), "repeated prefix: {}", l.id);
            assert!(!l.id.starts_with("b_b_"), "repeated prefix: {}", l.id);
        }
        assert!(
            r2.creative_layers
                .iter()
                .filter(|l| matches!(l.kind, CreativeLayerKind::TonalHeadroom { .. }))
                .count()
                <= 1
        );
    }

    #[test]
    fn photo_seed_key_is_path_independent_and_builtin_save_is_rejected() {
        assert_eq!(
            photo_seed_key(Path::new("/Users/alice/shoots/DSC_0042.ARW")),
            photo_seed_key(Path::new("./DSC_0042.arw"))
        );
        assert_eq!(
            photo_seed_key(Path::new("/Volumes/Archive/2026/DSC_0042.ARW")),
            "dsc_0042.arw"
        );

        let look = resolve_look("portra_400_cotton", None).unwrap();
        let mut r1 = DevelopRecipe::default();
        let mut r2 = DevelopRecipe::default();
        apply_look_with_seed(
            &mut r1,
            &look,
            1.0,
            Some("dsc_0042.arw"),
            true,
            SeedOverride::Locked(99_999),
        )
        .unwrap();
        assert_eq!(r1.look_seed, 99_999);
        apply_look_with_seed(
            &mut r2,
            &look,
            1.0,
            Some("dsc_0042.arw"),
            true,
            SeedOverride::Salt(1234),
        )
        .unwrap();
        assert_eq!(r2.look_seed, compute_photo_seed(Some("dsc_0042.arw"), 1234));

        // Built-in ID collision must be rejected by save_user_look_in_dir.
        assert!(is_builtin_look_id("portra_400_cotton"));
        assert!(!is_builtin_look_id("my_custom_portra"));
        let tmp = std::env::temp_dir().join(format!("rune_builtin_guard_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        assert!(save_user_look_in_dir(&tmp, &look).is_err());
        let unique = unique_user_look_id_in_dir(&tmp, "portra_400_cotton").unwrap();
        assert_eq!(unique, "portra_400_cotton_custom");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn core_macros_cover_grain_texture_stacks_never_disable_headroom_and_roundtrip() {
        // 1. CineStill 800T puts grain in TextureStack(grain_high_iso): GrainAmount MUST scale it!
        let cinestill = resolve_look("cinestill_800t_halation", None).unwrap();
        let mut r = DevelopRecipe::default();
        apply_look_to_recipe(&mut r, &cinestill, 1.0, Some("night.dng"), true).unwrap();
        let baseline = r.creative_layers.clone();
        let orig_grain_op = baseline
            .iter()
            .find(|l| l.id == "iso800_stack")
            .unwrap()
            .opacity;
        apply_look_macro(&mut r, &baseline, LookMacroTarget::GrainAmount, 0.5);
        let scaled_op = r
            .creative_layers
            .iter()
            .find(|l| l.id == "iso800_stack")
            .unwrap()
            .opacity;
        assert!((scaled_op - orig_grain_op * 0.5).abs() < 1e-5);
        let computed = compute_macro_value_from_layers(
            &r.creative_layers,
            &baseline,
            LookMacroTarget::GrainAmount,
        );
        assert!((computed - 0.5).abs() < 1e-4);

        // 2. MatteLift MUST drive ONLY FilmLut and NEVER touch TonalHeadroom!
        let portra = resolve_look("portra_400_cotton", None).unwrap();
        let mut rp = DevelopRecipe::default();
        apply_look_to_recipe(&mut rp, &portra, 1.0, Some("portrait.dng"), true).unwrap();
        let base_p = rp.creative_layers.clone();
        let orig_headroom = base_p
            .iter()
            .find(|l| matches!(l.kind, CreativeLayerKind::TonalHeadroom { .. }))
            .unwrap()
            .clone();
        apply_look_macro(&mut rp, &base_p, LookMacroTarget::MatteLift, 0.0);
        let after_headroom = rp
            .creative_layers
            .iter()
            .find(|l| matches!(l.kind, CreativeLayerKind::TonalHeadroom { .. }))
            .unwrap();
        assert_eq!(after_headroom, &orig_headroom);
        let lut_after = rp
            .creative_layers
            .iter()
            .find(|l| matches!(l.kind, CreativeLayerKind::FilmLut { .. }))
            .unwrap();
        if let CreativeLayerKind::FilmLut {
            shadow_toe_crush,
            matte_white_cap,
            ..
        } = lut_after.kind
        {
            assert!(shadow_toe_crush.abs() < 1e-6);
            assert!((matte_white_cap - 1.0).abs() < 1e-6);
        } else {
            panic!("expected FilmLut");
        }

        // 3. LookMacro::sanitized guards against NaN / inverted min..max.
        let bad_macro = LookMacro {
            id: "".to_owned(),
            label: "".to_owned(),
            description: "bad".to_owned(),
            target: LookMacroTarget::BorderWidth,
            default_value: f32::NAN,
            min: 2.0,
            max: 1.0,
            affected_layer_ids: Vec::new(),
        }
        .sanitized();
        assert!(bad_macro.min < bad_macro.max);
        assert!(
            bad_macro.default_value >= bad_macro.min && bad_macro.default_value <= bad_macro.max
        );

        // 4. All 6 macro targets appear across the 14 built-in looks, and Blend-If is actively used.
        let builtins = builtin_looks();
        let targets: std::collections::HashSet<LookMacroTarget> = builtins
            .iter()
            .flat_map(|l| l.macros.iter().map(|m| m.target))
            .collect();
        assert_eq!(targets.len(), 6);
        let blend_if_count = builtins
            .iter()
            .filter(|l| {
                l.creative_layers
                    .iter()
                    .any(|cl| cl.blend_if_underlying.is_some())
            })
            .count();
        assert!(blend_if_count >= 10);

        // 5. User texture dependency discovery.
        let mut custom = portra.clone();
        custom.creative_layers.push(CreativeLayer::new(
            "u",
            "User Tex",
            CreativeLayerKind::TextureStack {
                texture_id: "user:linen_canvas".to_owned(),
                secondary_texture_id: Some("user:silver_grit".to_owned()),
                mode: TextureStackMode::Single,
                pass_count: 1,
                scale: 1.0,
                contrast: 0.0,
                randomize_passes: false,
                tint: [1.0; 3],
                tint_strength: 0.0,
            },
        ));
        assert_eq!(
            look_user_texture_dependencies(&custom),
            vec![
                "user:linen_canvas".to_owned(),
                "user:silver_grit".to_owned()
            ]
        );
    }

    #[test]
    fn builtin_looks_ref_is_cached_and_matches_builtin_looks() {
        let a = builtin_looks_ref();
        let b = builtin_looks_ref();
        assert_eq!(a.len(), 14);
        assert_eq!(a.as_ptr(), b.as_ptr());
        assert_eq!(a, builtin_looks().as_slice());
        assert!(is_builtin_look_id("portra_400_cotton"));
        assert!(!is_builtin_look_id("nonexistent_custom_look"));
    }
}
