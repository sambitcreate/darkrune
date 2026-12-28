//! Non-destructive Creative Layer Stack data model for analog optics, coupled
//! tonal-headroom + texture-interference stacks, post-texture film LUTs, and
//! physical print/border artifacts.
//!
//! Strictly UI- and GPU-agnostic: all types serialize cleanly into `.darkrune-edit.json`
//! sidecars and `.drlook.json` repeatable Looks, and evaluate identically on GPU
//! (WGSL) and CPU (`crates/core/src/creative_math.rs`).

use serde::{Deserialize, Serialize};

use crate::{CoreError, LayerMaskItem, MAX_MASKS_PER_LAYER};

/// Maximum number of simultaneous creative layers supported in the real-time pipeline.
pub const MAX_CREATIVE_LAYERS: usize = 12;

/// Maximum number of color stops allowed in a [`CreativeLayerKind::GradientMap`].
pub const MAX_GRADIENT_MAP_STOPS: usize = 8;

/// Maximum number of texture passes allowed in [`TextureStackMode::Custom`].
pub const MAX_TEXTURE_PASSES: usize = 4;

const fn default_true() -> bool {
    true
}

const fn default_one() -> f32 {
    1.0
}

const fn default_white_rgb() -> [f32; 3] {
    [1.0, 1.0, 1.0]
}

const fn default_black_rgb() -> [f32; 3] {
    [0.05, 0.05, 0.05]
}

const fn default_halation_tint() -> [f32; 3] {
    [1.0, 0.28, 0.10]
}

const fn default_leak_a() -> [f32; 3] {
    [1.0, 0.36, 0.08]
}

const fn default_leak_b() -> [f32; 3] {
    [1.0, 0.72, 0.22]
}

const fn default_half() -> f32 {
    0.5
}

const fn default_pass_count() -> u8 {
    3
}

const fn default_matte_white_cap() -> f32 {
    0.96
}

fn default_grain_tex() -> String {
    "base_organic_grain".to_owned()
}

fn default_halftone_tex() -> String {
    "base_halftone_screen".to_owned()
}

fn default_paper_tex() -> String {
    "paper_cotton_rag".to_owned()
}

fn default_profile_id() -> String {
    "warm_portra".to_owned()
}

#[inline]
fn clamp_finite(v: f32, def: f32, lo: f32, hi: f32) -> f32 {
    if v.is_finite() { v.clamp(lo, hi) } else { def }
}

#[inline]
fn clamp_rgb(rgb: [f32; 3], def: [f32; 3]) -> [f32; 3] {
    [
        clamp_finite(rgb[0], def[0], 0.0, 1.0),
        clamp_finite(rgb[1], def[1], 0.0, 1.0),
        clamp_finite(rgb[2], def[2], 0.0, 1.0),
    ]
}

/// Photoshop / PDF compositing blend modes for creative layers and texture passes
/// (17 modes including all 8 Adobe Special-8 fill-opacity modes).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlendMode {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    SoftLight,
    HardLight,
    LinearDodge,
    ColorDodge,
    ColorBurn,
    LinearBurn,
    Difference,
    Exclusion,
    Color,
    Luminosity,
    VividLight,
    LinearLight,
    HardMix,
}

impl BlendMode {
    pub const ALL: [Self; 17] = [
        Self::Normal,
        Self::Multiply,
        Self::Screen,
        Self::Overlay,
        Self::SoftLight,
        Self::HardLight,
        Self::LinearDodge,
        Self::ColorDodge,
        Self::ColorBurn,
        Self::LinearBurn,
        Self::VividLight,
        Self::LinearLight,
        Self::HardMix,
        Self::Difference,
        Self::Exclusion,
        Self::Color,
        Self::Luminosity,
    ];

    /// Returns `true` for all 8 members of Adobe's "Special 8" blend modes where `fill_opacity`
    /// scales the source operand inside the nonlinear blend formula rather than acting as
    /// a post-blend linear lerp (distinct from `opacity`):
    /// `ColorBurn`, `LinearBurn`, `ColorDodge`, `LinearDodge`, `VividLight`, `LinearLight`,
    /// `HardMix`, and `Difference`.
    #[inline]
    pub const fn is_special_eight(self) -> bool {
        matches!(
            self,
            Self::ColorBurn
                | Self::LinearBurn
                | Self::ColorDodge
                | Self::LinearDodge
                | Self::VividLight
                | Self::LinearLight
                | Self::HardMix
                | Self::Difference
        )
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Multiply => "Multiply",
            Self::Screen => "Screen",
            Self::Overlay => "Overlay",
            Self::SoftLight => "Soft Light",
            Self::HardLight => "Hard Light",
            Self::LinearDodge => "Linear Dodge (Add)",
            Self::ColorDodge => "Color Dodge",
            Self::ColorBurn => "Color Burn",
            Self::LinearBurn => "Linear Burn",
            Self::Difference => "Difference",
            Self::Exclusion => "Exclusion",
            Self::Color => "Color",
            Self::Luminosity => "Luminosity",
            Self::VividLight => "Vivid Light",
            Self::LinearLight => "Linear Light",
            Self::HardMix => "Hard Mix",
        }
    }

    pub const fn cli_slug(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Multiply => "multiply",
            Self::Screen => "screen",
            Self::Overlay => "overlay",
            Self::SoftLight => "soft_light",
            Self::HardLight => "hard_light",
            Self::LinearDodge => "linear_dodge",
            Self::ColorDodge => "color_dodge",
            Self::ColorBurn => "color_burn",
            Self::LinearBurn => "linear_burn",
            Self::Difference => "difference",
            Self::Exclusion => "exclusion",
            Self::Color => "color",
            Self::Luminosity => "luminosity",
            Self::VividLight => "vivid_light",
            Self::LinearLight => "linear_light",
            Self::HardMix => "hard_mix",
        }
    }

    pub fn from_cli_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "normal" => Some(Self::Normal),
            "multiply" => Some(Self::Multiply),
            "screen" => Some(Self::Screen),
            "overlay" => Some(Self::Overlay),
            "soft_light" | "softlight" => Some(Self::SoftLight),
            "hard_light" | "hardlight" => Some(Self::HardLight),
            "linear_dodge" | "add" | "lineardodge" => Some(Self::LinearDodge),
            "color_dodge" | "colordodge" => Some(Self::ColorDodge),
            "color_burn" | "colorburn" => Some(Self::ColorBurn),
            "linear_burn" | "linearburn" => Some(Self::LinearBurn),
            "difference" | "diff" => Some(Self::Difference),
            "exclusion" => Some(Self::Exclusion),
            "color" => Some(Self::Color),
            "luminosity" | "luma" => Some(Self::Luminosity),
            "vivid_light" | "vividlight" => Some(Self::VividLight),
            "linear_light" | "linearlight" => Some(Self::LinearLight),
            "hard_mix" | "hardmix" => Some(Self::HardMix),
            _ => None,
        }
    }

    /// Stable integer discriminant matching WGSL `u32` blend constants (`0..=16`).
    #[inline]
    pub const fn to_uniform_u32(self) -> u32 {
        match self {
            Self::Normal => 0,
            Self::Multiply => 1,
            Self::Screen => 2,
            Self::Overlay => 3,
            Self::SoftLight => 4,
            Self::HardLight => 5,
            Self::LinearDodge => 6,
            Self::ColorDodge => 7,
            Self::ColorBurn => 8,
            Self::LinearBurn => 9,
            Self::Difference => 10,
            Self::Exclusion => 11,
            Self::Color => 12,
            Self::Luminosity => 13,
            Self::VividLight => 14,
            Self::LinearLight => 15,
            Self::HardMix => 16,
        }
    }
}

/// Photoshop-style underlying-luminance `Blend-If` feather range in normalized `0.0..=1.0`.
///
/// Underlying pixels with luminance `<= black_lo` or `>= white_hi` receive `0.0` weight;
/// pixels within `black_hi..=white_lo` receive `1.0` weight, with linear feather ramps in
/// `[black_lo, black_hi]` and `[white_lo, white_hi]`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BlendIfRange {
    pub black_lo: f32,
    pub black_hi: f32,
    pub white_lo: f32,
    pub white_hi: f32,
}

impl Default for BlendIfRange {
    fn default() -> Self {
        Self {
            black_lo: 0.0,
            black_hi: 0.0,
            white_lo: 1.0,
            white_hi: 1.0,
        }
    }
}

impl BlendIfRange {
    pub const fn new(black_lo: f32, black_hi: f32, white_lo: f32, white_hi: f32) -> Self {
        Self {
            black_lo,
            black_hi,
            white_lo,
            white_hi,
        }
    }

    /// Returns a sanitized range enforcing `0 <= black_lo <= black_hi <= white_lo <= white_hi <= 1`.
    pub fn sanitized(self) -> Self {
        let blo = clamp_finite(self.black_lo, 0.0, 0.0, 1.0);
        let bhi = clamp_finite(self.black_hi, blo, blo, 1.0);
        let whi = clamp_finite(self.white_hi, 1.0, bhi, 1.0);
        let wlo = clamp_finite(self.white_lo, whi, bhi, whi);
        Self {
            black_lo: blo,
            black_hi: bhi,
            white_lo: wlo,
            white_hi: whi,
        }
    }

    pub fn is_full_range(&self) -> bool {
        self.black_lo <= 1e-6
            && self.black_hi <= 1e-6
            && self.white_lo >= 1.0 - 1e-6
            && self.white_hi >= 1.0 - 1e-6
    }

    /// Evaluates the underlying-luminance Blend-If opacity multiplier in `0.0..=1.0`.
    #[inline]
    pub fn evaluate(self, underlying_luma: f32) -> f32 {
        let y = if underlying_luma.is_finite() {
            underlying_luma.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let lo_factor = if self.black_hi <= self.black_lo + 1e-6 {
            if y >= self.black_lo { 1.0 } else { 0.0 }
        } else {
            ((y - self.black_lo) / (self.black_hi - self.black_lo)).clamp(0.0, 1.0)
        };
        let hi_factor = if self.white_hi <= self.white_lo + 1e-6 {
            if y <= self.white_hi { 1.0 } else { 0.0 }
        } else {
            ((self.white_hi - y) / (self.white_hi - self.white_lo)).clamp(0.0, 1.0)
        };
        (lo_factor * hi_factor).clamp(0.0, 1.0)
    }
}

/// Pipeline execution stage for a creative layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CreativeStage {
    /// Evaluated in scene-referred HDR linear space BEFORE filmic tonemapping
    /// (true physical halation, optical bloom, lens blur, chromatic dispersion).
    PreTonemapLinear,
    /// Evaluated in display-referred `[0, 1]` sRGB space AFTER tonemapping in exact stack order
    /// (tonal headroom guard, base substrate, multi-pass texture interference, grain, post-LUT, borders).
    PostTonemapDisplay,
}

/// Single explicit pass inside [`TextureStackMode::Custom`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TexturePassSpec {
    #[serde(default = "default_paper_tex")]
    pub texture_id: String,
    pub blend_mode: BlendMode,
    #[serde(default = "default_one")]
    pub opacity: f32,
    #[serde(default = "default_one")]
    pub fill_opacity: f32,
    /// Pattern size relative to natural (`0.25..=8.0`); larger is a larger pattern.
    #[serde(default = "default_one")]
    pub scale: f32,
    pub rotation_deg: f32,
    pub flip_x: bool,
    pub flip_y: bool,
    pub invert: bool,
    pub contrast: f32,
    pub exposure_bias: f32,
}

impl Default for TexturePassSpec {
    fn default() -> Self {
        Self {
            texture_id: default_paper_tex(),
            blend_mode: BlendMode::Screen,
            opacity: 0.65,
            fill_opacity: 1.0,
            scale: 1.0,
            rotation_deg: 0.0,
            flip_x: false,
            flip_y: false,
            invert: false,
            contrast: 0.0,
            exposure_bias: 0.0,
        }
    }
}

impl TexturePassSpec {
    pub fn sanitized(&self) -> Self {
        let tex = self.texture_id.trim();
        Self {
            texture_id: if tex.is_empty() {
                default_paper_tex()
            } else {
                tex.to_owned()
            },
            blend_mode: self.blend_mode,
            opacity: clamp_finite(self.opacity, 0.65, 0.0, 1.0),
            fill_opacity: clamp_finite(self.fill_opacity, 1.0, 0.0, 1.0),
            scale: clamp_finite(self.scale, 1.0, 0.25, 8.0),
            rotation_deg: clamp_finite(self.rotation_deg, 0.0, -360.0, 360.0),
            flip_x: self.flip_x,
            flip_y: self.flip_y,
            invert: self.invert,
            contrast: clamp_finite(self.contrast, 0.0, -1.0, 1.0),
            exposure_bias: clamp_finite(self.exposure_bias, 0.0, -0.5, 0.5),
        }
    }
}

/// Multi-pass analog texture interference architecture.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum TextureStackMode {
    /// 1–3 multi-angle `Screen` passes + cross-rotated `Difference` pass with Special-8 fill opacity.
    #[default]
    ScreenDiff,
    /// `Screen` paper highlight lift paired with orthogonal `Color Burn` dark paper tooth.
    PaperBurn,
    /// Orthogonal dual-angle `Soft Light` paper/fabric weave.
    SoftWeave,
    /// Single-pass direct texture blend.
    Single,
    /// Explicit up-to-4 custom pass recipe.
    Custom {
        #[serde(default)]
        passes: Vec<TexturePassSpec>,
    },
}

impl TextureStackMode {
    pub fn sanitized(&self) -> Self {
        match self {
            Self::ScreenDiff => Self::ScreenDiff,
            Self::PaperBurn => Self::PaperBurn,
            Self::SoftWeave => Self::SoftWeave,
            Self::Single => Self::Single,
            Self::Custom { passes } => Self::Custom {
                passes: passes
                    .iter()
                    .take(MAX_TEXTURE_PASSES)
                    .map(TexturePassSpec::sanitized)
                    .collect(),
            },
        }
    }
}

/// Single stop in a [`CreativeLayerKind::GradientMap`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GradientStop {
    pub pos: f32,
    pub color: [f32; 3],
}

impl GradientStop {
    pub const fn new(pos: f32, color: [f32; 3]) -> Self {
        Self { pos, color }
    }

    pub fn sanitized(self) -> Self {
        Self {
            pos: clamp_finite(self.pos, 0.0, 0.0, 1.0),
            color: clamp_rgb(self.color, [0.5, 0.5, 0.5]),
        }
    }
}

/// Halftone screening geometry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HalftonePattern {
    #[default]
    Dot,
    Line,
    Crosshatch,
}

impl HalftonePattern {
    pub const ALL: [Self; 3] = [Self::Dot, Self::Line, Self::Crosshatch];

    pub const fn to_uniform_u32(self) -> u32 {
        match self {
            Self::Dot => 0,
            Self::Line => 1,
            Self::Crosshatch => 2,
        }
    }
}

/// Physical light leak geometry profile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LightLeakStyle {
    #[default]
    CornerGlow,
    EdgeStreak,
    DualEdge,
    BurnStrip,
}

impl LightLeakStyle {
    pub const ALL: [Self; 4] = [
        Self::CornerGlow,
        Self::EdgeStreak,
        Self::DualEdge,
        Self::BurnStrip,
    ];

    pub const fn to_uniform_u32(self) -> u32 {
        match self {
            Self::CornerGlow => 0,
            Self::EdgeStreak => 1,
            Self::DualEdge => 2,
            Self::BurnStrip => 3,
        }
    }
}

/// Physical border / film rebate / Polaroid / deckled frame style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BorderStyle {
    #[default]
    CleanFrame,
    FilmRebate,
    Polaroid,
    DeckledPaper,
}

impl BorderStyle {
    pub const ALL: [Self; 4] = [
        Self::CleanFrame,
        Self::FilmRebate,
        Self::Polaroid,
        Self::DeckledPaper,
    ];

    pub const fn to_uniform_u32(self) -> u32 {
        match self {
            Self::CleanFrame => 0,
            Self::FilmRebate => 1,
            Self::Polaroid => 2,
            Self::DeckledPaper => 3,
        }
    }
}

/// Typed creative effect payload stored in a [`CreativeLayer`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CreativeLayerKind {
    // ── Pre-Tonemap Scene-Linear Optical Layers ─────────────────────────────
    /// Emulsion backing reflection red/orange halation evaluated in HDR linear light.
    Halation {
        #[serde(default = "default_half")]
        amount: f32,
        #[serde(default = "default_one")]
        threshold: f32,
        #[serde(default = "default_half")]
        radius: f32,
        #[serde(default = "default_half")]
        scatter: f32,
        #[serde(default = "default_half")]
        red_shift: f32,
        #[serde(default = "default_halation_tint")]
        tint: [f32; 3],
    },
    /// Pro-Mist / optical highlight diffusion bloom evaluated in HDR linear light.
    Bloom {
        #[serde(default = "default_half")]
        amount: f32,
        #[serde(default = "default_one")]
        threshold: f32,
        #[serde(default = "default_half")]
        radius: f32,
        #[serde(default)]
        warmth: f32,
        #[serde(default = "default_half")]
        contrast_preserve: f32,
    },
    /// Optical shallow depth-of-field / tilt-shift / vintage edge falloff blur in linear light.
    LensBlur {
        #[serde(default = "default_half")]
        amount: f32,
        #[serde(default = "default_center")]
        focus_center: [f32; 2],
        #[serde(default = "default_focus_radius")]
        focus_radius: f32,
        #[serde(default = "default_half")]
        feather: f32,
        #[serde(default)]
        tilt_deg: f32,
        #[serde(default)]
        linear_band: bool,
    },
    /// Lateral spectral dispersion / vintage glass prismatic fringing in linear light.
    ChromaticDispersion {
        #[serde(default = "default_dispersion")]
        amount: f32,
        #[serde(default = "default_half")]
        radial_falloff: f32,
        #[serde(default)]
        angle_deg: f32,
        #[serde(default)]
        cyan_red_balance: f32,
    },

    // ── Ordered Post-Tonemap Display-Referred Analog Layers ─────────────────
    /// Underlying-luminance `Blend-If` tonal headroom guard: lifts dead blacks via `Screen`
    /// and pulls blown highlights via `Linear Burn` so downstream textures bite across all tones.
    TonalHeadroom {
        #[serde(default = "default_shadow_lift")]
        shadow_lift: f32,
        #[serde(default)]
        shadow_range_lo: f32,
        #[serde(default = "default_shadow_hi")]
        shadow_range_hi: f32,
        #[serde(default = "default_highlight_pull")]
        highlight_pull: f32,
        #[serde(default = "default_highlight_lo")]
        highlight_range_lo: f32,
        #[serde(default = "default_one")]
        highlight_range_hi: f32,
    },
    /// Dual-scale neutral-50% `Soft Light` base substrate combining organic film grain,
    /// periodic halftone screen, and orthogonal paper tooth with zero net exposure drift.
    BaseSubstrate {
        #[serde(default = "default_grain_tex")]
        grain_texture_id: String,
        #[serde(default = "default_base_grain_op")]
        grain_opacity: f32,
        #[serde(default = "default_halftone_tex")]
        halftone_texture_id: String,
        #[serde(default = "default_base_halftone_op")]
        halftone_opacity: f32,
        #[serde(default = "default_paper_tex")]
        paper_texture_id: String,
        #[serde(default = "default_base_paper_op")]
        paper_opacity: f32,
        /// Pattern size relative to natural (`0.25..=8.0`); larger is a larger pattern.
        #[serde(default = "default_one")]
        scale: f32,
        #[serde(default = "default_true")]
        orthogonal_weave: bool,
    },
    /// Multi-angle `Screen` + cross-rotated `Difference`/`Color Burn` texture interference stack
    /// utilizing Adobe Special-8 fill opacity and deterministic per-pass dihedral randomization.
    TextureStack {
        #[serde(default = "default_paper_tex")]
        texture_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        secondary_texture_id: Option<String>,
        #[serde(default)]
        mode: TextureStackMode,
        #[serde(default = "default_pass_count")]
        pass_count: u8,
        /// Pattern size relative to natural (`0.25..=8.0`); larger is a larger pattern.
        #[serde(default = "default_one")]
        scale: f32,
        #[serde(default)]
        contrast: f32,
        #[serde(default = "default_true")]
        randomize_passes: bool,
        #[serde(default = "default_white_rgb")]
        tint: [f32; 3],
        #[serde(default)]
        tint_strength: f32,
    },
    /// Resolution-independent procedural multi-octave analog film grain with shadow weighting.
    AnalogGrain {
        #[serde(default = "default_grain_amt")]
        amount: f32,
        #[serde(default = "default_half")]
        size: f32,
        #[serde(default = "default_half")]
        roughness: f32,
        #[serde(default = "default_grain_chroma")]
        color_chroma: f32,
        #[serde(default = "default_half")]
        shadow_weight: f32,
        #[serde(default = "default_half")]
        highlight_rolloff: f32,
    },
    /// Non-tiling procedural sparse SDF dust specks, curved emulsion hairs, and micro-scratches.
    DustAndScratches {
        #[serde(default = "default_dust")]
        dust_density: f32,
        #[serde(default = "default_hair")]
        hair_density: f32,
        #[serde(default = "default_scratch")]
        scratch_density: f32,
        #[serde(default = "default_one")]
        brightness: f32,
        #[serde(default = "default_half")]
        size: f32,
        #[serde(default = "default_half")]
        contrast: f32,
    },
    /// Non-tiling procedural film-back / shutter light leaks and corner edge burns.
    LightLeak {
        #[serde(default)]
        style: LightLeakStyle,
        #[serde(default = "default_half")]
        amount: f32,
        #[serde(default = "default_leak_pos")]
        position: [f32; 2],
        #[serde(default)]
        angle_deg: f32,
        #[serde(default = "default_half")]
        spread: f32,
        #[serde(default = "default_leak_a")]
        color_a: [f32; 3],
        #[serde(default = "default_leak_b")]
        color_b: [f32; 3],
    },
    /// Post-texture Film 3D LUT + shadow-toe crush + matte paper white cap (Stage 5 of the
    /// coupled analog chain: expands and color-tints lifted shadow texture fog!).
    FilmLut {
        #[serde(default = "default_profile_id")]
        profile_id: String,
        #[serde(default = "default_one")]
        strength: f32,
        #[serde(default = "default_toe")]
        shadow_toe_crush: f32,
        #[serde(default = "default_matte_white_cap")]
        matte_white_cap: f32,
        #[serde(default = "default_dither")]
        dither: f32,
    },
    /// Multi-stop tonal gradient map (up to 8 stops) for duotone, cyanotype, Risograph, and split-tone prints.
    GradientMap {
        #[serde(default = "default_gradient_stops")]
        stops: Vec<GradientStop>,
        #[serde(default)]
        preserve_luma: f32,
    },
    /// Procedural periodic offset halftone dot / line / crosshatch print screen.
    Halftone {
        #[serde(default)]
        pattern: HalftonePattern,
        #[serde(default = "default_halftone_freq")]
        frequency: f32,
        #[serde(default = "default_halftone_angle")]
        angle_deg: f32,
        #[serde(default = "default_half")]
        contrast: f32,
        #[serde(default)]
        dot_gain: f32,
        #[serde(default = "default_black_rgb")]
        ink_color: [f32; 3],
        #[serde(default = "default_white_rgb")]
        paper_color: [f32; 3],
        #[serde(default = "default_half")]
        color_mix: f32,
    },
    /// Physical print border, 35mm film rebate, Polaroid instant mount, or rough deckled paper edge.
    BorderFrame {
        #[serde(default)]
        style: BorderStyle,
        #[serde(default = "default_border_width")]
        width: f32,
        #[serde(default)]
        aspect_inner: f32,
        #[serde(default = "default_border_rough")]
        roughness: f32,
        #[serde(default)]
        corner_radius: f32,
        #[serde(default = "default_border_color")]
        color: [f32; 3],
        #[serde(default = "default_inner_shadow")]
        inner_shadow: f32,
    },
}

const fn default_center() -> [f32; 2] {
    [0.5, 0.5]
}
const fn default_focus_radius() -> f32 {
    0.35
}
const fn default_dispersion() -> f32 {
    0.25
}
const fn default_shadow_lift() -> f32 {
    0.22
}
const fn default_shadow_hi() -> f32 {
    71.0 / 255.0
}
const fn default_highlight_pull() -> f32 {
    0.18
}
const fn default_highlight_lo() -> f32 {
    61.0 / 255.0
}
const fn default_base_grain_op() -> f32 {
    0.45
}
const fn default_base_halftone_op() -> f32 {
    0.15
}
const fn default_base_paper_op() -> f32 {
    0.30
}
const fn default_grain_amt() -> f32 {
    0.30
}
const fn default_grain_chroma() -> f32 {
    0.25
}
const fn default_dust() -> f32 {
    0.25
}
const fn default_hair() -> f32 {
    0.12
}
const fn default_scratch() -> f32 {
    0.10
}
const fn default_leak_pos() -> [f32; 2] {
    [0.08, 0.15]
}
const fn default_toe() -> f32 {
    0.06
}
const fn default_dither() -> f32 {
    0.004
}
const fn default_halftone_freq() -> f32 {
    120.0
}
const fn default_halftone_angle() -> f32 {
    45.0
}
const fn default_border_width() -> f32 {
    0.045
}
const fn default_border_rough() -> f32 {
    0.2
}
const fn default_border_color() -> [f32; 3] {
    [0.95, 0.94, 0.91]
}
const fn default_inner_shadow() -> f32 {
    0.15
}

fn default_gradient_stops() -> Vec<GradientStop> {
    vec![
        GradientStop::new(0.0, [0.06, 0.09, 0.14]),
        GradientStop::new(0.5, [0.48, 0.45, 0.42]),
        GradientStop::new(1.0, [0.96, 0.93, 0.87]),
    ]
}

impl CreativeLayerKind {
    /// Returns the execution stage (Pre-Tonemap Linear vs Post-Tonemap Display).
    #[inline]
    pub const fn stage(&self) -> CreativeStage {
        match self {
            Self::Halation { .. }
            | Self::Bloom { .. }
            | Self::LensBlur { .. }
            | Self::ChromaticDispersion { .. } => CreativeStage::PreTonemapLinear,
            Self::TonalHeadroom { .. }
            | Self::BaseSubstrate { .. }
            | Self::TextureStack { .. }
            | Self::AnalogGrain { .. }
            | Self::DustAndScratches { .. }
            | Self::LightLeak { .. }
            | Self::FilmLut { .. }
            | Self::GradientMap { .. }
            | Self::Halftone { .. }
            | Self::BorderFrame { .. } => CreativeStage::PostTonemapDisplay,
        }
    }

    pub const fn type_slug(&self) -> &'static str {
        match self {
            Self::Halation { .. } => "halation",
            Self::Bloom { .. } => "bloom",
            Self::LensBlur { .. } => "lens_blur",
            Self::ChromaticDispersion { .. } => "chromatic_dispersion",
            Self::TonalHeadroom { .. } => "tonal_headroom",
            Self::BaseSubstrate { .. } => "base_substrate",
            Self::TextureStack { .. } => "texture_stack",
            Self::AnalogGrain { .. } => "analog_grain",
            Self::DustAndScratches { .. } => "dust_and_scratches",
            Self::LightLeak { .. } => "light_leak",
            Self::FilmLut { .. } => "film_lut",
            Self::GradientMap { .. } => "gradient_map",
            Self::Halftone { .. } => "halftone",
            Self::BorderFrame { .. } => "border_frame",
        }
    }

    pub fn sanitized(&self) -> Self {
        match self {
            Self::Halation {
                amount,
                threshold,
                radius,
                scatter,
                red_shift,
                tint,
            } => Self::Halation {
                amount: clamp_finite(*amount, 0.5, 0.0, 2.0),
                threshold: clamp_finite(*threshold, 1.0, 0.1, 4.0),
                radius: clamp_finite(*radius, 0.5, 0.05, 2.0),
                scatter: clamp_finite(*scatter, 0.5, 0.0, 1.0),
                red_shift: clamp_finite(*red_shift, 0.5, 0.0, 1.0),
                tint: clamp_rgb(*tint, default_halation_tint()),
            },
            Self::Bloom {
                amount,
                threshold,
                radius,
                warmth,
                contrast_preserve,
            } => Self::Bloom {
                amount: clamp_finite(*amount, 0.5, 0.0, 2.0),
                threshold: clamp_finite(*threshold, 1.0, 0.05, 4.0),
                radius: clamp_finite(*radius, 0.5, 0.05, 2.0),
                warmth: clamp_finite(*warmth, 0.0, -1.0, 1.0),
                contrast_preserve: clamp_finite(*contrast_preserve, 0.5, 0.0, 1.0),
            },
            Self::LensBlur {
                amount,
                focus_center,
                focus_radius,
                feather,
                tilt_deg,
                linear_band,
            } => Self::LensBlur {
                amount: clamp_finite(*amount, 0.5, 0.0, 1.0),
                focus_center: [
                    clamp_finite(focus_center[0], 0.5, 0.0, 1.0),
                    clamp_finite(focus_center[1], 0.5, 0.0, 1.0),
                ],
                focus_radius: clamp_finite(*focus_radius, 0.35, 0.02, 1.5),
                feather: clamp_finite(*feather, 0.5, 0.02, 1.0),
                tilt_deg: clamp_finite(*tilt_deg, 0.0, -180.0, 180.0),
                linear_band: *linear_band,
            },
            Self::ChromaticDispersion {
                amount,
                radial_falloff,
                angle_deg,
                cyan_red_balance,
            } => Self::ChromaticDispersion {
                amount: clamp_finite(*amount, 0.25, 0.0, 1.0),
                radial_falloff: clamp_finite(*radial_falloff, 0.5, 0.0, 1.0),
                angle_deg: clamp_finite(*angle_deg, 0.0, -180.0, 180.0),
                cyan_red_balance: clamp_finite(*cyan_red_balance, 0.0, -1.0, 1.0),
            },
            Self::TonalHeadroom {
                shadow_lift,
                shadow_range_lo,
                shadow_range_hi,
                highlight_pull,
                highlight_range_lo,
                highlight_range_hi,
            } => {
                let s_lo = clamp_finite(*shadow_range_lo, 0.0, 0.0, 0.9);
                let s_hi = clamp_finite(*shadow_range_hi, default_shadow_hi(), s_lo + 0.01, 1.0);
                let h_hi = clamp_finite(*highlight_range_hi, 1.0, 0.1, 1.0);
                let h_lo = clamp_finite(
                    *highlight_range_lo,
                    default_highlight_lo(),
                    0.0,
                    h_hi - 0.01,
                );
                Self::TonalHeadroom {
                    shadow_lift: clamp_finite(*shadow_lift, default_shadow_lift(), 0.0, 1.0),
                    shadow_range_lo: s_lo,
                    shadow_range_hi: s_hi,
                    highlight_pull: clamp_finite(
                        *highlight_pull,
                        default_highlight_pull(),
                        0.0,
                        1.0,
                    ),
                    highlight_range_lo: h_lo,
                    highlight_range_hi: h_hi,
                }
            }
            Self::BaseSubstrate {
                grain_texture_id,
                grain_opacity,
                halftone_texture_id,
                halftone_opacity,
                paper_texture_id,
                paper_opacity,
                scale,
                orthogonal_weave,
            } => Self::BaseSubstrate {
                grain_texture_id: if grain_texture_id.trim().is_empty() {
                    default_grain_tex()
                } else {
                    grain_texture_id.trim().to_owned()
                },
                grain_opacity: clamp_finite(*grain_opacity, default_base_grain_op(), 0.0, 1.0),
                halftone_texture_id: if halftone_texture_id.trim().is_empty() {
                    default_halftone_tex()
                } else {
                    halftone_texture_id.trim().to_owned()
                },
                halftone_opacity: clamp_finite(
                    *halftone_opacity,
                    default_base_halftone_op(),
                    0.0,
                    1.0,
                ),
                paper_texture_id: if paper_texture_id.trim().is_empty() {
                    default_paper_tex()
                } else {
                    paper_texture_id.trim().to_owned()
                },
                paper_opacity: clamp_finite(*paper_opacity, default_base_paper_op(), 0.0, 1.0),
                scale: clamp_finite(*scale, 1.0, 0.25, 8.0),
                orthogonal_weave: *orthogonal_weave,
            },
            Self::TextureStack {
                texture_id,
                secondary_texture_id,
                mode,
                pass_count,
                scale,
                contrast,
                randomize_passes,
                tint,
                tint_strength,
            } => Self::TextureStack {
                texture_id: if texture_id.trim().is_empty() {
                    default_paper_tex()
                } else {
                    texture_id.trim().to_owned()
                },
                secondary_texture_id: secondary_texture_id
                    .as_ref()
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty()),
                mode: mode.sanitized(),
                pass_count: (*pass_count).clamp(1, MAX_TEXTURE_PASSES as u8),
                scale: clamp_finite(*scale, 1.0, 0.25, 8.0),
                contrast: clamp_finite(*contrast, 0.0, -1.0, 1.0),
                randomize_passes: *randomize_passes,
                tint: clamp_rgb(*tint, default_white_rgb()),
                tint_strength: clamp_finite(*tint_strength, 0.0, 0.0, 1.0),
            },
            Self::AnalogGrain {
                amount,
                size,
                roughness,
                color_chroma,
                shadow_weight,
                highlight_rolloff,
            } => Self::AnalogGrain {
                amount: clamp_finite(*amount, default_grain_amt(), 0.0, 1.0),
                size: clamp_finite(*size, 0.5, 0.0, 1.0),
                roughness: clamp_finite(*roughness, 0.5, 0.0, 1.0),
                color_chroma: clamp_finite(*color_chroma, default_grain_chroma(), 0.0, 1.0),
                shadow_weight: clamp_finite(*shadow_weight, 0.5, 0.0, 1.0),
                highlight_rolloff: clamp_finite(*highlight_rolloff, 0.5, 0.0, 1.0),
            },
            Self::DustAndScratches {
                dust_density,
                hair_density,
                scratch_density,
                brightness,
                size,
                contrast,
            } => Self::DustAndScratches {
                dust_density: clamp_finite(*dust_density, default_dust(), 0.0, 1.0),
                hair_density: clamp_finite(*hair_density, default_hair(), 0.0, 1.0),
                scratch_density: clamp_finite(*scratch_density, default_scratch(), 0.0, 1.0),
                brightness: clamp_finite(*brightness, 1.0, 0.0, 1.0),
                size: clamp_finite(*size, 0.5, 0.1, 2.0),
                contrast: clamp_finite(*contrast, 0.5, 0.0, 1.0),
            },
            Self::LightLeak {
                style,
                amount,
                position,
                angle_deg,
                spread,
                color_a,
                color_b,
            } => Self::LightLeak {
                style: *style,
                amount: clamp_finite(*amount, 0.5, 0.0, 1.5),
                position: [
                    clamp_finite(position[0], 0.08, -0.5, 1.5),
                    clamp_finite(position[1], 0.15, -0.5, 1.5),
                ],
                angle_deg: clamp_finite(*angle_deg, 0.0, -180.0, 180.0),
                spread: clamp_finite(*spread, 0.5, 0.05, 1.5),
                color_a: clamp_rgb(*color_a, default_leak_a()),
                color_b: clamp_rgb(*color_b, default_leak_b()),
            },
            Self::FilmLut {
                profile_id,
                strength,
                shadow_toe_crush,
                matte_white_cap,
                dither,
            } => Self::FilmLut {
                profile_id: if profile_id.trim().is_empty() {
                    default_profile_id()
                } else {
                    crate::canonical_profile_id(profile_id)
                },
                strength: clamp_finite(*strength, 1.0, 0.0, 1.0),
                shadow_toe_crush: clamp_finite(*shadow_toe_crush, default_toe(), 0.0, 0.25),
                matte_white_cap: clamp_finite(
                    *matte_white_cap,
                    default_matte_white_cap(),
                    0.75,
                    1.0,
                ),
                dither: clamp_finite(*dither, default_dither(), 0.0, 0.03),
            },
            Self::GradientMap {
                stops,
                preserve_luma,
            } => {
                let mut clean: Vec<GradientStop> = stops
                    .iter()
                    .take(MAX_GRADIENT_MAP_STOPS)
                    .map(|s| s.sanitized())
                    .collect();
                if clean.len() < 2 {
                    clean = default_gradient_stops();
                }
                clean.sort_by(|a, b| a.pos.total_cmp(&b.pos));
                Self::GradientMap {
                    stops: clean,
                    preserve_luma: clamp_finite(*preserve_luma, 0.0, 0.0, 1.0),
                }
            }
            Self::Halftone {
                pattern,
                frequency,
                angle_deg,
                contrast,
                dot_gain,
                ink_color,
                paper_color,
                color_mix,
            } => Self::Halftone {
                pattern: *pattern,
                frequency: clamp_finite(*frequency, default_halftone_freq(), 16.0, 400.0),
                angle_deg: clamp_finite(*angle_deg, default_halftone_angle(), -180.0, 180.0),
                contrast: clamp_finite(*contrast, 0.5, 0.0, 1.0),
                dot_gain: clamp_finite(*dot_gain, 0.0, -0.5, 0.5),
                ink_color: clamp_rgb(*ink_color, default_black_rgb()),
                paper_color: clamp_rgb(*paper_color, default_white_rgb()),
                color_mix: clamp_finite(*color_mix, 0.5, 0.0, 1.0),
            },
            Self::BorderFrame {
                style,
                width,
                aspect_inner,
                roughness,
                corner_radius,
                color,
                inner_shadow,
            } => Self::BorderFrame {
                style: *style,
                width: clamp_finite(*width, default_border_width(), 0.005, 0.25),
                aspect_inner: clamp_finite(*aspect_inner, 0.0, 0.0, 4.0),
                roughness: clamp_finite(*roughness, default_border_rough(), 0.0, 1.0),
                corner_radius: clamp_finite(*corner_radius, 0.0, 0.0, 0.15),
                color: clamp_rgb(*color, default_border_color()),
                inner_shadow: clamp_finite(*inner_shadow, default_inner_shadow(), 0.0, 1.0),
            },
        }
    }
}

/// Ordered, maskable creative layer in `DevelopRecipe.creative_layers`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CreativeLayer {
    pub id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Linear compositing opacity (`0.0..=1.0`).
    #[serde(default = "default_one")]
    pub opacity: f32,
    /// Adobe Special-8 Fill Opacity (`0.0..=1.0`, scales operand inside nonlinear blend formula).
    #[serde(default = "default_one")]
    pub fill_opacity: f32,
    #[serde(default)]
    pub blend_mode: BlendMode,
    /// Optional underlying-luminance `Blend-If` feathering range (`0.0..=1.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend_if_underlying: Option<BlendIfRange>,
    /// Deterministic per-layer seed mixed with `DevelopRecipe.look_seed`.
    #[serde(default)]
    pub seed: u64,
    /// Composable spatial & luma masks reusing [`LayerMaskItem`] from `layers.rs`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub masks: Vec<LayerMaskItem>,
    #[serde(default)]
    pub mask_inverted: bool,
    pub kind: CreativeLayerKind,
}

/// Recipe, look and style schema version that changed texture `scale` from tiles per short edge
/// (larger number, smaller pattern) to apparent pattern size.
pub(crate) const TEXTURE_SCALE_SCHEMA_VERSION: u32 = 2;

/// Converts layers saved before [`TEXTURE_SCALE_SCHEMA_VERSION`] so their patterns keep their
/// size. Also clears the layer blend mode of texture stacks, which those versions ignored.
pub(crate) fn migrate_legacy_texture_layers(layers: &mut [CreativeLayer]) {
    for layer in layers {
        migrate_legacy_texture_kind(&mut layer.kind);
        if matches!(layer.kind, CreativeLayerKind::TextureStack { .. }) {
            layer.blend_mode = BlendMode::Normal;
        }
    }
}

/// Converts the layers a patch saved before [`TEXTURE_SCALE_SCHEMA_VERSION`] sets, adds or
/// replaces.
pub(crate) fn migrate_legacy_texture_patch(patch: &mut crate::RecipePatch) {
    if let Some(layers) = &mut patch.creative_layers {
        migrate_legacy_texture_layers(layers);
    }
    for op in patch.creative_ops.iter_mut().flatten() {
        match op {
            CreativeLayerOp::Add { layer, .. } => {
                migrate_legacy_texture_layers(std::slice::from_mut(layer));
            }
            CreativeLayerOp::Update { update, .. } => {
                if let Some(kind) = &mut update.kind {
                    migrate_legacy_texture_kind(kind);
                    if matches!(kind, CreativeLayerKind::TextureStack { .. }) {
                        update.blend_mode = Some(BlendMode::Normal);
                    }
                }
            }
            _ => {}
        }
    }
}

fn migrate_legacy_texture_kind(kind: &mut CreativeLayerKind) {
    use crate::textures::migrate_legacy_texture_scale;
    match kind {
        CreativeLayerKind::BaseSubstrate {
            scale,
            paper_texture_id,
            ..
        } => *scale = migrate_legacy_texture_scale(*scale, paper_texture_id),
        CreativeLayerKind::TextureStack {
            scale,
            texture_id,
            mode,
            ..
        } => {
            *scale = migrate_legacy_texture_scale(*scale, texture_id);
            if let TextureStackMode::Custom { passes } = mode {
                for (i, pass) in passes.iter_mut().enumerate() {
                    // Odd passes also got a hidden quarter turn on top of their rotation.
                    if i % 2 == 1 {
                        pass.rotation_deg += if pass.rotation_deg > 90.0 {
                            -270.0
                        } else {
                            90.0
                        };
                    }
                    pass.scale = migrate_legacy_texture_scale(pass.scale, &pass.texture_id);
                }
            }
        }
        _ => {}
    }
}

impl CreativeLayer {
    /// Creates a sensibly configured creative layer with default opacity/blend for `kind`.
    pub fn new(id: impl Into<String>, name: impl Into<String>, kind: CreativeLayerKind) -> Self {
        let blend_mode = match &kind {
            CreativeLayerKind::BaseSubstrate { .. } | CreativeLayerKind::AnalogGrain { .. } => {
                BlendMode::SoftLight
            }
            CreativeLayerKind::LightLeak { .. } | CreativeLayerKind::DustAndScratches { .. } => {
                BlendMode::Screen
            }
            _ => BlendMode::Normal,
        };
        Self {
            id: id.into(),
            name: name.into(),
            enabled: true,
            opacity: 1.0,
            fill_opacity: 1.0,
            blend_mode,
            blend_if_underlying: None,
            seed: 0,
            masks: Vec::new(),
            mask_inverted: false,
            kind,
        }
    }

    #[inline]
    pub const fn stage(&self) -> CreativeStage {
        self.kind.stage()
    }

    pub fn sanitized(&self) -> Self {
        let id = self.id.trim();
        let name = self.name.trim();
        Self {
            id: if id.is_empty() {
                format!("layer_{}", self.kind.type_slug())
            } else {
                id.to_owned()
            },
            name: if name.is_empty() {
                self.kind.type_slug().replace('_', " ")
            } else {
                name.to_owned()
            },
            enabled: self.enabled,
            opacity: clamp_finite(self.opacity, 1.0, 0.0, 1.0),
            fill_opacity: clamp_finite(self.fill_opacity, 1.0, 0.0, 1.0),
            blend_mode: self.blend_mode,
            blend_if_underlying: self.blend_if_underlying.map(BlendIfRange::sanitized),
            seed: self.seed,
            masks: self
                .masks
                .iter()
                .take(MAX_MASKS_PER_LAYER)
                .map(LayerMaskItem::sanitized)
                .collect(),
            mask_inverted: self.mask_inverted,
            kind: self.kind.sanitized(),
        }
    }
}

/// Deduplicates `CreativeLayer.id` values in place deterministically (`id`, `id_2`, `id_3`, ...),
/// ensuring layer lookup, update, toggle, and UI widget keys never collide.
pub fn dedupe_creative_layer_ids(layers: &mut [CreativeLayer]) {
    let mut seen = std::collections::HashSet::with_capacity(layers.len());
    for layer in layers.iter_mut() {
        let base = if layer.id.trim().is_empty() {
            format!("layer_{}", layer.kind.type_slug())
        } else {
            layer.id.trim().to_owned()
        };
        if seen.insert(base.clone()) {
            layer.id = base;
        } else {
            let mut suffix = 2usize;
            loop {
                let candidate = format!("{base}_{suffix}");
                if seen.insert(candidate.clone()) {
                    layer.id = candidate;
                    break;
                }
                suffix += 1;
            }
        }
    }
}

/// Custom deserializer for double-`Option<Option<T>>` fields so JSON `{"field": null}`
/// deserializes as `Some(None)` (explicit clear) while an omitted field deserializes as `None`
/// (leave unchanged).
fn deserialize_double_option<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
}

/// Partial field update payload for [`CreativeLayerOp::Update`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CreativeLayerUpdate {
    pub name: Option<String>,
    pub enabled: Option<bool>,
    pub opacity: Option<f32>,
    pub fill_opacity: Option<f32>,
    pub blend_mode: Option<BlendMode>,
    /// `Some(Some(range))` sets `blend_if_underlying`, `Some(None)` clears it (`null`),
    /// `None` leaves it unchanged (omitted).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub blend_if_underlying: Option<Option<BlendIfRange>>,
    pub seed: Option<u64>,
    pub masks: Option<Vec<LayerMaskItem>>,
    pub mask_inverted: Option<bool>,
    pub kind: Option<CreativeLayerKind>,
}

/// Composable sparse mutation operations on `DevelopRecipe.creative_layers` & `look_seed`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum CreativeLayerOp {
    Add {
        layer: CreativeLayer,
        #[serde(default)]
        index: Option<usize>,
    },
    Update {
        id: String,
        #[serde(flatten)]
        update: CreativeLayerUpdate,
    },
    Remove {
        id: String,
    },
    Reorder {
        id: String,
        new_index: usize,
    },
    Toggle {
        id: String,
        #[serde(default)]
        enabled: Option<bool>,
    },
    RerollSeed {
        /// When `Some(layer_id)`, rerolls that layer's seed; when `None`, rerolls `look_seed`.
        #[serde(default)]
        id: Option<String>,
        /// Explicit new seed; when `None`, deterministically advances via `splitmix64_step`.
        #[serde(default)]
        seed: Option<u64>,
    },
    Clear,
}

impl<'de> Deserialize<'de> for CreativeLayerOp {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        // Flat wire enum with `deny_unknown_fields` on every variant so `#[serde(flatten)]`
        // never swallows unknown keys on `Update` and `blend_if_underlying: null` clears cleanly.
        #[derive(Deserialize)]
        #[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
        enum CreativeLayerOpWire {
            Add {
                layer: CreativeLayer,
                #[serde(default)]
                index: Option<usize>,
            },
            Update {
                id: String,
                #[serde(default)]
                name: Option<String>,
                #[serde(default)]
                enabled: Option<bool>,
                #[serde(default)]
                opacity: Option<f32>,
                #[serde(default)]
                fill_opacity: Option<f32>,
                #[serde(default)]
                blend_mode: Option<BlendMode>,
                #[serde(default, deserialize_with = "deserialize_double_option")]
                blend_if_underlying: Option<Option<BlendIfRange>>,
                #[serde(default)]
                seed: Option<u64>,
                #[serde(default)]
                masks: Option<Vec<LayerMaskItem>>,
                #[serde(default)]
                mask_inverted: Option<bool>,
                #[serde(default)]
                kind: Option<CreativeLayerKind>,
            },
            Remove {
                id: String,
            },
            Reorder {
                id: String,
                new_index: usize,
            },
            Toggle {
                id: String,
                #[serde(default)]
                enabled: Option<bool>,
            },
            RerollSeed {
                #[serde(default)]
                id: Option<String>,
                #[serde(default)]
                seed: Option<u64>,
            },
            Clear,
        }

        match CreativeLayerOpWire::deserialize(deserializer)? {
            CreativeLayerOpWire::Add { layer, index } => Ok(Self::Add { layer, index }),
            CreativeLayerOpWire::Update {
                id,
                name,
                enabled,
                opacity,
                fill_opacity,
                blend_mode,
                blend_if_underlying,
                seed,
                masks,
                mask_inverted,
                kind,
            } => Ok(Self::Update {
                id,
                update: CreativeLayerUpdate {
                    name,
                    enabled,
                    opacity,
                    fill_opacity,
                    blend_mode,
                    blend_if_underlying,
                    seed,
                    masks,
                    mask_inverted,
                    kind,
                },
            }),
            CreativeLayerOpWire::Remove { id } => Ok(Self::Remove { id }),
            CreativeLayerOpWire::Reorder { id, new_index } => Ok(Self::Reorder { id, new_index }),
            CreativeLayerOpWire::Toggle { id, enabled } => Ok(Self::Toggle { id, enabled }),
            CreativeLayerOpWire::RerollSeed { id, seed } => Ok(Self::RerollSeed { id, seed }),
            CreativeLayerOpWire::Clear => Ok(Self::Clear),
        }
    }
}

const fn is_false(b: &bool) -> bool {
    !*b
}

/// Provenance metadata recording the currently active Creative Look (or remix),
/// persisted macro slider positions, and manual-edit state for Studio/CLI/MCP rehydration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActiveLookMeta {
    pub id: String,
    pub name: String,
    #[serde(default = "default_one")]
    pub intensity: f32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remixed_from: Vec<String>,
    /// Persisted macro slider values `(macro_id_or_target, value)` for clean rehydration
    /// across photo switches, undo/redo, and MCP edits.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub macro_values: Vec<(String, f32)>,
    /// Set to `true` once manual layer or grade edits diverge from the clean applied Look.
    #[serde(default, skip_serializing_if = "is_false")]
    pub edited: bool,
}

impl ActiveLookMeta {
    /// Constructs a fresh unedited [`ActiveLookMeta`] with empty persisted `macro_values`.
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        intensity: f32,
        remixed_from: Vec<String>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            intensity,
            remixed_from,
            macro_values: Vec::new(),
            edited: false,
        }
        .sanitized()
    }

    pub fn sanitized(&self) -> Self {
        let mut clean_macros: Vec<(String, f32)> = Vec::new();
        for (k, v) in self.macro_values.iter().take(16) {
            let key = k.trim();
            if key.is_empty() || !v.is_finite() {
                continue;
            }
            let clamped = v.clamp(0.0, 10.0);
            if let Some(existing) = clean_macros.iter_mut().find(|(ek, _)| ek == key) {
                existing.1 = clamped;
            } else {
                clean_macros.push((key.to_owned(), clamped));
            }
        }
        Self {
            id: self.id.trim().to_owned(),
            name: self.name.trim().to_owned(),
            intensity: clamp_finite(self.intensity, 1.0, 0.0, 1.0),
            remixed_from: self
                .remixed_from
                .iter()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .take(8)
                .collect(),
            macro_values: clean_macros,
            edited: self.edited,
        }
    }
}

/// Returns the authoritative single-source parameter schema for all 14 [`CreativeLayerKind`]
/// variants, all 17 [`BlendMode`]s (including Special-8 classification and uniform discriminants),
/// `blend_if_underlying`, and stack limits.
///
/// Consumed by `darkrune://creative/schema` (MCP), `dr fx schema` (CLI), and Studio UI inspectors.
pub fn creative_kind_param_schema() -> serde_json::Value {
    use serde_json::json;

    let blend_modes: Vec<serde_json::Value> = BlendMode::ALL
        .iter()
        .map(|m| {
            json!({
                "slug": m.cli_slug(),
                "label": m.label(),
                "is_special_eight": m.is_special_eight(),
                "uniform_u32": m.to_uniform_u32(),
            })
        })
        .collect();

    let kinds = json!([
        {
            "type": "halation",
            "stage": "pre_tonemap_linear",
            "description": "Emulsion backing reflection red/orange halation evaluated in HDR linear light.",
            "params": [
                {"name": "amount", "type": "f32", "min": 0.0, "max": 2.0, "default": 0.5},
                {"name": "threshold", "type": "f32", "min": 0.1, "max": 4.0, "default": 1.0},
                {"name": "radius", "type": "f32", "min": 0.05, "max": 2.0, "default": 0.5},
                {"name": "scatter", "type": "f32", "min": 0.0, "max": 1.0, "default": 0.5},
                {"name": "red_shift", "type": "f32", "min": 0.0, "max": 1.0, "default": 0.5},
                {"name": "tint", "type": "rgb", "min": 0.0, "max": 1.0, "default": [1.0, 0.28, 0.10]}
            ]
        },
        {
            "type": "bloom",
            "stage": "pre_tonemap_linear",
            "description": "Pro-Mist / optical highlight diffusion bloom evaluated in HDR linear light.",
            "params": [
                {"name": "amount", "type": "f32", "min": 0.0, "max": 2.0, "default": 0.5},
                {"name": "threshold", "type": "f32", "min": 0.05, "max": 4.0, "default": 1.0},
                {"name": "radius", "type": "f32", "min": 0.05, "max": 2.0, "default": 0.5},
                {"name": "warmth", "type": "f32", "min": -1.0, "max": 1.0, "default": 0.0},
                {"name": "contrast_preserve", "type": "f32", "min": 0.0, "max": 1.0, "default": 0.5}
            ]
        },
        {
            "type": "lens_blur",
            "stage": "pre_tonemap_linear",
            "description": "Optical shallow depth-of-field / tilt-shift / vintage edge falloff blur in linear light.",
            "params": [
                {"name": "amount", "type": "f32", "min": 0.0, "max": 1.0, "default": 0.5},
                {"name": "focus_center", "type": "vec2", "min": 0.0, "max": 1.0, "default": [0.5, 0.5]},
                {"name": "focus_radius", "type": "f32", "min": 0.02, "max": 1.5, "default": 0.35},
                {"name": "feather", "type": "f32", "min": 0.02, "max": 1.0, "default": 0.5},
                {"name": "tilt_deg", "type": "f32", "min": -180.0, "max": 180.0, "default": 0.0},
                {"name": "linear_band", "type": "bool", "default": false}
            ]
        },
        {
            "type": "chromatic_dispersion",
            "stage": "pre_tonemap_linear",
            "description": "Lateral spectral dispersion / vintage glass prismatic fringing in linear light.",
            "params": [
                {"name": "amount", "type": "f32", "min": 0.0, "max": 1.0, "default": 0.25},
                {"name": "radial_falloff", "type": "f32", "min": 0.0, "max": 1.0, "default": 0.5},
                {"name": "angle_deg", "type": "f32", "min": -180.0, "max": 180.0, "default": 0.0},
                {"name": "cyan_red_balance", "type": "f32", "min": -1.0, "max": 1.0, "default": 0.0}
            ]
        },
        {
            "type": "tonal_headroom",
            "stage": "post_tonemap_display",
            "description": "Underlying-luminance Blend-If tonal headroom guard lifting dead blacks and pulling blown whites before textures.",
            "params": [
                {"name": "shadow_lift", "type": "f32", "min": 0.0, "max": 1.0, "default": 0.22},
                {"name": "shadow_range_lo", "type": "f32", "min": 0.0, "max": 0.9, "default": 0.0},
                {"name": "shadow_range_hi", "type": "f32", "min": 0.01, "max": 1.0, "default": 0.2784},
                {"name": "highlight_pull", "type": "f32", "min": 0.0, "max": 1.0, "default": 0.18},
                {"name": "highlight_range_lo", "type": "f32", "min": 0.0, "max": 0.99, "default": 0.2392},
                {"name": "highlight_range_hi", "type": "f32", "min": 0.1, "max": 1.0, "default": 1.0}
            ]
        },
        {
            "type": "base_substrate",
            "stage": "post_tonemap_display",
            "description": "Dual-scale neutral-50% Soft Light substrate combining organic grain, halftone screen, and orthogonal paper tooth.",
            "params": [
                {"name": "grain_texture_id", "type": "texture_id", "default": "base_organic_grain"},
                {"name": "grain_opacity", "type": "f32", "min": 0.0, "max": 1.0, "default": 0.45},
                {"name": "halftone_texture_id", "type": "texture_id", "default": "base_halftone_screen"},
                {"name": "halftone_opacity", "type": "f32", "min": 0.0, "max": 1.0, "default": 0.15},
                {"name": "paper_texture_id", "type": "texture_id", "default": "paper_cotton_rag"},
                {"name": "paper_opacity", "type": "f32", "min": 0.0, "max": 1.0, "default": 0.30},
                {"name": "scale", "type": "f32", "min": 0.25, "max": 8.0, "default": 1.0, "description": "Pattern size relative to natural. Larger is a larger pattern; the same at every export size."},
                {"name": "orthogonal_weave", "type": "bool", "default": true}
            ]
        },
        {
            "type": "texture_stack",
            "stage": "post_tonemap_display",
            "description": "Multi-pass, tone-neutral analog texture stack with Special-8 fill opacity and deterministic dihedral randomization. The layer blend_mode replaces the primary texture's blend when it is not normal.",
            "params": [
                {"name": "texture_id", "type": "texture_id", "default": "paper_cotton_rag"},
                {"name": "secondary_texture_id", "type": "optional_texture_id", "default": null},
                {"name": "mode", "type": "enum", "values": ["screen_diff", "paper_burn", "soft_weave", "single", "custom"], "default": "screen_diff"},
                {"name": "pass_count", "type": "u8", "min": 1, "max": MAX_TEXTURE_PASSES, "default": 3},
                {"name": "scale", "type": "f32", "min": 0.25, "max": 8.0, "default": 1.0, "description": "Pattern size relative to natural. Larger is a larger pattern; the same at every export size."},
                {"name": "contrast", "type": "f32", "min": -1.0, "max": 1.0, "default": 0.0},
                {"name": "randomize_passes", "type": "bool", "default": true},
                {"name": "tint", "type": "rgb", "min": 0.0, "max": 1.0, "default": [1.0, 1.0, 1.0]},
                {"name": "tint_strength", "type": "f32", "min": 0.0, "max": 1.0, "default": 0.0}
            ]
        },
        {
            "type": "analog_grain",
            "stage": "post_tonemap_display",
            "description": "Resolution-independent procedural multi-octave analog film grain with shadow weighting.",
            "params": [
                {"name": "amount", "type": "f32", "min": 0.0, "max": 1.0, "default": 0.30},
                {"name": "size", "type": "f32", "min": 0.0, "max": 1.0, "default": 0.5},
                {"name": "roughness", "type": "f32", "min": 0.0, "max": 1.0, "default": 0.5},
                {"name": "color_chroma", "type": "f32", "min": 0.0, "max": 1.0, "default": 0.25},
                {"name": "shadow_weight", "type": "f32", "min": 0.0, "max": 1.0, "default": 0.5},
                {"name": "highlight_rolloff", "type": "f32", "min": 0.0, "max": 1.0, "default": 0.5}
            ]
        },
        {
            "type": "dust_and_scratches",
            "stage": "post_tonemap_display",
            "description": "Non-tiling procedural sparse SDF dust specks, curved emulsion hairs, and micro-scratches.",
            "params": [
                {"name": "dust_density", "type": "f32", "min": 0.0, "max": 1.0, "default": 0.25},
                {"name": "hair_density", "type": "f32", "min": 0.0, "max": 1.0, "default": 0.12},
                {"name": "scratch_density", "type": "f32", "min": 0.0, "max": 1.0, "default": 0.10},
                {"name": "brightness", "type": "f32", "min": 0.0, "max": 1.0, "default": 1.0},
                {"name": "size", "type": "f32", "min": 0.1, "max": 2.0, "default": 0.5},
                {"name": "contrast", "type": "f32", "min": 0.0, "max": 1.0, "default": 0.5}
            ]
        },
        {
            "type": "light_leak",
            "stage": "post_tonemap_display",
            "description": "Non-tiling procedural film-back / shutter light leaks and corner edge burns.",
            "params": [
                {"name": "style", "type": "enum", "values": ["corner_glow", "edge_streak", "dual_edge", "burn_strip"], "default": "corner_glow"},
                {"name": "amount", "type": "f32", "min": 0.0, "max": 1.5, "default": 0.5},
                {"name": "position", "type": "vec2", "min": -0.5, "max": 1.5, "default": [0.08, 0.15]},
                {"name": "angle_deg", "type": "f32", "min": -180.0, "max": 180.0, "default": 0.0},
                {"name": "spread", "type": "f32", "min": 0.05, "max": 1.5, "default": 0.5},
                {"name": "color_a", "type": "rgb", "min": 0.0, "max": 1.0, "default": [1.0, 0.36, 0.08]},
                {"name": "color_b", "type": "rgb", "min": 0.0, "max": 1.0, "default": [1.0, 0.72, 0.22]}
            ]
        },
        {
            "type": "film_lut",
            "stage": "post_tonemap_display",
            "description": "Post-texture 3D Film LUT + shadow-toe crush + matte paper white cap + optional triangular dither.",
            "params": [
                {"name": "profile_id", "type": "profile_id", "default": "warm_portra"},
                {"name": "strength", "type": "f32", "min": 0.0, "max": 1.0, "default": 1.0},
                {"name": "shadow_toe_crush", "type": "f32", "min": 0.0, "max": 0.25, "default": 0.06},
                {"name": "matte_white_cap", "type": "f32", "min": 0.75, "max": 1.0, "default": 0.96},
                {"name": "dither", "type": "f32", "min": 0.0, "max": 0.03, "default": 0.004}
            ]
        },
        {
            "type": "gradient_map",
            "stage": "post_tonemap_display",
            "description": "Multi-stop tonal gradient map (up to 8 stops) for duotone, cyanotype, Risograph, and split-tone prints.",
            "params": [
                {"name": "stops", "type": "gradient_stops", "min_len": 2, "max_len": MAX_GRADIENT_MAP_STOPS},
                {"name": "preserve_luma", "type": "f32", "min": 0.0, "max": 1.0, "default": 0.0}
            ]
        },
        {
            "type": "halftone",
            "stage": "post_tonemap_display",
            "description": "Procedural periodic offset halftone dot / line / crosshatch print screen.",
            "params": [
                {"name": "pattern", "type": "enum", "values": ["dot", "line", "crosshatch"], "default": "dot"},
                {"name": "frequency", "type": "f32", "min": 16.0, "max": 400.0, "default": 120.0},
                {"name": "angle_deg", "type": "f32", "min": -180.0, "max": 180.0, "default": 45.0},
                {"name": "contrast", "type": "f32", "min": 0.0, "max": 1.0, "default": 0.5},
                {"name": "dot_gain", "type": "f32", "min": -0.5, "max": 0.5, "default": 0.0},
                {"name": "ink_color", "type": "rgb", "min": 0.0, "max": 1.0, "default": [0.05, 0.05, 0.05]},
                {"name": "paper_color", "type": "rgb", "min": 0.0, "max": 1.0, "default": [1.0, 1.0, 1.0]},
                {"name": "color_mix", "type": "f32", "min": 0.0, "max": 1.0, "default": 0.5}
            ]
        },
        {
            "type": "border_frame",
            "stage": "post_tonemap_display",
            "description": "Aspect-correct physical print border, 35mm film rebate, Polaroid instant mount, or rough deckled paper edge.",
            "params": [
                {"name": "style", "type": "enum", "values": ["clean_frame", "film_rebate", "polaroid", "deckled_paper"], "default": "clean_frame"},
                {"name": "width", "type": "f32", "min": 0.005, "max": 0.25, "default": 0.045},
                {"name": "aspect_inner", "type": "f32", "min": 0.0, "max": 4.0, "default": 0.0},
                {"name": "roughness", "type": "f32", "min": 0.0, "max": 1.0, "default": 0.2},
                {"name": "corner_radius", "type": "f32", "min": 0.0, "max": 0.15, "default": 0.0},
                {"name": "color", "type": "rgb", "min": 0.0, "max": 1.0, "default": [0.95, 0.94, 0.91]},
                {"name": "inner_shadow", "type": "f32", "min": 0.0, "max": 1.0, "default": 0.15}
            ]
        }
    ]);

    json!({
        "schema_version": 1,
        "limits": {
            "max_creative_layers": MAX_CREATIVE_LAYERS,
            "max_texture_passes": MAX_TEXTURE_PASSES,
            "max_gradient_map_stops": MAX_GRADIENT_MAP_STOPS,
            "max_masks_per_layer": MAX_MASKS_PER_LAYER
        },
        "layer_common_fields": [
            {"name": "id", "type": "string"},
            {"name": "name", "type": "string"},
            {"name": "enabled", "type": "bool", "default": true},
            {"name": "opacity", "type": "f32", "min": 0.0, "max": 1.0, "default": 1.0},
            {"name": "fill_opacity", "type": "f32", "min": 0.0, "max": 1.0, "default": 1.0, "note": "Distinct from opacity on Special-8 blend modes"},
            {"name": "blend_mode", "type": "blend_mode", "default": "normal"},
            {"name": "blend_if_underlying", "type": "optional_blend_if_range", "default": null, "note": "Send null in update op to clear; applies to both pre-tonemap (Reinhard luma) and post-tonemap layers"},
            {"name": "seed", "type": "u64", "default": 0},
            {"name": "masks", "type": "array<LayerMaskItem>", "default": []},
            {"name": "mask_inverted", "type": "bool", "default": false}
        ],
        "blend_if_underlying": {
            "fields": ["black_lo", "black_hi", "white_lo", "white_hi"],
            "range": [0.0, 1.0],
            "invariant": "0 <= black_lo <= black_hi <= white_lo <= white_hi <= 1"
        },
        "blend_modes": blend_modes,
        "kinds": kinds
    })
}

/// Applies an ordered slice of [`CreativeLayerOp`]s to `layers` and `look_seed`.
pub fn apply_creative_ops(
    layers: &mut Vec<CreativeLayer>,
    look_seed: &mut u64,
    ops: &[CreativeLayerOp],
) -> Result<(), CoreError> {
    for op in ops {
        match op {
            CreativeLayerOp::Add { layer, index } => {
                if layers.len() >= MAX_CREATIVE_LAYERS {
                    return Err(CoreError::Validation(format!(
                        "Cannot add creative layer '{}': maximum of {MAX_CREATIVE_LAYERS} layers reached",
                        layer.id
                    )));
                }
                let mut clean = layer.sanitized();
                // Ensure unique layer id within the stack.
                if layers.iter().any(|l| l.id == clean.id) {
                    let base = clean.id.clone();
                    let mut suffix = 2usize;
                    while layers.iter().any(|l| l.id == format!("{base}_{suffix}")) {
                        suffix += 1;
                    }
                    clean.id = format!("{base}_{suffix}");
                }
                let idx = index.unwrap_or(layers.len()).min(layers.len());
                layers.insert(idx, clean);
            }
            CreativeLayerOp::Update { id, update } => {
                let target = layers
                    .iter_mut()
                    .find(|l| l.id == id.as_str())
                    .ok_or_else(|| {
                        CoreError::Validation(format!("Unknown creative layer id '{id}'"))
                    })?;
                if let Some(ref name) = update.name {
                    target.name = name.clone();
                }
                if let Some(enabled) = update.enabled {
                    target.enabled = enabled;
                }
                if let Some(opacity) = update.opacity {
                    target.opacity = opacity;
                }
                if let Some(fill_opacity) = update.fill_opacity {
                    target.fill_opacity = fill_opacity;
                }
                if let Some(blend_mode) = update.blend_mode {
                    target.blend_mode = blend_mode;
                }
                if let Some(blend_if) = update.blend_if_underlying {
                    target.blend_if_underlying = blend_if;
                }
                if let Some(seed) = update.seed {
                    target.seed = seed;
                }
                if let Some(ref masks) = update.masks {
                    target.masks = masks.clone();
                }
                if let Some(inv) = update.mask_inverted {
                    target.mask_inverted = inv;
                }
                if let Some(ref kind) = update.kind {
                    target.kind = kind.clone();
                }
                *target = target.sanitized();
            }
            CreativeLayerOp::Remove { id } => {
                let before = layers.len();
                layers.retain(|l| l.id != id.as_str());
                if layers.len() == before {
                    return Err(CoreError::Validation(format!(
                        "Unknown creative layer id '{id}'"
                    )));
                }
            }
            CreativeLayerOp::Reorder { id, new_index } => {
                let cur = layers
                    .iter()
                    .position(|l| l.id == id.as_str())
                    .ok_or_else(|| {
                        CoreError::Validation(format!("Unknown creative layer id '{id}'"))
                    })?;
                let item = layers.remove(cur);
                let dst = (*new_index).min(layers.len());
                layers.insert(dst, item);
            }
            CreativeLayerOp::Toggle { id, enabled } => {
                let target = layers
                    .iter_mut()
                    .find(|l| l.id == id.as_str())
                    .ok_or_else(|| {
                        CoreError::Validation(format!("Unknown creative layer id '{id}'"))
                    })?;
                target.enabled = enabled.unwrap_or(!target.enabled);
            }
            CreativeLayerOp::RerollSeed { id, seed } => {
                if let Some(layer_id) = id {
                    let target = layers
                        .iter_mut()
                        .find(|l| l.id == layer_id.as_str())
                        .ok_or_else(|| {
                            CoreError::Validation(format!("Unknown creative layer id '{layer_id}'"))
                        })?;
                    target.seed = match seed {
                        Some(s) => *s,
                        None => {
                            let mut st =
                                target.seed ^ look_seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
                            crate::creative_math::splitmix64_step(&mut st)
                        }
                    };
                } else {
                    *look_seed = match seed {
                        Some(s) => *s,
                        None => {
                            let mut st = (*look_seed).wrapping_add(0xD1B5_4A32_D192_ED03);
                            crate::creative_math::splitmix64_step(&mut st)
                        }
                    };
                }
            }
            CreativeLayerOp::Clear => {
                layers.clear();
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn special_eight_classification_and_cli_roundtrip() {
        for mode in BlendMode::ALL {
            let parsed = BlendMode::from_cli_str(mode.cli_slug()).expect("roundtrip slug");
            assert_eq!(parsed, mode);
        }
        assert!(BlendMode::ColorBurn.is_special_eight());
        assert!(BlendMode::LinearBurn.is_special_eight());
        assert!(BlendMode::ColorDodge.is_special_eight());
        assert!(BlendMode::LinearDodge.is_special_eight());
        assert!(BlendMode::VividLight.is_special_eight());
        assert!(BlendMode::LinearLight.is_special_eight());
        assert!(BlendMode::HardMix.is_special_eight());
        assert!(BlendMode::Difference.is_special_eight());
        assert_eq!(
            BlendMode::ALL
                .iter()
                .filter(|m| m.is_special_eight())
                .count(),
            8
        );
        assert!(!BlendMode::Normal.is_special_eight());
        assert!(!BlendMode::Screen.is_special_eight());
        assert!(!BlendMode::SoftLight.is_special_eight());
    }

    #[test]
    fn blend_if_underlying_feathering_matches_bounds() {
        let range = BlendIfRange::new(0.0, 71.0 / 255.0, 0.8, 1.0).sanitized();
        assert!((range.evaluate(0.0) - 0.0).abs() < 1e-6);
        assert!((range.evaluate(71.0 / 255.0) - 1.0).abs() < 1e-6);
        assert!((range.evaluate(0.5) - 1.0).abs() < 1e-6);
        assert!((range.evaluate(0.9) - 0.5).abs() < 1e-5);
        assert!((range.evaluate(1.0) - 0.0).abs() < 1e-6);
    }

    #[test]
    fn creative_ops_add_update_reorder_toggle_reroll_remove() {
        let mut layers = Vec::new();
        let mut seed = 42u64;
        let ops = vec![
            CreativeLayerOp::Add {
                layer: CreativeLayer::new(
                    "headroom",
                    "Tonal Headroom",
                    CreativeLayerKind::TonalHeadroom {
                        shadow_lift: 0.25,
                        shadow_range_lo: 0.0,
                        shadow_range_hi: 71.0 / 255.0,
                        highlight_pull: 0.2,
                        highlight_range_lo: 61.0 / 255.0,
                        highlight_range_hi: 1.0,
                    },
                ),
                index: None,
            },
            CreativeLayerOp::Add {
                layer: CreativeLayer::new(
                    "grain",
                    "Analog Grain",
                    CreativeLayerKind::AnalogGrain {
                        amount: 0.35,
                        size: 0.4,
                        roughness: 0.5,
                        color_chroma: 0.2,
                        shadow_weight: 0.6,
                        highlight_rolloff: 0.5,
                    },
                ),
                index: None,
            },
            CreativeLayerOp::Update {
                id: "grain".to_owned(),
                update: CreativeLayerUpdate {
                    opacity: Some(0.75),
                    fill_opacity: Some(0.5),
                    ..Default::default()
                },
            },
            CreativeLayerOp::Reorder {
                id: "grain".to_owned(),
                new_index: 0,
            },
            CreativeLayerOp::Toggle {
                id: "headroom".to_owned(),
                enabled: None,
            },
            CreativeLayerOp::RerollSeed {
                id: None,
                seed: None,
            },
        ];
        apply_creative_ops(&mut layers, &mut seed, &ops).expect("apply ops");
        assert_eq!(layers.len(), 2);
        assert_eq!(layers[0].id, "grain");
        assert!((layers[0].opacity - 0.75).abs() < 1e-6);
        assert!((layers[0].fill_opacity - 0.5).abs() < 1e-6);
        assert_eq!(layers[1].id, "headroom");
        assert!(!layers[1].enabled);
        assert_ne!(seed, 42);

        apply_creative_ops(
            &mut layers,
            &mut seed,
            &[CreativeLayerOp::Remove {
                id: "headroom".to_owned(),
            }],
        )
        .unwrap();
        assert_eq!(layers.len(), 1);
    }

    #[test]
    fn creative_op_update_clears_blend_if_on_null_and_rejects_unknown_fields() {
        let mut layers = vec![{
            let mut l = CreativeLayer::new(
                "grain",
                "Grain",
                CreativeLayerKind::AnalogGrain {
                    amount: 0.3,
                    size: 0.5,
                    roughness: 0.5,
                    color_chroma: 0.2,
                    shadow_weight: 0.5,
                    highlight_rolloff: 0.5,
                },
            );
            l.blend_if_underlying = Some(BlendIfRange::new(0.05, 0.2, 0.8, 0.95));
            l
        }];
        let mut seed = 1u64;

        // Omitted blend_if_underlying leaves existing range untouched.
        let keep_op: CreativeLayerOp =
            serde_json::from_str(r#"{"op":"update","id":"grain","opacity":0.8}"#).unwrap();
        apply_creative_ops(&mut layers, &mut seed, &[keep_op]).unwrap();
        assert!(layers[0].blend_if_underlying.is_some());

        // Explicit JSON null clears blend_if_underlying to None.
        let clear_op: CreativeLayerOp =
            serde_json::from_str(r#"{"op":"update","id":"grain","blend_if_underlying":null}"#)
                .unwrap();
        apply_creative_ops(&mut layers, &mut seed, &[clear_op]).unwrap();
        assert!(layers[0].blend_if_underlying.is_none());

        // Unknown fields on Update must fail deserialization (deny_unknown_fields).
        let bad: Result<CreativeLayerOp, _> =
            serde_json::from_str(r#"{"op":"update","id":"grain","typo_field":123}"#);
        assert!(bad.is_err());

        // Duplicate layer ids are deterministically deduplicated.
        let mut dup = vec![layers[0].clone(), layers[0].clone(), layers[0].clone()];
        dedupe_creative_layer_ids(&mut dup);
        assert_eq!(dup[0].id, "grain");
        assert_eq!(dup[1].id, "grain_2");
        assert_eq!(dup[2].id, "grain_3");
    }

    #[test]
    fn creative_kind_param_schema_covers_all_14_kinds_and_17_blend_modes() {
        let schema = creative_kind_param_schema();
        let kinds = schema["kinds"].as_array().expect("kinds array");
        assert_eq!(kinds.len(), 14);
        let blend_modes = schema["blend_modes"].as_array().expect("blend_modes array");
        assert_eq!(blend_modes.len(), 17);
        assert_eq!(
            blend_modes
                .iter()
                .filter(|b| b["is_special_eight"] == true)
                .count(),
            8
        );
    }
}
