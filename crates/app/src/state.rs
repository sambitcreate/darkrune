//! Application state, session catalog orchestration, undo/redo, Speed Edit,
//! live cursor color readout, interactive crop, and macOS document-state sync.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use darkrune_core::{
    ADVANCED_COLOR_SLICE_COUNT, ALL_CLIPBOARD_GROUPS, AdjustmentLayer, AiModelConfig, BrushDab,
    CameraProfileDescriptor, ChannelLevels, ClarityMethod, ColorTag, CompiledRecipe, CropAspect,
    CullFilter, CullFlag, DEFAULT_CAMERA_PROFILE, DEFAULT_PROFILE_STRENGTH, DevelopRecipe,
    FilmCurve, FilmNegativeParams, GrainType, HealMode, HealSpot, HistogramData, HistoryStack,
    LayerMaskItem, LevelsParams, LocalAdjustments, MAX_ADJUSTMENT_LAYERS, MAX_BRUSH_DABS_PER_MASK,
    MAX_HEAL_SPOTS, MAX_MASKS_PER_LAYER, MAX_PROMPT_POINTS, MaskCombineOp, MaskShape, ModelId,
    ModelStatus, PhotoMeta, ProcessingMode, ProfileCategory, PromptBox, PromptPoint,
    SegmentationEngine, SessionCatalog, SessionEntry, SmartMaskPrompt, StylePreset, ToneCurves,
    UserStyle, ViewportCamera, VignetteMethod, WbPreset, ZoomDetentState, all_param_descriptors,
    apply_style_to_recipe, auto_exposure_and_tone, auto_white_balance, builtin_presets,
    canonical_profile_id, compute_histogram_compiled, copy_recipe_groups,
    create_capture_one_session, default_curve_points, delete_user_style, filmic_tonemap,
    find_builtin_profile, find_scalar_param, import_user_profile, is_valid_camera_profile_id,
    linear_to_srgb, list_all_camera_profiles, list_user_styles, load_ai_model_config,
    models_root_dir, modified_recipe_groups, move_photo_with_sidecar, pick_white_balance,
    recipe_to_sparse_patch, rgb_to_hsl_and_lab, save_user_style, stack_style_onto_recipe,
    temperature_to_kelvin, update_ai_model_config, update_ai_model_config_at,
};
use darkrune_decode::{
    ActiveEngineSummary, ExportColorSpace, ExportFormat, ExportOptions, ExportRecipeSpec,
    HotFolderWatcher, LinearImage, ModelDownloadProgress, NamingContext, RawDecodeMode,
    SmartMaskResult, TextWatermark, ThumbnailRgba8, WatermarkPosition, active_engine_summary,
    builtin_export_recipes, download_model, evict_session_cache, expand_naming_template,
    export_image_with_options, export_multi_recipe, generate_demo_hdr_scene,
    generate_demo_thumbnail, generate_heuristic_mask, generate_smart_mask, guard_not_source,
    is_raw_extension, list_model_statuses, load_file_proxy_with_mode, load_file_with_options_info,
    load_from_memory, load_thumbnail, probe_image_dimensions, remove_model, scan_photo_folder,
    setup_model_from_local_dir,
};
use darkrune_mcp::{ActiveCanvasSnapshot, LocalMcpServer, McpService, McpSettings};
use rune::{AppHandle, ChromeInsets, GesturePhase, Haptic, LiveRegion, Mods, Pixels, TextEdit, Tx};

use crate::mcp_bridge::GuiMcpBridge;
use crate::ui::appearance::UiAppearanceConfig;

const SAMPLE_PORTRAIT_BYTES: &[u8] =
    include_bytes!("../../../assets/samples/editorial_portrait.jpg");

use crate::menu::build_menu_items;

/// Effect slot mark ID for the central GPU photo viewport.
/// Uses [`crate::ui::lighting::MARK_PHOTO_SLOT`] so `El::effect(PHOTO_VIEWPORT_MARK)` carries
/// both the effect callback tag and the compositor's `LightRole::PhotoSlot` role without conflict.
pub const PHOTO_VIEWPORT_MARK: u32 = crate::ui::lighting::MARK_PHOTO_SLOT;

/// Maximum interactive long-edge resolution decoded for folder browsing & neighbor prefetch.
/// Keeps 40–60MP RAW buffers at `~75 MiB` instead of `304–482 MiB` while preserving native
/// full-resolution promotion on zoom (`> 1.05×`) / loupe and lossless full-res exports.
pub const WORKING_DECODE_MAX_EDGE: u32 = 3840;

/// Maximum linear images retained in the background neighbor prefetch cache.
pub const MAX_PREFETCH_CACHE_ENTRIES: usize = 2;

/// Maximum total pixel-buffer memory (`rgba16f`) retained in the background neighbor prefetch cache.
pub const MAX_PREFETCH_CACHE_BYTES: usize = 192 * 1024 * 1024;

/// Maximum decoded filmstrip/grid thumbnails retained in the LRU thumbnail cache.
pub const MAX_THUMBNAIL_CACHE_ENTRIES: usize = 128;

/// Zoom threshold above which a working-resolution proxy is lazily promoted to full native pixels.
pub const FULLRES_PROMOTION_ZOOM_THRESHOLD: f32 = 1.05;

/// Minimum idle duration after the last AI Select / smart-mask use before `on_rest_reclaim`
/// evicts cached ONNX Runtime SAM encoder/decoder sessions (avoids reload stalls on 10s pauses).
pub const SAM_IDLE_EVICT_AFTER: Duration = Duration::from_secs(120);

/// Maximum age for reusing the most recent viewport cursor position when clicking a toolbar zoom
/// preset (`150%` / `200%`) right after leaving the photo canvas.
pub const RECENT_VIEWPORT_CURSOR_WINDOW: Duration = Duration::from_secs(5);

/// Idle timeout after which an unphased mouse-wheel zoom starts a fresh magnetic detent gesture.
pub const WHEEL_ZOOM_GESTURE_TIMEOUT: Duration = Duration::from_millis(400);

pub(crate) struct PrefetchJob {
    generation: u64,
    neighbors: Vec<(PathBuf, RawDecodeMode)>,
    keep_paths: Vec<PathBuf>,
    active_path: Option<PathBuf>,
}

pub(crate) struct FullResPromotionResult {
    seq: u64,
    path: PathBuf,
    mode: RawDecodeMode,
    result: Result<Arc<LinearImage>, String>,
}

/// Canonical `(min, max)` bounds for any top-level scalar parameter in `SCALAR_PARAMS`.
pub fn scalar_bounds(id: &str) -> (f32, f32) {
    let spec = find_scalar_param(id).unwrap_or_else(|| {
        panic!("scalar parameter `{id}` must be registered in darkrune_core::SCALAR_PARAMS")
    });
    (spec.min, spec.max)
}

/// Inclusive range `min..=max` sourced directly from `darkrune_core::SCALAR_PARAMS`.
pub fn scalar_range(id: &str) -> std::ops::RangeInclusive<f32> {
    let (min, max) = scalar_bounds(id);
    min..=max
}

/// Canonical default value sourced directly from `darkrune_core::SCALAR_PARAMS`.
pub fn scalar_default(id: &str) -> f32 {
    find_scalar_param(id)
        .unwrap_or_else(|| {
            panic!("scalar parameter `{id}` must be registered in darkrune_core::SCALAR_PARAMS")
        })
        .default
}

/// Cached `(min, max, default)` lookup map built once from `all_param_descriptors()` so
/// structured sliders (Advanced Color, Skin Tone, Lens, Keystone) also source bounds from core.
fn param_descriptor_table() -> &'static HashMap<String, (f32, f32, f32)> {
    static TABLE: OnceLock<HashMap<String, (f32, f32, f32)>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut map = HashMap::new();
        for d in all_param_descriptors() {
            if let (Some(min), Some(max)) = (d.min, d.max) {
                let def = d
                    .default
                    .as_ref()
                    .and_then(|v| v.as_f64())
                    .map_or(0.0, |v| v as f32);
                map.insert(d.id, (min, max, def));
            }
        }
        map
    })
}

/// Canonical `(min, max)` bounds for any structured dot-path parameter in `all_param_descriptors()`.
pub fn descriptor_bounds(id: &str) -> (f32, f32) {
    let &(min, max, _) = param_descriptor_table().get(id).unwrap_or_else(|| {
        panic!("parameter `{id}` must be registered with min/max in core registry")
    });
    (min, max)
}

/// Inclusive range `min..=max` sourced directly from `darkrune_core::all_param_descriptors()`.
pub fn descriptor_range(id: &str) -> std::ops::RangeInclusive<f32> {
    let (min, max) = descriptor_bounds(id);
    min..=max
}

/// Canonical default value sourced directly from `darkrune_core::all_param_descriptors()`.
pub fn descriptor_default(id: &str) -> f32 {
    param_descriptor_table()
        .get(id)
        .unwrap_or_else(|| {
            panic!("parameter `{id}` must be registered with default in core registry")
        })
        .2
}

/// Canonical exposure slider bounds sourced directly from `darkrune_core`'s parameter registry.
#[cfg(test)]
pub fn exposure_bounds() -> (f32, f32) {
    scalar_bounds("exposure")
}

/// Primary titlebar workspace mode (`Studio` creativity-first default vs `Develop` 7-tab darkroom).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WorkspaceMode {
    #[default]
    Studio,
    Develop,
}

/// Right inspector tab selection (`Studio` default + 7 Capture One / Lightroom Develop tabs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum InspectorTab {
    #[default]
    Studio,
    Light,
    Color,
    Detail,
    Crop,
    Layers,
    Presets,
    Metadata,
}

impl InspectorTab {
    /// The 7 precision Develop darkroom tabs shown in the Develop rail / tab bar.
    pub const ALL: [Self; 7] = [
        Self::Light,
        Self::Color,
        Self::Detail,
        Self::Crop,
        Self::Layers,
        Self::Presets,
        Self::Metadata,
    ];
    pub const LABELS: [&'static str; 7] = [
        "Light", "Color", "Detail", "Lens", "Layers", "Style", "Info",
    ];

    pub fn index(self) -> usize {
        match self {
            Self::Light => 0,
            Self::Color => 1,
            Self::Detail => 2,
            Self::Crop => 3,
            Self::Layers => 4,
            Self::Presets => 5,
            Self::Metadata => 6,
            Self::Studio => 7,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Studio => "Studio",
            other => Self::LABELS[other.index()],
        }
    }

    pub fn from_index(i: usize) -> Self {
        if i == 7 {
            Self::Studio
        } else {
            Self::ALL.get(i).copied().unwrap_or(Self::Light)
        }
    }
}

/// Active channel inside the interactive Tone Curve Editor (Capture One 5-tab layout).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CurveChannel {
    Rgb,
    #[default]
    Luma,
    Red,
    Green,
    Blue,
}

impl CurveChannel {
    pub const ALL: [Self; 5] = [Self::Rgb, Self::Luma, Self::Red, Self::Green, Self::Blue];

    pub fn label(self) -> &'static str {
        match self {
            Self::Rgb => "RGB",
            Self::Luma => "Luma",
            Self::Red => "Red",
            Self::Green => "Green",
            Self::Blue => "Blue",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Rgb => "RGB",
            Self::Luma => "Luma",
            Self::Red => "R",
            Self::Green => "G",
            Self::Blue => "B",
        }
    }

    pub fn points(self, curves: &ToneCurves) -> &[[f32; 2]] {
        match self {
            Self::Rgb => &curves.rgb,
            Self::Luma => &curves.luma,
            Self::Red => &curves.red,
            Self::Green => &curves.green,
            Self::Blue => &curves.blue,
        }
    }

    pub fn points_mut(self, curves: &mut ToneCurves) -> &mut Vec<[f32; 2]> {
        match self {
            Self::Rgb => &mut curves.rgb,
            Self::Luma => &mut curves.luma,
            Self::Red => &mut curves.red,
            Self::Green => &mut curves.green,
            Self::Blue => &mut curves.blue,
        }
    }

    /// Returns the hovered pixel's normalized `[0.0, 1.0]` tonal value for this curve channel
    /// to position Capture One's live vertical tonal indicator line.
    pub fn probe_tone(self, readout: &CursorColorReadout) -> f32 {
        let r = readout.rgb8[0] as f32 / 255.0;
        let g = readout.rgb8[1] as f32 / 255.0;
        let b = readout.rgb8[2] as f32 / 255.0;
        let v = match self {
            Self::Rgb | Self::Luma => 0.2126 * r + 0.7152 * g + 0.0722 * b,
            Self::Red => r,
            Self::Green => g,
            Self::Blue => b,
        };
        v.clamp(0.0, 1.0)
    }
}

/// Active channel inside the Capture One-style Levels tool (`RGB | R | G | B`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LevelsChannel {
    #[default]
    Rgb,
    Red,
    Green,
    Blue,
}

impl LevelsChannel {
    pub const ALL: [Self; 4] = [Self::Rgb, Self::Red, Self::Green, Self::Blue];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Rgb => "RGB",
            Self::Red => "Red",
            Self::Green => "Green",
            Self::Blue => "Blue",
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Rgb => "RGB",
            Self::Red => "R",
            Self::Green => "G",
            Self::Blue => "B",
        }
    }

    pub fn channel(self, lv: &LevelsParams) -> ChannelLevels {
        match self {
            Self::Rgb => lv.master_channel().sanitized(),
            Self::Red => lv.red.sanitized(),
            Self::Green => lv.green.sanitized(),
            Self::Blue => lv.blue.sanitized(),
        }
    }

    pub fn is_modified(self, lv: &LevelsParams) -> bool {
        !self.channel(lv).is_identity()
    }

    pub fn set_in_black(self, lv: &mut LevelsParams, v: f32) {
        match self {
            Self::Rgb => lv.in_black = v.min(lv.in_white - 0.02).clamp(0.0, 0.95),
            Self::Red => lv.red.in_black = v.min(lv.red.in_white - 0.02).clamp(0.0, 0.95),
            Self::Green => lv.green.in_black = v.min(lv.green.in_white - 0.02).clamp(0.0, 0.95),
            Self::Blue => lv.blue.in_black = v.min(lv.blue.in_white - 0.02).clamp(0.0, 0.95),
        }
    }

    pub fn set_in_mid(self, lv: &mut LevelsParams, v: f32) {
        let clamped = v.clamp(-1.0, 1.0);
        match self {
            Self::Rgb => lv.in_mid = clamped,
            Self::Red => lv.red.in_mid = clamped,
            Self::Green => lv.green.in_mid = clamped,
            Self::Blue => lv.blue.in_mid = clamped,
        }
    }

    pub fn set_in_white(self, lv: &mut LevelsParams, v: f32) {
        match self {
            Self::Rgb => lv.in_white = v.max(lv.in_black + 0.02).clamp(0.05, 1.0),
            Self::Red => lv.red.in_white = v.max(lv.red.in_black + 0.02).clamp(0.05, 1.0),
            Self::Green => lv.green.in_white = v.max(lv.green.in_black + 0.02).clamp(0.05, 1.0),
            Self::Blue => lv.blue.in_white = v.max(lv.blue.in_black + 0.02).clamp(0.05, 1.0),
        }
    }

    pub fn set_out_black(self, lv: &mut LevelsParams, v: f32) {
        let clamped = v.clamp(0.0, 1.0);
        match self {
            Self::Rgb => lv.out_black = clamped,
            Self::Red => lv.red.out_black = clamped,
            Self::Green => lv.green.out_black = clamped,
            Self::Blue => lv.blue.out_black = clamped,
        }
    }

    pub fn set_out_white(self, lv: &mut LevelsParams, v: f32) {
        let clamped = v.clamp(0.0, 1.0);
        match self {
            Self::Rgb => lv.out_white = clamped,
            Self::Red => lv.red.out_white = clamped,
            Self::Green => lv.green.out_white = clamped,
            Self::Blue => lv.blue.out_white = clamped,
        }
    }
}

/// Active view mode inside the Capture One-style Color Balance card (`3-Way | Master`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorBalanceView {
    #[default]
    ThreeWay,
    Master,
    /// Enlarged single Shadows wheel (Capture One `Shadow` tab).
    Shadows,
    /// Enlarged single Midtones wheel.
    Midtones,
    /// Enlarged single Highlights wheel.
    Highlights,
}

/// Active mode inside the Capture One-style 3-tab Color Editor (`Basic | Advanced | Skin Tone`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorEditorMode {
    #[default]
    Basic,
    Advanced,
    SkinTone,
}

impl ColorEditorMode {
    pub const ALL: [Self; 3] = [Self::Basic, Self::Advanced, Self::SkinTone];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Basic => "Basic",
            Self::Advanced => "Advanced",
            Self::SkinTone => "Skin Tone",
        }
    }
}

/// Capture One Speed Edit parameter bound to a conflict-free hold key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpeedEditParam {
    Exposure,
    Contrast,
    Brightness,
    Saturation,
    Highlights,
    Shadows,
    Whites,
    Clarity,
    Temperature,
    Tint,
}

impl SpeedEditParam {
    /// Maps lowercase letter hotkeys without conflicting with `0`–`5` ratings,
    /// `P`/`X` culling, `F`/`I` panels, `C` crop, or `\` compare.
    pub fn from_key(ch: &str) -> Option<Self> {
        match ch.to_ascii_lowercase().as_str() {
            "q" => Some(Self::Exposure),
            "w" => Some(Self::Contrast),
            "e" => Some(Self::Brightness),
            "r" => Some(Self::Saturation),
            "a" => Some(Self::Highlights),
            "s" => Some(Self::Shadows),
            "d" => Some(Self::Whites),
            "z" => Some(Self::Clarity),
            "t" => Some(Self::Temperature),
            "y" => Some(Self::Tint),
            _ => None,
        }
    }

    pub const fn key_label(self) -> &'static str {
        match self {
            Self::Exposure => "Q",
            Self::Contrast => "W",
            Self::Brightness => "E",
            Self::Saturation => "R",
            Self::Highlights => "A",
            Self::Shadows => "S",
            Self::Whites => "D",
            Self::Clarity => "Z",
            Self::Temperature => "T",
            Self::Tint => "Y",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Exposure => "Exposure",
            Self::Contrast => "Contrast",
            Self::Brightness => "Brightness",
            Self::Saturation => "Saturation",
            Self::Highlights => "Highlights",
            Self::Shadows => "Shadows",
            Self::Whites => "Whites",
            Self::Clarity => "Clarity",
            Self::Temperature => "Temperature",
            Self::Tint => "Tint",
        }
    }

    pub fn format_value(self, r: &DevelopRecipe) -> String {
        match self {
            Self::Exposure => format!("{:+.2} EV", r.exposure),
            Self::Contrast => format!("{:+.0}", r.contrast * 100.0),
            Self::Brightness => format!("{:+.0}", r.brightness * 100.0),
            Self::Saturation => format!("{:+.0}", r.saturation * 100.0),
            Self::Highlights => format!("{:+.0}", r.highlights * 100.0),
            Self::Shadows => format!("{:+.0}", r.shadows * 100.0),
            Self::Whites => format!("{:+.0}", r.whites * 100.0),
            Self::Clarity => format!("{:+.0}", r.clarity * 100.0),
            Self::Temperature => format!("{} K", temperature_to_kelvin(r.temperature)),
            Self::Tint => format!("{:+.0}", r.tint * 100.0),
        }
    }

    /// Applies a normalized scrub delta (`~1.0` ≈ full comfortable sweep) and returns
    /// `true` if the recipe parameter changed.
    pub fn apply_delta(self, r: &mut DevelopRecipe, delta: f32) -> bool {
        if !delta.is_finite() || delta.abs() < 1e-6 {
            return false;
        }
        let (param_id, scale) = match self {
            Self::Exposure => ("exposure", 3.0),
            Self::Contrast => ("contrast", 1.0),
            Self::Brightness => ("brightness", 1.0),
            Self::Saturation => ("saturation", 1.0),
            Self::Highlights => ("highlights", 1.0),
            Self::Shadows => ("shadows", 1.0),
            Self::Whites => ("whites", 1.0),
            Self::Clarity => ("clarity", 1.0),
            Self::Temperature => ("temperature", 1.0),
            Self::Tint => ("tint", 1.0),
        };
        let (min, max) = scalar_bounds(param_id);
        let slot = match self {
            Self::Exposure => &mut r.exposure,
            Self::Contrast => &mut r.contrast,
            Self::Brightness => &mut r.brightness,
            Self::Saturation => &mut r.saturation,
            Self::Highlights => &mut r.highlights,
            Self::Shadows => &mut r.shadows,
            Self::Whites => &mut r.whites,
            Self::Clarity => &mut r.clarity,
            Self::Temperature => &mut r.temperature,
            Self::Tint => &mut r.tint,
        };
        let prev = *slot;
        *slot = (prev + delta * scale).clamp(min, max);
        let changed = (*slot - prev).abs() > 1e-6;
        if changed && matches!(self, Self::Temperature | Self::Tint) {
            r.wb_preset = WbPreset::Custom;
        }
        changed
    }
}

/// Live Capture One pixel probe values under the cursor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CursorColorReadout {
    pub rgb8: [u8; 3],
    pub hsl: [f32; 3],
    pub lab: [f32; 3],
}

/// Maximum pinned live Color Readout markers on the photo viewport (`#1..#4`).
pub const MAX_PINNED_READOUTS: usize = 4;

/// A numbered Color Readout marker pinned to a source UV on the canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PinnedReadout {
    pub source_uv: [f32; 2],
    pub slot_uv: [f32; 2],
}

/// Pinned orange-bordered Capture One Compare Variant reference frame (`⌘⏎`).
#[derive(Clone)]
pub struct CompareReference {
    pub label: String,
    pub variant_tag: String,
    pub pixels: Pixels,
}

/// Active handle when dragging the crop frame on the photo canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CropDragHandle {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Left,
    Right,
    Top,
    Bottom,
    Move,
}

/// Active interactive canvas tool for Phase 4 Layers, Masks & Spot Retouching.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CanvasTool {
    #[default]
    Hand,
    AiSelect,
    Brush,
    Eraser,
    LinearGradient,
    RadialGradient,
    Heal,
    Clone,
    MagicBrush,
}

impl CanvasTool {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Hand => "Hand",
            Self::AiSelect => "AI Select",
            Self::Brush => "Brush",
            Self::Eraser => "Eraser",
            Self::LinearGradient => "Linear Mask",
            Self::RadialGradient => "Radial Mask",
            Self::Heal => "Heal",
            Self::Clone => "Clone",
            Self::MagicBrush => "Magic Brush",
        }
    }

    pub const fn hud_badge(self) -> &'static str {
        match self {
            Self::Hand => "HAND",
            Self::AiSelect => "AI SELECT (W)",
            Self::Brush => "BRUSH (B)",
            Self::Eraser => "ERASER (E)",
            Self::LinearGradient => "LINEAR MASK (L)",
            Self::RadialGradient => "RADIAL MASK (T)",
            Self::Heal => "HEAL (Q)",
            Self::Clone => "CLONE (S)",
            Self::MagicBrush => "MAGIC BRUSH (⌥ SUBTRACT)",
        }
    }

    pub const fn is_retouch_or_mask(self) -> bool {
        !matches!(self, Self::Hand)
    }
}

/// Transient drag tracking for interactive canvas AI Select/Brush/Eraser/Gradient/Heal operations.
#[derive(Clone, Copy, Debug)]
pub enum LayerDragState {
    AiSelect {
        start_uv: [f32; 2],
        current_uv: [f32; 2],
        start_local: [f32; 2],
        shift_held: bool,
        alt_held: bool,
        dragging_box: bool,
    },
    Brush {
        layer_idx: usize,
        mask_idx: usize,
        erase: bool,
    },
    Linear {
        layer_idx: usize,
        mask_idx: usize,
        start_uv: [f32; 2],
    },
    Radial {
        layer_idx: usize,
        mask_idx: usize,
        center_uv: [f32; 2],
    },
    Heal {
        spot_idx: usize,
    },
}

/// Telemetry from the most recent AI Subject, AI Background, or Interactive AI Select run.
#[derive(Clone, Debug, PartialEq)]
pub struct AiMaskStatus {
    pub engine: SegmentationEngine,
    pub backend_label: String,
    pub elapsed_ms: u64,
    pub iou_score: Option<f32>,
    pub instance_count: Option<usize>,
    pub fallback_note: Option<String>,
}

impl AiMaskStatus {
    pub fn from_result(res: &SmartMaskResult) -> Self {
        Self {
            engine: res.engine_used,
            backend_label: res.backend_label.clone(),
            elapsed_ms: res.elapsed_ms,
            iou_score: res.iou_score,
            instance_count: res.instance_count,
            fallback_note: res.fallback_note.clone(),
        }
    }

    /// Compact single-line badge text, e.g. `Apple Vision ANE · 48ms` or `SAM 2.1 · 18ms · IoU 0.94`.
    pub fn compact_badge(&self) -> String {
        let short_engine = match self.engine {
            SegmentationEngine::AppleVision => "Apple Vision ANE",
            SegmentationEngine::Sam21Tiny => "SAM 2.1",
            SegmentationEngine::Sam3Tracker => "SAM 3",
            SegmentationEngine::Heuristic => "Heuristic",
            SegmentationEngine::Auto => self.backend_label.as_str(),
        };
        let mut parts = vec![short_engine.to_owned(), format!("{}ms", self.elapsed_ms)];
        if let Some(iou) = self.iou_score {
            parts.push(format!("IoU {:.2}", iou));
        }
        parts.join(" · ")
    }
}

/// Lifecycle phase of a background ONNX model download job displayed in Settings → AI Models.
#[derive(Clone, Debug, PartialEq)]
pub enum ModelDownloadPhase {
    Downloading {
        fraction: f32,
        file_index: usize,
        total_files: usize,
        file_name: String,
        bytes_downloaded: u64,
        total_bytes: u64,
        status: String,
    },
    Completed,
    Cancelled,
    Error(String),
}

/// Shared state for an active or recently finished ONNX model download job.
#[derive(Clone, Debug)]
pub struct ModelDownloadJob {
    pub phase: ModelDownloadPhase,
    pub cancel: Arc<AtomicBool>,
}

impl ModelDownloadJob {
    pub fn with_phase(phase: ModelDownloadPhase) -> Self {
        Self {
            phase,
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn is_active(&self) -> bool {
        matches!(self.phase, ModelDownloadPhase::Downloading { .. })
    }

    pub fn apply_progress(&mut self, progress: ModelDownloadProgress) {
        self.phase = ModelDownloadPhase::Downloading {
            fraction: progress.overall_fraction.clamp(0.0, 1.0),
            file_index: progress.file_index,
            total_files: progress.total_files,
            file_name: progress.file_name,
            bytes_downloaded: progress.bytes_downloaded,
            total_bytes: progress.total_bytes,
            status: progress.status,
        };
    }

    pub fn request_cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn is_cancel_requested(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

/// RAII registry of active/recent ONNX model download jobs.
///
/// Automatically signals cancellation on every active download's `AtomicBool` when dropped
/// (e.g. on `AppState` drop / window close), without preventing `..AppState::default()` struct
/// update syntax.
#[derive(Default)]
pub struct ModelDownloadRegistry {
    pub jobs: Arc<Mutex<HashMap<ModelId, Arc<Mutex<ModelDownloadJob>>>>>,
}

impl ModelDownloadRegistry {
    pub fn cancel_all(&self) {
        if let Ok(map) = self.jobs.lock() {
            for job_arc in map.values() {
                if let Ok(job) = job_arc.lock() {
                    job.request_cancel();
                }
            }
        }
    }
}

impl Drop for ModelDownloadRegistry {
    fn drop(&mut self) {
        self.cancel_all();
    }
}

/// Active tab inside the titlebar `Overlays` popover (`Overlays | View & Light`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum OverlaysPopoverTab {
    #[default]
    Overlays,
    ViewLight,
}

/// Active navigation section inside the dedicated Settings view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsSection {
    #[default]
    Appearance,
    Workflow,
    AgentMcp,
    AiModels,
    CliAndSkill,
    Shortcuts,
    Security,
}

/// Capture One-style configurable neutral viewport Proof Margin (`Compact | Studio | Exhibition`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProofMargin {
    #[default]
    Compact,
    Studio,
    Exhibition,
}

impl ProofMargin {
    pub const ALL: [Self; 3] = [Self::Compact, Self::Studio, Self::Exhibition];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Compact => "Compact",
            Self::Studio => "Studio",
            Self::Exhibition => "Exhibition",
        }
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Studio => "studio",
            Self::Exhibition => "exhibition",
        }
    }

    pub fn from_slug(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "compact" => Some(Self::Compact),
            "studio" => Some(Self::Studio),
            "exhibition" => Some(Self::Exhibition),
            _ => None,
        }
    }

    pub const fn next(self) -> Self {
        match self {
            Self::Compact => Self::Studio,
            Self::Studio => Self::Exhibition,
            Self::Exhibition => Self::Compact,
        }
    }

    /// Extra outer mat padding in points (adds to shader's ~14pt internal pad).
    pub const fn extra_padding_pts(self) -> f32 {
        match self {
            Self::Compact => 0.0,
            Self::Studio => crate::tokens::size::PROOF_MARGIN_STUDIO,
            Self::Exhibition => crate::tokens::size::PROOF_MARGIN_EXHIBITION,
        }
    }

    pub const fn effective_pt_label(self) -> &'static str {
        match self {
            Self::Compact => "16 pt",
            Self::Studio => "48 pt",
            Self::Exhibition => "84 pt",
        }
    }
}

/// Grouping category inside Settings → Keyboard Shortcuts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShortcutCategory {
    ToolsAndMasks,
    ViewAndOverlays,
    CullingAndNav,
    Workflow,
}

impl ShortcutCategory {
    pub const ALL: [Self; 4] = [
        Self::ToolsAndMasks,
        Self::ViewAndOverlays,
        Self::CullingAndNav,
        Self::Workflow,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::ToolsAndMasks => "Tools & Masks",
            Self::ViewAndOverlays => "View & Overlays",
            Self::CullingAndNav => "Culling & Navigation",
            Self::Workflow => "Workflow & Sessions",
        }
    }
}

/// Customizable single-key actions persisted in `~/.config/darkrune/settings.json`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShortcutAction {
    AiSelect,
    Brush,
    Eraser,
    LinearMask,
    RadialMask,
    Heal,
    Clone,
    Crop,
    RedMaskOverlay,
    Loupe,
    CompareSplit,
    GridBrowser,
    PickFlag,
    RejectFlag,
    Filmstrip,
    Inspector,
}

impl ShortcutAction {
    pub const ALL: [Self; 16] = [
        Self::AiSelect,
        Self::Brush,
        Self::Eraser,
        Self::LinearMask,
        Self::RadialMask,
        Self::Heal,
        Self::Clone,
        Self::Crop,
        Self::RedMaskOverlay,
        Self::Loupe,
        Self::CompareSplit,
        Self::GridBrowser,
        Self::PickFlag,
        Self::RejectFlag,
        Self::Filmstrip,
        Self::Inspector,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::AiSelect => "ai_select",
            Self::Brush => "brush",
            Self::Eraser => "eraser",
            Self::LinearMask => "linear_mask",
            Self::RadialMask => "radial_mask",
            Self::Heal => "heal",
            Self::Clone => "clone",
            Self::Crop => "crop",
            Self::RedMaskOverlay => "red_mask_overlay",
            Self::Loupe => "loupe",
            Self::CompareSplit => "compare_split",
            Self::GridBrowser => "grid_browser",
            Self::PickFlag => "pick_flag",
            Self::RejectFlag => "reject_flag",
            Self::Filmstrip => "filmstrip",
            Self::Inspector => "inspector",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.id() == id)
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::AiSelect => "AI Select Mask (Layers)",
            Self::Brush => "Mask Brush",
            Self::Eraser => "Mask Eraser (Layers)",
            Self::LinearMask => "Linear Gradient Mask",
            Self::RadialMask => "Radial Gradient Mask (Layers)",
            Self::Heal => "Spot Heal (Layers)",
            Self::Clone => "Clone Stamp (Layers)",
            Self::Crop => "Crop & Geometry",
            Self::RedMaskOverlay => "Red Mask Overlay",
            Self::Loupe => "GPU Loupe Magnifier",
            Self::CompareSplit => "Before / After Split",
            Self::GridBrowser => "Grid Browser",
            Self::PickFlag => "Flag as Pick",
            Self::RejectFlag => "Flag as Reject",
            Self::Filmstrip => "Toggle Filmstrip",
            Self::Inspector => "Toggle Inspector",
        }
    }

    pub const fn category(self) -> ShortcutCategory {
        match self {
            Self::AiSelect
            | Self::Brush
            | Self::Eraser
            | Self::LinearMask
            | Self::RadialMask
            | Self::Heal
            | Self::Clone
            | Self::Crop => ShortcutCategory::ToolsAndMasks,
            Self::RedMaskOverlay | Self::Loupe | Self::CompareSplit | Self::GridBrowser => {
                ShortcutCategory::ViewAndOverlays
            }
            Self::PickFlag | Self::RejectFlag | Self::Filmstrip | Self::Inspector => {
                ShortcutCategory::CullingAndNav
            }
        }
    }

    pub const fn default_key(self) -> &'static str {
        match self {
            Self::AiSelect => "w",
            Self::Brush => "b",
            Self::Eraser => "e",
            Self::LinearMask => "l",
            Self::RadialMask => "t",
            Self::Heal => "q",
            Self::Clone => "s",
            Self::Crop => "c",
            Self::RedMaskOverlay => "m",
            Self::Loupe => "o",
            Self::CompareSplit => "\\",
            Self::GridBrowser => "g",
            Self::PickFlag => "p",
            Self::RejectFlag => "x",
            Self::Filmstrip => "f",
            Self::Inspector => "i",
        }
    }
}

/// User-customizable shortcut binding table with safe validation & defaults.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShortcutBindings {
    pub overrides: BTreeMap<String, String>,
}

impl ShortcutBindings {
    pub fn key_for(&self, action: ShortcutAction) -> &str {
        self.overrides
            .get(action.id())
            .map(String::as_str)
            .unwrap_or_else(|| action.default_key())
    }

    pub fn display_key(&self, action: ShortcutAction) -> String {
        let k = self.key_for(action);
        if k == "\\" {
            "\\".to_owned()
        } else {
            k.to_ascii_uppercase()
        }
    }

    pub fn matches(&self, action: ShortcutAction, ch: &str) -> bool {
        self.key_for(action).eq_ignore_ascii_case(ch)
    }

    pub fn is_customized(&self, action: ShortcutAction) -> bool {
        self.overrides
            .get(action.id())
            .is_some_and(|v| !v.eq_ignore_ascii_case(action.default_key()))
    }

    pub fn is_any_customized(&self) -> bool {
        ShortcutAction::ALL
            .into_iter()
            .any(|a| self.is_customized(a))
    }

    pub fn set_key(&mut self, action: ShortcutAction, raw_key: &str) -> Result<(), String> {
        let norm = raw_key.trim().to_ascii_lowercase();
        if norm.chars().count() != 1 {
            return Err("Shortcut must be a single character key".to_owned());
        }
        let c = norm.chars().next().unwrap();
        if matches!(c, '0'..='5') {
            return Err("Digits 0–5 are reserved for star ratings".to_owned());
        }
        if !(c.is_ascii_alphanumeric() || matches!(c, '\\' | '[' | ']' | '/' | '.' | ',' | ';')) {
            return Err(format!("Unsupported shortcut key '{c}'"));
        }
        if let Some(conflict) = ShortcutAction::ALL
            .into_iter()
            .find(|&other| other != action && self.key_for(other).eq_ignore_ascii_case(&norm))
        {
            let display = if norm == "\\" {
                "\\".to_owned()
            } else {
                norm.to_ascii_uppercase()
            };
            return Err(format!(
                "Key '{display}' is already bound to {}",
                conflict.label()
            ));
        }
        if norm == action.default_key() {
            self.overrides.remove(action.id());
        } else {
            self.overrides.insert(action.id().to_owned(), norm);
        }
        Ok(())
    }

    pub fn reset_defaults(&mut self) {
        self.overrides.clear();
    }
}

pub use crate::state_settings::PersistedAppSettings;

/// Selected connection guide tab inside Settings → Agent & Local MCP.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum McpClientGuide {
    #[default]
    StreamableHttp,
    StdioCli,
    SkillMd,
}

/// Hover `ⓘ` Tier 2 info popover metadata (purely transient UI state — never dirties recipe
/// or pushes undo history).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InfoTip {
    pub title: &'static str,
    pub shortcut: Option<&'static str>,
    pub description: &'static str,
    pub cli_key: &'static str,
    pub tier: &'static str,
}

/// Default hover-intent delay (`180 ms`) before revealing floating info popovers.
pub const HOVER_INTENT_DELAY_MS: u64 = 180;

/// Hover-intent timing state used to gate floating `ⓘ` popovers cleanly.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HoverIntentState {
    pub hovered_info_since: Option<Instant>,
    pub hover_info_ready: bool,
}

/// Active resize gesture state for the resizable right inspector & bottom filmstrip rails.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum RailResizeState {
    #[default]
    Idle,
    Inspector {
        start_w: f32,
    },
    Filmstrip {
        start_h: f32,
    },
}

/// Visual severity tone of a floating toast notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastTone {
    Info,
    Success,
    Warning,
    Error,
}

/// Action executed when the user clicks a toast's optional action pill.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToastAction {
    RevealPath(PathBuf),
    Undo,
}

/// Single toast entry in the bottom-right notification stack.
#[derive(Clone, Debug, PartialEq)]
pub struct ToastItem {
    pub id: u64,
    pub title: String,
    pub detail: Option<String>,
    pub tone: ToastTone,
    pub action: Option<(String, ToastAction)>,
    pub created_at: Instant,
}

/// Maximum simultaneous toasts displayed in the floating toast stack.
pub const MAX_VISIBLE_TOASTS: usize = 4;

/// State of the `⌘K` Darkroom Command Palette modal.
#[derive(Clone, Debug)]
pub struct CommandPaletteState {
    pub open: bool,
    pub selected: usize,
    pub query_edit: TextEdit,
}

impl Default for CommandPaletteState {
    fn default() -> Self {
        Self {
            open: false,
            selected: 0,
            query_edit: TextEdit::new(""),
        }
    }
}

/// Unified read-only view over every interactive eyedropper / canvas picker on `AppState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActivePickerKind {
    WhiteBalance,
    FilmBase,
    ColorSlice,
    SkinTone,
    ColorReadout,
    LevelsBlack,
    LevelsWhite,
    NormalizeSource,
    NormalizeTarget,
    CurvePoint,
}

pub struct AppState {
    pub image: Arc<LinearImage>,
    /// Incremented whenever `image` changes so the GPU compositor re-uploads once.
    pub image_generation: u64,
    pub recipe: DevelopRecipe,
    /// Cached compiled recipe for O(1) live cursor color readout without per-move rebuilds.
    pub compiled_recipe: CompiledRecipe,
    /// Last persisted/baseline recipe for macOS `documentEdited` dirty tracking.
    pub saved_recipe: DevelopRecipe,
    pub history: HistoryStack,
    pub camera: ViewportCamera,
    pub histogram: HistogramData,
    pub presets: Vec<StylePreset>,

    // Inspector & workspace layout state
    pub active_tab: InspectorTab,
    pub last_develop_tab: InspectorTab,
    /// Creativity-First Studio Mode state (`studio_panel.rs`, `creative_stack_ui.rs`, `look_gallery_ui.rs`).
    pub studio: crate::studio_panel::StudioUiState,
    /// Expands the slim `24pt` Studio Scope bar to show the full RGB waveform histogram.
    pub studio_scope_open: bool,
    pub curve_channel: CurveChannel,
    pub levels_channel: LevelsChannel,
    pub color_balance_view: ColorBalanceView,
    pub color_editor_mode: ColorEditorMode,
    pub selected_color_slice: usize,
    pub dragging_curve_pt: Option<usize>,
    pub selected_hsl_band: usize,
    pub show_inspector: bool,
    pub show_filmstrip: bool,
    pub base_open: bool,
    pub wb_open: bool,
    pub tone_open: bool,
    pub levels_open: bool,
    pub curve_open: bool,
    pub color_balance_open: bool,
    pub presence_open: bool,
    pub bw_open: bool,
    pub hsl_open: bool,
    pub clarity_open: bool,
    pub sharpen_open: bool,
    pub nr_open: bool,
    pub grain_open: bool,
    pub vignette_open: bool,
    pub crop_open: bool,
    pub rotate_open: bool,
    pub keystone_open: bool,
    pub lens_open: bool,
    pub grid_open: bool,
    pub layers_open: bool,
    pub masks_open: bool,
    pub local_adj_open: bool,
    pub heal_open: bool,
    pub iptc_open: bool,
    pub batch_rename_open: bool,
    pub smart_albums_open: bool,

    // Studio Airy 3-tier progressive disclosure toggles (Tier 1 inline `Advanced ▸` drawers)
    pub profile_picker_open: bool,
    pub base_advanced_open: bool,
    pub wb_presets_open: bool,
    pub tone_advanced_open: bool,
    pub levels_advanced_open: bool,
    pub film_neg_advanced_open: bool,
    pub color_adv_range_open: bool,
    pub skin_tone_advanced_open: bool,
    pub bw_split_open: bool,
    pub clarity_advanced_open: bool,
    pub sharpen_advanced_open: bool,
    pub nr_advanced_open: bool,
    pub grain_advanced_open: bool,
    pub vignette_advanced_open: bool,
    pub crop_advanced_open: bool,
    pub keystone_advanced_open: bool,
    pub lens_advanced_open: bool,
    pub layers_mask_actions_open: bool,
    pub local_adj_advanced_open: bool,
    pub heal_advanced_open: bool,
    pub user_styles_advanced_open: bool,
    pub clipboard_groups_open: bool,

    // Cached user camera profiles (EXIF-matched sorted first; refreshed on photo open/import/picker open)
    pub user_profiles: Vec<(CameraProfileDescriptor, bool)>,
    pub active_raw_decode_mode: RawDecodeMode,

    // Studio Airy Settings progressive disclosure & transient floating popovers
    pub settings_mcp_tools_open: bool,
    pub settings_security_json_open: bool,
    pub overlays_popover_open: bool,
    pub overlays_popover_tab: OverlaysPopoverTab,
    pub hovered_info: Option<InfoTip>,

    // Custom Studio UI Appearance & Style Lab preferences + Settings UI interactive state
    pub appearance: UiAppearanceConfig,
    /// Customizable Left/Right workspace layout, Edit Mode & drag-to-reorder runtime state.
    pub workspace: crate::workspace_state::WorkspaceRuntimeState,
    /// Whether the macOS window is currently key/focused (gates 120 Hz Edit Mode jiggle polling).
    pub window_focused: bool,
    /// Set for `--scene` / `--snap` launches so interactive scene inspection never clobbers `settings.json`.
    pub ephemeral_scene: bool,
    pub settings_search: TextEdit,
    pub settings_shortcut_filter: TextEdit,
    pub settings_shortcut_cat: Option<ShortcutCategory>,
    pub preview_exposure: f32,
    pub preview_recovery: bool,
    /// Cached fingerprint of the last `NSMenu` sent to AppKit so `sync_native_menu` skips
    /// redundant menu rebuilds on slider releases and non-menu mutations.
    pub(crate) last_menu_hash: Cell<u64>,

    // Interactive Capture One tools & live probe state
    pub active_tool: CanvasTool,
    pub active_layer_index: Option<usize>,
    pub current_mods: Mods,
    pub ai_select_points: Vec<PromptPoint>,
    pub ai_select_bbox: Option<PromptBox>,
    pub ai_select_bbox_preview: Option<PromptBox>,
    pub ai_select_invert: bool,
    pub ai_select_include_mode: bool,
    /// 2026-11 wave 2: Magic Brush / Refine / Copy Mask tool settings (`masks_ui.rs`).
    pub masks_ui: crate::masks_ui::MasksUiState,
    pub ai_select_target_layer: Option<usize>,
    pub last_ai_mask_status: Option<AiMaskStatus>,
    /// Timestamp of the last AI Select / smart-mask interaction; ONNX SAM sessions are only
    /// evicted on idle once `>= SAM_IDLE_EVICT_AFTER` has elapsed and AI Select is inactive.
    pub last_ai_select_used: Option<Instant>,
    pub brush_radius: f32,
    pub brush_hardness: f32,
    pub brush_opacity: f32,
    pub heal_radius: f32,
    pub heal_feather: f32,
    pub heal_opacity: f32,
    pub layer_drag: Option<LayerDragState>,
    pub wb_eyedropper_active: bool,
    pub film_base_picker_active: bool,
    pub film_neg_open: bool,
    pub color_slice_picker_active: bool,
    pub skin_picker_active: bool,
    pub readout_picker_active: bool,
    pub pinned_readouts: Vec<PinnedReadout>,
    pub speed_edit: Option<SpeedEditParam>,
    pub speed_edit_snapshot: Option<DevelopRecipe>,
    pub viewport_rect_pts: [f32; 2],
    pub viewport_scale: f32,
    /// Live pointer position inside the photo viewport in `[0.0, 1.0]^2` while hovered (`None` outside).
    pub viewport_cursor_uv: Option<[f32; 2]>,
    /// Most recent pointer position over the photo viewport + timestamp for toolbar `150%`/`200%` clicks.
    pub last_viewport_cursor_uv: Option<([f32; 2], Instant)>,
    /// Magnetic snap detent state machine (`100%` Fit, `150%`, `200%`) for continuous zoom gestures.
    pub zoom_detent: ZoomDetentState,
    /// Timestamp of the last unphased wheel zoom tick so pauses reset magnetic hold resistance.
    pub last_wheel_zoom_at: Option<Instant>,
    pub cursor_readout: Option<CursorColorReadout>,
    pub crop_drag: Option<(CropDragHandle, [f32; 2], [f32; 4])>,

    // Phase 3 Pro Workflow: Grid Browser, Auto-Advance, Compare Variant, Styles & Clipboard, Multi-Recipe Export
    pub auto_advance: bool,
    pub show_grid_browser: bool,
    pub browser_search_edit: TextEdit,
    /// Session browser shows the compact List View instead of the card grid.
    pub browser_list_view: bool,
    pub compare_reference: Option<CompareReference>,
    /// Smart Adjustments & Auto Analysis GUI state (`crate::smart_ui`).
    pub smart: crate::smart_ui::SmartUiState,
    /// Color tab → Normalize eyedroppers + saved target colour.
    pub normalize: crate::normalize_ui::NormalizeUiState,
    pub pickers: crate::pickers_ui::PickersUiState,
    pub clipboard_groups: BTreeSet<String>,
    pub clipboard_open: bool,
    pub variants_open: bool,
    pub styles_open: bool,
    pub user_styles: Vec<UserStyle>,
    pub user_styles_open: bool,
    pub style_name_edit: TextEdit,
    /// Crop tab custom `W:H` ratio input.
    pub crop_ratio_edit: TextEdit,
    /// Per-tool (Curve / Levels) preset disclosures — see `tool_presets_ui.rs`.
    pub tool_presets: crate::tool_presets_ui::ToolPresetsUi,
    /// Browser Group Similar stacks — see `similar.rs`.
    pub similar: crate::similar::SimilarUi,
    /// AI Review scores / auto-reject / dust removal — see `assist_ui.rs`.
    pub assist: crate::assist_ui::AssistUi,
    /// Full-screen slideshow — see `slideshow.rs`.
    pub slideshow: crate::slideshow::SlideshowState,
    /// Color probe secondary readout: `false` = HSL · Lab, `true` = CMYK (see `color_probe.rs`).
    pub probe_cmyk: bool,
    pub stack_styles: bool,
    pub style_strength: f32,
    pub show_export: bool,
    pub export_recipes: Vec<ExportRecipeSpec>,
    pub export_naming_edit: TextEdit,
    pub export_watermark_enabled: bool,
    pub export_watermark_edit: TextEdit,
    /// Metadata inspector buffers (IPTC fields, keywords, metadata clipboard).
    pub meta_editor: crate::metadata_view::MetadataEditor,
    /// Smart Albums & facet filter state (Meta tab).
    pub albums: crate::albums_view::AlbumsState,
    pub export_watermark_opacity: f32,
    pub export_watermark_position: WatermarkPosition,
    pub export_strip_metadata: bool,
    pub export_color_space: ExportColorSpace,
    pub export_output_dir: Option<PathBuf>,
    pub export_output: crate::export_output_view::ExportOutputUi,

    // Phase 5: Proof Margin, Hot Folder Auto-Ingest & Custom Keyboard Shortcuts
    pub proof_margin: ProofMargin,
    pub hot_folder_watcher: Option<HotFolderWatcher>,
    pub hot_folder_dir: Option<PathBuf>,
    pub hot_folder_style: Option<String>,
    pub hot_folder_ingested_count: usize,
    pub shortcuts: ShortcutBindings,
    pub recording_shortcut: Option<ShortcutAction>,
    pub recording_shortcut_error: Option<String>,

    // Folder / session catalog & filmstrip culling state
    pub catalog: SessionCatalog,
    pub demo_mode: bool,
    /// Override display name for demo frame switching so we never deep-clone `self.image`.
    pub demo_display_name: Option<String>,
    /// `true` when `self.image` is a working-resolution proxy (`WORKING_DECODE_MAX_EDGE`)
    /// smaller than the on-disk photo's native dimensions.
    pub active_image_is_working_proxy: bool,
    /// Native `[width, height]` probed from disk header (`<1ms`) for status/crop/export UI.
    pub active_image_native_dims: Option<[u32; 2]>,
    pub thumbnails: HashMap<PathBuf, Pixels>,
    pub(crate) thumbnail_lru: VecDeque<PathBuf>,
    pub prefetch_cache: Arc<Mutex<HashMap<PathBuf, Arc<LinearImage>>>>,
    pub(crate) prefetch_modes: Arc<Mutex<HashMap<PathBuf, RawDecodeMode>>>,
    pub prefetch_in_flight: Arc<Mutex<HashSet<PathBuf>>>,
    pub(crate) prefetch_gen: Arc<AtomicU64>,
    pub(crate) prefetch_worker_tx: Mutex<Option<mpsc::Sender<PrefetchJob>>>,
    pub(crate) fullres_promo_seq: Arc<AtomicU64>,
    pub(crate) fullres_promo_in_flight: Option<(PathBuf, RawDecodeMode, u64)>,
    pub(crate) fullres_promo_result: Arc<Mutex<Option<FullResPromotionResult>>>,
    /// Lock-free fast-path flag set when `fullres_promo_result` contains a completed decode.
    pub(crate) fullres_promo_ready: Arc<AtomicBool>,

    // Pointer / drag & drop interaction state
    pub drag_undo_snapshot: Option<DevelopRecipe>,
    pub last_drag_pos: Option<(f32, f32)>,
    pub drop_hover: bool,

    // Status, modal sheets, Settings view, Local MCP server & native menu handle
    pub status_message: Option<String>,
    pub show_about: bool,
    /// Sparkle started at launch (bundled release build); enables "Check for Updates…".
    pub updater_available: bool,
    pub confirm_close: bool,
    pub show_settings: bool,
    pub settings_section: SettingsSection,
    pub mcp_client_guide: McpClientGuide,
    pub mcp_settings: McpSettings,
    pub mcp_server: Option<LocalMcpServer>,
    pub mcp_shared_canvas: Arc<Mutex<ActiveCanvasSnapshot>>,
    pub mcp_allow_live: Arc<AtomicBool>,
    pub mcp_error: Option<String>,
    pub mcp_request_count: u64,
    pub mcp_last_activity: Option<String>,
    pub mcp_copied_tag: Option<String>,
    pub app_handle: Option<AppHandle<AppState>>,
    /// Latched `true` when the host platform returns `MenuError::Unsupported`.
    pub(crate) native_menu_unsupported: Cell<bool>,

    // AI Segmentation Models & Download Manager state (Settings → AI Models)
    pub ai_model_config: AiModelConfig,
    pub ai_model_statuses: Vec<ModelStatus>,
    pub ai_engine_summary: ActiveEngineSummary,
    pub ai_license_toggles: HashMap<ModelId, bool>,
    pub ai_download_jobs: ModelDownloadRegistry,
    pub ai_download_revision: u64,
    /// Non-`None` while a background AI segmentation job is running off the UI thread.
    pub ai_segmenting_label: Option<String>,
    /// Monotonic token used to discard superseded background AI segmentation results.
    pub ai_seg_request_seq: Arc<AtomicU64>,

    // Wave 1A: Subtree memoization revisions, resizable rails, toasts, ⌘K palette & hover intent
    pub ui_chrome_rev: u64,
    pub ui_inspector_rev: u64,
    pub ui_filmstrip_rev: u64,
    pub ui_status_rev: u64,
    pub ui_cursor_rev: u64,
    pub inspector_w: f32,
    pub filmstrip_h: f32,
    pub(crate) inspector_live_w: rune::Live<f32>,
    pub(crate) filmstrip_live_h: rune::Live<f32>,
    pub(crate) inspector_split_drag: Cell<rune_kit::headless::split_drag::SplitDragState>,
    pub(crate) filmstrip_split_drag: Cell<rune_kit::headless::split_drag::SplitDragState>,
    pub rail_resize: RailResizeState,
    pub toasts: Vec<ToastItem>,
    pub toast_next_id: u64,
    /// Armed deadline for `WAKE_TOAST` so `poll_app` does not re-arm the timer every frame.
    pub(crate) toast_wake_deadline: Cell<Option<Instant>>,
    pub command_palette: CommandPaletteState,
    pub hover_intent: HoverIntentState,
}

fn image_camera_make_model(image: &LinearImage) -> (Option<&str>, Option<&str>) {
    let make = image
        .camera_calibration
        .as_ref()
        .map(|c| c.make.as_str())
        .filter(|s| !s.trim().is_empty());
    let model = image
        .exif
        .as_ref()
        .and_then(|e| e.camera_model.as_deref())
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            image
                .camera_calibration
                .as_ref()
                .map(|c| c.model.as_str())
                .filter(|s| !s.trim().is_empty())
        });
    (make, model)
}

fn collect_sorted_user_profiles(
    image: &LinearImage,
    profiles_dir: Option<&Path>,
) -> Vec<(CameraProfileDescriptor, bool)> {
    let (make, model) = image_camera_make_model(image);
    let all = list_all_camera_profiles(make, model, profiles_dir);
    let mut seen_builtin = false;
    let mut out = Vec::new();
    for desc in all {
        if desc.category == ProfileCategory::User {
            // `list_all_camera_profiles` places EXIF-matched user profiles strictly before builtins.
            out.push((desc, !seen_builtin));
        } else {
            seen_builtin = true;
        }
    }
    out
}

impl Default for AppState {
    fn default() -> Self {
        let image = Arc::new(
            load_from_memory(
                SAMPLE_PORTRAIT_BYTES,
                "Editorial_Portrait.jpg (Sample)",
                "Sample • 16-bit Linear FP16",
            )
            .unwrap_or_else(|_| generate_demo_hdr_scene(1600, 1066)),
        );
        let presets = builtin_presets();
        let recipe = DevelopRecipe::default();
        let compiled_recipe = CompiledRecipe::from_recipe(&recipe);
        let histogram = compute_histogram_compiled(&image.histogram_proxy, &compiled_recipe);

        let (catalog, thumbnails) = build_demo_session(&image, &presets);
        let persisted = PersistedAppSettings::load();
        let mcp_settings = persisted.mcp;
        let initial_snap = ActiveCanvasSnapshot {
            display_name: image.display_name.clone(),
            source_path: image.source_path.clone(),
            image: image.clone(),
            is_working_proxy: false,
            native_dims: None,
            recipe: recipe.clone(),
            rating: catalog.active_meta().map_or(0, |m| m.rating),
            flag: catalog.active_meta().map_or(CullFlag::None, |m| m.flag),
            color_tag: catalog
                .active_entry()
                .map_or(ColorTag::None, |e| e.effective_color_tag()),
            demo_mode: true,
            folder: catalog.folder.clone(),
            catalog_len: catalog.len(),
        };
        let mcp_allow_live = Arc::new(AtomicBool::new(mcp_settings.allow_live_canvas_edits));

        let user_profiles = collect_sorted_user_profiles(&image, None);
        let ai_model_config = load_ai_model_config().unwrap_or_default();
        let ai_model_statuses = list_model_statuses();
        let ai_engine_summary = active_engine_summary();
        let mut ai_license_toggles = HashMap::new();
        for id in ModelId::ALL {
            ai_license_toggles.insert(id, ai_model_config.is_license_accepted(id));
        }

        Self {
            image,
            image_generation: 1,
            recipe: recipe.clone(),
            compiled_recipe,
            saved_recipe: recipe,
            history: HistoryStack::default(),
            camera: ViewportCamera::default(),
            histogram,
            presets,
            active_tab: InspectorTab::Studio,
            last_develop_tab: InspectorTab::Light,
            studio: crate::studio_panel::StudioUiState::default(),
            studio_scope_open: false,
            curve_channel: CurveChannel::Luma,
            levels_channel: LevelsChannel::Rgb,
            color_balance_view: ColorBalanceView::ThreeWay,
            color_editor_mode: ColorEditorMode::Basic,
            selected_color_slice: 0,
            dragging_curve_pt: None,
            selected_hsl_band: 0,
            show_inspector: true,
            show_filmstrip: false,
            base_open: false,
            wb_open: true,
            tone_open: true,
            levels_open: false,
            curve_open: false,
            color_balance_open: true,
            presence_open: true,
            bw_open: false,
            hsl_open: false,
            clarity_open: true,
            sharpen_open: false,
            nr_open: false,
            grain_open: false,
            vignette_open: false,
            crop_open: true,
            rotate_open: true,
            keystone_open: false,
            lens_open: false,
            grid_open: false,
            layers_open: true,
            masks_open: false,
            local_adj_open: true,
            heal_open: false,
            iptc_open: true,
            batch_rename_open: false,
            smart_albums_open: false,
            profile_picker_open: false,
            base_advanced_open: false,
            wb_presets_open: false,
            tone_advanced_open: false,
            levels_advanced_open: false,
            film_neg_advanced_open: false,
            color_adv_range_open: false,
            skin_tone_advanced_open: false,
            bw_split_open: false,
            clarity_advanced_open: false,
            sharpen_advanced_open: false,
            nr_advanced_open: false,
            grain_advanced_open: false,
            vignette_advanced_open: false,
            crop_advanced_open: false,
            keystone_advanced_open: false,
            lens_advanced_open: false,
            layers_mask_actions_open: false,
            local_adj_advanced_open: false,
            heal_advanced_open: false,
            user_styles_advanced_open: false,
            clipboard_groups_open: false,
            user_profiles,
            active_raw_decode_mode: RawDecodeMode::Linear,
            settings_mcp_tools_open: false,
            settings_security_json_open: false,
            overlays_popover_open: false,
            overlays_popover_tab: OverlaysPopoverTab::Overlays,
            hovered_info: None,
            appearance: if cfg!(test) {
                UiAppearanceConfig::default()
            } else {
                persisted.appearance
            },
            workspace: if cfg!(test) {
                crate::workspace_state::WorkspaceRuntimeState::default()
            } else {
                crate::workspace_state::WorkspaceRuntimeState::with_config(persisted.workspace)
            },
            window_focused: true,
            ephemeral_scene: false,
            settings_search: TextEdit::new(""),
            settings_shortcut_filter: TextEdit::new(""),
            settings_shortcut_cat: None,
            preview_exposure: 0.35,
            preview_recovery: true,
            last_menu_hash: Cell::new(0),
            active_tool: CanvasTool::Hand,
            active_layer_index: None,
            current_mods: Mods::default(),
            ai_select_points: Vec::new(),
            ai_select_bbox: None,
            ai_select_bbox_preview: None,
            ai_select_invert: false,
            ai_select_include_mode: true,
            masks_ui: crate::masks_ui::MasksUiState::default(),
            ai_select_target_layer: None,
            last_ai_mask_status: None,
            last_ai_select_used: None,
            brush_radius: 0.06,
            brush_hardness: 0.45,
            brush_opacity: 0.85,
            heal_radius: 0.032,
            heal_feather: 0.42,
            heal_opacity: 1.0,
            layer_drag: None,
            wb_eyedropper_active: false,
            film_base_picker_active: false,
            film_neg_open: true,
            color_slice_picker_active: false,
            skin_picker_active: false,
            readout_picker_active: false,
            pinned_readouts: Vec::new(),
            speed_edit: None,
            speed_edit_snapshot: None,
            viewport_rect_pts: [0.0, 0.0],
            viewport_scale: 1.0,
            viewport_cursor_uv: None,
            last_viewport_cursor_uv: None,
            zoom_detent: ZoomDetentState::default(),
            last_wheel_zoom_at: None,
            cursor_readout: None,
            crop_drag: None,
            auto_advance: false,
            show_grid_browser: false,
            browser_search_edit: TextEdit::new(""),
            browser_list_view: false,
            compare_reference: None,
            smart: crate::smart_ui::SmartUiState::with_auto_settings(persisted.auto_adjust.clone()),
            normalize: crate::normalize_ui::NormalizeUiState::default(),
            pickers: crate::pickers_ui::PickersUiState::default(),
            clipboard_groups: ALL_CLIPBOARD_GROUPS
                .iter()
                .filter(|(id, _)| *id != "geometry")
                .map(|(id, _)| (*id).to_owned())
                .collect(),
            clipboard_open: false,
            variants_open: false,
            styles_open: true,
            user_styles: list_user_styles().unwrap_or_default(),
            user_styles_open: false,
            style_name_edit: TextEdit::new(""),
            crop_ratio_edit: TextEdit::new(""),
            tool_presets: Default::default(),
            similar: Default::default(),
            assist: Default::default(),
            slideshow: Default::default(),
            probe_cmyk: false,
            stack_styles: false,
            style_strength: 1.0,
            show_export: false,
            export_recipes: builtin_export_recipes(),
            export_naming_edit: TextEdit::new("{ImageName}_{Recipe}"),
            export_watermark_enabled: false,
            export_watermark_edit: TextEdit::new("© Darkrune"),
            meta_editor: crate::metadata_view::MetadataEditor::default(),
            albums: crate::albums_view::AlbumsState::default(),
            export_watermark_opacity: 0.45,
            export_watermark_position: WatermarkPosition::BottomRight,
            export_strip_metadata: false,
            export_color_space: ExportColorSpace::Srgb,
            export_output_dir: None,
            export_output: Default::default(),
            proof_margin: persisted.proof_margin,
            hot_folder_watcher: None,
            hot_folder_dir: None,
            hot_folder_style: persisted.hot_folder_style,
            hot_folder_ingested_count: 0,
            shortcuts: persisted.shortcuts,
            recording_shortcut: None,
            recording_shortcut_error: None,
            catalog,
            demo_mode: true,
            demo_display_name: None,
            active_image_is_working_proxy: false,
            active_image_native_dims: None,
            thumbnail_lru: thumbnails.keys().cloned().collect(),
            thumbnails,
            prefetch_cache: Arc::new(Mutex::new(HashMap::new())),
            prefetch_modes: Arc::new(Mutex::new(HashMap::new())),
            prefetch_in_flight: Arc::new(Mutex::new(HashSet::new())),
            prefetch_gen: Arc::new(AtomicU64::new(0)),
            prefetch_worker_tx: Mutex::new(None),
            fullres_promo_seq: Arc::new(AtomicU64::new(0)),
            fullres_promo_in_flight: None,
            fullres_promo_result: Arc::new(Mutex::new(None)),
            fullres_promo_ready: Arc::new(AtomicBool::new(false)),
            drag_undo_snapshot: None,
            last_drag_pos: None,
            drop_hover: false,
            status_message: Some("Ready — drop a RAW/photo or press ⌘O to open".to_owned()),
            show_about: false,
            updater_available: false,
            confirm_close: false,
            show_settings: false,
            settings_section: SettingsSection::Appearance,
            mcp_client_guide: McpClientGuide::StreamableHttp,
            mcp_settings,
            mcp_server: None,
            mcp_shared_canvas: Arc::new(Mutex::new(initial_snap)),
            mcp_allow_live,
            mcp_error: None,
            mcp_request_count: 0,
            mcp_last_activity: None,
            mcp_copied_tag: None,
            app_handle: None,
            native_menu_unsupported: Cell::new(false),
            ai_model_config,
            ai_model_statuses,
            ai_engine_summary,
            ai_license_toggles,
            ai_download_jobs: ModelDownloadRegistry::default(),
            ai_download_revision: 0,
            ai_segmenting_label: None,
            ai_seg_request_seq: Arc::new(AtomicU64::new(0)),
            ui_chrome_rev: 1,
            ui_inspector_rev: 1,
            ui_filmstrip_rev: 1,
            ui_status_rev: 1,
            ui_cursor_rev: 1,
            inspector_w: crate::tokens::size::INSPECTOR_W,
            filmstrip_h: crate::tokens::size::FILMSTRIP_H,
            inspector_live_w: rune::Live::new(crate::tokens::size::INSPECTOR_W),
            filmstrip_live_h: rune::Live::new(crate::tokens::size::FILMSTRIP_H),
            inspector_split_drag: Cell::new(rune_kit::headless::split_drag::SplitDragState::Idle),
            filmstrip_split_drag: Cell::new(rune_kit::headless::split_drag::SplitDragState::Idle),
            rail_resize: RailResizeState::Idle,
            toasts: Vec::new(),
            toast_next_id: 1,
            toast_wake_deadline: Cell::new(None),
            command_palette: CommandPaletteState::default(),
            hover_intent: HoverIntentState::default(),
        }
    }
}

impl AppState {
    pub fn is_dirty(&self) -> bool {
        self.recipe != self.saved_recipe
    }

    /// Active photo display name (honoring zero-clone `demo_display_name` in demo sessions).
    pub fn active_display_name(&self) -> &str {
        self.demo_display_name
            .as_deref()
            .unwrap_or(&self.image.display_name)
    }

    /// Native `[width, height]` of the active photo (from `<1ms` header probe when displaying
    /// a working-resolution proxy, otherwise the active `LinearImage` dimensions).
    pub fn active_display_dims(&self) -> [u32; 2] {
        self.active_image_native_dims
            .unwrap_or([self.image.width, self.image.height])
    }

    /// Inserts a filmstrip/grid thumbnail into the bounded LRU cache (`MAX_THUMBNAIL_CACHE_ENTRIES`).
    pub(crate) fn insert_thumbnail_bounded(&mut self, path: PathBuf, px: Pixels) {
        if let Some(pos) = self.thumbnail_lru.iter().position(|p| p == &path) {
            self.thumbnail_lru.remove(pos);
        } else {
            let active_path = self.image.source_path.as_deref();
            while self.thumbnails.len() >= MAX_THUMBNAIL_CACHE_ENTRIES {
                let victim = self
                    .thumbnail_lru
                    .iter()
                    .position(|p| Some(p.as_path()) != active_path)
                    .and_then(|idx| self.thumbnail_lru.remove(idx))
                    .or_else(|| self.thumbnail_lru.pop_front());
                if let Some(old) = victim {
                    self.thumbnails.remove(&old);
                } else {
                    self.thumbnails.clear();
                    break;
                }
            }
        }
        self.thumbnail_lru.push_back(path.clone());
        self.thumbnails.insert(path, px);
    }

    /// Re-keys a cached thumbnail after an on-disk rename while preserving LRU tracking.
    pub(crate) fn rename_thumbnail_key(&mut self, from: &Path, to: &Path) {
        if let Some(px) = self.thumbnails.remove(from) {
            if let Some(pos) = self.thumbnail_lru.iter().position(|p| p == from) {
                self.thumbnail_lru.remove(pos);
            }
            self.insert_thumbnail_bounded(to.to_path_buf(), px);
        }
    }

    /// Removes `path` from the prefetch cache and its mode map.
    pub(crate) fn evict_prefetch_path(&self, path: &Path) {
        let removed = self
            .prefetch_cache
            .lock()
            .ok()
            .and_then(|mut cache| cache.remove(path));
        if let Some(img) = removed {
            crate::drop_off_ui::drop_off_ui(img);
        }
        if let Ok(mut modes) = self.prefetch_modes.lock() {
            modes.remove(path);
        }
    }

    pub fn any_text_input_focused(&self) -> bool {
        self.command_palette.open
            || self.command_palette.query_edit.focused
            || self.browser_search_edit.focused
            || self.style_name_edit.focused
            || self.crop_ratio_edit.focused
            || self.export_naming_edit.focused
            || self.export_watermark_edit.focused
            || self.export_output.any_focused()
            || self.meta_editor.any_focused()
            || self.albums.name_edit.focused
            || self.tool_presets.curve_name_edit.focused
            || self.settings_search.focused
            || self.settings_shortcut_filter.focused
            || self.workspace_any_text_focused()
            || self.studio.any_text_focused()
    }

    /// Clears focus on all active `TextEdit` fields and returns `true` if any field was focused.
    pub fn blur_all_text_inputs(&mut self) -> bool {
        let mut had_focus = false;
        let mut clear = |edit: &mut TextEdit| {
            if edit.focused {
                edit.focused = false;
                had_focus = true;
            }
        };
        clear(&mut self.command_palette.query_edit);
        clear(&mut self.browser_search_edit);
        clear(&mut self.style_name_edit);
        clear(&mut self.crop_ratio_edit);
        clear(&mut self.export_naming_edit);
        clear(&mut self.export_watermark_edit);
        clear(&mut self.albums.name_edit);
        clear(&mut self.tool_presets.curve_name_edit);
        clear(&mut self.settings_search);
        clear(&mut self.settings_shortcut_filter);
        clear(&mut self.workspace.panel_name_edit);
        clear(&mut self.studio.save_look_name_edit);
        if self.export_output.blur_all() {
            had_focus = true;
        }
        if self.meta_editor.blur_all() {
            had_focus = true;
        }
        if had_focus {
            self.bump_all_ui_revs();
        }
        had_focus
    }

    // -------------------------------------------------------------------------
    // Wave 1A: Subtree revision stamps, Rail Resize, Toasts, ⌘K Palette,
    // Hover Intent, Unified Pickers & Idle Memory Reclaim
    // -------------------------------------------------------------------------

    /// Advances all non-cursor UI subtree revisions so toolbar, inspector, filmstrip,
    /// and status bar regions stay fresh after recipe, photo, or workspace mutations.
    pub fn bump_all_ui_revs(&mut self) {
        self.ui_chrome_rev = self.ui_chrome_rev.wrapping_add(1);
        self.ui_inspector_rev = self.ui_inspector_rev.wrapping_add(1);
        self.ui_filmstrip_rev = self.ui_filmstrip_rev.wrapping_add(1);
        self.ui_status_rev = self.ui_status_rev.wrapping_add(1);
    }

    #[inline]
    pub fn bump_chrome_rev(&mut self) {
        self.ui_chrome_rev = self.ui_chrome_rev.wrapping_add(1);
    }

    #[inline]
    pub fn bump_inspector_rev(&mut self) {
        self.ui_inspector_rev = self.ui_inspector_rev.wrapping_add(1);
    }

    #[inline]
    pub fn bump_filmstrip_rev(&mut self) {
        self.ui_filmstrip_rev = self.ui_filmstrip_rev.wrapping_add(1);
    }

    #[inline]
    pub fn bump_status_rev(&mut self) {
        self.ui_status_rev = self.ui_status_rev.wrapping_add(1);
    }

    #[inline]
    pub fn bump_cursor_rev(&mut self) {
        self.ui_cursor_rev = self.ui_cursor_rev.wrapping_add(1);
    }

    fn hash_workspace_toolbar_state(&self, h: &mut DefaultHasher) {
        self.workspace.edit_mode.hash(h);
        self.workspace.layout_rev.hash(h);
        self.workspace.add_toolbar_picker_open.hash(h);
        if let Some(drag) = &self.workspace.drag
            && drag.target.is_toolbar()
        {
            true.hash(h);
            drag.target.hash(h);
            drag.current_index.hash(h);
            drag.active.hash(h);
            drag.visual_delta.to_bits().hash(h);
        } else {
            false.hash(h);
        }
        (if self.workspace.edit_mode {
            self.workspace.jiggle.tick
        } else {
            0
        })
        .hash(h);
    }

    fn hash_workspace_inspector_state(&self, h: &mut DefaultHasher) {
        self.workspace.edit_mode.hash(h);
        self.workspace.layout_rev.hash(h);
        self.workspace.config.inspector_side.hash(h);
        self.workspace.config.pin_histogram.hash(h);
        self.workspace.config.solo_mode.hash(h);
        self.resolved_active_panel_ref().hash(h);
        if let Some(ed) = &self.workspace.panel_editor {
            true.hash(h);
            ed.editing_id.hash(h);
            ed.icon.hash(h);
            hash_text_edit(&self.workspace.panel_name_edit, h);
        } else {
            false.hash(h);
        }
        self.workspace.add_tool_picker_open.hash(h);
        if let Some(drag) = &self.workspace.drag
            && !drag.target.is_toolbar()
        {
            true.hash(h);
            drag.target.hash(h);
            drag.current_index.hash(h);
            drag.active.hash(h);
            drag.visual_delta.to_bits().hash(h);
        } else {
            false.hash(h);
        }
        (if self.workspace.edit_mode {
            self.workspace.jiggle.tick
        } else {
            0
        })
        .hash(h);
    }

    /// Exact hash input for `rune::region_with("top-toolbar", ...)`.
    /// Deliberately excludes `ui_cursor_rev`, `cursor_readout`, and `camera.loupe_uv` so
    /// pointer movement across the photo canvas never rebuilds the titlebar toolbar.
    pub fn toolbar_region_key(&self, insets: ChromeInsets) -> u64 {
        let mut h = DefaultHasher::new();
        self.ui_chrome_rev.hash(&mut h);
        self.appearance.hash(&mut h);
        crate::tokens::last_resolved_dark().hash(&mut h);
        self.hash_workspace_toolbar_state(&mut h);
        insets.leading.to_bits().hash(&mut h);
        insets.trailing.to_bits().hash(&mut h);
        insets.height.to_bits().hash(&mut h);
        self.image_generation.hash(&mut h);
        self.active_display_name().hash(&mut h);
        self.is_dirty().hash(&mut h);
        self.camera.zoom.to_bits().hash(&mut h);
        self.camera.split_compare.hash(&mut h);
        self.camera.crop_mode.hash(&mut h);
        self.camera.loupe_enabled.hash(&mut h);
        self.camera.exposure_warning.hash(&mut h);
        self.camera.focus_mask.hash(&mut h);
        self.camera.soft_proof.is_active().hash(&mut h);
        self.compare_reference.is_some().hash(&mut h);
        std::mem::discriminant(&self.active_tool).hash(&mut h);
        self.show_filmstrip.hash(&mut h);
        self.recipe.preset_name.hash(&mut h);
        self.active_overlay_count().hash(&mut h);
        self.overlays_popover_open.hash(&mut h);
        self.overlays_popover_tab.hash(&mut h);
        self.show_grid_browser.hash(&mut h);
        self.is_mcp_running().hash(&mut h);
        self.show_settings.hash(&mut h);
        self.show_export.hash(&mut h);
        self.is_studio_mode().hash(&mut h);
        h.finish()
    }

    /// Exact hash input for `rune::region_with("status-bar", ...)`.
    /// Deliberately excludes `ui_cursor_rev`, `cursor_readout`, and `camera.loupe_uv`.
    pub fn status_region_key(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.ui_status_rev.hash(&mut h);
        self.appearance.hash(&mut h);
        crate::tokens::last_resolved_dark().hash(&mut h);
        self.image_generation.hash(&mut h);
        let [disp_w, disp_h] = self.active_display_dims();
        disp_w.hash(&mut h);
        disp_h.hash(&mut h);
        self.image.format_label.hash(&mut h);
        self.camera.zoom.to_bits().hash(&mut h);
        self.camera.rotation_deg.to_bits().hash(&mut h);
        self.status_message.hash(&mut h);
        std::mem::discriminant(&self.proof_margin).hash(&mut h);
        self.shortcuts.overrides.hash(&mut h);
        self.is_studio_mode().hash(&mut h);
        h.finish()
    }

    /// Exact hash input for `rune::region_with("filmstrip-bar", ...)`.
    /// Deliberately excludes `ui_cursor_rev`, `cursor_readout`, and `camera.loupe_uv`.
    pub fn filmstrip_region_key(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.ui_filmstrip_rev.hash(&mut h);
        self.appearance.hash(&mut h);
        crate::tokens::last_resolved_dark().hash(&mut h);
        self.filmstrip_h.to_bits().hash(&mut h);
        self.auto_advance.hash(&mut h);
        self.catalog.folder.hash(&mut h);
        self.catalog.active_index.hash(&mut h);
        std::mem::discriminant(&self.catalog.filter).hash(&mut h);
        if let CullFilter::MinRating(r) = self.catalog.filter {
            r.hash(&mut h);
        }
        self.catalog
            .color_tag_filter
            .as_ref()
            .map(std::mem::discriminant)
            .hash(&mut h);
        self.catalog.search_query.hash(&mut h);
        self.catalog
            .album_filter
            .as_ref()
            .map(|(label, members)| (label.as_str(), members.len()))
            .hash(&mut h);
        self.thumbnails.len().hash(&mut h);
        self.assist.enabled.hash(&mut h);
        self.assist.computing.hash(&mut h);
        self.assist.sort_by_sharpness.hash(&mut h);
        self.assist.generation.hash(&mut h);
        self.similar.enabled.hash(&mut h);
        self.similar.computing.hash(&mut h);
        self.similar.generation.hash(&mut h);
        self.similar.expanded.hash(&mut h);
        self.catalog.entries.len().hash(&mut h);
        for entry in &self.catalog.entries {
            entry.path.hash(&mut h);
            entry.meta.rating.hash(&mut h);
            std::mem::discriminant(&entry.meta.flag).hash(&mut h);
            std::mem::discriminant(&entry.effective_color_tag()).hash(&mut h);
            entry.meta.variant_count().hash(&mut h);
        }
        h.finish()
    }

    /// Hash input for the scrollable inspector controls (excluding `ui_cursor_rev` / `cursor_readout`).
    pub fn inspector_controls_region_key(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.ui_inspector_rev.hash(&mut h);
        self.appearance.hash(&mut h);
        crate::tokens::last_resolved_dark().hash(&mut h);
        self.hash_workspace_inspector_state(&mut h);
        self.inspector_w.to_bits().hash(&mut h);
        self.image_generation.hash(&mut h);
        self.active_tab.index().hash(&mut h);
        std::mem::discriminant(&self.curve_channel).hash(&mut h);
        std::mem::discriminant(&self.levels_channel).hash(&mut h);
        std::mem::discriminant(&self.color_balance_view).hash(&mut h);
        std::mem::discriminant(&self.color_editor_mode).hash(&mut h);
        self.selected_color_slice.hash(&mut h);
        self.dragging_curve_pt.hash(&mut h);
        self.selected_hsl_band.hash(&mut h);
        // Card & progressive disclosure booleans (may be toggled directly from widgets.rs)
        for flag in [
            self.studio_scope_open,
            self.base_open,
            self.wb_open,
            self.tone_open,
            self.levels_open,
            self.curve_open,
            self.color_balance_open,
            self.presence_open,
            self.bw_open,
            self.hsl_open,
            self.clarity_open,
            self.sharpen_open,
            self.nr_open,
            self.grain_open,
            self.vignette_open,
            self.crop_open,
            self.rotate_open,
            self.keystone_open,
            self.lens_open,
            self.grid_open,
            self.layers_open,
            self.masks_open,
            self.local_adj_open,
            self.heal_open,
            self.iptc_open,
            self.batch_rename_open,
            self.smart_albums_open,
            self.film_neg_open,
            self.profile_picker_open,
            self.base_advanced_open,
            self.wb_presets_open,
            self.tone_advanced_open,
            self.levels_advanced_open,
            self.film_neg_advanced_open,
            self.color_adv_range_open,
            self.skin_tone_advanced_open,
            self.bw_split_open,
            self.clarity_advanced_open,
            self.sharpen_advanced_open,
            self.nr_advanced_open,
            self.grain_advanced_open,
            self.vignette_advanced_open,
            self.crop_advanced_open,
            self.keystone_advanced_open,
            self.lens_advanced_open,
            self.layers_mask_actions_open,
            self.local_adj_advanced_open,
            self.heal_advanced_open,
            self.user_styles_advanced_open,
            self.clipboard_groups_open,
            self.clipboard_open,
            self.variants_open,
            self.styles_open,
            self.user_styles_open,
            self.probe_cmyk,
            self.stack_styles,
            self.normalize.open,
            self.ai_select_invert,
            self.ai_select_include_mode,
            self.camera.crop_mode,
        ] {
            flag.hash(&mut h);
        }
        self.active_picker_kind().hash(&mut h);
        std::mem::discriminant(&self.active_tool).hash(&mut h);
        self.active_layer_index.hash(&mut h);
        self.camera.view_color_range.hash(&mut h);
        self.camera.mask_overlay_mode.hash(&mut h);
        self.camera.soft_proof.is_active().hash(&mut h);
        self.camera.soft_proof.gamut_warning.hash(&mut h);
        self.pinned_readouts.len().hash(&mut h);
        self.style_strength.to_bits().hash(&mut h);
        self.brush_radius.to_bits().hash(&mut h);
        self.brush_hardness.to_bits().hash(&mut h);
        self.brush_opacity.to_bits().hash(&mut h);
        self.heal_radius.to_bits().hash(&mut h);
        self.heal_feather.to_bits().hash(&mut h);
        self.heal_opacity.to_bits().hash(&mut h);
        self.ai_select_points.len().hash(&mut h);
        self.ai_select_bbox.is_some().hash(&mut h);
        self.ai_segmenting_label.hash(&mut h);
        self.hovered_info.map(|t| t.title).hash(&mut h);
        self.masks_ui.hash_ui_state(&mut h);
        if let Some(st) = &self.last_ai_mask_status {
            true.hash(&mut h);
            std::mem::discriminant(&st.engine).hash(&mut h);
            st.backend_label.hash(&mut h);
            st.elapsed_ms.hash(&mut h);
            st.iou_score.map(f32::to_bits).hash(&mut h);
            st.instance_count.hash(&mut h);
            st.fallback_note.hash(&mut h);
        } else {
            false.hash(&mut h);
        }
        std::mem::discriminant(&self.ai_engine_summary.configured_engine).hash(&mut h);
        std::mem::discriminant(&self.ai_engine_summary.effective_auto_engine).hash(&mut h);
        std::mem::discriminant(&self.ai_engine_summary.effective_interactive_engine).hash(&mut h);
        self.ai_engine_summary.apple_vision_available.hash(&mut h);
        self.ai_engine_summary.apple_vision_label.hash(&mut h);
        self.ai_engine_summary.installed_models.len().hash(&mut h);
        self.catalog.entries.len().hash(&mut h);
        if self.active_panel_contains(darkrune_core::ToolCardId::HealClone) {
            self.dust_copy_targets_count().hash(&mut h);
        }
        self.normalize
            .target
            .map(|rgb| rgb.map(f32::to_bits))
            .hash(&mut h);
        self.catalog.has_clipboard().hash(&mut h);
        if self.active_panel_contains(darkrune_core::ToolCardId::AdjustmentsClipboard) {
            self.clipboard_groups.hash(&mut h);
        }
        self.compare_reference.is_some().hash(&mut h);
        self.user_styles.len().hash(&mut h);
        self.user_profiles.len().hash(&mut h);
        self.active_variant_count().hash(&mut h);
        self.active_variant_index().hash(&mut h);
        hash_text_edit(&self.style_name_edit, &mut h);
        hash_text_edit(&self.crop_ratio_edit, &mut h);
        self.tool_presets.curve_open.hash(&mut h);
        self.tool_presets.levels_open.hash(&mut h);
        self.tool_presets.user_curves.len().hash(&mut h);
        hash_text_edit(&self.tool_presets.curve_name_edit, &mut h);
        self.albums.hash_ui_state(&mut h);
        self.catalog
            .album_filter
            .as_ref()
            .map(|(l, m)| (l.as_str(), m.len()))
            .hash(&mut h);
        self.meta_editor.for_path.hash(&mut h);
        for field in &self.meta_editor.fields {
            hash_text_edit(field, &mut h);
        }
        hash_text_edit(&self.meta_editor.keyword_edit, &mut h);
        hash_text_edit(&self.meta_editor.rename_edit, &mut h);
        self.meta_editor.keywords.hash(&mut h);
        self.meta_editor.clipboard.is_some().hash(&mut h);
        self.meta_editor.write_xmp.hash(&mut h);
        self.meta_editor.status.hash(&mut h);
        self.meta_editor.rename_preview.hash(&mut h);
        self.catalog
            .active_meta()
            .map(|m| self.meta_editor.is_dirty(&m.iptc))
            .hash(&mut h);
        self.recipe.layers.len().hash(&mut h);
        self.recipe.creative_layers.len().hash(&mut h);
        self.recipe.look_seed.hash(&mut h);
        if let Some(ref meta) = self.recipe.active_look {
            true.hash(&mut h);
            meta.id.hash(&mut h);
            meta.name.hash(&mut h);
            meta.intensity.to_bits().hash(&mut h);
            meta.remixed_from.len().hash(&mut h);
            for p in &meta.remixed_from {
                p.hash(&mut h);
            }
            meta.edited.hash(&mut h);
            meta.macro_values.len().hash(&mut h);
            for (k, v) in &meta.macro_values {
                k.hash(&mut h);
                v.to_bits().hash(&mut h);
            }
        } else {
            false.hash(&mut h);
        }
        for cl in &self.recipe.creative_layers {
            cl.id.hash(&mut h);
            cl.name.hash(&mut h);
            cl.enabled.hash(&mut h);
            cl.opacity.to_bits().hash(&mut h);
            cl.fill_opacity.to_bits().hash(&mut h);
            cl.blend_mode.hash(&mut h);
            cl.seed.hash(&mut h);
            hash_creative_layer_kind(&cl.kind, &mut h);
            cl.masks.len().hash(&mut h);
            for mask in &cl.masks {
                hash_layer_mask_item(mask, &mut h);
            }
            cl.blend_if_underlying
                .map(|r| {
                    [
                        r.black_lo.to_bits(),
                        r.black_hi.to_bits(),
                        r.white_lo.to_bits(),
                        r.white_hi.to_bits(),
                    ]
                })
                .hash(&mut h);
        }
        self.studio.hash_ui_state(&mut h);
        self.recipe.heal_spots.len().hash(&mut h);
        self.recipe.camera_profile.hash(&mut h);
        self.recipe.preset_name.hash(&mut h);
        self.recipe.exposure.to_bits().hash(&mut h);
        self.recipe.temperature.to_bits().hash(&mut h);
        self.recipe.geometry.straighten_deg.to_bits().hash(&mut h);
        for v in self.recipe.geometry.crop {
            v.to_bits().hash(&mut h);
        }
        std::mem::discriminant(&self.recipe.geometry.aspect_preset).hash(&mut h);
        self.recipe
            .geometry
            .custom_ratio
            .map(f32::to_bits)
            .hash(&mut h);
        self.recipe.geometry.rotate_90.hash(&mut h);
        self.recipe.geometry.flip_h.hash(&mut h);
        self.recipe.geometry.flip_v.hash(&mut h);
        std::mem::discriminant(&self.recipe.geometry.grid).hash(&mut h);
        self.recipe.geometry.grid_orientation.hash(&mut h);
        if self.curve_open && self.active_panel_contains(darkrune_core::ToolCardId::ToneCurve) {
            self.cursor_readout
                .map(|c| (self.curve_channel.probe_tone(&c) * 255.0).round() as u8)
                .hash(&mut h);
        }
        h.finish()
    }

    /// Region cache key for `develop-inspector` reusing a precomputed `controls_key`.
    ///
    /// In Studio mode, `studio_mini_histogram` and `look_dna_card` do not display cursor RGB
    /// probe values or pinned readouts, so hover movement over the canvas does ZERO Studio
    /// inspector widget tree rebuilds.
    pub fn inspector_region_key_with(&self, controls_key: u64) -> u64 {
        let mut h = DefaultHasher::new();
        controls_key.hash(&mut h);
        self.camera.exposure_warning.hash(&mut h);
        self.hovered_info.map(|t| t.title).hash(&mut h);
        if !self.is_studio_mode() {
            self.ui_cursor_rev.hash(&mut h);
            self.cursor_readout.map(|c| c.rgb8).hash(&mut h);
            self.pinned_readouts.len().hash(&mut h);
            for pin in &self.pinned_readouts {
                for v in [
                    pin.source_uv[0],
                    pin.source_uv[1],
                    pin.slot_uv[0],
                    pin.slot_uv[1],
                ] {
                    v.to_bits().hash(&mut h);
                }
            }
        }
        h.finish()
    }

    #[cfg(test)]
    pub fn inspector_region_key(&self) -> u64 {
        self.inspector_region_key_with(self.inspector_controls_region_key())
    }

    /// Starts resizing the right inspector rail from its left divider handle.
    #[cfg(test)]
    pub fn start_inspector_resize(&mut self) {
        self.rail_resize = RailResizeState::Inspector {
            start_w: self.inspector_w,
        };
    }

    /// Updates `inspector_w` from cumulative horizontal drag delta.
    /// Left-docked inspector widens when dragging right (`+delta_x`);
    /// Right-docked inspector widens when dragging left (`-delta_x`).
    #[cfg(test)]
    pub fn drag_inspector_resize(&mut self, delta_x: f32) {
        if let RailResizeState::Inspector { start_w } = self.rail_resize {
            let raw = match self.workspace.config.inspector_side {
                darkrune_core::InspectorSide::Left => start_w + delta_x,
                darkrune_core::InspectorSide::Right => start_w - delta_x,
            };
            let next = raw.clamp(
                crate::tokens::size::INSPECTOR_MIN_W,
                crate::tokens::size::INSPECTOR_MAX_W,
            );
            if (next - self.inspector_w).abs() > 0.25 {
                self.inspector_w = next;
                self.inspector_live_w.set(next);
                self.bump_inspector_rev();
            }
        }
    }

    /// Starts resizing the bottom filmstrip rail from its top divider handle.
    #[cfg(test)]
    pub fn start_filmstrip_resize(&mut self) {
        self.rail_resize = RailResizeState::Filmstrip {
            start_h: self.filmstrip_h,
        };
    }

    /// Updates `filmstrip_h` from cumulative vertical drag delta (dragging up tallens filmstrip).
    #[cfg(test)]
    pub fn drag_filmstrip_resize(&mut self, delta_y: f32) {
        if let RailResizeState::Filmstrip { start_h } = self.rail_resize {
            let next = (start_h - delta_y).clamp(
                crate::tokens::size::FILMSTRIP_MIN_H,
                crate::tokens::size::FILMSTRIP_MAX_H,
            );
            if (next - self.filmstrip_h).abs() > 0.25 {
                self.filmstrip_h = next;
                self.filmstrip_live_h.set(next);
                self.bump_filmstrip_rev();
            }
        }
    }

    /// Commits the active rail resize gesture.
    #[cfg(test)]
    pub fn end_rail_resize(&mut self) {
        self.rail_resize = RailResizeState::Idle;
        self.inspector_split_drag
            .set(rune_kit::headless::split_drag::SplitDragState::Idle);
        self.filmstrip_split_drag
            .set(rune_kit::headless::split_drag::SplitDragState::Idle);
    }

    /// Cancels an active rail resize gesture and restores the rail's starting dimension.
    pub fn cancel_rail_resize(&mut self) {
        self.inspector_split_drag
            .set(rune_kit::headless::split_drag::SplitDragState::Idle);
        self.filmstrip_split_drag
            .set(rune_kit::headless::split_drag::SplitDragState::Idle);
        match self.rail_resize {
            RailResizeState::Idle => {}
            RailResizeState::Inspector { start_w } => {
                let clamped = start_w.clamp(
                    crate::tokens::size::INSPECTOR_MIN_W,
                    crate::tokens::size::INSPECTOR_MAX_W,
                );
                self.inspector_w = clamped;
                self.inspector_live_w.set(clamped);
                self.rail_resize = RailResizeState::Idle;
                self.bump_inspector_rev();
            }
            RailResizeState::Filmstrip { start_h } => {
                let clamped = start_h.clamp(
                    crate::tokens::size::FILMSTRIP_MIN_H,
                    crate::tokens::size::FILMSTRIP_MAX_H,
                );
                self.filmstrip_h = clamped;
                self.filmstrip_live_h.set(clamped);
                self.rail_resize = RailResizeState::Idle;
                self.bump_filmstrip_rev();
            }
        }
    }

    /// Resets workspace panel dimensions, visibility, dock side, cards, custom panels & toolbar
    /// to Studio Airy defaults.
    pub fn reset_workspace_layout(&mut self) {
        self.inspector_w = crate::tokens::size::INSPECTOR_W;
        self.filmstrip_h = crate::tokens::size::FILMSTRIP_H;
        self.inspector_live_w.set(crate::tokens::size::INSPECTOR_W);
        self.filmstrip_live_h.set(crate::tokens::size::FILMSTRIP_H);
        self.rail_resize = RailResizeState::Idle;
        self.show_inspector = true;
        self.show_filmstrip = false;
        self.workspace.config = darkrune_core::WorkspaceLayoutConfig::default();
        self.workspace.drag = None;
        self.workspace.add_tool_picker_open = false;
        self.workspace.add_toolbar_picker_open = false;
        self.workspace.panel_editor = None;
        self.workspace.panel_name_edit.focused = false;
        self.workspace.active_panel =
            crate::workspace_state::ActiveInspectorPanel::BuiltIn(self.active_tab);
        self.workspace.item_rects.borrow_mut().clear();
        self.workspace.layout_rev = self.workspace.layout_rev.wrapping_add(1);
        self.status_message = Some("Reset workspace layout to Studio Airy defaults".to_owned());
        self.bump_all_ui_revs();
    }

    /// Appends a toast notification to the floating bottom-right stack (bounded to `MAX_VISIBLE_TOASTS`).
    pub fn push_toast(
        &mut self,
        title: impl Into<String>,
        detail: Option<String>,
        tone: ToastTone,
        action: Option<(String, ToastAction)>,
    ) -> u64 {
        let id = self.toast_next_id;
        self.toast_next_id = self.toast_next_id.wrapping_add(1).max(1);
        self.toasts.push(ToastItem {
            id,
            title: title.into(),
            detail,
            tone,
            action,
            created_at: Instant::now(),
        });
        while self.toasts.len() > MAX_VISIBLE_TOASTS {
            self.toasts.remove(0);
        }
        id
    }

    /// Dismisses a toast by its unique ID. Returns `true` if a toast was removed.
    pub fn dismiss_toast(&mut self, id: u64) -> bool {
        let before = self.toasts.len();
        self.toasts.retain(|t| t.id != id);
        self.toasts.len() != before
    }

    fn toast_ttl(tone: ToastTone) -> Duration {
        match tone {
            ToastTone::Info | ToastTone::Success => Duration::from_millis(5500),
            ToastTone::Warning | ToastTone::Error => Duration::from_millis(8500),
        }
    }

    /// Returns the shortest remaining lifetime across active toasts (`Duration::ZERO` if expired).
    pub fn next_toast_expiry_delay(&self, now: Instant) -> Option<Duration> {
        self.toasts
            .iter()
            .map(|t| {
                Self::toast_ttl(t.tone).saturating_sub(now.saturating_duration_since(t.created_at))
            })
            .min()
    }

    pub(crate) fn next_toast_expiry_instant(&self) -> Option<Instant> {
        self.toasts
            .iter()
            .map(|t| t.created_at + Self::toast_ttl(t.tone))
            .min()
    }

    /// Schedules a Rune poll wakeup at the earliest active toast expiry so toasts auto-dismiss
    /// cleanly even while the user is completely idle.
    pub fn schedule_toast_wakeup(&self, tx: &mut Tx) {
        if let Some(delay) = self.next_toast_expiry_delay(Instant::now()) {
            tx.wake_after_key(crate::power::WAKE_TOAST, delay);
        }
    }

    /// Prunes toasts older than their severity TTL (`5.5s` info/success, `8.5s` warning/error).
    pub fn prune_expired_toasts(&mut self) -> bool {
        self.prune_expired_toasts_at(Instant::now())
    }

    /// Deterministic clock variant of [`Self::prune_expired_toasts`] for unit testing.
    pub fn prune_expired_toasts_at(&mut self, now: Instant) -> bool {
        let before = self.toasts.len();
        self.toasts
            .retain(|t| now.saturating_duration_since(t.created_at) < Self::toast_ttl(t.tone));
        self.toasts.len() != before
    }

    /// Executes a toast's action button (`Reveal in Finder` / `Undo`) and dismisses the toast.
    pub fn run_toast_action_tx(&mut self, id: u64, tx: &mut Tx) {
        let action = self
            .toasts
            .iter()
            .find(|t| t.id == id)
            .and_then(|t| t.action.as_ref().map(|(_, a)| a.clone()));
        self.dismiss_toast(id);
        match action {
            Some(ToastAction::RevealPath(path)) => {
                Self::reveal_path_in_file_manager(&path);
            }
            Some(ToastAction::Undo) => {
                self.undo_tx(tx);
            }
            None => {}
        }
    }

    /// Reveals `path` in macOS Finder (or OS file manager on Linux/Windows).
    pub fn reveal_path_in_file_manager(path: &Path) {
        #[cfg(target_os = "macos")]
        {
            let mut cmd = Command::new("open");
            if !path.is_dir() {
                cmd.arg("-R");
            }
            let _ = cmd.arg(path).spawn();
        }
        #[cfg(target_os = "linux")]
        {
            let target = if path.is_dir() {
                path
            } else {
                path.parent().unwrap_or(path)
            };
            let _ = Command::new("xdg-open").arg(target).spawn();
        }
        #[cfg(target_os = "windows")]
        {
            let _ = Command::new("explorer").arg(path).spawn();
        }
    }

    /// Opens the `⌘K` Command Palette with a clean search query.
    pub fn open_command_palette(&mut self) {
        self.command_palette.open = true;
        self.command_palette.query_edit.clear();
        self.command_palette.selected = 0;
        self.overlays_popover_open = false;
        self.dismiss_hovered_info();
    }

    /// Opens the `⌘K` Command Palette and focuses its search field immediately.
    pub fn open_command_palette_tx(&mut self, tx: &mut Tx) {
        self.open_command_palette();
        tx.focus("command-palette-input", false);
    }

    /// Closes the `⌘K` Command Palette.
    pub fn close_command_palette(&mut self) {
        self.command_palette.open = false;
        self.command_palette.query_edit.clear();
        self.command_palette.query_edit.focused = false;
        self.command_palette.selected = 0;
    }

    /// Executes a `⌘K` Command Palette entry by its canonical command ID.
    pub fn execute_command_palette_item(&mut self, item_id: &str, tx: Option<&mut Tx>) -> bool {
        let ran = crate::command_palette::execute_command(self, item_id, tx);
        self.close_command_palette();
        if ran {
            self.bump_all_ui_revs();
        }
        ran
    }

    /// Records the start of hovering a Tier 2 `ⓘ` badge (for 180ms hover-intent gating).
    pub fn begin_hover_intent(&mut self, tip: InfoTip, now: Instant) {
        let same_tip = self.hovered_info == Some(tip);
        self.hovered_info = Some(tip);
        if !same_tip {
            self.hover_intent.hovered_info_since = Some(now);
            self.hover_intent.hover_info_ready = false;
        }
    }

    /// Advances hover-intent readiness once `HOVER_INTENT_DELAY_MS` has elapsed.
    pub fn poll_hover_intent(&mut self, now: Instant) -> bool {
        if self.hovered_info.is_none() {
            self.hover_intent = HoverIntentState::default();
            return false;
        }
        if self.hover_intent.hover_info_ready {
            return false;
        }
        if let Some(since) = self.hover_intent.hovered_info_since
            && now.saturating_duration_since(since) >= Duration::from_millis(HOVER_INTENT_DELAY_MS)
        {
            self.hover_intent.hover_info_ready = true;
            return true;
        }
        false
    }

    /// Resets hover-intent timing state.
    pub fn clear_hover_intent(&mut self) {
        self.hover_intent = HoverIntentState::default();
    }

    /// Idle memory reclaim hook (`App::on_rest`): trims non-adjacent frames from
    /// `prefetch_cache` (retaining only active ± 1 neighbors within `MAX_PREFETCH_CACHE_ENTRIES`
    /// and `MAX_PREFETCH_CACHE_BYTES`), evicts idle ONNX SAM sessions, and prunes expired toasts.
    /// Returns `true` only when visible UI state changed.
    pub fn on_rest_reclaim(&mut self) -> bool {
        let keep: HashSet<PathBuf> = self
            .catalog
            .neighbor_paths()
            .into_iter()
            .take(MAX_PREFETCH_CACHE_ENTRIES)
            .collect();

        let mut evicted: Vec<Arc<LinearImage>> = Vec::new();
        if let Ok(mut cache) = self.prefetch_cache.lock() {
            let stale: Vec<PathBuf> = cache
                .keys()
                .filter(|path| !keep.contains(*path))
                .cloned()
                .collect();
            for path in stale {
                if let Some(removed) = cache.remove(&path) {
                    evicted.push(removed);
                }
            }
            let mut total_bytes: usize = cache.values().map(|img| linear_image_bytes(img)).sum();
            while total_bytes > MAX_PREFETCH_CACHE_BYTES && !cache.is_empty() {
                if let Some(victim) = cache.keys().next().cloned() {
                    if let Some(removed) = cache.remove(&victim) {
                        total_bytes = total_bytes.saturating_sub(linear_image_bytes(&removed));
                        evicted.push(removed);
                    }
                } else {
                    break;
                }
            }
            if let Ok(mut modes) = self.prefetch_modes.lock() {
                modes.retain(|path, _| cache.contains_key(path));
            }
        }
        if !evicted.is_empty() {
            crate::drop_off_ui::drop_off_ui(evicted);
        }

        // Flush macOS CoreImage compiled/intermediate caches during genuine idle rests rather
        // than per-decode (avoids kernel recompiles during prefetch/promotion/export).
        darkrune_decode::raw::clear_core_image_caches();

        // Only evict ONNX Runtime SAM sessions after prolonged idle (`>= 120s`) when AI Select
        // is not active and no segmentation is running, so pausing 10s while refining a mask
        // never triggers a costly model reload + re-encode on the next click.
        if self.active_tool != CanvasTool::AiSelect
            && self.ai_segmenting_label.is_none()
            && self
                .last_ai_select_used
                .is_some_and(|t| t.elapsed() >= SAM_IDLE_EVICT_AFTER)
        {
            evict_session_cache();
            self.last_ai_select_used = None;
        }

        self.prune_expired_toasts()
    }

    /// Returns the currently armed eyedropper / canvas picker, if any.
    pub fn active_picker_kind(&self) -> Option<ActivePickerKind> {
        if self.wb_eyedropper_active {
            return Some(ActivePickerKind::WhiteBalance);
        }
        if self.film_base_picker_active {
            return Some(ActivePickerKind::FilmBase);
        }
        if self.color_slice_picker_active {
            return Some(ActivePickerKind::ColorSlice);
        }
        if self.skin_picker_active {
            return Some(ActivePickerKind::SkinTone);
        }
        if self.readout_picker_active {
            return Some(ActivePickerKind::ColorReadout);
        }
        if let Some(white) = self.smart.levels_picker {
            return Some(if white {
                ActivePickerKind::LevelsWhite
            } else {
                ActivePickerKind::LevelsBlack
            });
        }
        if let Some(norm) = self.normalize.picker {
            return Some(match norm {
                crate::normalize_ui::NormalizePick::Source => ActivePickerKind::NormalizeSource,
                crate::normalize_ui::NormalizePick::Target => ActivePickerKind::NormalizeTarget,
            });
        }
        if self.pickers.armed.is_some() {
            return Some(ActivePickerKind::CurvePoint);
        }
        None
    }

    /// Disarms every canvas eyedropper / picker cleanly so no two pickers can conflict.
    pub fn clear_all_pickers(&mut self) {
        self.wb_eyedropper_active = false;
        self.film_base_picker_active = false;
        self.color_slice_picker_active = false;
        self.skin_picker_active = false;
        self.readout_picker_active = false;
        self.smart.levels_picker = None;
        self.normalize.picker = None;
        self.pickers.armed = None;
    }

    /// Clears any active or pending `ⓘ` hover info popover and refreshes inspector badge styling.
    pub fn dismiss_hovered_info(&mut self) {
        let had_any = self.hovered_info.is_some()
            || self.hover_intent.hovered_info_since.is_some()
            || self.hover_intent.hover_info_ready;
        self.hovered_info = None;
        self.clear_hover_intent();
        if had_any {
            self.bump_inspector_rev();
        }
    }

    /// Toggles the develop inspector panel and dismisses any anchored `ⓘ` popover.
    pub fn toggle_inspector(&mut self) {
        self.show_inspector = !self.show_inspector;
        if !self.show_inspector {
            self.exit_workspace_edit_mode_silent();
        }
        self.dismiss_hovered_info();
        self.bump_chrome_rev();
    }

    pub fn set_show_export_tx(&mut self, show: bool, tx: &mut Tx) {
        self.show_export = show;
        self.overlays_popover_open = false;
        self.dismiss_hovered_info();
        if show {
            self.show_settings = false;
            self.exit_workspace_edit_mode_silent();
        }
        self.sync_window_state(tx);
    }

    /// Sets the transient Tier 2 hover `ⓘ` info popover without dirtying recipe or undo history.
    pub fn set_hovered_info(&mut self, tip: InfoTip) {
        self.hovered_info = Some(tip);
        self.hover_intent.hovered_info_since = Some(Instant::now());
        self.hover_intent.hover_info_ready = true;
    }

    /// Clears the transient hover `ⓘ` info popover only if it still matches `title`.
    pub fn clear_hovered_info(&mut self, title: &'static str) {
        if self.hovered_info.is_some_and(|t| t.title == title) {
            self.hovered_info = None;
            self.clear_hover_intent();
        }
    }

    /// Toggles the Concept A titlebar `Overlays ▾` floating diagnostic popover.
    pub fn toggle_overlays_popover(&mut self) {
        self.overlays_popover_open = !self.overlays_popover_open;
        if self.overlays_popover_open {
            self.dismiss_hovered_info();
        }
    }

    /// Counts currently active diagnostic / guide overlays for the titlebar `Overlays ▾` indicator.
    pub fn active_overlay_count(&self) -> usize {
        usize::from(self.camera.exposure_warning)
            + usize::from(self.camera.focus_mask)
            + usize::from(self.camera.mask_overlay_mode != 0)
            + usize::from(self.camera.loupe_enabled)
            + usize::from(self.camera.soft_proof.is_active())
            + usize::from(
                (self.camera.crop_mode || self.camera.grid_overlay_always)
                    && self.recipe.geometry.grid != darkrune_core::CompositionGrid::None,
            )
    }

    pub fn toggle_grid_browser_tx(&mut self, tx: &mut Tx) {
        self.show_grid_browser = !self.show_grid_browser;
        self.overlays_popover_open = false;
        self.dismiss_hovered_info();
        if self.show_grid_browser {
            self.exit_workspace_edit_mode_silent();
            self.camera.crop_mode = false;
            self.camera.loupe_enabled = false;
            self.clear_all_pickers();
            self.status_message =
                Some("Grid Browser — click to select, press G for Viewer".to_owned());
        } else {
            self.status_message = Some("Single-Frame Viewer".to_owned());
        }
        self.bump_all_ui_revs();
        self.sync_window_state(tx);
        crate::browser::reveal_active_photo_tx(self, tx);
    }

    pub fn is_mcp_running(&self) -> bool {
        self.mcp_server.is_some()
    }

    /// Keeps the lock-protected MCP snapshot in sync with the active canvas without blocking UI.
    pub fn sync_mcp_canvas_snapshot(&self) {
        if let Ok(mut snap) = self.mcp_shared_canvas.lock() {
            snap.display_name = self.active_display_name().to_owned();
            snap.source_path = self.image.source_path.clone();
            snap.image = self.image.clone();
            snap.is_working_proxy = self.active_image_is_working_proxy;
            snap.native_dims = self.active_image_native_dims.map(|[w, h]| (w, h));
            snap.recipe = self.recipe.clone();
            snap.rating = self.catalog.active_meta().map_or(0, |m| m.rating);
            snap.flag = self
                .catalog
                .active_meta()
                .map_or(CullFlag::None, |m| m.flag);
            snap.color_tag = self
                .catalog
                .active_entry()
                .map_or(ColorTag::None, |e| e.effective_color_tag());
            snap.demo_mode = self.demo_mode;
            snap.folder = self.catalog.folder.clone();
            snap.catalog_len = self.catalog.len();
        }
    }

    /// Starts the embedded Streamable HTTP MCP server if persisted settings have `enabled: true`.
    pub fn init_mcp_if_enabled(&mut self) {
        if self.mcp_settings.enabled && self.mcp_server.is_none() {
            self.start_mcp_server();
        }
    }

    pub(crate) fn start_mcp_server(&mut self) {
        let Some(handle) = self.app_handle.clone() else {
            self.mcp_error = Some("AppHandle unavailable in headless mode".to_owned());
            return;
        };
        self.sync_mcp_canvas_snapshot();
        self.mcp_allow_live
            .store(self.mcp_settings.allow_live_canvas_edits, Ordering::SeqCst);
        let bridge = Arc::new(GuiMcpBridge {
            handle,
            shared_canvas: self.mcp_shared_canvas.clone(),
            allow_live_edits: self.mcp_allow_live.clone(),
        });
        let service = Arc::new(McpService::new(bridge));
        match LocalMcpServer::start(self.mcp_settings.port, service) {
            Ok(server) => {
                self.mcp_error = None;
                let url = server.endpoint_url();
                self.mcp_server = Some(server);
                self.status_message = Some(format!("Local MCP running at {url}"));
            }
            Err(err) => {
                self.mcp_server = None;
                self.mcp_error = Some(err.clone());
                self.status_message = Some(format!("MCP failed to start: {err}"));
            }
        }
    }

    pub(crate) fn stop_mcp_server(&mut self) {
        if let Some(mut srv) = self.mcp_server.take() {
            srv.stop();
        }
        self.mcp_error = None;
        self.status_message = Some("Local MCP server stopped".to_owned());
    }

    pub fn set_show_settings_tx(&mut self, show: bool, tx: &mut Tx) {
        self.show_settings = show;
        self.overlays_popover_open = false;
        self.dismiss_hovered_info();
        if show {
            self.show_export = false;
            self.exit_workspace_edit_mode_silent();
            self.refresh_ai_models();
        } else {
            self.recording_shortcut = None;
            self.recording_shortcut_error = None;
        }
        self.mcp_copied_tag = None;
        self.sync_window_state(tx);
    }

    /// Jumps straight from Layers / darkroom workspace into `Settings → AI Models`.
    pub fn open_ai_models_settings_tx(&mut self, tx: &mut Tx) {
        self.settings_section = SettingsSection::AiModels;
        self.refresh_ai_models();
        self.set_show_settings_tx(true, tx);
    }

    /// Reloads AI segmentation config, disk install statuses, license toggles, and engine summary.
    pub fn refresh_ai_models(&mut self) {
        self.ai_model_config = load_ai_model_config().unwrap_or_default();
        self.ai_model_statuses = list_model_statuses();
        self.ai_engine_summary = active_engine_summary();
        for id in ModelId::ALL {
            let entry = self.ai_license_toggles.entry(id).or_insert(false);
            if self.ai_model_config.is_license_accepted(id) {
                *entry = true;
            }
        }
    }

    pub fn refresh_ai_models_tx(&mut self, tx: &mut Tx) {
        self.refresh_ai_models();
        self.status_message = Some("Refreshed AI segmentation models".to_owned());
        self.sync_window_state(tx);
    }

    /// Selects and atomically persists the active segmentation engine (`ai_models.json`),
    /// merging against on-disk config under a lock so CLI/MCP changes are never clobbered.
    pub fn set_ai_engine(&mut self, engine: SegmentationEngine) -> Result<(), String> {
        let updated = update_ai_model_config(|cfg| {
            cfg.active_engine = engine;
        })
        .map_err(|e| e.to_string())?;
        self.ai_model_config = updated;
        self.ai_model_statuses = list_model_statuses();
        self.ai_engine_summary = active_engine_summary();
        self.status_message = Some(format!(
            "AI Segmentation Engine: {} ({})",
            engine.display_name(),
            self.ai_effective_engine_readout()
        ));
        Ok(())
    }

    pub fn set_ai_engine_tx(&mut self, engine: SegmentationEngine, tx: &mut Tx) {
        if let Err(err) = self.set_ai_engine(engine) {
            self.status_message = Some(format!("Failed to save AI model config: {err}"));
        }
        self.sync_window_state(tx);
    }

    /// Human-readable effective engine summary shown in `Settings → AI Models`.
    pub fn ai_effective_engine_readout(&self) -> String {
        let subj = match self.ai_engine_summary.effective_auto_engine {
            SegmentationEngine::AppleVision => "Apple Vision ANE",
            SegmentationEngine::Sam3Tracker => "SAM 3",
            SegmentationEngine::Sam21Tiny => "SAM 2.1",
            SegmentationEngine::Heuristic => "Heuristic",
            SegmentationEngine::Auto => "Auto",
        };
        let inter = match self.ai_engine_summary.effective_interactive_engine {
            SegmentationEngine::AppleVision => "Apple Vision ANE",
            SegmentationEngine::Sam3Tracker => "SAM 3",
            SegmentationEngine::Sam21Tiny => "SAM 2.1",
            SegmentationEngine::Heuristic => "Heuristic",
            SegmentationEngine::Auto => "Auto",
        };
        format!("Subject: {subj} · Interactive: {inter}")
    }

    pub fn is_ai_license_checked(&self, id: ModelId) -> bool {
        !id.spec().requires_license_acceptance
            || self.ai_model_config.is_license_accepted(id)
            || self.ai_license_toggles.get(&id).copied().unwrap_or(false)
    }

    pub fn toggle_ai_license_acceptance(&mut self, id: ModelId) {
        let next = !self.ai_license_toggles.get(&id).copied().unwrap_or(false);
        self.ai_license_toggles.insert(id, next);
        // If user accepts a SAM 3 license, mark both SAM 3 variants toggled so UI stays cohesive.
        if id.is_sam3() {
            self.ai_license_toggles
                .insert(ModelId::Sam3TrackerQ4f16, next);
            self.ai_license_toggles
                .insert(ModelId::Sam3TrackerFp16, next);
        }
    }

    /// Returns a snapshot of the current download job for `id`, if any.
    pub fn model_download_job(&self, id: ModelId) -> Option<ModelDownloadJob> {
        let job_arc = self
            .ai_download_jobs
            .jobs
            .lock()
            .ok()
            .and_then(|map| map.get(&id).cloned())?;
        job_arc.lock().ok().map(|j| j.clone())
    }

    /// Starts a background download for `id` using `download_model` with live progress & cancel.
    pub fn start_model_download(&mut self, id: ModelId) -> Result<(), String> {
        let spec = id.spec();
        let accepted = self.is_ai_license_checked(id);
        if spec.requires_license_acceptance && !accepted {
            let msg = format!(
                "Accept the {} before downloading {}",
                spec.license, spec.display_name
            );
            let job = Arc::new(Mutex::new(ModelDownloadJob::with_phase(
                ModelDownloadPhase::Error(msg.clone()),
            )));
            if let Ok(mut map) = self.ai_download_jobs.jobs.lock() {
                map.insert(id, job);
            }
            self.status_message = Some(msg.clone());
            return Err(msg);
        }

        if let Some(existing) = self.model_download_job(id)
            && existing.is_active()
        {
            return Ok(());
        }

        let initial_job = ModelDownloadJob::with_phase(ModelDownloadPhase::Downloading {
            fraction: 0.0,
            file_index: 0,
            total_files: spec.files.len(),
            file_name: spec
                .files
                .first()
                .map(|f| f.filename.to_owned())
                .unwrap_or_default(),
            bytes_downloaded: 0,
            total_bytes: spec.approx_bytes,
            status: format!("Starting {}…", spec.display_name),
        });
        let cancel = initial_job.cancel.clone();
        let job = Arc::new(Mutex::new(initial_job));
        if let Ok(mut map) = self.ai_download_jobs.jobs.lock() {
            map.insert(id, job.clone());
        }
        self.status_message = Some(format!("Downloading {}…", spec.display_name));

        let app_handle = self.app_handle.clone();
        std::thread::spawn(move || {
            let progress_job = job.clone();
            let progress_handle = app_handle.clone();
            let result = download_model(id, accepted, Some(cancel), move |progress| {
                if let Ok(mut guard) = progress_job.lock() {
                    guard.apply_progress(progress);
                }
                if let Some(ref handle) = progress_handle {
                    handle.update_if(|s, _| {
                        s.ai_download_revision = s.ai_download_revision.saturating_add(1);
                        true
                    });
                }
            });

            let final_status_msg = match result {
                Ok(_status) => {
                    if let Ok(mut guard) = job.lock() {
                        guard.phase = ModelDownloadPhase::Completed;
                    }
                    format!(
                        "Installed {} — ready for Smart Selection",
                        spec.display_name
                    )
                }
                Err(darkrune_decode::ModelError::Cancelled(_)) => {
                    if let Ok(mut guard) = job.lock() {
                        guard.phase = ModelDownloadPhase::Cancelled;
                    }
                    format!("Cancelled download of {}", spec.display_name)
                }
                Err(err) => {
                    let msg = err.to_string();
                    if let Ok(mut guard) = job.lock() {
                        guard.phase = ModelDownloadPhase::Error(msg.clone());
                    }
                    format!("Download failed for {}: {msg}", spec.display_name)
                }
            };

            if let Some(handle) = app_handle {
                handle.update_if(move |s, _| {
                    s.ai_download_revision = s.ai_download_revision.saturating_add(1);
                    let completed = matches!(
                        s.model_download_job(id).map(|j| j.phase),
                        Some(ModelDownloadPhase::Completed)
                    );
                    if id.is_sam3() && completed {
                        s.persist_preferred_sam3_variant(id);
                    } else {
                        s.refresh_ai_models();
                    }
                    s.status_message = Some(final_status_msg);
                    true
                });
            }
        });

        Ok(())
    }

    /// Reloads `ai_models.json` from disk under a lock (preserving any `accepted_licenses` written
    /// by `download_model` / `setup_model_from_local_dir`), updates `preferred_sam3_variant`, and saves.
    fn persist_preferred_sam3_variant_at(&mut self, config_path: &Path, id: ModelId) {
        if !id.is_sam3() {
            return;
        }
        if let Ok(fresh) = update_ai_model_config_at(config_path, |cfg| {
            cfg.preferred_sam3_variant = id;
        }) {
            self.ai_model_config = fresh;
        }
    }

    fn persist_preferred_sam3_variant(&mut self, id: ModelId) {
        let path = darkrune_core::ai_model_config_path();
        self.persist_preferred_sam3_variant_at(&path, id);
        self.refresh_ai_models();
    }

    /// Signals cancellation on every active background ONNX model download job (called on Drop/close).
    pub fn cancel_all_model_downloads(&self) {
        self.ai_download_jobs.cancel_all();
    }

    pub fn start_model_download_tx(&mut self, id: ModelId, tx: &mut Tx) {
        let _ = self.start_model_download(id);
        self.sync_window_state(tx);
    }

    /// Cancels an active download job for `id` via its shared `AtomicBool`.
    pub fn cancel_model_download(&mut self, id: ModelId) -> bool {
        let job_arc = self
            .ai_download_jobs
            .jobs
            .lock()
            .ok()
            .and_then(|map| map.get(&id).cloned());
        if let Some(job_arc) = job_arc
            && let Ok(job) = job_arc.lock()
        {
            job.request_cancel();
            self.status_message = Some(format!("Cancelling {} download…", id.display_name()));
            return true;
        }
        false
    }

    pub fn cancel_model_download_tx(&mut self, id: ModelId, tx: &mut Tx) {
        self.cancel_model_download(id);
        self.sync_window_state(tx);
    }

    /// Installs model `id` offline from a local directory using `setup_model_from_local_dir`.
    pub fn import_model_from_local_dir(&mut self, id: ModelId, dir: &Path) -> Result<(), String> {
        let accepted = self.is_ai_license_checked(id);
        match setup_model_from_local_dir(id, dir, accepted) {
            Ok(_) => {
                if let Ok(mut map) = self.ai_download_jobs.jobs.lock() {
                    map.remove(&id);
                }
                if id.is_sam3() {
                    self.persist_preferred_sam3_variant(id);
                } else {
                    self.refresh_ai_models();
                }
                self.status_message = Some(format!(
                    "Imported {} from {}",
                    id.display_name(),
                    dir.display()
                ));
                Ok(())
            }
            Err(err) => {
                let msg = err.to_string();
                let job = Arc::new(Mutex::new(ModelDownloadJob::with_phase(
                    ModelDownloadPhase::Error(msg.clone()),
                )));
                if let Ok(mut map) = self.ai_download_jobs.jobs.lock() {
                    map.insert(id, job);
                }
                self.status_message = Some(format!("Import failed: {msg}"));
                Err(msg)
            }
        }
    }

    pub fn import_model_from_local_dir_tx(&mut self, id: ModelId, dir: PathBuf, tx: &mut Tx) {
        if let Some(handle) = self.app_handle.clone() {
            let spec = id.spec();
            let accepted = self.is_ai_license_checked(id);
            if spec.requires_license_acceptance && !accepted {
                let _ = self.import_model_from_local_dir(id, &dir);
                self.sync_window_state(tx);
                return;
            }
            let job = Arc::new(Mutex::new(ModelDownloadJob::with_phase(
                ModelDownloadPhase::Downloading {
                    fraction: 0.25,
                    file_index: 0,
                    total_files: spec.files.len(),
                    file_name: "Copying local weights…".to_owned(),
                    bytes_downloaded: 0,
                    total_bytes: spec.approx_bytes,
                    status: format!("Importing {}…", spec.display_name),
                },
            )));
            if let Ok(mut map) = self.ai_download_jobs.jobs.lock() {
                map.insert(id, job.clone());
            }
            self.status_message = Some(format!("Importing {}…", spec.display_name));
            self.sync_window_state(tx);

            std::thread::spawn(move || {
                let result = setup_model_from_local_dir(id, &dir, accepted);
                handle.update_if(move |s, tx| {
                    s.ai_download_revision = s.ai_download_revision.saturating_add(1);
                    match result {
                        Ok(_) => {
                            if let Ok(mut map) = s.ai_download_jobs.jobs.lock() {
                                map.remove(&id);
                            }
                            if id.is_sam3() {
                                s.persist_preferred_sam3_variant(id);
                            } else {
                                s.refresh_ai_models();
                            }
                            s.status_message = Some(format!(
                                "Imported {} from {}",
                                id.display_name(),
                                dir.display()
                            ));
                        }
                        Err(err) => {
                            let msg = err.to_string();
                            if let Ok(mut guard) = job.lock() {
                                guard.phase = ModelDownloadPhase::Error(msg.clone());
                            }
                            s.status_message = Some(format!("Import failed: {msg}"));
                        }
                    }
                    s.sync_window_state(tx);
                    true
                });
            });
            return;
        }
        let _ = self.import_model_from_local_dir(id, &dir);
        self.sync_window_state(tx);
    }

    /// Removes installed/partial files for `id` from `models_root_dir()`.
    pub fn remove_ai_model(&mut self, id: ModelId) -> Result<(), String> {
        remove_model(id).map_err(|e| e.to_string())?;
        if let Ok(mut map) = self.ai_download_jobs.jobs.lock() {
            map.remove(&id);
        }
        self.refresh_ai_models();
        self.status_message = Some(format!("Removed {}", id.display_name()));
        Ok(())
    }

    pub fn remove_ai_model_tx(&mut self, id: ModelId, tx: &mut Tx) {
        if let Err(err) = self.remove_ai_model(id) {
            self.status_message = Some(format!("Failed to remove {}: {err}", id.display_name()));
        }
        self.sync_window_state(tx);
    }

    /// Opens `models_root_dir()` in Finder (macOS) or the OS file manager.
    pub fn open_ai_models_folder_tx(&mut self, tx: &mut Tx) {
        let dir = models_root_dir();
        let _ = std::fs::create_dir_all(&dir);
        #[cfg(target_os = "macos")]
        let res = Command::new("open").arg(&dir).spawn();
        #[cfg(target_os = "linux")]
        let res = Command::new("xdg-open").arg(&dir).spawn();
        #[cfg(target_os = "windows")]
        let res = Command::new("explorer").arg(&dir).spawn();

        match res {
            Ok(_) => {
                self.status_message = Some(format!("Opened models folder: {}", dir.display()));
            }
            Err(err) => {
                self.status_message = Some(format!("Could not open models folder: {err}"));
            }
        }
        self.sync_window_state(tx);
    }

    pub fn apply_external_mcp_recipe(&mut self, new_recipe: DevelopRecipe) -> (bool, bool) {
        let sanitized = new_recipe.sanitized();
        let changed = self.recipe != sanitized;
        if changed {
            self.history.push(self.recipe.clone());
            self.recipe = sanitized;
            self.catalog.update_active_recipe(self.recipe.clone());
        }
        let mut meta_synced = false;
        if let Some(path) = self.image.source_path.as_deref() {
            if let Ok(Some(disk_meta)) = PhotoMeta::load_sidecar(path)
                && let Some(entry) = self.catalog.active_entry_mut()
            {
                entry.meta.revision = disk_meta.revision;
                entry.meta.history = disk_meta.history;
                entry.meta.rating = disk_meta.rating;
                entry.meta.flag = disk_meta.flag;
                entry.meta.color_tag = disk_meta.color_tag;
                entry.color_tag = disk_meta.color_tag;
                entry.meta.active_variant_index = disk_meta.active_variant_index;
                entry.meta.variants = disk_meta.variants;
                entry.meta.recipe = self.recipe.clone();
                meta_synced = true;
            }
            self.saved_recipe = self.recipe.clone();
        }
        if changed {
            self.rehydrate_studio_from_recipe();
            self.sync_profile_state_after_recipe_change();
            self.recompute_histogram();
        }
        (changed, meta_synced)
    }

    /// Applies an edit delivered by a connected local MCP agent onto the live canvas,
    /// pushing the previous recipe onto `HistoryStack` so the user can hit `⌘Z` to undo.
    pub fn apply_external_mcp_recipe_tx(
        &mut self,
        new_recipe: DevelopRecipe,
        summary: String,
        tx: &mut Tx,
    ) {
        let (changed, meta_synced) = self.apply_external_mcp_recipe(new_recipe);
        if changed {
            self.status_message = Some(format!("{summary} (⌘Z to undo)"));
            self.sync_window_state(tx);
            tx.announce("Applied live MCP agent edit", LiveRegion::Polite);
        } else if meta_synced {
            self.status_message = Some(summary);
            self.sync_window_state(tx);
        }
    }

    pub fn recompute_histogram(&mut self) {
        self.recompute_histogram_inner(false);
    }

    /// Recomputes compiled recipe & histogram; during `is_drag_move == true` (120 Hz drags),
    /// only invalidates the inspector region and defers MCP snapshot cloning until release.
    fn recompute_histogram_inner(&mut self, is_drag_move: bool) {
        if self
            .active_layer_index
            .is_some_and(|i| i >= self.recipe.layers.len())
        {
            self.active_layer_index = self.recipe.layers.len().checked_sub(1);
        }
        if self
            .ai_select_target_layer
            .is_some_and(|i| i >= self.recipe.layers.len())
        {
            self.ai_select_target_layer = None;
        }
        self.sync_active_layer_camera();
        self.compiled_recipe = CompiledRecipe::from_recipe(&self.recipe);
        self.histogram =
            compute_histogram_compiled(&self.image.histogram_proxy, &self.compiled_recipe);
        if is_drag_move {
            self.bump_inspector_rev();
        } else {
            self.bump_all_ui_revs();
            self.sync_mcp_canvas_snapshot();
        }
    }

    /// Clears in-flight pointer/keyboard interaction state so menu actions, undo/redo,
    /// or photo switches never leak stale undo snapshots or stuck drags.
    pub fn clear_transient_interactions(&mut self) {
        self.cancel_rail_resize();
        self.workspace.drag = None;
        self.speed_edit = None;
        self.speed_edit_snapshot = None;
        self.crop_drag = None;
        self.layer_drag = None;
        self.ai_select_bbox_preview = None;
        self.drag_undo_snapshot = None;
        self.dragging_curve_pt = None;
        self.last_drag_pos = None;
    }

    /// Syncs macOS `NSWindow.documentEdited`, live native menu enabled/checked states,
    /// pending toast expiry wakeups, and the shared MCP canvas snapshot.
    pub fn sync_window_state(&self, tx: &mut Tx) {
        self.sync_mcp_canvas_snapshot();
        tx.set_document_edited(self.is_dirty());
        self.schedule_toast_wakeup(tx);
        self.sync_native_menu();
    }

    pub fn sync_native_menu(&self) {
        if self.native_menu_unsupported.get() {
            return;
        }
        if let Some(handle) = &self.app_handle {
            let hash = self.menu_state_hash();
            if self.last_menu_hash.get() != hash {
                self.last_menu_hash.set(hash);
                if matches!(
                    handle.set_menu(build_menu_items(self)),
                    Err(rune::MenuError::Unsupported)
                ) {
                    self.native_menu_unsupported.set(true);
                }
            }
        }
    }

    pub(crate) fn update_slider_inner(
        &mut self,
        done: bool,
        refresh_histogram: bool,
        mutate: impl FnOnce(&mut DevelopRecipe),
    ) {
        if self.drag_undo_snapshot.is_none() {
            self.drag_undo_snapshot = Some(self.recipe.clone());
        }
        mutate(&mut self.recipe);
        self.recipe.preset_name = None;
        if refresh_histogram {
            self.recompute_histogram_inner(!done);
        } else {
            self.bump_inspector_rev();
        }
        if done {
            self.catalog.update_active_recipe(self.recipe.clone());
            if let Some(prev) = self.drag_undo_snapshot.take()
                && prev != self.recipe
            {
                self.history.push(prev);
            }
        }
    }

    pub fn update_slider_tx(
        &mut self,
        done: bool,
        tx: &mut Tx,
        mutate: impl FnOnce(&mut DevelopRecipe),
    ) {
        self.update_slider_inner(done, true, mutate);
        if done {
            self.sync_window_state(tx);
        }
    }

    /// Geometry-only slider update (skips histogram recomputation for 120Hz zero-lag drag).
    pub fn update_geometry_slider_tx(
        &mut self,
        done: bool,
        tx: &mut Tx,
        mutate: impl FnOnce(&mut DevelopRecipe),
    ) {
        self.update_slider_inner(done, false, mutate);
        if done {
            self.sync_window_state(tx);
        }
    }

    pub fn commit_recipe_change(&mut self, next: DevelopRecipe, status: impl Into<String>) {
        self.clear_transient_interactions();
        if self.recipe != next {
            self.history.push(self.recipe.clone());
            self.recipe = next;
            self.catalog.update_active_recipe(self.recipe.clone());
            if !self.studio.suppress_commit_rehydrate {
                self.rehydrate_studio_from_recipe();
            }
            self.sync_profile_state_after_recipe_change();
            self.recompute_histogram();
            self.status_message = Some(status.into());
        }
    }

    // -------------------------------------------------------------------------
    // Speed Edit (Capture One key+drag / key+scroll workflow)
    // -------------------------------------------------------------------------

    pub fn begin_speed_edit(&mut self, param: SpeedEditParam) {
        if self.speed_edit != Some(param) {
            self.speed_edit = Some(param);
        }
    }

    pub fn scrub_speed_edit(&mut self, delta: f32) -> bool {
        let Some(param) = self.speed_edit else {
            return false;
        };
        if self.speed_edit_snapshot.is_none() {
            self.speed_edit_snapshot = Some(self.recipe.clone());
        }
        if param.apply_delta(&mut self.recipe, delta) {
            self.recipe.preset_name = None;
            self.recompute_histogram();
            true
        } else {
            false
        }
    }

    pub fn end_speed_edit_tx(&mut self, tx: &mut Tx) {
        self.speed_edit = None;
        self.last_drag_pos = None;
        if let Some(prev) = self.speed_edit_snapshot.take()
            && prev != self.recipe
        {
            self.history.push(prev);
            self.catalog.update_active_recipe(self.recipe.clone());
            self.sync_window_state(tx);
        }
    }

    // -------------------------------------------------------------------------
    // Auto Color Science, WB Eyedropper & Viewer Diagnostics
    // -------------------------------------------------------------------------

    pub fn raw_decode_mode_for_recipe(recipe: &DevelopRecipe) -> RawDecodeMode {
        if canonical_profile_id(&recipe.camera_profile) == "apple_raw" {
            RawDecodeMode::AppleNativeBoost
        } else {
            RawDecodeMode::Linear
        }
    }

    pub fn refresh_user_profiles(&mut self) {
        self.user_profiles = collect_sorted_user_profiles(&self.image, None);
    }

    #[cfg(test)]
    pub fn refresh_user_profiles_in_dir(&mut self, dir: &Path) {
        self.user_profiles = collect_sorted_user_profiles(&self.image, Some(dir));
    }

    /// Returns `(display_label, is_exif_matched_user_profile)` for the active camera profile.
    pub fn active_camera_profile_label(&self) -> (String, bool) {
        let canon = canonical_profile_id(&self.recipe.camera_profile);
        if let Some((desc, matched)) = self.user_profiles.iter().find(|(d, _)| d.id == canon) {
            return (desc.name.clone(), *matched);
        }
        if let Some(desc) = find_builtin_profile(&canon) {
            return (desc.name, false);
        }
        let fallback = canon.strip_prefix("user:").unwrap_or(&canon);
        (fallback.replace('_', " "), false)
    }

    pub fn toggle_profile_picker(&mut self) {
        self.profile_picker_open = !self.profile_picker_open;
        if self.profile_picker_open {
            self.refresh_user_profiles();
        }
    }

    fn sync_profile_state_after_recipe_change(&mut self) {
        let canon = canonical_profile_id(&self.recipe.camera_profile);
        if canon.starts_with("user:") && !self.user_profiles.iter().any(|(d, _)| d.id == canon) {
            self.refresh_user_profiles();
        }
        self.maybe_redecode_active_raw_for_profile();
    }

    fn maybe_redecode_active_raw_for_profile(&mut self) {
        let desired_mode = Self::raw_decode_mode_for_recipe(&self.recipe);
        if desired_mode == self.active_raw_decode_mode {
            return;
        }
        let Some(path) = self.image.source_path.clone() else {
            self.active_raw_decode_mode = desired_mode;
            return;
        };
        if !is_raw_extension(&path) {
            self.active_raw_decode_mode = desired_mode;
            return;
        }
        let max_edge = if self.active_image_is_working_proxy {
            Some(WORKING_DECODE_MAX_EDGE)
        } else {
            None
        };
        if let Ok(decoded) = load_file_proxy_with_mode(&path, max_edge, desired_mode) {
            self.cancel_pending_fullres_promotion();
            let prev = std::mem::replace(&mut self.image, Arc::new(decoded));
            crate::drop_off_ui::drop_off_ui(prev);
            self.image_generation = self.image_generation.wrapping_add(1);
            self.active_raw_decode_mode = desired_mode;
            self.refresh_user_profiles();
        }
    }

    pub fn set_camera_profile(&mut self, profile_id: impl AsRef<str>) {
        let canon = canonical_profile_id(profile_id.as_ref());
        if !is_valid_camera_profile_id(&canon) {
            self.status_message = Some(format!(
                "Unknown camera profile: {}",
                profile_id.as_ref().trim()
            ));
            return;
        }
        if canonical_profile_id(&self.recipe.camera_profile) == canon {
            return;
        }
        let mut next = self.recipe.clone();
        next.camera_profile = canon.clone();
        next.preset_name = None;
        let label = self
            .user_profiles
            .iter()
            .find(|(d, _)| d.id == canon)
            .map(|(d, _)| d.name.clone())
            .or_else(|| find_builtin_profile(&canon).map(|d| d.name))
            .unwrap_or(canon);
        self.commit_recipe_change(next, format!("Camera Profile: {label}"));
    }

    pub fn set_camera_profile_tx(&mut self, profile_id: impl AsRef<str>, tx: &mut Tx) {
        self.set_camera_profile(profile_id);
        self.sync_window_state(tx);
    }

    pub fn reset_base_characteristics_tx(&mut self, tx: &mut Tx) {
        let mut next = self.recipe.clone();
        next.camera_profile = DEFAULT_CAMERA_PROFILE.to_owned();
        next.profile_strength = DEFAULT_PROFILE_STRENGTH;
        next.film_curve = FilmCurve::FilmStandard;
        next.processing_mode = ProcessingMode::Photography;
        next.preset_name = None;
        self.commit_recipe_change(next, "Reset Base Characteristics");
        self.sync_window_state(tx);
    }

    pub fn import_camera_profile_path_tx(&mut self, path: PathBuf, tx: &mut Tx) {
        match import_user_profile(&path, None) {
            Ok(desc) => {
                self.refresh_user_profiles();
                self.profile_picker_open = false;
                let name = desc.name.clone();
                self.set_camera_profile(&desc.id);
                let msg = format!("Imported & activated profile: {name}");
                self.status_message = Some(msg.clone());
                self.sync_window_state(tx);
                tx.announce(msg, LiveRegion::Polite);
            }
            Err(err) => {
                self.status_message = Some(format!("Profile import failed: {err}"));
            }
        }
    }

    /// Hermetic profile import helper used by unit tests (writes into `dir` rather than `~/.config`).
    #[cfg(test)]
    pub fn import_camera_profile_from_dir(
        &mut self,
        dir: &Path,
        path: &Path,
    ) -> Result<CameraProfileDescriptor, String> {
        let desc = darkrune_core::import_user_profile_in_dir(dir, path, None)
            .map_err(|e| e.to_string())?;
        self.refresh_user_profiles_in_dir(dir);
        self.profile_picker_open = false;
        self.set_camera_profile(&desc.id);
        self.status_message = Some(format!("Imported & activated profile: {}", desc.name));
        Ok(desc)
    }

    pub fn set_film_curve(&mut self, curve: FilmCurve) {
        if self.recipe.film_curve == curve {
            return;
        }
        let mut next = self.recipe.clone();
        next.film_curve = curve;
        next.preset_name = None;
        self.commit_recipe_change(next, format!("Film Curve: {}", curve.label()));
    }

    pub fn set_film_curve_tx(&mut self, curve: FilmCurve, tx: &mut Tx) {
        self.set_film_curve(curve);
        self.sync_window_state(tx);
    }

    pub fn apply_wb_preset(&mut self, preset: WbPreset) {
        let mut next = self.recipe.clone();
        next.apply_wb_preset(preset);
        next.preset_name = None;
        let kelvin = temperature_to_kelvin(next.temperature);
        self.commit_recipe_change(next, format!("WB Preset: {} ({kelvin} K)", preset.label()));
    }

    pub fn apply_wb_preset_tx(&mut self, preset: WbPreset, tx: &mut Tx) {
        self.apply_wb_preset(preset);
        self.sync_window_state(tx);
    }

    pub fn set_clarity_method(&mut self, method: ClarityMethod) {
        if self.recipe.clarity_method == method {
            return;
        }
        let mut next = self.recipe.clone();
        next.clarity_method = method;
        next.preset_name = None;
        self.commit_recipe_change(next, format!("Clarity Method: {}", method.label()));
    }

    pub fn set_clarity_method_tx(&mut self, method: ClarityMethod, tx: &mut Tx) {
        self.set_clarity_method(method);
        self.sync_window_state(tx);
    }

    pub fn set_grain_type(&mut self, grain_type: GrainType) {
        if self.recipe.grain_type == grain_type {
            return;
        }
        let mut next = self.recipe.clone();
        next.grain_type = grain_type;
        next.preset_name = None;
        self.commit_recipe_change(next, format!("Film Grain: {}", grain_type.label()));
    }

    pub fn set_grain_type_tx(&mut self, grain_type: GrainType, tx: &mut Tx) {
        self.set_grain_type(grain_type);
        self.sync_window_state(tx);
    }

    pub fn set_vignette_method(&mut self, method: VignetteMethod) {
        if self.recipe.vignette_method == method {
            return;
        }
        let mut next = self.recipe.clone();
        next.vignette_method = method;
        next.preset_name = None;
        self.commit_recipe_change(next, format!("Vignette Method: {}", method.label()));
    }

    pub fn set_vignette_method_tx(&mut self, method: VignetteMethod, tx: &mut Tx) {
        self.set_vignette_method(method);
        self.sync_window_state(tx);
    }

    /// Returns `true` when the workspace is currently in Creativity-First Studio mode.
    #[inline]
    pub fn is_studio_mode(&self) -> bool {
        matches!(
            self.resolved_active_panel_ref(),
            crate::workspace_state::ActivePanelRef::BuiltIn(InspectorTab::Studio)
        )
    }

    #[inline]
    pub fn workspace_mode(&self) -> WorkspaceMode {
        if self.is_studio_mode() {
            WorkspaceMode::Studio
        } else {
            WorkspaceMode::Develop
        }
    }

    pub fn set_workspace_mode(&mut self, mode: WorkspaceMode) {
        self.reveal_develop_inspector();
        match mode {
            WorkspaceMode::Studio => {
                if self.active_tab != InspectorTab::Studio {
                    self.last_develop_tab = self.active_tab;
                }
                self.set_active_tab(InspectorTab::Studio);
            }
            WorkspaceMode::Develop => {
                let target = if self.last_develop_tab == InspectorTab::Studio {
                    InspectorTab::Light
                } else {
                    self.last_develop_tab
                };
                self.set_active_tab(target);
            }
        }
        self.bump_all_ui_revs();
    }

    pub fn set_workspace_mode_tx(&mut self, mode: WorkspaceMode, tx: &mut Tx) {
        self.set_workspace_mode(mode);
        self.sync_window_state(tx);
    }

    fn switch_builtin_tab_preserving_pickers(&mut self, tab: InspectorTab) {
        let was_studio = self.is_studio_mode();
        if tab != InspectorTab::Studio {
            self.last_develop_tab = tab;
        }
        self.active_tab = tab;
        self.workspace.active_panel = crate::workspace_state::ActiveInspectorPanel::BuiltIn(tab);
        self.workspace.drag = None;
        self.workspace.item_rects.borrow_mut().clear();
        if was_studio != (tab == InspectorTab::Studio) {
            self.bump_chrome_rev();
        }
        self.bump_inspector_rev();
    }

    pub fn set_active_tab(&mut self, tab: InspectorTab) {
        self.switch_builtin_tab_preserving_pickers(tab);
        self.dismiss_hovered_info();
        if tab == InspectorTab::Metadata {
            crate::metadata_view::on_tab_opened(self);
        }
        if tab != InspectorTab::Color {
            self.camera.view_color_range = -1;
        }
        self.clear_all_pickers();
    }

    pub fn set_color_editor_mode(&mut self, mode: ColorEditorMode) {
        if self.color_editor_mode != mode {
            self.color_editor_mode = mode;
            self.camera.view_color_range = -1;
            if mode != ColorEditorMode::Advanced {
                self.color_slice_picker_active = false;
            }
            if mode != ColorEditorMode::SkinTone {
                self.skin_picker_active = false;
            }
        }
    }

    pub fn set_selected_color_slice(&mut self, index: usize) {
        let clamped = index.min(ADVANCED_COLOR_SLICE_COUNT - 1);
        self.selected_color_slice = clamped;
        if self.camera.view_color_range >= 0
            && (self.camera.view_color_range as usize) < ADVANCED_COLOR_SLICE_COUNT
        {
            self.camera.view_color_range = clamped as i32;
        }
    }

    pub fn toggle_view_color_range(&mut self, target: i32) {
        if self.camera.view_color_range == target {
            self.camera.view_color_range = -1;
            self.status_message = Some("View Selected Color Range OFF".to_owned());
        } else {
            self.camera.view_color_range = target;
            self.status_message = Some(if target == 4 {
                "Viewing Skin Tone selected color range".to_owned()
            } else {
                format!("Viewing Color Slice {} selected range", target + 1)
            });
        }
    }

    pub fn toggle_color_slice_picker_tx(&mut self, tx: &mut Tx) {
        let next = !self.color_slice_picker_active;
        self.clear_all_pickers();
        self.color_slice_picker_active = next;
        if self.color_slice_picker_active {
            self.camera.crop_mode = false;
            self.crop_drag = None;
            self.switch_builtin_tab_preserving_pickers(InspectorTab::Color);
            self.hsl_open = true;
            self.color_editor_mode = ColorEditorMode::Advanced;
            self.status_message = Some(format!(
                "Color Picker — click a color on the photo for Slice {}",
                self.selected_color_slice + 1
            ));
        } else {
            self.status_message = Some("Cancelled Color Picker".to_owned());
        }
        self.bump_all_ui_revs();
        self.sync_window_state(tx);
    }

    pub fn toggle_skin_picker_tx(&mut self, tx: &mut Tx) {
        let next = !self.skin_picker_active;
        self.clear_all_pickers();
        self.skin_picker_active = next;
        if self.skin_picker_active {
            self.camera.crop_mode = false;
            self.crop_drag = None;
            self.switch_builtin_tab_preserving_pickers(InspectorTab::Color);
            self.hsl_open = true;
            self.color_editor_mode = ColorEditorMode::SkinTone;
            self.status_message =
                Some("Skin Tone Picker — click skin on the photo to sample target".to_owned());
        } else {
            self.status_message = Some("Cancelled Skin Tone Picker".to_owned());
        }
        self.bump_all_ui_revs();
        self.sync_window_state(tx);
    }

    /// Samples a 3×3 linear RGB patch under the viewport click, populates the active
    /// Advanced Color Editor slice's target Hue/Sat, and enables the slice.
    pub fn pick_color_slice_at_viewport(&mut self, local_x: f32, local_y: f32) -> bool {
        let Some([su, sv]) = self.viewport_local_to_source_uv(local_x, local_y) else {
            self.color_slice_picker_active = false;
            self.status_message = Some("Click inside the photo to pick a color slice".to_owned());
            return false;
        };
        let avg = self.sample_raw_patch_linear(su, sv, 1);
        let pre_adv = self.compiled_recipe.evaluate_pre_advanced_color_linear(avg);
        let idx = self
            .selected_color_slice
            .min(ADVANCED_COLOR_SLICE_COUNT - 1);
        let mut next = self.recipe.clone();
        if let Some((hue, sat, _)) = next.pick_color_slice_from_rgb(idx, pre_adv) {
            next.preset_name = None;
            self.color_slice_picker_active = false;
            self.commit_recipe_change(
                next,
                format!(
                    "Picked Slice {} ({hue:.0}° · Sat {:.0}%)",
                    idx + 1,
                    sat * 100.0
                ),
            );
            true
        } else {
            self.color_slice_picker_active = false;
            false
        }
    }

    pub fn pick_color_slice_at_viewport_tx(&mut self, local_x: f32, local_y: f32, tx: &mut Tx) {
        if self.pick_color_slice_at_viewport(local_x, local_y) {
            self.sync_window_state(tx);
        }
    }

    /// Samples a 3×3 linear RGB patch under the viewport click, populates Skin Tone
    /// target H/S/L, and enables Skin Tone Uniformity.
    pub fn pick_skin_tone_at_viewport(&mut self, local_x: f32, local_y: f32) -> bool {
        let Some([su, sv]) = self.viewport_local_to_source_uv(local_x, local_y) else {
            self.skin_picker_active = false;
            self.status_message = Some("Click inside the photo to pick a skin tone".to_owned());
            return false;
        };
        let avg = self.sample_raw_patch_linear(su, sv, 1);
        let pre_adv = self.compiled_recipe.evaluate_pre_advanced_color_linear(avg);
        let mut next = self.recipe.clone();
        let (hue, sat, lum) = next.pick_skin_tone_from_rgb(pre_adv);
        next.preset_name = None;
        self.skin_picker_active = false;
        self.commit_recipe_change(
            next,
            format!(
                "Picked Skin Tone ({hue:.0}° · S{:.0} L{:.0})",
                sat * 100.0,
                lum * 100.0
            ),
        );
        true
    }

    pub fn pick_skin_tone_at_viewport_tx(&mut self, local_x: f32, local_y: f32, tx: &mut Tx) {
        if self.pick_skin_tone_at_viewport(local_x, local_y) {
            self.sync_window_state(tx);
        }
    }

    pub fn auto_white_balance_tx(&mut self, tx: &mut Tx) {
        let (temp, tint) = auto_white_balance(&self.image.histogram_proxy);
        let mut next = self.recipe.clone();
        next.temperature = temp;
        next.tint = tint;
        next.wb_preset = WbPreset::Custom;
        next.preset_name = None;
        let kelvin = temperature_to_kelvin(temp);
        let msg = format!("Auto WB ({kelvin} K, Tint {:+.0})", tint * 100.0);
        self.commit_recipe_change(next, msg);
        self.sync_window_state(tx);
    }

    pub fn auto_tone_tx(&mut self, tx: &mut Tx) {
        let (exp, con, hi, sh) = auto_exposure_and_tone(&self.image.histogram_proxy);
        let mut next = self.recipe.clone();
        next.exposure = exp;
        next.contrast = con;
        next.highlights = hi;
        next.shadows = sh;
        next.preset_name = None;
        self.commit_recipe_change(
            next,
            format!("Auto Tone (Exp {exp:+.2} EV, Con {:+.0})", con * 100.0),
        );
        self.sync_window_state(tx);
    }

    pub fn auto_levels_tx(&mut self, tx: &mut Tx) {
        let levels = darkrune_core::color_science::auto_levels_with_clip(
            &self.image.histogram_proxy,
            self.smart.auto_settings.levels_clip_fraction(),
        );
        let mut next = self.recipe.clone();
        next.levels = levels;
        next.preset_name = None;
        self.commit_recipe_change(
            next,
            format!(
                "Auto Levels (In {:.0}–{:.0})",
                levels.in_black * 255.0,
                levels.in_white * 255.0
            ),
        );
        self.sync_window_state(tx);
    }

    pub fn toggle_exposure_warning_tx(&mut self, tx: &mut Tx) {
        self.camera.exposure_warning = !self.camera.exposure_warning;
        self.status_message = Some(if self.camera.exposure_warning {
            "Exposure & Shadow Clipping Warning ON".to_owned()
        } else {
            "Exposure Clipping Warning OFF".to_owned()
        });
        self.sync_window_state(tx);
    }

    pub fn toggle_focus_mask_tx(&mut self, tx: &mut Tx) {
        self.camera.focus_mask = !self.camera.focus_mask;
        self.status_message = Some(if self.camera.focus_mask {
            "Focus Mask Overlay ON".to_owned()
        } else {
            "Focus Mask Overlay OFF".to_owned()
        });
        self.sync_window_state(tx);
    }

    pub fn toggle_crop_mode_tx(&mut self, tx: &mut Tx) {
        self.camera.crop_mode = !self.camera.crop_mode;
        if self.camera.crop_mode {
            self.clear_all_pickers();
            self.camera.view_color_range = -1;
            self.camera.split_compare = false;
            self.switch_builtin_tab_preserving_pickers(InspectorTab::Crop);
            self.crop_open = true;
            self.status_message =
                Some("Crop mode — drag corners/edges or pick an aspect ratio".to_owned());
        } else {
            self.crop_drag = None;
            self.status_message = Some("Applied crop preview".to_owned());
        }
        self.bump_all_ui_revs();
        self.sync_window_state(tx);
    }

    pub fn toggle_wb_eyedropper_tx(&mut self, tx: &mut Tx) {
        let next = !self.wb_eyedropper_active;
        self.clear_all_pickers();
        self.wb_eyedropper_active = next;
        if self.wb_eyedropper_active {
            self.camera.view_color_range = -1;
            self.camera.crop_mode = false;
            self.crop_drag = None;
            self.switch_builtin_tab_preserving_pickers(InspectorTab::Light);
            self.wb_open = true;
            self.status_message =
                Some("WB Eyedropper — click a neutral gray surface on the photo".to_owned());
        } else {
            self.status_message = Some("Cancelled WB Eyedropper".to_owned());
        }
        self.bump_all_ui_revs();
        self.sync_window_state(tx);
    }

    /// Samples a 3×3 raw linear RGB patch under the viewport click and neutralizes WB.
    pub fn pick_wb_at_viewport_tx(&mut self, local_x: f32, local_y: f32, tx: &mut Tx) {
        let Some([su, sv]) = self.viewport_local_to_source_uv(local_x, local_y) else {
            self.wb_eyedropper_active = false;
            self.status_message = Some("Click inside the photo to pick White Balance".to_owned());
            return;
        };
        let avg = self.sample_raw_patch_linear(su, sv, 1);
        let (temp, tint) = pick_white_balance(avg);
        let mut next = self.recipe.clone();
        next.temperature = temp;
        next.tint = tint;
        next.wb_preset = WbPreset::Custom;
        next.preset_name = None;
        self.wb_eyedropper_active = false;
        let kelvin = temperature_to_kelvin(temp);
        self.commit_recipe_change(
            next,
            format!("Picked WB ({kelvin} K, Tint {:+.0})", tint * 100.0),
        );
        self.sync_window_state(tx);
    }

    /// Records a normalized `[0.0, 1.0]^2` cursor position inside the photo viewport without
    /// bumping any UI revision (safe at 120 Hz with `tx.live_only()`).
    pub fn record_viewport_cursor_uv(&mut self, uv: [f32; 2]) {
        if uv[0].is_finite() && uv[1].is_finite() {
            let clamped = [uv[0].clamp(0.0, 1.0), uv[1].clamp(0.0, 1.0)];
            self.viewport_cursor_uv = Some(clamped);
            self.last_viewport_cursor_uv = Some((clamped, Instant::now()));
        }
    }

    /// Converts viewport-local pointer coordinates `(local_x, local_y)` in layout points into
    /// viewport-relative `[0.0, 1.0]^2` UV coordinates, updating live cursor tracking when inside
    /// the viewport and cleanly falling back to viewport center `[0.5, 0.5]` when outside or
    /// before the first layout pass.
    pub fn viewport_local_to_uv(&mut self, local_x: f32, local_y: f32) -> [f32; 2] {
        let w = self.viewport_rect_pts[0];
        let h = self.viewport_rect_pts[1];
        if w > 1.0
            && h > 1.0
            && local_x.is_finite()
            && local_y.is_finite()
            && (0.0..=w).contains(&local_x)
            && (0.0..=h).contains(&local_y)
        {
            let uv = [local_x / w, local_y / h];
            self.record_viewport_cursor_uv(uv);
            uv
        } else {
            [0.5, 0.5]
        }
    }

    /// Updates live cursor tracking from `on_pointer_move_local` over the photo viewport.
    pub fn update_viewport_cursor(&mut self, local_x: f32, local_y: f32) {
        let w = self.viewport_rect_pts[0];
        let h = self.viewport_rect_pts[1];
        if w > 1.0
            && h > 1.0
            && local_x.is_finite()
            && local_y.is_finite()
            && (0.0..=w).contains(&local_x)
            && (0.0..=h).contains(&local_y)
        {
            self.record_viewport_cursor_uv([local_x / w, local_y / h]);
        }
    }

    /// Clears live hover cursor when the pointer exits the photo viewport while retaining
    /// `last_viewport_cursor_uv` briefly for toolbar `150%` / `200%` clicks.
    pub fn clear_viewport_cursor_hover(&mut self) {
        self.viewport_cursor_uv = None;
    }

    /// Returns the anchor UV for keyboard zoom (`⌘+` / `⌘-` / `⌘⌥1` / `⌘⌥2`): uses the live
    /// cursor when hovering the photo viewport, falling back to viewport center `[0.5, 0.5]`.
    pub fn active_zoom_anchor_uv(&self) -> [f32; 2] {
        self.viewport_cursor_uv.unwrap_or([0.5, 0.5])
    }

    /// Returns the anchor UV for toolbar/menu zoom presets (`150%` / `200%`): uses the live or
    /// recently hovered viewport cursor (within [`RECENT_VIEWPORT_CURSOR_WINDOW`]), falling back
    /// to viewport center `[0.5, 0.5]` when the cursor has not recently been over the photo.
    pub fn toolbar_zoom_anchor_uv(&self) -> [f32; 2] {
        if let Some(uv) = self.viewport_cursor_uv {
            return uv;
        }
        if let Some((uv, at)) = self.last_viewport_cursor_uv
            && at.elapsed() <= RECENT_VIEWPORT_CURSOR_WINDOW
        {
            return uv;
        }
        [0.5, 0.5]
    }

    /// Resets viewport zoom to `Fit` (`1.0`, `pan = [0.0, 0.0]`, `rotation_deg = 0.0`) and syncs
    /// magnetic detent state.
    pub fn reset_zoom_to_fit(&mut self) {
        self.camera.reset();
        self.zoom_detent.sync_external(self.camera.zoom);
        self.last_wheel_zoom_at = None;
    }

    /// Jumps to a discrete zoom preset (`1.0` Fit, `1.5`, `2.0`, etc.) anchored at `anchor_uv`.
    pub fn zoom_to_preset_at(&mut self, target_zoom: f32, anchor_uv: [f32; 2]) {
        if (target_zoom - 1.0).abs() <= 1e-3 {
            self.reset_zoom_to_fit();
            return;
        }
        self.camera.zoom_to_at(target_zoom, anchor_uv);
        self.zoom_detent.sync_external(self.camera.zoom);
        self.last_wheel_zoom_at = None;
        self.maybe_request_fullres_promotion();
    }

    /// Steps viewport zoom one stop along [`darkrune_core::ZOOM_STEP_LADDER`] anchored at
    /// `anchor_uv`. Returns `true` if the resulting zoom landed on a magnetic detent (`1.0`,
    /// `1.5`, or `2.0`).
    pub fn zoom_step_at(&mut self, zoom_in: bool, anchor_uv: [f32; 2]) -> bool {
        let prev = self.camera.zoom;
        let next = ViewportCamera::next_zoom_step(prev, zoom_in);
        self.camera.zoom_to_at(next, anchor_uv);
        self.zoom_detent.sync_external(self.camera.zoom);
        self.last_wheel_zoom_at = None;
        self.maybe_request_fullres_promotion();
        (self.camera.zoom - prev).abs() > 1e-4 && self.camera.active_zoom_detent().is_some()
    }

    /// Keyboard `⌘+` / `⌘-` zoom anchored at the current viewport cursor (or center if outside).
    pub fn zoom_step_tx(&mut self, zoom_in: bool, tx: &mut Tx) {
        let anchor = self.active_zoom_anchor_uv();
        let hit_detent = self.zoom_step_at(zoom_in, anchor);
        if hit_detent && self.appearance.haptics {
            tx.haptic(Haptic::Selection);
        }
    }

    /// Double-click / Smart Magnify toggle between `Fit` (`1.0`) and `200%` (`2.0`) anchored at
    /// `anchor_uv`.
    pub fn toggle_double_click_zoom_at(&mut self, anchor_uv: [f32; 2]) {
        if (self.camera.zoom - 1.0).abs() < 0.05 {
            self.zoom_to_preset_at(2.0, anchor_uv);
        } else {
            self.reset_zoom_to_fit();
        }
    }

    /// Double-click / Smart Magnify toggle with optional `Haptic::Selection`.
    pub fn toggle_double_click_zoom_at_tx(&mut self, anchor_uv: [f32; 2], tx: &mut Tx) {
        self.toggle_double_click_zoom_at(anchor_uv);
        if self.appearance.haptics {
            tx.haptic(Haptic::Selection);
        }
    }

    /// Applies one continuous trackpad-pinch or scroll-wheel zoom step anchored at `anchor_uv`
    /// through the magnetic snap detent state machine (`100%` Fit, `150%`, `200%`).
    ///
    /// Returns `(zoom_changed, entered_detent)`.
    pub fn apply_continuous_zoom_at(
        &mut self,
        factor: f32,
        anchor_uv: [f32; 2],
        phase: GesturePhase,
        unphased_wheel: bool,
    ) -> (bool, Option<f32>) {
        match phase {
            GesturePhase::Began => {
                self.zoom_detent.begin_gesture(self.camera.zoom);
                self.last_wheel_zoom_at = None;
            }
            GesturePhase::Moved if unphased_wheel => {
                let now = Instant::now();
                let stale = self
                    .last_wheel_zoom_at
                    .is_none_or(|prev| now.duration_since(prev) > WHEEL_ZOOM_GESTURE_TIMEOUT);
                if stale {
                    self.zoom_detent.begin_gesture(self.camera.zoom);
                }
                self.last_wheel_zoom_at = Some(now);
            }
            GesturePhase::Moved | GesturePhase::Ended => {}
        }

        let prev_zoom = self.camera.zoom;
        let mut entered_detent = None;
        if factor.is_finite() && factor > 0.0 && (factor - 1.0).abs() > 1e-6 {
            let step = self.zoom_detent.step(self.camera.zoom, factor);
            entered_detent = step.entered_detent;
            self.camera.zoom_to_at(step.zoom, anchor_uv);
            self.maybe_request_fullres_promotion();
        }

        if phase == GesturePhase::Ended {
            self.zoom_detent.end_gesture(self.camera.zoom);
            self.last_wheel_zoom_at = None;
        }

        let zoom_changed = (self.camera.zoom - prev_zoom).abs() > 1e-6;
        (zoom_changed, entered_detent)
    }

    /// Applies a continuous cursor-anchored zoom gesture with magnetic snap detents and fires
    /// `Haptic::Selection` once when entering a detent (`1.0`, `1.5`, or `2.0`).
    pub fn apply_continuous_zoom_at_tx(
        &mut self,
        factor: f32,
        anchor_uv: [f32; 2],
        phase: GesturePhase,
        unphased_wheel: bool,
        tx: &mut Tx,
    ) {
        let (zoom_changed, entered_detent) =
            self.apply_continuous_zoom_at(factor, anchor_uv, phase, unphased_wheel);
        if entered_detent.is_some() && self.appearance.haptics {
            tx.haptic(Haptic::Selection);
        }
        if !zoom_changed && entered_detent.is_none() {
            tx.live_only();
        }
    }

    /// O(1) live cursor color probe (`RGB • HSL • Lab`). Never recomputes the histogram,
    /// bumps ONLY `ui_cursor_rev`, and returns `true` only when `cursor_readout` changed
    /// so pointer-move handlers can call `tx.live_only()` on identical samples.
    pub fn update_cursor_readout_changed(&mut self, local_x: f32, local_y: f32) -> bool {
        let prev = self.cursor_readout;
        let w = self.viewport_rect_pts[0];
        let h = self.viewport_rect_pts[1];
        if w <= 1.0 || h <= 1.0 {
            self.cursor_readout = None;
            let changed = prev != self.cursor_readout;
            if changed {
                self.bump_cursor_rev();
            }
            return changed;
        }
        let slot_u = (local_x / w).clamp(0.0, 1.0);
        let is_before = self.camera.show_original
            || (self.camera.split_compare && slot_u < self.camera.split_pos);
        let distortion = if is_before {
            0.0
        } else {
            self.recipe.lens.sanitized().distortion
        };
        let Some([su, sv]) =
            self.viewport_local_to_source_uv_with_distortion(local_x, local_y, distortion)
        else {
            self.cursor_readout = None;
            let changed = prev != self.cursor_readout;
            if changed {
                self.bump_cursor_rev();
            }
            return changed;
        };
        let src_lin = self.sample_raw_pixel_linear(su, sv);
        let graded_lin = if is_before {
            filmic_tonemap(src_lin)
        } else {
            self.compiled_recipe.evaluate_pixel_linear(src_lin)
        };
        let srgb = [
            linear_to_srgb(graded_lin[0]),
            linear_to_srgb(graded_lin[1]),
            linear_to_srgb(graded_lin[2]),
        ];
        let rgb8 = [
            (srgb[0] * 255.0).round().clamp(0.0, 255.0) as u8,
            (srgb[1] * 255.0).round().clamp(0.0, 255.0) as u8,
            (srgb[2] * 255.0).round().clamp(0.0, 255.0) as u8,
        ];
        let (hsl, lab) = rgb_to_hsl_and_lab(srgb);
        let next = Some(CursorColorReadout { rgb8, hsl, lab });
        let changed = prev != next;
        self.cursor_readout = next;
        if changed {
            self.bump_cursor_rev();
        }
        changed
    }

    pub(crate) fn viewport_local_to_source_uv(
        &self,
        local_x: f32,
        local_y: f32,
    ) -> Option<[f32; 2]> {
        self.viewport_local_to_source_uv_with_distortion(
            local_x,
            local_y,
            self.recipe.lens.sanitized().distortion,
        )
    }

    fn viewport_local_to_source_uv_with_distortion(
        &self,
        local_x: f32,
        local_y: f32,
        distortion: f32,
    ) -> Option<[f32; 2]> {
        let w = self.viewport_rect_pts[0];
        let h = self.viewport_rect_pts[1];
        if w <= 1.0 || h <= 1.0 {
            return None;
        }
        let scale = self.viewport_scale.max(1.0);
        let slot_uv = [local_x / w, local_y / h];
        let slot_size = [w * scale, h * scale];
        self.recipe.geometry.viewport_to_source_uv_with_lens_params(
            slot_uv,
            slot_size,
            [self.image.width, self.image.height],
            &self.camera,
            &darkrune_core::LensParams {
                distortion,
                ..self.recipe.lens.sanitized()
            },
        )
    }

    fn sample_raw_pixel_linear(&self, su: f32, sv: f32) -> [f32; 3] {
        let w = self.image.width as usize;
        let h = self.image.height as usize;
        if w == 0 || h == 0 || self.image.rgba16f.len() < w * h * 4 {
            return [0.0; 3];
        }
        let px = ((su.clamp(0.0, 1.0) * (w - 1) as f32).round() as usize).min(w - 1);
        let py = ((sv.clamp(0.0, 1.0) * (h - 1) as f32).round() as usize).min(h - 1);
        let idx = (py * w + px) * 4;
        [
            self.image.rgba16f[idx].to_f32(),
            self.image.rgba16f[idx + 1].to_f32(),
            self.image.rgba16f[idx + 2].to_f32(),
        ]
    }

    pub(crate) fn sample_raw_patch_linear(&self, su: f32, sv: f32, radius: isize) -> [f32; 3] {
        let w = self.image.width as isize;
        let h = self.image.height as isize;
        if w <= 0 || h <= 0 || self.image.rgba16f.len() < (w * h * 4) as usize {
            return [0.0; 3];
        }
        let cx = ((su.clamp(0.0, 1.0) * (w - 1) as f32).round() as isize).clamp(0, w - 1);
        let cy = ((sv.clamp(0.0, 1.0) * (h - 1) as f32).round() as isize).clamp(0, h - 1);
        let mut acc = [0.0_f32; 3];
        let mut count = 0.0_f32;
        for dy in -radius..=radius {
            let y = (cy + dy).clamp(0, h - 1) as usize;
            for dx in -radius..=radius {
                let x = (cx + dx).clamp(0, w - 1) as usize;
                let idx = (y * w as usize + x) * 4;
                acc[0] += self.image.rgba16f[idx].to_f32();
                acc[1] += self.image.rgba16f[idx + 1].to_f32();
                acc[2] += self.image.rgba16f[idx + 2].to_f32();
                count += 1.0;
            }
        }
        let inv = if count > 0.0 { 1.0 / count } else { 0.0 };
        [acc[0] * inv, acc[1] * inv, acc[2] * inv]
    }

    // -------------------------------------------------------------------------
    // Interactive Crop Dragging (pixel-exact inverse of shaders/develop.wgsl)
    // -------------------------------------------------------------------------

    fn viewport_local_to_oriented_uv(
        &self,
        local_x: f32,
        local_y: f32,
        w_pt: f32,
        h_pt: f32,
    ) -> [f32; 2] {
        let scale = self.viewport_scale.max(1.0);
        let slot_uv = [local_x / w_pt.max(1.0), local_y / h_pt.max(1.0)];
        let slot_size = [(w_pt * scale).max(1.0), (h_pt * scale).max(1.0)];
        self.recipe.geometry.viewport_to_oriented_uv(
            slot_uv,
            slot_size,
            [self.image.width, self.image.height],
            &self.camera,
        )
    }

    pub fn begin_crop_drag(&mut self, local_x: f32, local_y: f32, w_pt: f32, h_pt: f32) {
        let uv = self.viewport_local_to_oriented_uv(local_x, local_y, w_pt, h_pt);
        let rect = self.recipe.geometry.sanitized_crop();
        let [x, y, w, h] = rect;
        let x2 = x + w;
        let y2 = y + h;
        let tol = 0.055 / self.camera.zoom.max(1.0);

        let near_l = (uv[0] - x).abs() <= tol && uv[1] >= y - tol && uv[1] <= y2 + tol;
        let near_r = (uv[0] - x2).abs() <= tol && uv[1] >= y - tol && uv[1] <= y2 + tol;
        let near_t = (uv[1] - y).abs() <= tol && uv[0] >= x - tol && uv[0] <= x2 + tol;
        let near_b = (uv[1] - y2).abs() <= tol && uv[0] >= x - tol && uv[0] <= x2 + tol;

        let handle = if near_l && near_t {
            Some(CropDragHandle::TopLeft)
        } else if near_r && near_t {
            Some(CropDragHandle::TopRight)
        } else if near_l && near_b {
            Some(CropDragHandle::BottomLeft)
        } else if near_r && near_b {
            Some(CropDragHandle::BottomRight)
        } else if near_l {
            Some(CropDragHandle::Left)
        } else if near_r {
            Some(CropDragHandle::Right)
        } else if near_t {
            Some(CropDragHandle::Top)
        } else if near_b {
            Some(CropDragHandle::Bottom)
        } else if uv[0] > x && uv[0] < x2 && uv[1] > y && uv[1] < y2 {
            Some(CropDragHandle::Move)
        } else {
            None
        };

        if let Some(hnd) = handle {
            if self.drag_undo_snapshot.is_none() {
                self.drag_undo_snapshot = Some(self.recipe.clone());
            }
            self.crop_drag = Some((hnd, uv, rect));
        }
    }

    pub fn update_crop_drag(&mut self, local_x: f32, local_y: f32, w_pt: f32, h_pt: f32) {
        let Some((handle, start_uv, [sx, sy, sw, sh])) = self.crop_drag else {
            return;
        };
        let uv = self.viewport_local_to_oriented_uv(local_x, local_y, w_pt, h_pt);
        let dx = uv[0] - start_uv[0];
        let dy = uv[1] - start_uv[1];
        const MIN_DIM: f32 = 0.08;

        let [ori_w, ori_h] = self
            .recipe
            .geometry
            .oriented_size(self.image.width, self.image.height);
        let ori_aspect = ori_w as f32 / ori_h.max(1) as f32;
        let norm_ratio = self
            .recipe
            .geometry
            .aspect_ratio(ori_aspect)
            .map(|r| r / ori_aspect);

        let mut x1 = sx;
        let mut y1 = sy;
        let mut x2 = sx + sw;
        let mut y2 = sy + sh;

        match handle {
            CropDragHandle::Move => {
                let nx = (sx + dx).clamp(0.0, 1.0 - sw);
                let ny = (sy + dy).clamp(0.0, 1.0 - sh);
                self.recipe.geometry.crop = [nx, ny, sw, sh];
                self.recipe.preset_name = None;
                return;
            }
            CropDragHandle::TopLeft => {
                x1 = (sx + dx).clamp(0.0, x2 - MIN_DIM);
                y1 = (sy + dy).clamp(0.0, y2 - MIN_DIM);
            }
            CropDragHandle::TopRight => {
                x2 = (sx + sw + dx).clamp(x1 + MIN_DIM, 1.0);
                y1 = (sy + dy).clamp(0.0, y2 - MIN_DIM);
            }
            CropDragHandle::BottomLeft => {
                x1 = (sx + dx).clamp(0.0, x2 - MIN_DIM);
                y2 = (sy + sh + dy).clamp(y1 + MIN_DIM, 1.0);
            }
            CropDragHandle::BottomRight => {
                x2 = (sx + sw + dx).clamp(x1 + MIN_DIM, 1.0);
                y2 = (sy + sh + dy).clamp(y1 + MIN_DIM, 1.0);
            }
            CropDragHandle::Left => x1 = (sx + dx).clamp(0.0, x2 - MIN_DIM),
            CropDragHandle::Right => x2 = (sx + sw + dx).clamp(x1 + MIN_DIM, 1.0),
            CropDragHandle::Top => y1 = (sy + dy).clamp(0.0, y2 - MIN_DIM),
            CropDragHandle::Bottom => y2 = (sy + sh + dy).clamp(y1 + MIN_DIM, 1.0),
        }

        // Enforce locked aspect ratio cleanly when preset != Free
        if let Some(nr) = norm_ratio
            && nr > 1e-4
        {
            let mut nw = (x2 - x1).max(MIN_DIM);
            let mut nh = (y2 - y1).max(MIN_DIM);
            let drive_by_h = matches!(handle, CropDragHandle::Top | CropDragHandle::Bottom);
            if drive_by_h {
                nw = (nh * nr).max(MIN_DIM);
            } else {
                nh = (nw / nr).max(MIN_DIM);
            }
            // Anchor opposite edge/corner
            match handle {
                CropDragHandle::TopLeft => {
                    let max_w = x2.min(y2 * nr);
                    nw = nw.min(max_w);
                    nh = nw / nr;
                    x1 = x2 - nw;
                    y1 = y2 - nh;
                }
                CropDragHandle::TopRight => {
                    let max_w = (1.0 - x1).min(y2 * nr);
                    nw = nw.min(max_w);
                    nh = nw / nr;
                    x2 = x1 + nw;
                    y1 = y2 - nh;
                }
                CropDragHandle::BottomLeft => {
                    let max_w = x2.min((1.0 - y1) * nr);
                    nw = nw.min(max_w);
                    nh = nw / nr;
                    x1 = x2 - nw;
                    y2 = y1 + nh;
                }
                CropDragHandle::BottomRight => {
                    let max_w = (1.0 - x1).min((1.0 - y1) * nr);
                    nw = nw.min(max_w);
                    nh = nw / nr;
                    x2 = x1 + nw;
                    y2 = y1 + nh;
                }
                CropDragHandle::Left => {
                    let cy = sy + sh * 0.5;
                    let max_w = x2.min(1.0 * nr);
                    nw = nw.min(max_w);
                    nh = (nw / nr).min(1.0);
                    nw = nh * nr;
                    x1 = x2 - nw;
                    y1 = (cy - nh * 0.5).clamp(0.0, 1.0 - nh);
                    y2 = y1 + nh;
                }
                CropDragHandle::Right => {
                    let cy = sy + sh * 0.5;
                    let max_w = (1.0 - x1).min(1.0 * nr);
                    nw = nw.min(max_w);
                    nh = (nw / nr).min(1.0);
                    nw = nh * nr;
                    x2 = x1 + nw;
                    y1 = (cy - nh * 0.5).clamp(0.0, 1.0 - nh);
                    y2 = y1 + nh;
                }
                CropDragHandle::Top => {
                    let cx = sx + sw * 0.5;
                    let max_h = y2.min(1.0 / nr);
                    nh = nh.min(max_h);
                    nw = (nh * nr).min(1.0);
                    nh = nw / nr;
                    y1 = y2 - nh;
                    x1 = (cx - nw * 0.5).clamp(0.0, 1.0 - nw);
                    x2 = x1 + nw;
                }
                CropDragHandle::Bottom => {
                    let cx = sx + sw * 0.5;
                    let max_h = (1.0 - y1).min(1.0 / nr);
                    nh = nh.min(max_h);
                    nw = (nh * nr).min(1.0);
                    nh = nw / nr;
                    y2 = y1 + nh;
                    x1 = (cx - nw * 0.5).clamp(0.0, 1.0 - nw);
                    x2 = x1 + nw;
                }
                CropDragHandle::Move => {}
            }
        }

        self.recipe.geometry.crop = [
            x1.clamp(0.0, 0.99),
            y1.clamp(0.0, 0.99),
            (x2 - x1).clamp(0.01, 1.0 - x1.clamp(0.0, 0.99)),
            (y2 - y1).clamp(0.01, 1.0 - y1.clamp(0.0, 0.99)),
        ];
        self.recipe.preset_name = None;
    }

    pub fn end_crop_drag_tx(&mut self, tx: &mut Tx) {
        self.crop_drag = None;
        self.catalog.update_active_recipe(self.recipe.clone());
        if let Some(prev) = self.drag_undo_snapshot.take()
            && prev != self.recipe
        {
            self.history.push(prev);
        }
        self.sync_window_state(tx);
    }

    /// Applies the Crop tab's custom `W:H` ratio input (e.g. `7:5`).
    pub fn apply_custom_crop_ratio_tx(&mut self, tx: &mut Tx) {
        let raw = self.crop_ratio_edit.text.clone();
        let Some(ratio) = darkrune_core::parse_crop_ratio_str(&raw) else {
            self.status_message = Some(format!("Invalid crop ratio '{raw}' — use W:H, e.g. 7:5"));
            self.sync_window_state(tx);
            return;
        };
        let [disp_w, disp_h] = self.active_display_dims();
        let mut next = self.recipe.clone();
        next.geometry.set_custom_ratio(ratio, disp_w, disp_h);
        next.preset_name = None;
        self.crop_ratio_edit.clear();
        if next != self.recipe {
            self.history.push(self.recipe.clone());
            self.recipe = next;
            self.catalog.update_active_recipe(self.recipe.clone());
        }
        self.status_message = Some(format!(
            "Crop aspect: {}",
            darkrune_core::format_crop_ratio(ratio)
        ));
        self.bump_inspector_rev();
        self.sync_window_state(tx);
    }

    /// Capture One `Switch Orientation` (`Shift+X`): landscape <-> portrait crop swap.
    pub fn switch_crop_orientation_tx(&mut self, tx: &mut Tx) {
        let [disp_w, disp_h] = self.active_display_dims();
        let mut next = self.recipe.clone();
        next.geometry.switch_crop_orientation(disp_w, disp_h);
        next.preset_name = None;
        if next != self.recipe {
            self.history.push(self.recipe.clone());
            self.recipe = next;
            self.catalog.update_active_recipe(self.recipe.clone());
            self.status_message = Some("Crop orientation switched (⇧X)".to_owned());
            self.bump_inspector_rev();
            self.sync_window_state(tx);
        }
    }

    pub fn set_crop_aspect_tx(&mut self, preset: CropAspect, tx: &mut Tx) {
        let [disp_w, disp_h] = self.active_display_dims();
        let mut next = self.recipe.clone();
        next.geometry.apply_aspect_preset(preset, disp_w, disp_h);
        next.preset_name = None;
        if next != self.recipe {
            self.history.push(self.recipe.clone());
            self.recipe = next;
            self.catalog.update_active_recipe(self.recipe.clone());
            self.status_message = Some(format!("Crop aspect: {}", preset.label()));
            self.bump_inspector_rev();
            self.sync_window_state(tx);
        }
    }

    pub fn apply_preset(&mut self, preset_id: &str) {
        let Some(preset) = self.presets.iter().find(|p| p.id == preset_id).cloned() else {
            self.status_message = Some(format!("Preset not found: {preset_id}"));
            return;
        };
        let strength = self.style_strength.clamp(0.0, 1.0);
        let mut next = if self.stack_styles {
            let mut stacked = self.recipe.clone();
            let patch = recipe_to_sparse_patch(&preset.recipe);
            let _ = stack_style_onto_recipe(&mut stacked, &patch, strength);
            stacked.preset_name = None;
            stacked
        } else if (strength - 1.0).abs() > 1e-3 {
            let mut blended =
                darkrune_core::blend_recipes(&DevelopRecipe::default(), &preset.recipe, strength);
            blended.geometry = self.recipe.geometry;
            blended.preset_name = None;
            if preset.recipe.creative_layers.is_empty() && preset.recipe.active_look.is_none() {
                blended.creative_layers = self.recipe.creative_layers.clone();
                blended.look_seed = self.recipe.look_seed;
                blended.active_look = self.recipe.active_look.clone();
            }
            blended
        } else {
            let mut replaced = preset.recipe.clone();
            replaced.geometry = self.recipe.geometry;
            if preset.recipe.creative_layers.is_empty() && preset.recipe.active_look.is_none() {
                replaced.creative_layers = self.recipe.creative_layers.clone();
                replaced.look_seed = self.recipe.look_seed;
                replaced.active_look = self.recipe.active_look.clone();
            }
            replaced
        };
        next.geometry = self.recipe.geometry;
        let label = if self.stack_styles {
            format!("Stacked style: {} ({:.0}%)", preset.name, strength * 100.0)
        } else {
            format!("Applied style: {}", preset.name)
        };
        self.commit_recipe_change(next, label);
    }

    pub fn apply_preset_tx(&mut self, preset_id: &str, tx: &mut Tx) {
        self.apply_preset(preset_id);
        self.sync_window_state(tx);
    }

    // -------------------------------------------------------------------------
    // Phase 3: Virtual Variants, Compare Variant, Selective Clipboard, User Styles,
    // 120Hz Loupe, Pinned Color Readouts & Multi-Recipe Export
    // -------------------------------------------------------------------------

    pub fn active_variant_count(&self) -> usize {
        self.catalog
            .active_meta()
            .map_or(1, PhotoMeta::variant_count)
    }

    pub fn active_variant_index(&self) -> usize {
        self.catalog
            .active_meta()
            .map_or(0, |m| m.active_variant_index)
    }

    pub fn new_variant(&mut self, label: Option<String>) -> usize {
        self.catalog.update_active_recipe(self.recipe.clone());
        let idx = if let Some(entry) = self.catalog.active_entry_mut() {
            let i = entry.meta.new_variant(label);
            entry.color_tag = entry.meta.color_tag;
            self.recipe = entry.meta.recipe.clone();
            self.saved_recipe = self.recipe.clone();
            i
        } else {
            0
        };
        self.clear_transient_interactions();
        self.history.clear();
        self.rehydrate_studio_for_photo_switch();
        self.sync_profile_state_after_recipe_change();
        self.recompute_histogram();
        self.status_message = Some(format!("Created Variant V{} (Neutral)", idx + 1));
        idx
    }

    pub fn new_variant_tx(&mut self, label: Option<String>, tx: &mut Tx) {
        self.new_variant(label);
        if !self.demo_mode
            && let Some(idx) = self.catalog.active_index
        {
            let _ = self.catalog.save_entry_sidecar_mut(idx);
        }
        self.sync_window_state(tx);
    }

    pub fn clone_variant(&mut self, label: Option<String>) -> usize {
        self.catalog.update_active_recipe(self.recipe.clone());
        let idx = if let Some(entry) = self.catalog.active_entry_mut() {
            let i = entry.meta.clone_variant(label);
            entry.color_tag = entry.meta.color_tag;
            self.recipe = entry.meta.recipe.clone();
            self.saved_recipe = self.recipe.clone();
            i
        } else {
            0
        };
        self.clear_transient_interactions();
        self.history.clear();
        self.rehydrate_studio_for_photo_switch();
        self.recompute_histogram();
        self.status_message = Some(format!("Cloned Variant V{}", idx + 1));
        idx
    }

    pub fn clone_variant_tx(&mut self, label: Option<String>, tx: &mut Tx) {
        self.clone_variant(label);
        if !self.demo_mode
            && let Some(idx) = self.catalog.active_index
        {
            let _ = self.catalog.save_entry_sidecar_mut(idx);
        }
        self.sync_window_state(tx);
    }

    pub fn select_variant(&mut self, index: usize) -> bool {
        self.catalog.update_active_recipe(self.recipe.clone());
        let switched = if let Some(entry) = self.catalog.active_entry_mut() {
            if entry.meta.select_variant(index) {
                entry.color_tag = entry.meta.color_tag;
                self.recipe = entry.meta.recipe.clone();
                self.saved_recipe = self.recipe.clone();
                true
            } else {
                false
            }
        } else {
            false
        };
        if switched {
            self.clear_transient_interactions();
            self.history.clear();
            self.rehydrate_studio_for_photo_switch();
            self.sync_profile_state_after_recipe_change();
            self.recompute_histogram();
            self.status_message = Some(format!("Selected Variant V{}", index + 1));
        }
        switched
    }

    pub fn select_variant_tx(&mut self, index: usize, tx: &mut Tx) {
        if self.select_variant(index) {
            if !self.demo_mode
                && let Some(idx) = self.catalog.active_index
            {
                let _ = self.catalog.save_entry_sidecar_mut(idx);
            }
            self.sync_window_state(tx);
        }
    }

    pub fn next_variant_tx(&mut self, tx: &mut Tx) {
        let count = self.active_variant_count();
        if count > 1 {
            let next = (self.active_variant_index() + 1) % count;
            self.select_variant_tx(next, tx);
        }
    }

    pub fn delete_active_variant(&mut self) -> bool {
        let cur = self.active_variant_index();
        let deleted = if let Some(entry) = self.catalog.active_entry_mut() {
            if entry.meta.delete_variant(cur) {
                entry.color_tag = entry.meta.color_tag;
                self.recipe = entry.meta.recipe.clone();
                self.saved_recipe = self.recipe.clone();
                true
            } else {
                false
            }
        } else {
            false
        };
        if deleted {
            self.clear_transient_interactions();
            self.history.clear();
            self.rehydrate_studio_for_photo_switch();
            self.sync_profile_state_after_recipe_change();
            self.recompute_histogram();
            self.status_message = Some(format!(
                "Deleted variant • Now on V{}",
                self.active_variant_index() + 1
            ));
        }
        deleted
    }

    pub fn delete_active_variant_tx(&mut self, tx: &mut Tx) {
        if self.delete_active_variant() {
            if !self.demo_mode
                && let Some(idx) = self.catalog.active_index
            {
                let _ = self.catalog.save_entry_sidecar_mut(idx);
            }
            self.sync_window_state(tx);
        }
    }

    /// Pins the current frame & active variant as a Capture One orange-bordered Compare Reference.
    pub fn pin_compare_variant(&mut self) {
        let pixels = render_graded_demo_pixels(&self.image, &self.recipe, 960);
        let variant_tag = format!("V{}", self.active_variant_index() + 1);
        let label = self.active_display_name().to_owned();
        self.compare_reference = Some(CompareReference {
            label: label.clone(),
            variant_tag: variant_tag.clone(),
            pixels,
        });
        self.camera.split_compare = false;
        self.show_grid_browser = false;
        self.status_message = Some(format!(
            "Compare Variant pinned: {label} ({variant_tag}) — switch variant or photo to compare"
        ));
    }

    pub fn toggle_compare_variant_tx(&mut self, tx: &mut Tx) {
        if self.compare_reference.is_some() {
            self.compare_reference = None;
            self.status_message = Some("Cleared Compare Variant reference".to_owned());
        } else {
            self.pin_compare_variant();
        }
        self.bump_inspector_rev();
        self.sync_window_state(tx);
    }

    // -------------------------------------------------------------------------
    // Phase 4: Adjustment Layers, Composable Masks, AI Subject/Bg & Heal/Clone
    // -------------------------------------------------------------------------

    /// Keeps `active_layer_index` within bounds and mirrors it into `camera.active_layer_index`.
    pub fn sync_active_layer_camera(&mut self) {
        let len = self.recipe.layers.len().min(MAX_ADJUSTMENT_LAYERS);
        if len == 0 {
            self.active_layer_index = None;
            self.camera.active_layer_index = -1;
            self.camera.mask_overlay_mode = 0;
        } else if let Some(idx) = self.active_layer_index {
            let clamped = idx.min(len - 1);
            self.active_layer_index = Some(clamped);
            self.camera.active_layer_index = clamped as i32;
        } else {
            self.camera.active_layer_index = -1;
            self.camera.mask_overlay_mode = 0;
        }
    }

    pub fn select_layer(&mut self, index: Option<usize>) {
        let len = self.recipe.layers.len().min(MAX_ADJUSTMENT_LAYERS);
        let next_idx = index.filter(|&i| i < len);
        if next_idx != self.ai_select_target_layer {
            self.ai_select_points.clear();
            self.ai_select_bbox = None;
            self.ai_select_bbox_preview = None;
            self.ai_select_invert = false;
            self.ai_select_target_layer = next_idx;
        }
        self.active_layer_index = next_idx;
        self.sync_active_layer_camera();
        self.status_message = Some(match self.active_layer_index {
            Some(i) => format!("Selected layer: {}", self.recipe.layers[i].name),
            None => "Selected Background (Base Image)".to_owned(),
        });
    }

    pub fn select_layer_tx(&mut self, index: Option<usize>, tx: &mut Tx) {
        self.select_layer(index);
        self.sync_window_state(tx);
    }

    pub fn set_canvas_tool(&mut self, tool: CanvasTool) {
        self.active_tool = tool;
        self.layer_drag = None;
        self.ai_select_bbox_preview = None;
        if tool.is_retouch_or_mask() {
            self.camera.crop_mode = false;
            self.crop_drag = None;
            self.clear_all_pickers();
            self.camera.view_color_range = -1;
            self.show_grid_browser = false;
            self.switch_builtin_tab_preserving_pickers(InspectorTab::Layers);
            if matches!(tool, CanvasTool::Heal | CanvasTool::Clone) {
                self.heal_open = true;
            }
            if tool == CanvasTool::AiSelect {
                self.layers_open = true;
                self.ai_select_target_layer = self.active_layer_index;
                self.last_ai_select_used = Some(Instant::now());
            }
        }
        self.bump_all_ui_revs();
        self.status_message = Some(match tool {
            CanvasTool::Hand => "Hand cursor active".to_owned(),
            CanvasTool::AiSelect => {
                "AI Select: Click to include · ⌥Click to exclude · ⇧Drag for box · Esc done"
                    .to_owned()
            }
            _ => format!("Tool: {} — drag on photo • Esc for Hand", tool.label()),
        });
    }

    pub fn set_canvas_tool_tx(&mut self, tool: CanvasTool, tx: &mut Tx) {
        self.set_canvas_tool(tool);
        self.sync_window_state(tx);
    }

    pub fn set_mask_overlay_mode(&mut self, mode: i32) {
        let clamped = mode.clamp(0, 2);
        if clamped != 0 && self.active_layer_index.is_none() && !self.recipe.layers.is_empty() {
            self.active_layer_index = Some(self.recipe.layers.len() - 1);
        }
        self.sync_active_layer_camera();
        if self.active_layer_index.is_none() && clamped != 0 {
            self.camera.mask_overlay_mode = 0;
            self.status_message =
                Some("Add or select an adjustment layer to view its mask".to_owned());
            return;
        }
        self.camera.mask_overlay_mode = clamped;
        self.status_message = Some(match clamped {
            1 => "Mask Overlay: Red Rubylith (M)".to_owned(),
            2 => "Mask Overlay: Grayscale (⌥M)".to_owned(),
            _ => "Mask Overlay: Off".to_owned(),
        });
    }

    pub fn set_mask_overlay_mode_tx(&mut self, mode: i32, tx: &mut Tx) {
        self.set_mask_overlay_mode(mode);
        self.sync_window_state(tx);
    }

    pub fn toggle_red_mask_overlay(&mut self) {
        let next = if self.camera.mask_overlay_mode == 1 {
            0
        } else {
            1
        };
        self.set_mask_overlay_mode(next);
    }

    pub fn toggle_red_mask_overlay_tx(&mut self, tx: &mut Tx) {
        self.toggle_red_mask_overlay();
        self.sync_window_state(tx);
    }

    pub fn toggle_gray_mask_overlay(&mut self) {
        let next = if self.camera.mask_overlay_mode == 2 {
            0
        } else {
            2
        };
        self.set_mask_overlay_mode(next);
    }

    pub fn toggle_gray_mask_overlay_tx(&mut self, tx: &mut Tx) {
        self.toggle_gray_mask_overlay();
        self.sync_window_state(tx);
    }

    fn next_layer_id(&self) -> String {
        let mut n = self.recipe.layers.len() + 1;
        while self
            .recipe
            .layers
            .iter()
            .any(|l| l.id == format!("layer-{n}"))
        {
            n += 1;
        }
        format!("layer-{n}")
    }

    fn next_heal_spot_id(&self) -> String {
        let mut n = self.recipe.heal_spots.len() + 1;
        while self
            .recipe
            .heal_spots
            .iter()
            .any(|h| h.id == format!("heal-{n}"))
        {
            n += 1;
        }
        format!("heal-{n}")
    }

    pub fn add_layer_with_shape(
        &mut self,
        name: String,
        shape: Option<MaskShape>,
    ) -> Option<usize> {
        if self.recipe.layers.len() >= MAX_ADJUSTMENT_LAYERS {
            self.status_message = Some(format!(
                "Maximum {MAX_ADJUSTMENT_LAYERS} adjustment layers reached"
            ));
            return None;
        }
        let id = self.next_layer_id();
        let layer = match shape {
            Some(s) => AdjustmentLayer::new_with_mask(id, name.clone(), s),
            None => AdjustmentLayer::new(id, name.clone()),
        };
        let mut next = self.recipe.clone();
        next.layers.push(layer);
        next.preset_name = None;
        let idx = next.layers.len() - 1;
        self.active_layer_index = Some(idx);
        self.commit_recipe_change(next, format!("Added layer: {name}"));
        Some(idx)
    }

    pub fn add_empty_layer_tx(&mut self, tx: &mut Tx) {
        let n = self.recipe.layers.len() + 1;
        self.add_layer_with_shape(format!("Adjustment {n}"), None);
        self.sync_window_state(tx);
    }

    pub fn add_filled_layer_tx(&mut self, tx: &mut Tx) {
        let n = self.recipe.layers.len() + 1;
        self.add_layer_with_shape(format!("Filled Layer {n}"), Some(MaskShape::Filled));
        self.sync_window_state(tx);
    }

    pub fn add_linear_layer_tx(&mut self, tx: &mut Tx) {
        let n = self.recipe.layers.len() + 1;
        let shape = MaskShape::LinearGradient {
            start: [0.5, 0.16],
            end: [0.5, 0.62],
            feather: 0.75,
        };
        if self
            .add_layer_with_shape(format!("Linear Gradient {n}"), Some(shape))
            .is_some()
        {
            self.set_canvas_tool(CanvasTool::LinearGradient);
        }
        self.sync_window_state(tx);
    }

    pub fn add_radial_layer_tx(&mut self, tx: &mut Tx) {
        let n = self.recipe.layers.len() + 1;
        let shape = MaskShape::RadialGradient {
            center: [0.5, 0.46],
            radius: [0.28, 0.34],
            angle_deg: 0.0,
            feather: 0.45,
        };
        if self
            .add_layer_with_shape(format!("Radial Gradient {n}"), Some(shape))
            .is_some()
        {
            self.set_canvas_tool(CanvasTool::RadialGradient);
        }
        self.sync_window_state(tx);
    }

    pub fn add_luma_layer_tx(&mut self, tx: &mut Tx) {
        let n = self.recipe.layers.len() + 1;
        let shape = MaskShape::LumaRange {
            low: 0.45,
            high: 1.0,
            low_falloff: 0.15,
            high_falloff: 0.05,
        };
        self.add_layer_with_shape(format!("Luma Range {n}"), Some(shape));
        self.sync_window_state(tx);
    }

    fn apply_ai_subject_result(
        &mut self,
        background: bool,
        mask: MaskShape,
        status: AiMaskStatus,
    ) -> Option<usize> {
        let name = if background {
            "AI Background".to_owned()
        } else {
            "AI Subject".to_owned()
        };
        let idx = self.add_layer_with_shape(name.clone(), Some(mask))?;
        let mut msg = format!("{name} · {}", status.compact_badge());
        if let Some(note) = &status.fallback_note {
            msg.push_str(&format!(" ({note})"));
            self.push_toast(
                format!("{name} used fallback"),
                Some(note.clone()),
                ToastTone::Warning,
                None,
            );
        }
        self.last_ai_mask_status = Some(status);
        self.status_message = Some(msg);
        Some(idx)
    }

    pub fn add_ai_subject_layer(&mut self, background: bool) -> Option<usize> {
        self.last_ai_select_used = Some(Instant::now());
        let prompt = if background {
            SmartMaskPrompt::AutoBackground
        } else {
            SmartMaskPrompt::AutoSubject
        };

        let (mask, status) = match generate_smart_mask(&self.image, &prompt, None) {
            Ok(res) => {
                let status = AiMaskStatus::from_result(&res);
                (res.mask, status)
            }
            Err(err) => {
                let mask = generate_heuristic_mask(&self.image, background);
                let status = AiMaskStatus {
                    engine: SegmentationEngine::Heuristic,
                    backend_label: "Heuristic Fallback".to_owned(),
                    elapsed_ms: 0,
                    iou_score: None,
                    instance_count: None,
                    fallback_note: Some(err.to_string()),
                };
                (mask, status)
            }
        };

        self.apply_ai_subject_result(background, mask, status)
    }

    pub fn add_ai_subject_layer_tx(&mut self, background: bool, tx: &mut Tx) {
        self.last_ai_select_used = Some(Instant::now());
        if let Some(handle) = self.app_handle.clone() {
            let prompt = if background {
                SmartMaskPrompt::AutoBackground
            } else {
                SmartMaskPrompt::AutoSubject
            };
            let label = if background {
                "Segmenting background…".to_owned()
            } else {
                "Segmenting subject…".to_owned()
            };
            let req_id = self.ai_seg_request_seq.fetch_add(1, Ordering::AcqRel) + 1;
            let image = self.image.clone();
            let expected_src = self.image.source_path.clone();
            self.ai_segmenting_label = Some(label.clone());
            self.status_message = Some(label);
            self.sync_window_state(tx);

            std::thread::spawn(move || {
                let (mask, status) = match generate_smart_mask(&image, &prompt, None) {
                    Ok(res) => {
                        let status = AiMaskStatus::from_result(&res);
                        (res.mask, status)
                    }
                    Err(err) => {
                        let mask = generate_heuristic_mask(&image, background);
                        let status = AiMaskStatus {
                            engine: SegmentationEngine::Heuristic,
                            backend_label: "Heuristic Fallback".to_owned(),
                            elapsed_ms: 0,
                            iou_score: None,
                            instance_count: None,
                            fallback_note: Some(err.to_string()),
                        };
                        (mask, status)
                    }
                };
                handle.update_if(move |s, tx| {
                    if s.ai_seg_request_seq.load(Ordering::Acquire) != req_id {
                        return false;
                    }
                    s.ai_segmenting_label = None;
                    if s.image.source_path == expected_src
                        && s.apply_ai_subject_result(background, mask, status)
                            .is_some()
                    {
                        s.set_mask_overlay_mode(1);
                    }
                    s.sync_window_state(tx);
                    true
                });
            });
            return;
        }
        if self.add_ai_subject_layer(background).is_some() {
            self.set_mask_overlay_mode(1);
        }
        self.sync_window_state(tx);
    }

    fn apply_ai_select_result(
        &mut self,
        result: Result<SmartMaskResult, darkrune_decode::VisionError>,
    ) -> bool {
        match result {
            Ok(res) => {
                let status = AiMaskStatus::from_result(&res);
                let mut next = self.recipe.clone();
                let target_idx = self
                    .ai_select_target_layer
                    .or(self.active_layer_index)
                    .filter(|&i| i < next.layers.len());

                let layer_idx = if let Some(idx) = target_idx {
                    // Inversion is already baked into the prompt's RasterMask bytes; avoid double-invert.
                    next.layers[idx].inverted = false;
                    if let Some(mi) = next.layers[idx]
                        .masks
                        .iter()
                        .rposition(|m| matches!(m.shape, MaskShape::RasterMask { .. }))
                    {
                        next.layers[idx].masks[mi].shape = res.mask;
                    } else if next.layers[idx].masks.len() < MAX_MASKS_PER_LAYER {
                        next.layers[idx].masks.push(LayerMaskItem::new(res.mask));
                    } else if let Some(last) = next.layers[idx].masks.last_mut() {
                        last.shape = res.mask;
                    }
                    idx
                } else {
                    if next.layers.len() >= MAX_ADJUSTMENT_LAYERS {
                        self.status_message = Some(format!(
                            "Maximum {MAX_ADJUSTMENT_LAYERS} adjustment layers reached"
                        ));
                        return false;
                    }
                    let id = self.next_layer_id();
                    next.layers.push(AdjustmentLayer::new_with_mask(
                        id,
                        "AI Selection".to_owned(),
                        res.mask,
                    ));
                    next.layers.len() - 1
                };

                next.preset_name = None;
                self.active_layer_index = Some(layer_idx);
                self.ai_select_target_layer = Some(layer_idx);
                let mut msg = format!("AI Select · {}", status.compact_badge());
                if let Some(note) = &status.fallback_note {
                    msg.push_str(&format!(" ({note})"));
                }
                self.last_ai_mask_status = Some(status);
                self.commit_recipe_change(next, msg);
                if self.camera.mask_overlay_mode == 0 {
                    self.camera.mask_overlay_mode = 1;
                }
                self.sync_active_layer_camera();
                true
            }
            Err(err) => {
                let err_str = err.to_string();
                self.status_message = Some(format!("AI Select failed: {err_str}"));
                self.push_toast("AI Select failed", Some(err_str), ToastTone::Error, None);
                false
            }
        }
    }

    /// Runs interactive `AI Select` segmentation for current `ai_select_points` + `ai_select_bbox`,
    /// offloading inference to a worker thread when a live `AppHandle` is attached so the 120Hz UI
    /// thread never stalls during ONNX model loading or encoding.
    pub fn run_ai_select_segmentation(&mut self) -> bool {
        if self.ai_select_points.is_empty() && self.ai_select_bbox.is_none() {
            return false;
        }
        self.last_ai_select_used = Some(Instant::now());
        let prompt = SmartMaskPrompt::Interactive {
            points: self.ai_select_points.clone(),
            bbox: self.ai_select_bbox,
            invert: self.ai_select_invert,
        };
        if let Some(handle) = self.app_handle.clone() {
            let req_id = self.ai_seg_request_seq.fetch_add(1, Ordering::AcqRel) + 1;
            let image = self.image.clone();
            let expected_src = self.image.source_path.clone();
            self.ai_segmenting_label = Some("Segmenting selection…".to_owned());
            self.status_message = self.ai_segmenting_label.clone();

            std::thread::spawn(move || {
                let result = generate_smart_mask(&image, &prompt, None);
                handle.update_if(move |s, tx| {
                    if s.ai_seg_request_seq.load(Ordering::Acquire) != req_id {
                        return false;
                    }
                    s.ai_segmenting_label = None;
                    if s.image.source_path == expected_src {
                        s.apply_ai_select_result(result);
                    }
                    s.sync_window_state(tx);
                    true
                });
            });
            return true;
        }
        let result = generate_smart_mask(&self.image, &prompt, None);
        self.apply_ai_select_result(result)
    }

    /// Appends a normalized `[0, 1]` prompt point (`+ Include` or `− Exclude`) and segments immediately.
    pub fn ai_select_add_point(&mut self, u: f32, v: f32, positive: bool) -> bool {
        if self.ai_select_points.len() >= MAX_PROMPT_POINTS {
            self.status_message = Some(format!(
                "Maximum {MAX_PROMPT_POINTS} AI Select prompt points reached"
            ));
            return false;
        }
        self.ai_select_points
            .push(PromptPoint::new(u, v, positive).sanitized());
        self.run_ai_select_segmentation()
    }

    /// Sets the interactive bounding box (`PromptBox`) and runs segmentation immediately.
    pub fn ai_select_set_bbox(&mut self, bbox: PromptBox) -> bool {
        let clean = bbox.sanitized();
        if !clean.is_valid() {
            return false;
        }
        self.ai_select_bbox = Some(clean);
        self.ai_select_bbox_preview = None;
        self.run_ai_select_segmentation()
    }

    /// Toggles `AI Select` mask inversion and re-segments (or flips active layer invert if no prompts).
    pub fn ai_select_toggle_invert(&mut self) -> bool {
        self.ai_select_invert = !self.ai_select_invert;
        if !self.ai_select_points.is_empty() || self.ai_select_bbox.is_some() {
            self.run_ai_select_segmentation()
        } else {
            self.toggle_active_layer_invert()
        }
    }

    pub fn ai_select_toggle_invert_tx(&mut self, tx: &mut Tx) {
        if self.ai_select_toggle_invert() {
            self.sync_window_state(tx);
        }
    }

    /// Clears interactive prompt points & bounding box without discarding the active layer mask.
    pub fn ai_select_clear_points(&mut self) {
        self.ai_select_points.clear();
        self.ai_select_bbox = None;
        self.ai_select_bbox_preview = None;
        self.ai_select_invert = false;
        self.status_message = Some("Cleared AI Select prompts".to_owned());
    }

    pub fn ai_select_clear_points_tx(&mut self, tx: &mut Tx) {
        self.ai_select_clear_points();
        self.sync_window_state(tx);
    }

    /// Finishes the interactive `AI Select` session, keeping the mask and returning to Hand cursor.
    pub fn ai_select_done(&mut self) {
        self.ai_select_points.clear();
        self.ai_select_bbox = None;
        self.ai_select_bbox_preview = None;
        self.ai_select_invert = false;
        self.ai_select_target_layer = None;
        self.set_canvas_tool(CanvasTool::Hand);
    }

    pub fn ai_select_done_tx(&mut self, tx: &mut Tx) {
        self.ai_select_done();
        self.sync_window_state(tx);
    }

    /// Clears all interactive AI Select prompt state & telemetry when switching photos.
    pub fn reset_ai_select_for_photo_switch(&mut self) {
        self.ai_select_points.clear();
        self.ai_select_bbox = None;
        self.ai_select_bbox_preview = None;
        self.ai_select_invert = false;
        self.ai_select_target_layer = None;
        self.last_ai_mask_status = None;
    }

    pub fn duplicate_layer_tx(&mut self, idx: usize, tx: &mut Tx) {
        if idx >= self.recipe.layers.len() || self.recipe.layers.len() >= MAX_ADJUSTMENT_LAYERS {
            return;
        }
        let mut cloned = self.recipe.layers[idx].clone();
        cloned.id = self.next_layer_id();
        cloned.name = format!("{} Copy", cloned.name);
        let mut next = self.recipe.clone();
        let insert_at = idx + 1;
        next.layers.insert(insert_at, cloned);
        next.preset_name = None;
        if let Some(t) = self.ai_select_target_layer
            && insert_at <= t
        {
            self.ai_select_target_layer = Some(t + 1);
        }
        self.active_layer_index = Some(insert_at);
        self.commit_recipe_change(next, "Duplicated adjustment layer");
        self.sync_window_state(tx);
    }

    pub fn remove_layer(&mut self, idx: usize) -> bool {
        if idx >= self.recipe.layers.len() {
            return false;
        }
        let mut next = self.recipe.clone();
        let removed = next.layers.remove(idx);
        next.preset_name = None;
        if next.layers.is_empty() {
            self.active_layer_index = None;
        } else if let Some(cur) = self.active_layer_index {
            if cur >= next.layers.len() {
                self.active_layer_index = Some(next.layers.len() - 1);
            } else if idx < cur {
                self.active_layer_index = Some(cur - 1);
            }
        }
        if let Some(t) = self.ai_select_target_layer {
            if t == idx {
                self.ai_select_target_layer = None;
                self.ai_select_points.clear();
                self.ai_select_bbox = None;
                self.ai_select_bbox_preview = None;
                self.ai_select_invert = false;
            } else if idx < t {
                self.ai_select_target_layer = Some(t - 1);
            }
        }
        self.commit_recipe_change(next, format!("Deleted layer: {}", removed.name));
        true
    }

    pub fn remove_layer_tx(&mut self, idx: usize, tx: &mut Tx) {
        if self.remove_layer(idx) {
            self.sync_window_state(tx);
        }
    }

    pub fn move_layer(&mut self, idx: usize, delta: isize) -> bool {
        let len = self.recipe.layers.len();
        if idx >= len {
            return false;
        }
        let target = idx as isize + delta;
        if target < 0 || target >= len as isize {
            return false;
        }
        let target = target as usize;
        let mut next = self.recipe.clone();
        next.layers.swap(idx, target);
        next.preset_name = None;
        if self.active_layer_index == Some(idx) {
            self.active_layer_index = Some(target);
        } else if self.active_layer_index == Some(target) {
            self.active_layer_index = Some(idx);
        }
        if self.ai_select_target_layer == Some(idx) {
            self.ai_select_target_layer = Some(target);
        } else if self.ai_select_target_layer == Some(target) {
            self.ai_select_target_layer = Some(idx);
        }
        self.commit_recipe_change(next, "Reordered adjustment layer");
        true
    }

    pub fn move_layer_tx(&mut self, idx: usize, delta: isize, tx: &mut Tx) {
        if self.move_layer(idx, delta) {
            self.sync_window_state(tx);
        }
    }

    pub fn toggle_layer_enabled_tx(&mut self, idx: usize, tx: &mut Tx) {
        if idx >= self.recipe.layers.len() {
            return;
        }
        let mut next = self.recipe.clone();
        next.layers[idx].enabled = !next.layers[idx].enabled;
        let on = next.layers[idx].enabled;
        let name = next.layers[idx].name.clone();
        self.commit_recipe_change(
            next,
            format!("{}: {}", name, if on { "Visible" } else { "Hidden" }),
        );
        self.sync_window_state(tx);
    }

    pub fn toggle_active_layer_invert(&mut self) -> bool {
        let Some(idx) = self.active_layer_index else {
            return false;
        };
        if idx >= self.recipe.layers.len() {
            return false;
        }
        let mut next = self.recipe.clone();
        next.layers[idx].inverted = !next.layers[idx].inverted;
        let inv = next.layers[idx].inverted;
        self.commit_recipe_change(
            next,
            if inv {
                "Inverted active layer mask"
            } else {
                "Restored active layer mask polarity"
            },
        );
        true
    }

    pub fn toggle_active_layer_invert_tx(&mut self, tx: &mut Tx) {
        if self.toggle_active_layer_invert() {
            self.sync_window_state(tx);
        }
    }

    pub fn clear_active_layer_masks_tx(&mut self, tx: &mut Tx) {
        let Some(idx) = self.active_layer_index else {
            return;
        };
        if idx >= self.recipe.layers.len() {
            return;
        }
        let mut next = self.recipe.clone();
        next.layers[idx].masks.clear();
        next.layers[idx].inverted = false;
        self.commit_recipe_change(next, "Cleared active layer masks");
        self.sync_window_state(tx);
    }

    pub fn reset_active_layer_adjustments_tx(&mut self, tx: &mut Tx) {
        let Some(idx) = self.active_layer_index else {
            return;
        };
        if idx >= self.recipe.layers.len() {
            return;
        }
        let mut next = self.recipe.clone();
        next.layers[idx].adjustments = LocalAdjustments::default();
        self.commit_recipe_change(next, "Reset local adjustments on active layer");
        self.sync_window_state(tx);
    }

    pub fn add_mask_to_active_layer(&mut self, shape: MaskShape) -> bool {
        let Some(idx) = self.active_layer_index else {
            return false;
        };
        if idx >= self.recipe.layers.len()
            || self.recipe.layers[idx].masks.len() >= MAX_MASKS_PER_LAYER
        {
            return false;
        }
        let label = shape.kind_label();
        let mut next = self.recipe.clone();
        next.layers[idx].masks.push(LayerMaskItem::new(shape));
        self.commit_recipe_change(next, format!("Added {label} mask to layer"));
        true
    }

    pub fn add_mask_to_active_layer_tx(&mut self, shape: MaskShape, tx: &mut Tx) {
        if self.add_mask_to_active_layer(shape) {
            self.sync_window_state(tx);
        }
    }

    pub fn set_layer_mask_op(
        &mut self,
        layer_idx: usize,
        mask_idx: usize,
        op: MaskCombineOp,
    ) -> bool {
        if layer_idx >= self.recipe.layers.len()
            || mask_idx >= self.recipe.layers[layer_idx].masks.len()
        {
            return false;
        }
        let mut next = self.recipe.clone();
        next.layers[layer_idx].masks[mask_idx].op = op;
        self.commit_recipe_change(next, format!("Mask combine mode: {}", op.label()));
        true
    }

    pub fn set_layer_mask_op_tx(
        &mut self,
        layer_idx: usize,
        mask_idx: usize,
        op: MaskCombineOp,
        tx: &mut Tx,
    ) {
        if self.set_layer_mask_op(layer_idx, mask_idx, op) {
            self.sync_window_state(tx);
        }
    }

    pub fn toggle_layer_mask_invert_tx(&mut self, layer_idx: usize, mask_idx: usize, tx: &mut Tx) {
        if layer_idx >= self.recipe.layers.len()
            || mask_idx >= self.recipe.layers[layer_idx].masks.len()
        {
            return;
        }
        let mut next = self.recipe.clone();
        next.layers[layer_idx].masks[mask_idx].inverted =
            !next.layers[layer_idx].masks[mask_idx].inverted;
        self.commit_recipe_change(next, "Toggled mask item polarity");
        self.sync_window_state(tx);
    }

    pub fn remove_layer_mask_tx(&mut self, layer_idx: usize, mask_idx: usize, tx: &mut Tx) {
        if layer_idx >= self.recipe.layers.len()
            || mask_idx >= self.recipe.layers[layer_idx].masks.len()
        {
            return;
        }
        let mut next = self.recipe.clone();
        next.layers[layer_idx].masks.remove(mask_idx);
        self.commit_recipe_change(next, "Removed mask from layer");
        self.sync_window_state(tx);
    }

    #[cfg(test)]
    pub fn add_heal_spot(
        &mut self,
        target: [f32; 2],
        source: Option<[f32; 2]>,
        mode: HealMode,
    ) -> Option<usize> {
        if self.recipe.heal_spots.len() >= MAX_HEAL_SPOTS {
            self.status_message =
                Some(format!("Maximum {MAX_HEAL_SPOTS} heal/clone spots reached"));
            return None;
        }
        let id = self.next_heal_spot_id();
        let radius = self.heal_radius.clamp(0.004, 0.15);
        let src = source.unwrap_or_else(|| HealSpot::auto_source_for_target(target, radius));
        let spot = HealSpot {
            id,
            target,
            source: src,
            radius,
            feather: self.heal_feather.clamp(0.0, 1.0),
            opacity: self.heal_opacity.clamp(0.0, 1.0),
            mode,
        }
        .sanitized();
        let mut next = self.recipe.clone();
        next.heal_spots.push(spot);
        next.preset_name = None;
        let idx = next.heal_spots.len() - 1;
        self.commit_recipe_change(next, format!("Placed {} spot #{}", mode.label(), idx + 1));
        Some(idx)
    }

    pub fn remove_heal_spot_tx(&mut self, idx: usize, tx: &mut Tx) {
        if idx >= self.recipe.heal_spots.len() {
            return;
        }
        let mut next = self.recipe.clone();
        next.heal_spots.remove(idx);
        self.commit_recipe_change(next, format!("Removed retouch spot #{}", idx + 1));
        self.sync_window_state(tx);
    }

    pub fn clear_heal_spots(&mut self) {
        if self.recipe.heal_spots.is_empty() {
            return;
        }
        let mut next = self.recipe.clone();
        next.heal_spots.clear();
        self.commit_recipe_change(next, "Cleared all Heal & Clone spots");
    }

    pub fn clear_heal_spots_tx(&mut self, tx: &mut Tx) {
        self.clear_heal_spots();
        self.sync_window_state(tx);
    }

    /// Interactive canvas drag start for AI Select, Brush, Eraser, Linear/Radial Gradient, and Heal/Clone.
    pub fn begin_canvas_tool_drag(&mut self, local_x: f32, local_y: f32) {
        let Some([su, sv]) = self.viewport_local_to_source_uv(local_x, local_y) else {
            return;
        };
        if self.active_tool == CanvasTool::MagicBrush {
            self.magic_brush_click([su.clamp(0.0, 1.0), sv.clamp(0.0, 1.0)]);
            return;
        }
        if self.active_tool == CanvasTool::AiSelect {
            self.layer_drag = Some(LayerDragState::AiSelect {
                start_uv: [su, sv],
                current_uv: [su, sv],
                start_local: [local_x, local_y],
                shift_held: self.current_mods.shift,
                alt_held: self.current_mods.alt,
                dragging_box: false,
            });
            self.ai_select_bbox_preview = None;
            return;
        }
        if self.drag_undo_snapshot.is_none() {
            self.drag_undo_snapshot = Some(self.recipe.clone());
        }
        match self.active_tool {
            CanvasTool::Hand | CanvasTool::AiSelect | CanvasTool::MagicBrush => {}
            CanvasTool::Brush | CanvasTool::Eraser => {
                let erase = self.active_tool == CanvasTool::Eraser;
                let layer_idx = match self.active_layer_index {
                    Some(i) if i < self.recipe.layers.len() => i,
                    _ => {
                        if self.recipe.layers.len() >= MAX_ADJUSTMENT_LAYERS {
                            self.drag_undo_snapshot = None;
                            return;
                        }
                        let id = self.next_layer_id();
                        let n = self.recipe.layers.len() + 1;
                        self.recipe
                            .layers
                            .push(AdjustmentLayer::new(id, format!("Brush Layer {n}")));
                        let idx = self.recipe.layers.len() - 1;
                        self.active_layer_index = Some(idx);
                        idx
                    }
                };
                let mask_idx = if let Some(mi) = self.recipe.layers[layer_idx]
                    .masks
                    .iter()
                    .rposition(|m| matches!(m.shape, MaskShape::BrushStrokes { .. }))
                {
                    mi
                } else if self.recipe.layers[layer_idx].masks.len() < MAX_MASKS_PER_LAYER {
                    self.recipe.layers[layer_idx].masks.push(LayerMaskItem::new(
                        MaskShape::BrushStrokes {
                            strokes: Vec::new(),
                        },
                    ));
                    self.recipe.layers[layer_idx].masks.len() - 1
                } else {
                    self.drag_undo_snapshot = None;
                    return;
                };
                let dab = BrushDab {
                    x: su,
                    y: sv,
                    radius: self.brush_radius,
                    hardness: self.brush_hardness,
                    opacity: self.brush_opacity,
                    erase,
                }
                .sanitized();
                if let MaskShape::BrushStrokes { strokes } =
                    &mut self.recipe.layers[layer_idx].masks[mask_idx].shape
                    && strokes.len() < MAX_BRUSH_DABS_PER_MASK
                {
                    strokes.push(dab);
                }
                self.layer_drag = Some(LayerDragState::Brush {
                    layer_idx,
                    mask_idx,
                    erase,
                });
                self.sync_active_layer_camera();
            }
            CanvasTool::LinearGradient => {
                let layer_idx = match self.active_layer_index {
                    Some(i) if i < self.recipe.layers.len() => i,
                    _ => {
                        if self.recipe.layers.len() >= MAX_ADJUSTMENT_LAYERS {
                            self.drag_undo_snapshot = None;
                            return;
                        }
                        let id = self.next_layer_id();
                        let n = self.recipe.layers.len() + 1;
                        self.recipe
                            .layers
                            .push(AdjustmentLayer::new(id, format!("Linear Gradient {n}")));
                        let idx = self.recipe.layers.len() - 1;
                        self.active_layer_index = Some(idx);
                        idx
                    }
                };
                let shape = MaskShape::LinearGradient {
                    start: [su, sv],
                    end: [su, (sv + 0.02).min(1.0)],
                    feather: 0.75,
                };
                let mask_idx = if let Some(mi) = self.recipe.layers[layer_idx]
                    .masks
                    .iter()
                    .rposition(|m| matches!(m.shape, MaskShape::LinearGradient { .. }))
                {
                    self.recipe.layers[layer_idx].masks[mi].shape = shape;
                    mi
                } else if self.recipe.layers[layer_idx].masks.len() < MAX_MASKS_PER_LAYER {
                    self.recipe.layers[layer_idx]
                        .masks
                        .push(LayerMaskItem::new(shape));
                    self.recipe.layers[layer_idx].masks.len() - 1
                } else {
                    self.drag_undo_snapshot = None;
                    return;
                };
                self.layer_drag = Some(LayerDragState::Linear {
                    layer_idx,
                    mask_idx,
                    start_uv: [su, sv],
                });
                self.sync_active_layer_camera();
            }
            CanvasTool::RadialGradient => {
                let layer_idx = match self.active_layer_index {
                    Some(i) if i < self.recipe.layers.len() => i,
                    _ => {
                        if self.recipe.layers.len() >= MAX_ADJUSTMENT_LAYERS {
                            self.drag_undo_snapshot = None;
                            return;
                        }
                        let id = self.next_layer_id();
                        let n = self.recipe.layers.len() + 1;
                        self.recipe
                            .layers
                            .push(AdjustmentLayer::new(id, format!("Radial Gradient {n}")));
                        let idx = self.recipe.layers.len() - 1;
                        self.active_layer_index = Some(idx);
                        idx
                    }
                };
                let shape = MaskShape::RadialGradient {
                    center: [su, sv],
                    radius: [0.05, 0.05],
                    angle_deg: 0.0,
                    feather: 0.45,
                };
                let mask_idx = if let Some(mi) = self.recipe.layers[layer_idx]
                    .masks
                    .iter()
                    .rposition(|m| matches!(m.shape, MaskShape::RadialGradient { .. }))
                {
                    self.recipe.layers[layer_idx].masks[mi].shape = shape;
                    mi
                } else if self.recipe.layers[layer_idx].masks.len() < MAX_MASKS_PER_LAYER {
                    self.recipe.layers[layer_idx]
                        .masks
                        .push(LayerMaskItem::new(shape));
                    self.recipe.layers[layer_idx].masks.len() - 1
                } else {
                    self.drag_undo_snapshot = None;
                    return;
                };
                self.layer_drag = Some(LayerDragState::Radial {
                    layer_idx,
                    mask_idx,
                    center_uv: [su, sv],
                });
                self.sync_active_layer_camera();
            }
            CanvasTool::Heal | CanvasTool::Clone => {
                if self.recipe.heal_spots.len() >= MAX_HEAL_SPOTS {
                    self.drag_undo_snapshot = None;
                    self.status_message =
                        Some(format!("Maximum {MAX_HEAL_SPOTS} heal/clone spots reached"));
                    return;
                }
                let mode = if self.active_tool == CanvasTool::Clone {
                    HealMode::Clone
                } else {
                    HealMode::Heal
                };
                let id = self.next_heal_spot_id();
                let radius = self.heal_radius.clamp(0.004, 0.15);
                let spot = HealSpot {
                    id,
                    target: [su, sv],
                    source: HealSpot::auto_source_for_target([su, sv], radius),
                    radius,
                    feather: self.heal_feather.clamp(0.0, 1.0),
                    opacity: self.heal_opacity.clamp(0.0, 1.0),
                    mode,
                }
                .sanitized();
                self.recipe.heal_spots.push(spot);
                let spot_idx = self.recipe.heal_spots.len() - 1;
                self.layer_drag = Some(LayerDragState::Heal { spot_idx });
            }
        }
    }

    pub fn update_canvas_tool_drag(&mut self, local_x: f32, local_y: f32) {
        let Some(drag) = self.layer_drag else {
            return;
        };
        let Some([su, sv]) = self.viewport_local_to_source_uv(local_x, local_y) else {
            return;
        };
        match drag {
            LayerDragState::AiSelect {
                start_uv,
                start_local,
                shift_held,
                alt_held,
                dragging_box,
                ..
            } => {
                let shift_now = shift_held || self.current_mods.shift;
                let moved = (local_x - start_local[0]).hypot(local_y - start_local[1]);
                let is_box = dragging_box || (shift_now && moved >= 4.0);
                self.layer_drag = Some(LayerDragState::AiSelect {
                    start_uv,
                    current_uv: [su, sv],
                    start_local,
                    shift_held: shift_now,
                    alt_held,
                    dragging_box: is_box,
                });
                if is_box {
                    self.ai_select_bbox_preview =
                        Some(PromptBox::new(start_uv[0], start_uv[1], su, sv).sanitized());
                }
            }
            LayerDragState::Brush {
                layer_idx,
                mask_idx,
                erase,
            } => {
                if let Some(layer) = self.recipe.layers.get_mut(layer_idx)
                    && let Some(mask) = layer.masks.get_mut(mask_idx)
                    && let MaskShape::BrushStrokes { strokes } = &mut mask.shape
                {
                    let spacing = (self.brush_radius * 0.25).max(0.004);
                    let far_enough = strokes.last().is_none_or(|prev| {
                        let dx = su - prev.x;
                        let dy = sv - prev.y;
                        (dx * dx + dy * dy).sqrt() >= spacing
                    });
                    if far_enough && strokes.len() < MAX_BRUSH_DABS_PER_MASK {
                        strokes.push(
                            BrushDab {
                                x: su,
                                y: sv,
                                radius: self.brush_radius,
                                hardness: self.brush_hardness,
                                opacity: self.brush_opacity,
                                erase,
                            }
                            .sanitized(),
                        );
                    }
                }
            }
            LayerDragState::Linear {
                layer_idx,
                mask_idx,
                start_uv,
            } => {
                if let Some(layer) = self.recipe.layers.get_mut(layer_idx)
                    && let Some(mask) = layer.masks.get_mut(mask_idx)
                    && let MaskShape::LinearGradient { start, end, .. } = &mut mask.shape
                {
                    *start = start_uv;
                    *end = [su, sv];
                }
            }
            LayerDragState::Radial {
                layer_idx,
                mask_idx,
                center_uv,
            } => {
                if let Some(layer) = self.recipe.layers.get_mut(layer_idx)
                    && let Some(mask) = layer.masks.get_mut(mask_idx)
                    && let MaskShape::RadialGradient { center, radius, .. } = &mut mask.shape
                {
                    *center = center_uv;
                    radius[0] = (su - center_uv[0]).abs().clamp(0.02, 1.0);
                    radius[1] = (sv - center_uv[1]).abs().clamp(0.02, 1.0);
                }
            }
            LayerDragState::Heal { spot_idx } => {
                if let Some(spot) = self.recipe.heal_spots.get_mut(spot_idx) {
                    spot.source = [su.clamp(0.0, 1.0), sv.clamp(0.0, 1.0)];
                }
            }
        }
    }

    pub fn finish_canvas_tool_drag(&mut self) {
        if let Some(LayerDragState::Brush {
            layer_idx,
            mask_idx,
            ..
        }) = self.layer_drag
        {
            self.auto_mask_finish_brush_drag(layer_idx, mask_idx);
        }
        if let Some(LayerDragState::AiSelect {
            start_uv,
            current_uv,
            shift_held,
            alt_held,
            dragging_box,
            ..
        }) = self.layer_drag.take()
        {
            self.ai_select_bbox_preview = None;
            let candidate_box =
                PromptBox::new(start_uv[0], start_uv[1], current_uv[0], current_uv[1]).sanitized();
            if (dragging_box || shift_held) && candidate_box.is_valid() {
                self.ai_select_set_bbox(candidate_box);
            } else {
                let positive = self.ai_select_include_mode && !alt_held;
                self.ai_select_add_point(start_uv[0], start_uv[1], positive);
            }
            return;
        }
        self.layer_drag = None;
        self.recipe.preset_name = None;
        self.catalog.update_active_recipe(self.recipe.clone());
        if let Some(prev) = self.drag_undo_snapshot.take()
            && prev != self.recipe
        {
            self.history.push(prev);
        }
        self.recompute_histogram();
    }

    pub fn end_canvas_tool_drag_tx(&mut self, tx: &mut Tx) {
        self.finish_canvas_tool_drag();
        self.sync_window_state(tx);
    }

    /// Projects a source-image UV `[su, sv]` (`0..=1`) into viewport local coordinates (points)
    /// for crisp Capture One vector canvas guides (Linear/Radial Gradient & Heal/Clone pins).
    pub fn source_uv_to_viewport_local(&self, uv: [f32; 2], vw_pts: f32, vh_pts: f32) -> [f32; 2] {
        let scale = self.viewport_scale.max(1.0);
        let slot_w = (vw_pts * scale).max(1.0);
        let slot_h = (vh_pts * scale).max(1.0);
        let geo = &self.recipe.geometry;
        let [ori_w, ori_h] = geo.oriented_size(self.image.width, self.image.height);
        let [cx, cy, cw, ch] = geo.sanitized_crop();

        // Un-rotate first via quarter_turns(), then un-flip (exact inverse of oriented_to_source_uv_unclamped).
        let (mut ou, mut ov) = match geo.quarter_turns() {
            1 => (1.0 - uv[1], uv[0]),
            2 => (1.0 - uv[0], 1.0 - uv[1]),
            3 => (uv[1], 1.0 - uv[0]),
            _ => (uv[0], uv[1]),
        };
        if geo.flip_h {
            ou = 1.0 - ou;
        }
        if geo.flip_v {
            ov = 1.0 - ov;
        }

        let (frame_w, frame_h, frame_u, frame_v) = if self.camera.crop_mode {
            (ori_w as f32, ori_h as f32, ou, ov)
        } else {
            (
                (ori_w as f32 * cw).max(1.0),
                (ori_h as f32 * ch).max(1.0),
                (ou - cx) / cw.max(1e-4),
                (ov - cy) / ch.max(1e-4),
            )
        };

        let pad = 28.0_f32;
        let avail_w = (slot_w - pad * 2.0).max(1.0);
        let avail_h = (slot_h - pad * 2.0).max(1.0);
        let fit_scale = (avail_w / frame_w).min(avail_h / frame_h);
        let fitted_w = frame_w * fit_scale;
        let fitted_h = frame_h * fit_scale;

        let zoom = self.camera.zoom.max(0.05);
        let pan_x = self.camera.pan[0] * slot_w * 0.5;
        let pan_y = self.camera.pan[1] * slot_h * 0.5;
        let (sn, cs) = self.camera.rotation_deg.to_radians().sin_cos();

        let rx = (frame_u - 0.5) * fitted_w * zoom;
        let ry = (frame_v - 0.5) * fitted_h * zoom;
        let px = rx * cs - ry * sn + pan_x;
        let py = rx * sn + ry * cs + pan_y;

        [(px / slot_w + 0.5) * vw_pts, (py / slot_h + 0.5) * vh_pts]
    }

    // -------------------------------------------------------------------------
    // Phase 5: Film Negative Conversion, Proof Margin, 4-Folder Sessions,
    // Hot Folder Auto-Ingest, External Editor Handoff & Custom Shortcuts
    // -------------------------------------------------------------------------

    pub fn set_processing_mode(&mut self, mode: ProcessingMode) {
        if self.recipe.processing_mode == mode {
            return;
        }
        let mut next = self.recipe.clone();
        next.processing_mode = mode;
        next.preset_name = None;
        if mode != ProcessingMode::FilmNegative {
            self.film_base_picker_active = false;
        }
        self.commit_recipe_change(next, format!("Processing mode: {}", mode.label()));
    }

    pub fn set_processing_mode_tx(&mut self, mode: ProcessingMode, tx: &mut Tx) {
        self.set_processing_mode(mode);
        self.sync_window_state(tx);
    }

    pub fn toggle_film_base_picker_tx(&mut self, tx: &mut Tx) {
        let next = !self.film_base_picker_active;
        self.clear_all_pickers();
        self.film_base_picker_active = next;
        if self.film_base_picker_active {
            self.active_tool = CanvasTool::Hand;
            self.camera.crop_mode = false;
            self.switch_builtin_tab_preserving_pickers(InspectorTab::Light);
            self.film_neg_open = true;
            self.status_message =
                Some("Film Base Picker — click unexposed orange film border on photo".to_owned());
        } else {
            self.status_message = Some("Cancelled Film Base Picker".to_owned());
        }
        self.bump_all_ui_revs();
        self.sync_window_state(tx);
    }

    /// Samples a 3×3 raw pre-grade linear patch under the viewport click, switches to
    /// `ProcessingMode::FilmNegative`, and calibrates the C-41 orange film base mask.
    pub fn pick_film_base_at_viewport(&mut self, local_x: f32, local_y: f32) -> bool {
        let Some([su, sv]) = self.viewport_local_to_source_uv(local_x, local_y) else {
            self.film_base_picker_active = false;
            self.status_message = Some("Click inside the photo to sample the film base".to_owned());
            return false;
        };
        let avg = self.sample_raw_patch_linear(su, sv, 1);
        let mut next = self.recipe.clone();
        let base = next.convert_film_negative_from_base(avg);
        next.preset_name = None;
        self.film_base_picker_active = false;
        self.commit_recipe_change(
            next,
            format!(
                "Converted Film Negative (Base RGB {:.2}, {:.2}, {:.2})",
                base[0], base[1], base[2]
            ),
        );
        true
    }

    pub fn pick_film_base_at_viewport_tx(&mut self, local_x: f32, local_y: f32, tx: &mut Tx) {
        self.pick_film_base_at_viewport(local_x, local_y);
        self.sync_window_state(tx);
    }

    pub fn convert_film_negative_auto_tx(&mut self, tx: &mut Tx) {
        // Sample near top-left border (typical film rebate / neutral border) with safe fallback
        let avg = self.sample_raw_patch_linear(0.03, 0.03, 2);
        let mut next = self.recipe.clone();
        let base = next.convert_film_negative_from_base(avg);
        next.preset_name = None;
        self.commit_recipe_change(
            next,
            format!(
                "Converted Film Negative (Auto Base {:.2}, {:.2}, {:.2})",
                base[0], base[1], base[2]
            ),
        );
        self.sync_window_state(tx);
    }

    pub fn reset_film_negative_tx(&mut self, tx: &mut Tx) {
        let mut next = self.recipe.clone();
        next.film_negative = FilmNegativeParams::default();
        next.preset_name = None;
        self.commit_recipe_change(next, "Reset Film Negative conversion parameters");
        self.sync_window_state(tx);
    }

    pub fn set_proof_margin(&mut self, margin: ProofMargin) {
        self.proof_margin = margin;
        self.save_app_settings();
        self.status_message = Some(format!(
            "Proof Margin: {} ({})",
            margin.label(),
            margin.effective_pt_label()
        ));
    }

    pub fn set_proof_margin_tx(&mut self, margin: ProofMargin, tx: &mut Tx) {
        self.set_proof_margin(margin);
        self.sync_window_state(tx);
    }

    pub fn cycle_proof_margin(&mut self) {
        let next = self.proof_margin.next();
        self.set_proof_margin(next);
    }

    pub fn cycle_proof_margin_tx(&mut self, tx: &mut Tx) {
        self.cycle_proof_margin();
        self.sync_window_state(tx);
    }

    /// Creates a Capture One 4-folder session (`Capture/`, `Selects/`, `Output/`, `Trash/`)
    /// and opens `Capture/` as the active session folder.
    pub fn create_capture_one_session_tx(&mut self, root: PathBuf, tx: &mut Tx) {
        match create_capture_one_session(&root) {
            Ok(layout) => {
                self.open_folder_tx(layout.capture.clone(), tx);
                let _ = self.start_hot_folder_watch(layout.capture.clone());
                self.status_message = Some(format!(
                    "Created Capture One Session (Capture/Selects/Output/Trash) in {}",
                    root.display()
                ));
                self.sync_window_state(tx);
            }
            Err(err) => {
                self.status_message = Some(format!("Create session failed: {err}"));
            }
        }
    }

    /// Safely moves the active photo + `.darkrune-edit.json` sidecar into `Selects/` (`⌘J`)
    /// without ever clobbering existing files.
    pub fn move_active_to_selects_tx(&mut self, tx: &mut Tx) {
        if self.demo_mode {
            self.status_message = Some("Open a photo from disk to move it to Selects/".to_owned());
            return;
        }
        let Some(photo_path) = self.image.source_path.clone() else {
            self.status_message = Some("No disk photo active to move to Selects/".to_owned());
            return;
        };
        let Some(parent) = photo_path.parent() else {
            return;
        };
        let selects_dir = if parent
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("Capture"))
        {
            parent
                .parent()
                .map(|root| root.join("Selects"))
                .unwrap_or_else(|| parent.join("Selects"))
        } else {
            parent.join("Selects")
        };

        if let Some(idx) = self.catalog.active_index {
            self.autosave_dirty_entry_sidecar(idx);
        }
        match move_photo_with_sidecar(&photo_path, &selects_dir) {
            Ok(dest) => {
                let name = dest
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "photo".to_owned());
                if let Some(idx) = self.catalog.active_index
                    && idx < self.catalog.entries.len()
                {
                    self.catalog.entries.remove(idx);
                    if self.catalog.entries.is_empty() {
                        self.catalog.active_index = None;
                    } else {
                        self.catalog.active_index = Some(idx.min(self.catalog.entries.len() - 1));
                        self.load_active_catalog_photo_tx(tx);
                    }
                }
                self.status_message = Some(format!("Moved {name} + sidecar → Selects/"));
                self.sync_window_state(tx);
            }
            Err(err) => {
                self.status_message = Some(format!("Move to Selects failed: {err}"));
            }
        }
    }

    /// Non-destructively exports a full-resolution 16-bit TIFF sibling (`<stem>_edit.tif`)
    /// without ever touching the original RAW, then opens it in macOS's default external editor.
    pub fn edit_with_external_editor_tx(&mut self, tx: &mut Tx) {
        let Some(src) = self.image.source_path.clone() else {
            self.status_message =
                Some("Open a photo from disk to use Edit With External Editor…".to_owned());
            return;
        };
        let parent = src.parent().unwrap_or_else(|| Path::new("."));
        let stem = src
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "photo".to_owned());
        let mut dest = parent.join(format!("{stem}_edit.tif"));
        let mut suffix = 2u32;
        while dest.exists() || dest.symlink_metadata().is_ok() {
            dest = parent.join(format!("{stem}_edit_{suffix}.tif"));
            suffix += 1;
        }
        if let Err(err) = guard_not_source(&src, &dest) {
            self.status_message = Some(format!("External editor guard: {err}"));
            return;
        }
        let opts = ExportOptions {
            format: ExportFormat::Tiff16,
            color_space: ExportColorSpace::DisplayP3,
            respect_crop: true,
            ..ExportOptions::default()
        };
        let _ = self.apply_fullres_promotion_if_ready();
        let needs_fullres = self.active_image_is_working_proxy && self.image.source_path.is_some();
        if let Some(handle) = self.app_handle.clone() {
            let image = Arc::clone(&self.image);
            let is_proxy = self.active_image_is_working_proxy;
            let decode_mode = self.active_raw_decode_mode;
            let recipe = self.recipe.clone();
            let toast_title = if needs_fullres {
                "Decoding full resolution for export…"
            } else {
                "Exporting 16-bit TIFF…"
            };
            self.status_message = Some(toast_title.to_owned());
            self.push_toast(toast_title, None, ToastTone::Info, None);
            self.schedule_toast_wakeup(tx);
            self.bump_status_rev();
            let _ = std::thread::Builder::new()
                .name("darkrune-export-external".to_owned())
                .spawn(move || {
                    let result =
                        Self::resolve_fullres_image_for_export_from(&image, is_proxy, decode_mode)
                            .and_then(|export_img| {
                                export_image_with_options(&export_img, &recipe, &dest, &opts)
                                    .map_err(|e| e.to_string())
                            });
                    let launch_res = result.as_ref().ok().map(|()| {
                        #[cfg(target_os = "macos")]
                        {
                            Command::new("open").arg(&dest).spawn()
                        }
                        #[cfg(not(target_os = "macos"))]
                        {
                            Err::<std::process::Child, std::io::Error>(std::io::Error::new(
                                std::io::ErrorKind::Unsupported,
                                "external launch supported on macOS",
                            ))
                        }
                    });
                    handle.update_if(move |s, tx| {
                        let fname = dest
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "edit.tif".to_owned());
                        match (result, launch_res) {
                            (Ok(()), Some(Ok(_))) => {
                                s.status_message = Some(format!(
                                    "Exported 16-bit TIFF {fname} → opened externally"
                                ));
                                s.sync_window_state(tx);
                            }
                            (Ok(()), Some(Err(err))) => {
                                s.status_message =
                                    Some(format!("Exported {fname} (open failed: {err})"));
                                s.sync_window_state(tx);
                            }
                            (Ok(()), None) => {
                                s.status_message = Some(format!("Exported 16-bit TIFF {fname}"));
                                s.sync_window_state(tx);
                            }
                            (Err(err), _) => {
                                s.status_message =
                                    Some(format!("External edit export failed: {err}"));
                                s.push_toast("Export failed", Some(err), ToastTone::Error, None);
                                s.schedule_toast_wakeup(tx);
                            }
                        }
                        s.bump_status_rev();
                        true
                    });
                });
            return;
        }
        let export_img = match self.resolve_fullres_image_for_export() {
            Ok(img) => img,
            Err(err) => {
                self.status_message = Some(format!("External editor decode failed: {err}"));
                return;
            }
        };
        match export_image_with_options(&export_img, &self.recipe, &dest, &opts) {
            Ok(()) => {
                #[cfg(target_os = "macos")]
                let launch = Command::new("open").arg(&dest).spawn();
                #[cfg(not(target_os = "macos"))]
                let launch: std::io::Result<std::process::Child> = Err(std::io::Error::new(
                    std::io::ErrorKind::Unsupported,
                    "external launch supported on macOS",
                ));
                let fname = dest
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "edit.tif".to_owned());
                match launch {
                    Ok(_) => {
                        self.status_message =
                            Some(format!("Exported 16-bit TIFF {fname} → opened externally"));
                    }
                    Err(err) => {
                        self.status_message =
                            Some(format!("Exported {fname} (open failed: {err})"));
                    }
                }
                self.sync_window_state(tx);
            }
            Err(err) => {
                self.status_message = Some(format!("External edit export failed: {err}"));
            }
        }
    }

    pub fn start_hot_folder_watch(&mut self, dir: PathBuf) -> Result<(), String> {
        let watcher = HotFolderWatcher::new(dir.clone()).map_err(|e| e.to_string())?;
        self.hot_folder_watcher = Some(watcher);
        self.hot_folder_dir = Some(dir.clone());
        let name = dir
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| dir.display().to_string());
        self.status_message = Some(format!("Hot Folder watching '{name}' for new shots"));
        Ok(())
    }

    pub fn start_hot_folder_watch_tx(&mut self, dir: PathBuf, tx: &mut Tx) {
        match self.start_hot_folder_watch(dir) {
            Ok(()) => self.sync_window_state(tx),
            Err(err) => self.status_message = Some(format!("Hot Folder error: {err}")),
        }
    }

    pub fn stop_hot_folder_watch(&mut self) {
        self.hot_folder_watcher = None;
        self.hot_folder_dir = None;
        self.status_message = Some("Hot Folder watch stopped".to_owned());
    }

    pub fn stop_hot_folder_watch_tx(&mut self, tx: &mut Tx) {
        self.stop_hot_folder_watch();
        self.sync_window_state(tx);
    }

    /// Polls the active `HotFolderWatcher` for newly stable photos, ingests them into the
    /// session catalog, and optionally applies `hot_folder_style` + saves their sidecars.
    pub fn poll_hot_folder(&mut self) -> usize {
        let ready = {
            let Some(watcher) = self.hot_folder_watcher.as_mut() else {
                return 0;
            };
            match watcher.poll_ready() {
                Ok(files) => files,
                Err(_) => return 0,
            }
        };
        if ready.is_empty() {
            return 0;
        }
        let mut ingested = 0usize;
        for path in ready {
            if self.catalog.entries.iter().any(|e| e.path == path) {
                continue;
            }
            let mut meta = PhotoMeta::load_sidecar(&path)
                .ok()
                .flatten()
                .unwrap_or_default();
            if let Some(style_id) = self.hot_folder_style.as_deref()
                && let Some(preset) = self.presets.iter().find(|p| p.id == style_id)
            {
                meta.recipe = preset.recipe.clone();
                let _ = meta.save_sidecar_in_place(&path);
            }
            self.catalog.entries.push(SessionEntry::new(path, meta));
            ingested += 1;
        }
        if ingested > 0 {
            self.demo_mode = false;
            self.hot_folder_ingested_count += ingested;
            self.status_message = Some(format!(
                "Hot Folder ingested {ingested} new photo(s) ({} total)",
                self.hot_folder_ingested_count
            ));
        }
        ingested
    }

    pub fn poll_hot_folder_tx(&mut self, tx: &mut Tx) {
        let n = self.poll_hot_folder();
        if n > 0 {
            self.populate_visible_thumbnails(24);
            if let Some(last) = self.catalog.entries.len().checked_sub(1) {
                self.catalog.select_index(last);
                self.load_active_catalog_photo_tx(tx);
            }
        } else {
            self.status_message = Some("Hot Folder: no new shots ready yet".to_owned());
        }
        self.sync_window_state(tx);
    }

    pub fn set_hot_folder_style_tx(&mut self, style_id: Option<String>, tx: &mut Tx) {
        self.hot_folder_style = style_id;
        self.save_app_settings();
        self.status_message = Some(match self.hot_folder_style.as_deref() {
            Some(id) => format!("Hot Folder auto-apply style: {id}"),
            None => "Hot Folder auto-apply style: None".to_owned(),
        });
        self.sync_window_state(tx);
    }

    pub fn clear_compare_variant_tx(&mut self, tx: &mut Tx) {
        if self.compare_reference.take().is_some() {
            self.status_message = Some("Cleared Compare Variant reference".to_owned());
            self.bump_inspector_rev();
            self.sync_window_state(tx);
        }
    }

    pub fn toggle_clipboard_group(&mut self, group: &str) {
        if !self.clipboard_groups.remove(group) {
            self.clipboard_groups.insert(group.to_owned());
        }
    }

    pub fn autoselect_adjusted_groups(&mut self) {
        let adjusted = modified_recipe_groups(&self.recipe);
        self.clipboard_groups = adjusted.into_iter().map(str::to_owned).collect();
        self.status_message = Some(format!(
            "Autoselected {} adjusted group(s)",
            self.clipboard_groups.len()
        ));
    }

    pub fn paste_selected_adjustments(&mut self) -> bool {
        let Some(copied) = self.catalog.paste_adjustments() else {
            self.status_message = Some("No adjustments copied yet".to_owned());
            return false;
        };
        let groups: Vec<String> = self.clipboard_groups.iter().cloned().collect();
        if groups.is_empty() {
            self.status_message = Some("Select at least one clipboard group to apply".to_owned());
            return false;
        }
        let mut next = self.recipe.clone();
        if copy_recipe_groups(&mut next, &copied, &groups).is_ok() {
            next.preset_name = None;
            let count = groups.len();
            self.commit_recipe_change(
                next,
                format!("Applied {count} selected adjustment group(s)"),
            );
            true
        } else {
            false
        }
    }

    pub fn paste_selected_adjustments_tx(&mut self, tx: &mut Tx) {
        if self.paste_selected_adjustments() {
            self.sync_window_state(tx);
            tx.announce("Applied selected adjustments", LiveRegion::Polite);
        }
    }

    pub fn save_current_as_user_style(&mut self, raw_name: &str) -> Result<(), String> {
        let name = raw_name.trim();
        let groups: Vec<String> = self.clipboard_groups.iter().cloned().collect();
        let style = UserStyle::from_recipe(
            name,
            format!("Saved from {}", self.active_display_name()),
            &self.recipe,
            &groups,
        )
        .map_err(|e| e.to_string())?;
        save_user_style(&style).map_err(|e| e.to_string())?;
        self.user_styles = list_user_styles().unwrap_or_else(|_| vec![style]);
        self.style_name_edit.clear();
        self.status_message = Some(format!("Saved User Style: {name}"));
        Ok(())
    }

    pub fn save_current_as_user_style_tx(&mut self, tx: &mut Tx) {
        let name = self.style_name_edit.text.clone();
        match self.save_current_as_user_style(&name) {
            Ok(()) => self.sync_window_state(tx),
            Err(err) => self.status_message = Some(format!("Save Style failed: {err}")),
        }
    }

    pub fn apply_user_style(&mut self, idx: usize) -> bool {
        let Some(style) = self.user_styles.get(idx).cloned() else {
            return false;
        };
        let strength = self.style_strength.clamp(0.0, 1.0);
        let mut next = self.recipe.clone();
        let res = if self.stack_styles {
            stack_style_onto_recipe(&mut next, &style.patch, strength)
        } else {
            apply_style_to_recipe(&mut next, &style, strength)
        };
        if res.is_ok() {
            next.preset_name = None;
            let verb = if self.stack_styles {
                "Stacked"
            } else {
                "Applied"
            };
            self.commit_recipe_change(
                next,
                format!(
                    "{verb} User Style: {} ({:.0}%)",
                    style.name,
                    strength * 100.0
                ),
            );
            true
        } else {
            false
        }
    }

    pub fn apply_user_style_tx(&mut self, idx: usize, tx: &mut Tx) {
        if self.apply_user_style(idx) {
            self.sync_window_state(tx);
        }
    }

    pub fn delete_user_style_tx(&mut self, idx: usize, tx: &mut Tx) {
        let Some(style) = self.user_styles.get(idx).cloned() else {
            return;
        };
        if let Ok(slug) = style.slug() {
            let _ = delete_user_style(&slug);
        }
        self.user_styles.remove(idx);
        self.status_message = Some(format!("Deleted User Style: {}", style.name));
        self.sync_window_state(tx);
    }

    pub fn toggle_loupe_tx(&mut self, tx: &mut Tx) {
        self.camera.loupe_enabled = !self.camera.loupe_enabled;
        if self.camera.loupe_enabled {
            self.show_grid_browser = false;
            self.camera.crop_mode = false;
            self.maybe_request_fullres_promotion();
            self.status_message = Some(format!(
                "120Hz GPU Loupe ON ({:.1}×) — move pointer to inspect",
                self.camera.loupe_zoom
            ));
        } else {
            self.status_message = Some("GPU Loupe OFF".to_owned());
        }
        self.sync_window_state(tx);
    }

    /// Updates `camera.loupe_uv` and returns `true` only when the UV moved measurably.
    /// Does not bump toolbar, inspector, filmstrip, or status revisions.
    pub fn update_loupe_uv_changed(&mut self, local_x: f32, local_y: f32) -> bool {
        let w = self.viewport_rect_pts[0];
        let h = self.viewport_rect_pts[1];
        if w > 1.0 && h > 1.0 {
            let next = [(local_x / w).clamp(0.0, 1.0), (local_y / h).clamp(0.0, 1.0)];
            let prev = self.camera.loupe_uv;
            if (next[0] - prev[0]).abs() > 1e-5 || (next[1] - prev[1]).abs() > 1e-5 {
                self.camera.loupe_uv = next;
                return true;
            }
        }
        false
    }

    pub fn toggle_readout_picker_tx(&mut self, tx: &mut Tx) {
        let next = !self.readout_picker_active;
        self.clear_all_pickers();
        self.readout_picker_active = next;
        if self.readout_picker_active {
            self.camera.crop_mode = false;
            self.status_message =
                Some("Pin Readout — click photo to pin live RGB/Lab marker (#1–#4)".to_owned());
        } else {
            self.status_message = Some("Pin Readout tool OFF".to_owned());
        }
        self.bump_all_ui_revs();
        self.sync_window_state(tx);
    }

    pub fn pin_color_readout_at_viewport(&mut self, local_x: f32, local_y: f32) -> bool {
        let w = self.viewport_rect_pts[0];
        let h = self.viewport_rect_pts[1];
        if w <= 1.0 || h <= 1.0 {
            return false;
        }
        let Some(source_uv) = self.viewport_local_to_source_uv(local_x, local_y) else {
            return false;
        };
        let slot_uv = [(local_x / w).clamp(0.0, 1.0), (local_y / h).clamp(0.0, 1.0)];
        if self.pinned_readouts.len() >= MAX_PINNED_READOUTS {
            self.pinned_readouts.remove(0);
        }
        self.pinned_readouts
            .push(PinnedReadout { source_uv, slot_uv });
        self.status_message = Some(format!(
            "Pinned Color Readout #{} (live graded RGB/Lab)",
            self.pinned_readouts.len()
        ));
        true
    }

    pub fn pin_color_readout_at_viewport_tx(&mut self, local_x: f32, local_y: f32, tx: &mut Tx) {
        if self.pin_color_readout_at_viewport(local_x, local_y) {
            self.sync_window_state(tx);
        }
    }

    pub fn evaluate_pinned_readout(&self, pin: &PinnedReadout) -> CursorColorReadout {
        let src_lin = self.sample_raw_pixel_linear(pin.source_uv[0], pin.source_uv[1]);
        let graded_lin = self.compiled_recipe.evaluate_pixel_linear(src_lin);
        let srgb = [
            linear_to_srgb(graded_lin[0]),
            linear_to_srgb(graded_lin[1]),
            linear_to_srgb(graded_lin[2]),
        ];
        let rgb8 = [
            (srgb[0] * 255.0).round().clamp(0.0, 255.0) as u8,
            (srgb[1] * 255.0).round().clamp(0.0, 255.0) as u8,
            (srgb[2] * 255.0).round().clamp(0.0, 255.0) as u8,
        ];
        let (hsl, lab) = rgb_to_hsl_and_lab(srgb);
        CursorColorReadout { rgb8, hsl, lab }
    }

    pub fn current_naming_context(&self, recipe_name: &str) -> NamingContext {
        let image_name = self
            .image
            .source_path
            .as_deref()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Editorial_Portrait".to_owned());
        let (camera, lens, iso) = self.image.exif.as_ref().map_or_else(
            || {
                (
                    "Leica_Q3".to_owned(),
                    "28mm".to_owned(),
                    "ISO100".to_owned(),
                )
            },
            |ex| {
                (
                    ex.camera_model.clone().unwrap_or_default(),
                    ex.lens_model.clone().unwrap_or_default(),
                    ex.iso.map(|i| format!("ISO{i}")).unwrap_or_default(),
                )
            },
        );
        NamingContext {
            image_name,
            counter: self.catalog.active_index.map_or(1, |i| i + 1),
            date: "2026-11-26".to_owned(),
            camera,
            lens,
            iso,
            variant_index: self.active_variant_index(),
            recipe_name: recipe_name.to_owned(),
        }
    }

    pub fn preview_export_filename(&self, spec: &ExportRecipeSpec) -> String {
        let tpl = if self.export_naming_edit.text.trim().is_empty() {
            spec.naming_template.as_str()
        } else {
            self.export_naming_edit.text.as_str()
        };
        let ctx = self.current_naming_context(&spec.name);
        let stem = expand_naming_template(tpl, &ctx);
        format!("{stem}.{}", spec.options.format.extension())
    }

    pub fn run_multi_recipe_export_tx(&mut self, out_dir: PathBuf, tx: &mut Tx) {
        self.export_output_dir = Some(out_dir.clone());
        let tpl = if self.export_naming_edit.text.trim().is_empty() {
            "{ImageName}_{Recipe}".to_owned()
        } else {
            self.export_naming_edit.text.clone()
        };
        let wm = TextWatermark {
            enabled: self.export_watermark_enabled,
            text: self.export_watermark_edit.text.clone(),
            opacity: self.export_watermark_opacity,
            scale: 1.0,
            position: self.export_watermark_position,
        };
        let output_overrides = match self.export_output.resolve() {
            Ok(o) => o,
            Err(err) => {
                self.status_message = Some(format!("Export output settings: {err}"));
                return;
            }
        };
        let recipes: Vec<ExportRecipeSpec> = self
            .export_recipes
            .iter()
            .cloned()
            .map(|mut r| {
                r.naming_template = tpl.clone();
                r.options.strip_metadata = self.export_strip_metadata;
                r.options.watermark = wm.clone();
                r.options.color_space = self.export_color_space;
                output_overrides.apply(&mut r.options);
                r
            })
            .collect();
        let ctx = self.current_naming_context("");
        let _ = self.apply_fullres_promotion_if_ready();
        let needs_fullres = self.active_image_is_working_proxy && self.image.source_path.is_some();
        if let Some(handle) = self.app_handle.clone() {
            let image = Arc::clone(&self.image);
            let is_proxy = self.active_image_is_working_proxy;
            let decode_mode = self.active_raw_decode_mode;
            let recipe = self.recipe.clone();
            let src_path = self.image.source_path.clone();
            let toast_title = if needs_fullres {
                "Decoding full resolution for export…"
            } else {
                "Exporting recipes…"
            };
            self.status_message = Some(toast_title.to_owned());
            self.push_toast(toast_title, None, ToastTone::Info, None);
            self.schedule_toast_wakeup(tx);
            self.bump_status_rev();
            let _ = std::thread::Builder::new()
                .name("darkrune-export-multi".to_owned())
                .spawn(move || {
                    let result =
                        Self::resolve_fullres_image_for_export_from(&image, is_proxy, decode_mode)
                            .and_then(|export_img| {
                                export_multi_recipe(
                                    &export_img,
                                    &recipe,
                                    &out_dir,
                                    &recipes,
                                    &ctx,
                                    src_path.as_deref(),
                                    false,
                                )
                                .map_err(|e| e.to_string())
                            });
                    handle.update_if(move |s, tx| {
                        match result {
                            Ok(items) => {
                                let msg = format!(
                                    "Exported {} recipe(s) to {}",
                                    items.len(),
                                    out_dir.display()
                                );
                                s.status_message = Some(msg.clone());
                                s.push_toast(
                                    format!("Exported {} recipe(s)", items.len()),
                                    Some(out_dir.display().to_string()),
                                    ToastTone::Success,
                                    Some((
                                        "Reveal in Finder".to_owned(),
                                        ToastAction::RevealPath(out_dir),
                                    )),
                                );
                                s.show_export = false;
                                s.bump_all_ui_revs();
                                s.sync_window_state(tx);
                                tx.announce(msg, LiveRegion::Polite);
                            }
                            Err(err_str) => {
                                s.status_message =
                                    Some(format!("Multi-recipe export failed: {err_str}"));
                                s.push_toast(
                                    "Export failed",
                                    Some(err_str),
                                    ToastTone::Error,
                                    None,
                                );
                                s.schedule_toast_wakeup(tx);
                                s.bump_status_rev();
                            }
                        }
                        true
                    });
                });
            return;
        }
        let export_img = match self.resolve_fullres_image_for_export() {
            Ok(img) => img,
            Err(err) => {
                self.status_message = Some(format!("Multi-recipe export decode failed: {err}"));
                self.push_toast("Export failed", Some(err), ToastTone::Error, None);
                self.schedule_toast_wakeup(tx);
                return;
            }
        };
        match export_multi_recipe(
            &export_img,
            &self.recipe,
            &out_dir,
            &recipes,
            &ctx,
            self.image.source_path.as_deref(),
            false,
        ) {
            Ok(items) => {
                let msg = format!(
                    "Exported {} recipe(s) to {}",
                    items.len(),
                    out_dir.display()
                );
                self.status_message = Some(msg.clone());
                self.push_toast(
                    format!("Exported {} recipe(s)", items.len()),
                    Some(out_dir.display().to_string()),
                    ToastTone::Success,
                    Some((
                        "Reveal in Finder".to_owned(),
                        ToastAction::RevealPath(out_dir),
                    )),
                );
                self.show_export = false;
                self.bump_all_ui_revs();
                self.sync_window_state(tx);
                tx.announce(msg, LiveRegion::Polite);
            }
            Err(err) => {
                let err_str = err.to_string();
                self.status_message = Some(format!("Multi-recipe export failed: {err_str}"));
                self.push_toast("Export failed", Some(err_str), ToastTone::Error, None);
                self.schedule_toast_wakeup(tx);
            }
        }
    }

    pub fn reset_recipe(&mut self) {
        self.commit_recipe_change(DevelopRecipe::default(), "Reset all adjustments to Neutral");
    }

    pub fn reset_recipe_tx(&mut self, tx: &mut Tx) {
        let was_modified = !self.recipe.is_neutral();
        self.reset_recipe();
        if was_modified {
            self.push_toast(
                "Reset adjustments to Neutral",
                None,
                ToastTone::Info,
                Some(("Undo".to_owned(), ToastAction::Undo)),
            );
        }
        self.sync_window_state(tx);
        tx.announce("Reset all adjustments", LiveRegion::Polite);
    }

    pub fn reset_active_curve_channel_tx(&mut self, tx: &mut Tx) {
        let mut next = self.recipe.clone();
        *self.curve_channel.points_mut(&mut next.curves) = default_curve_points();
        next.preset_name = None;
        let label = format!("Reset {} curve", self.curve_channel.label());
        self.commit_recipe_change(next, label);
        self.sync_window_state(tx);
    }

    pub fn undo(&mut self) {
        self.clear_transient_interactions();
        if self.history.undo(&mut self.recipe) {
            self.catalog.update_active_recipe(self.recipe.clone());
            self.rehydrate_studio_from_recipe();
            self.sync_profile_state_after_recipe_change();
            self.recompute_histogram();
            self.status_message = Some("Undid last adjustment".to_owned());
        }
    }

    pub fn undo_tx(&mut self, tx: &mut Tx) {
        self.undo();
        self.sync_window_state(tx);
    }

    pub fn redo(&mut self) {
        self.clear_transient_interactions();
        if self.history.redo(&mut self.recipe) {
            self.catalog.update_active_recipe(self.recipe.clone());
            self.rehydrate_studio_from_recipe();
            self.sync_profile_state_after_recipe_change();
            self.recompute_histogram();
            self.status_message = Some("Redid adjustment".to_owned());
        }
    }

    pub fn redo_tx(&mut self, tx: &mut Tx) {
        self.redo();
        self.sync_window_state(tx);
    }

    pub fn copy_adjustments_tx(&mut self, tx: &mut Tx) {
        self.catalog.copy_adjustments(&self.recipe);
        self.status_message = Some("Copied develop adjustments to clipboard".to_owned());
        self.sync_native_menu();
        tx.announce("Copied adjustments", LiveRegion::Polite);
    }

    pub fn save_sidecar_tx(&mut self, tx: &mut Tx) {
        let Some(path) = self.image.source_path.as_deref() else {
            self.status_message =
                Some("Open a photo from disk to save a .darkrune-edit.json sidecar".to_owned());
            return;
        };
        let mut meta = self
            .catalog
            .active_meta()
            .cloned()
            .map(|mut m| {
                m.recipe = self.recipe.clone();
                m
            })
            .unwrap_or_else(|| PhotoMeta {
                recipe: self.recipe.clone(),
                ..PhotoMeta::default()
            });
        let diffs = darkrune_core::recipe_field_diffs(&self.saved_recipe, &self.recipe);
        if !diffs.is_empty() {
            meta.push_history(
                darkrune_core::EditActor::Human,
                format!("GUI save ({} field(s))", diffs.len()),
                diffs,
                Some(self.saved_recipe.clone()),
            );
        }
        match meta.save_sidecar_in_place(path) {
            Ok(sidecar) => {
                if let Some(active) = self.catalog.active_meta_mut() {
                    *active = meta;
                }
                self.saved_recipe = self.recipe.clone();
                let name = sidecar
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "sidecar".to_owned());
                self.status_message = Some(format!("Saved sidecar {name}"));
                self.push_toast(
                    "Sidecar saved",
                    Some(name.clone()),
                    ToastTone::Success,
                    Some(("Reveal".to_owned(), ToastAction::RevealPath(sidecar))),
                );
                self.bump_all_ui_revs();
                self.sync_window_state(tx);
                tx.announce(format!("Saved sidecar {name}"), LiveRegion::Polite);
            }
            Err(err) => {
                let err_str = err.to_string();
                self.status_message = Some(format!("Sidecar save failed: {err_str}"));
                self.push_toast("Sidecar save failed", Some(err_str), ToastTone::Error, None);
                self.schedule_toast_wakeup(tx);
            }
        }
    }

    /// Removes `path` from `prefetch_cache` (so active + prefetch never hold duplicate copies)
    /// and returns the cached image if its decode mode matches `decode_mode`.
    fn take_prefetched_image(
        &self,
        path: &Path,
        decode_mode: RawDecodeMode,
    ) -> Option<Arc<LinearImage>> {
        let img = self
            .prefetch_cache
            .lock()
            .ok()
            .and_then(|mut c| c.remove(path));
        let cached_mode = self
            .prefetch_modes
            .lock()
            .ok()
            .and_then(|mut m| m.remove(path));
        let img = img?;
        if !is_raw_extension(path)
            || cached_mode == Some(decode_mode)
            || (cached_mode.is_none() && decode_mode == RawDecodeMode::Linear)
        {
            Some(img)
        } else {
            crate::drop_off_ui::drop_off_ui(img);
            None
        }
    }

    /// Cancels any in-flight lazy full-resolution promotion decode so stale results are discarded.
    fn cancel_pending_fullres_promotion(&mut self) {
        self.fullres_promo_seq.fetch_add(1, Ordering::AcqRel);
        self.fullres_promo_in_flight = None;
        self.fullres_promo_ready.store(false, Ordering::Release);
        let stale = self
            .fullres_promo_result
            .lock()
            .ok()
            .and_then(|mut slot| slot.take());
        if let Some(prev) = stale {
            crate::drop_off_ui::drop_off_ui(prev);
        }
    }

    /// Records native dimensions via `<1ms` header probe and determines whether `decoded` is a
    /// working-resolution proxy (`max_edge = WORKING_DECODE_MAX_EDGE`) smaller than native pixels.
    fn record_decoded_resolution_metadata(&mut self, path: &Path, decoded: &LinearImage) {
        let native_dims = probe_image_dimensions(path)
            .ok()
            .and_then(|[nw, nh]| (nw >= decoded.width && nh >= decoded.height).then_some([nw, nh]));
        let decoded_long = decoded.width.max(decoded.height);
        let is_proxy = match native_dims {
            Some([nw, nh]) => {
                nw > decoded.width
                    || nh > decoded.height
                    || (nw.max(nh) > WORKING_DECODE_MAX_EDGE
                        && decoded_long <= WORKING_DECODE_MAX_EDGE)
            }
            // Safety net: if header probing fails (or reports dims smaller than decoded pixels)
            // and the decoded long edge hit the working proxy cap, conservatively treat it as a
            // working proxy so exports always re-decode full native pixels from disk.
            None => decoded_long >= WORKING_DECODE_MAX_EDGE.saturating_sub(1),
        };
        self.active_image_native_dims = native_dims.or(Some([decoded.width, decoded.height]));
        self.active_image_is_working_proxy = is_proxy;
    }

    fn resolve_fullres_image_for_export_from(
        image: &Arc<LinearImage>,
        is_working_proxy: bool,
        decode_mode: RawDecodeMode,
    ) -> Result<Arc<LinearImage>, String> {
        if !is_working_proxy {
            return Ok(Arc::clone(image));
        }
        let Some(path) = image.source_path.as_deref() else {
            return Ok(Arc::clone(image));
        };
        load_file_proxy_with_mode(path, None, decode_mode)
            .map(Arc::new)
            .map_err(|e| e.to_string())
    }

    /// Returns a full native-resolution [`LinearImage`] for lossless exports.
    ///
    /// When the active viewport image is a working-resolution proxy (`WORKING_DECODE_MAX_EDGE`),
    /// decodes native full resolution (`max_edge: None`) directly from `source_path` so exports
    /// are NEVER downscaled.
    pub(crate) fn resolve_fullres_image_for_export(&self) -> Result<Arc<LinearImage>, String> {
        Self::resolve_fullres_image_for_export_from(
            &self.image,
            self.active_image_is_working_proxy,
            self.active_raw_decode_mode,
        )
    }

    /// Lazily kicks off a single background native full-resolution (`max_edge: None`) promotion
    /// when viewing a working-res proxy at `camera.zoom > 1.05` or with `loupe_enabled`.
    pub fn maybe_request_fullres_promotion(&mut self) {
        if self.demo_mode || !self.active_image_is_working_proxy {
            return;
        }
        if self.camera.zoom <= FULLRES_PROMOTION_ZOOM_THRESHOLD && !self.camera.loupe_enabled {
            return;
        }
        let Some(path) = self.image.source_path.clone() else {
            return;
        };
        let mode = self.active_raw_decode_mode;
        let seq = self.fullres_promo_seq.load(Ordering::Acquire);
        if self
            .fullres_promo_in_flight
            .as_ref()
            .is_some_and(|(p, m, s)| p == &path && *m == mode && *s == seq)
        {
            return;
        }
        self.fullres_promo_in_flight = Some((path.clone(), mode, seq));
        let seq_atomic = Arc::clone(&self.fullres_promo_seq);
        let result_slot = Arc::clone(&self.fullres_promo_result);
        let ready_flag = Arc::clone(&self.fullres_promo_ready);
        let handle = self.app_handle.clone();
        let spawned = std::thread::Builder::new()
            .name("darkrune-fullres-promote".to_owned())
            .spawn(move || {
                if seq_atomic.load(Ordering::Acquire) != seq {
                    return;
                }
                let result = load_file_proxy_with_mode(&path, None, mode)
                    .map(Arc::new)
                    .map_err(|e| e.to_string());
                if seq_atomic.load(Ordering::Acquire) != seq {
                    return;
                }
                let overwritten = result_slot.lock().ok().and_then(|mut slot| {
                    slot.replace(FullResPromotionResult {
                        seq,
                        path,
                        mode,
                        result,
                    })
                });
                ready_flag.store(true, Ordering::Release);
                if let Some(prev) = overwritten {
                    crate::drop_off_ui::drop_off_ui(prev);
                }
                if let Some(h) = handle {
                    h.update_if(|s, tx| s.poll_fullres_promotion_tx(tx));
                }
            });
        if let Err(err) = spawned {
            self.fullres_promo_in_flight = None;
            self.status_message = Some(format!("Full-res zoom decode failed to start: {err}"));
            self.bump_status_rev();
        }
    }

    /// Swaps in a completed background full-resolution promotion if its generation still matches
    /// the active photo and decode mode; clears `fullres_promo_in_flight` and reports a clean
    /// status message on failure so subsequent zoom/loupe retries are never permanently wedged.
    pub(crate) fn apply_fullres_promotion_if_ready(&mut self) -> bool {
        if !self.fullres_promo_ready.swap(false, Ordering::AcqRel) {
            return false;
        }
        let ready = self
            .fullres_promo_result
            .lock()
            .ok()
            .and_then(|mut slot| slot.take());
        let Some(res) = ready else {
            return false;
        };
        let current_seq = self.fullres_promo_seq.load(Ordering::Acquire);
        let matches_active = res.seq == current_seq
            && self.image.source_path.as_deref() == Some(res.path.as_path())
            && self.active_raw_decode_mode == res.mode
            && !self.demo_mode;
        if !matches_active {
            crate::drop_off_ui::drop_off_ui(res);
            return false;
        }
        self.fullres_promo_in_flight = None;
        match res.result {
            Ok(img) => {
                let prev = std::mem::replace(&mut self.image, img);
                crate::drop_off_ui::drop_off_ui(prev);
                self.active_image_is_working_proxy = false;
                self.active_image_native_dims = Some([self.image.width, self.image.height]);
                self.image_generation = self.image_generation.wrapping_add(1);
                self.sync_mcp_canvas_snapshot();
                self.bump_status_rev();
                true
            }
            Err(err) => {
                self.status_message = Some(format!("Full-res zoom decode failed: {err}"));
                self.bump_status_rev();
                true
            }
        }
    }

    pub fn poll_fullres_promotion_tx(&mut self, tx: &mut Tx) -> bool {
        if self.apply_fullres_promotion_if_ready() {
            self.sync_window_state(tx);
            true
        } else {
            false
        }
    }

    pub fn open_image_path_tx(&mut self, path: PathBuf, tx: &mut Tx) {
        let restored_meta = PhotoMeta::load_sidecar(&path)
            .ok()
            .flatten()
            .unwrap_or_default();
        let decode_mode = Self::raw_decode_mode_for_recipe(&restored_meta.recipe);

        let cached = self.take_prefetched_image(&path, decode_mode);
        let decoded_res = match cached {
            Some(img) => Ok((img, None)),
            None => load_file_with_options_info(&path, Some(WORKING_DECODE_MAX_EDGE), decode_mode)
                .map(|info| {
                    (
                        Arc::new(info.image),
                        Some(([info.native_width, info.native_height], info.was_downscaled)),
                    )
                }),
        };

        match decoded_res {
            Ok((decoded, decoded_meta)) => {
                let name = decoded.display_name.clone();

                if self.demo_mode || !self.catalog.entries.iter().any(|e| e.path == path) {
                    self.demo_mode = false;
                    let parent = path.parent().map(Path::to_path_buf);
                    let mut paths = parent
                        .as_deref()
                        .and_then(|d| scan_photo_folder(d).ok())
                        .unwrap_or_default();
                    if !paths.contains(&path) {
                        paths.insert(0, path.clone());
                    }
                    self.catalog.load_paths(parent, paths);
                    if let Some(pos) = self.catalog.entries.iter().position(|e| e.path == path) {
                        self.catalog.select_index(pos);
                    }
                    self.thumbnails.clear();
                    self.thumbnail_lru.clear();
                    self.populate_visible_thumbnails(24);
                }

                self.cancel_pending_fullres_promotion();
                self.demo_display_name = None;
                if let Some((native_dims, was_downscaled)) = decoded_meta {
                    self.active_image_native_dims = Some(native_dims);
                    self.active_image_is_working_proxy = was_downscaled;
                } else {
                    self.record_decoded_resolution_metadata(&path, &decoded);
                }
                let [disp_w, disp_h] = self.active_display_dims();
                let dims = format!("{disp_w}×{disp_h}");
                let prev = std::mem::replace(&mut self.image, decoded);
                crate::drop_off_ui::drop_off_ui(prev);
                self.image_generation = self.image_generation.wrapping_add(1);
                self.active_raw_decode_mode = decode_mode;
                self.recipe = restored_meta.recipe.clone();
                self.saved_recipe = restored_meta.recipe;
                self.rehydrate_studio_for_photo_switch();
                self.refresh_user_profiles();
                self.clear_transient_interactions();
                self.reset_ai_select_for_photo_switch();
                crate::metadata_view::on_photo_switch(self);
                self.history.clear();
                self.reset_zoom_to_fit();
                self.clear_all_pickers();
                self.camera.view_color_range = -1;
                self.cursor_readout = None;
                self.bump_cursor_rev();
                self.recompute_histogram();
                self.status_message = Some(format!("Loaded {name} ({dims})"));

                tx.set_represented_file(Some(path));
                tx.set_title(format!("{name} — Darkrune"));
                self.sync_window_state(tx);
                self.spawn_prefetch_neighbors();
            }
            Err(err) => {
                self.status_message = Some(format!("Could not open image: {err}"));
            }
        }
    }

    pub fn open_folder_tx(&mut self, dir: PathBuf, tx: &mut Tx) {
        match scan_photo_folder(&dir) {
            Ok(paths) if !paths.is_empty() => {
                let count = paths.len();
                let folder_name = dir
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| dir.display().to_string());
                self.demo_mode = false;
                self.catalog.load_paths(Some(dir), paths);
                self.thumbnails.clear();
                self.thumbnail_lru.clear();
                self.prefetch_gen.fetch_add(1, Ordering::AcqRel);
                let evicted: Vec<Arc<LinearImage>> = self
                    .prefetch_cache
                    .lock()
                    .ok()
                    .map(|mut cache| cache.drain().map(|(_, v)| v).collect())
                    .unwrap_or_default();
                if !evicted.is_empty() {
                    crate::drop_off_ui::drop_off_ui(evicted);
                }
                if let Ok(mut modes) = self.prefetch_modes.lock() {
                    modes.clear();
                }
                self.populate_visible_thumbnails(32);
                self.show_filmstrip = true;
                self.load_active_catalog_photo_tx(tx);
                self.status_message = Some(format!("Opened folder {folder_name} ({count} photos)"));
                self.sync_native_menu();
                tx.announce(
                    format!("Opened folder {folder_name} with {count} photos"),
                    LiveRegion::Polite,
                );
            }
            Ok(_) => {
                self.status_message =
                    Some("No supported RAW or photo files found in folder".to_owned());
            }
            Err(err) => {
                self.status_message = Some(format!("Could not scan folder: {err}"));
            }
        }
    }

    /// Auto-saves dirty `.darkrune-edit.json` sidecar edits for `index` before switching away
    /// in a real folder session so unsaved adjustments are never silently discarded.
    pub(crate) fn autosave_dirty_entry_sidecar(&mut self, index: usize) {
        if self.demo_mode || !self.is_dirty() || self.image.source_path.is_none() {
            return;
        }
        let Some(entry) = self.catalog.entries.get_mut(index) else {
            return;
        };
        if !entry.path.is_file() {
            // Renamed / moved outside the GUI (e.g. `dr rename`): never write an orphan
            // sidecar under the old name; the edit stays dirty in memory.
            self.status_message = Some(format!(
                "Not auto-saved: {} was renamed or moved outside Darkrune",
                entry.path.display()
            ));
            return;
        }
        // `dr meta` / `dr cull` / MCP may have saved a newer revision since this entry was
        // loaded: merge the GUI recipe onto the on-disk sidecar (keeping its IPTC, rating,
        // flag, tag, variants and history) instead of overwriting it with stale fields.
        let disk = match PhotoMeta::load_sidecar(&entry.path) {
            Ok(d) => d,
            Err(err) => {
                self.status_message = Some(format!("Not auto-saved: {err}"));
                return;
            }
        };
        let expected = disk.as_ref().map(|d| d.revision);
        let mut meta = match disk {
            Some(d) if d.revision > entry.meta.revision => d,
            _ => entry.meta.clone(),
        };
        let diffs = darkrune_core::recipe_field_diffs(&self.saved_recipe, &self.recipe);
        meta.recipe = self.recipe.clone();
        if !diffs.is_empty() {
            meta.push_history(
                darkrune_core::EditActor::Human,
                format!("GUI auto-save ({} field(s))", diffs.len()),
                diffs,
                Some(self.saved_recipe.clone()),
            );
        }
        match meta.save_sidecar_checked_in_place(&entry.path, expected) {
            Ok(_) => {
                entry.color_tag = meta.color_tag;
                entry.meta = meta;
                self.saved_recipe = self.recipe.clone();
            }
            Err(err) => {
                entry.meta.recipe = self.recipe.clone();
                self.status_message = Some(format!("Not auto-saved: {err}"));
            }
        }
    }

    pub fn switch_catalog_index_tx(&mut self, index: usize, tx: &mut Tx) {
        if self.catalog.active_index == Some(index) {
            return;
        }
        let prev = self.catalog.active_index;
        self.catalog.update_active_recipe(self.recipe.clone());
        if self.catalog.select_index(index).is_some() {
            if let Some(prev_idx) = prev {
                self.autosave_dirty_entry_sidecar(prev_idx);
            }
            self.load_active_catalog_photo_tx(tx);
        }
    }

    pub fn select_next_photo_tx(&mut self, tx: &mut Tx) {
        let prev = self.catalog.active_index;
        self.catalog.update_active_recipe(self.recipe.clone());
        if self.catalog.select_next().is_some() {
            if let Some(prev_idx) = prev {
                self.autosave_dirty_entry_sidecar(prev_idx);
            }
            self.load_active_catalog_photo_tx(tx);
        }
    }

    pub fn select_prev_photo_tx(&mut self, tx: &mut Tx) {
        let prev = self.catalog.active_index;
        self.catalog.update_active_recipe(self.recipe.clone());
        if self.catalog.select_prev().is_some() {
            if let Some(prev_idx) = prev {
                self.autosave_dirty_entry_sidecar(prev_idx);
            }
            self.load_active_catalog_photo_tx(tx);
        }
    }

    pub(crate) fn load_active_catalog_photo_tx(&mut self, tx: &mut Tx) {
        let Some(entry) = self.catalog.active_entry().cloned() else {
            return;
        };
        if self.demo_mode {
            let name = entry
                .path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Alpine_Twilight_HDR.dng".to_owned());
            self.demo_display_name = Some(format!("{name} (Demo)"));
            self.recipe = entry.meta.recipe.clone();
            self.saved_recipe = entry.meta.recipe;
            self.rehydrate_studio_for_photo_switch();
            self.clear_transient_interactions();
            self.reset_ai_select_for_photo_switch();
            crate::metadata_view::on_photo_switch(self);
            self.clear_all_pickers();
            self.camera.view_color_range = -1;
            self.cursor_readout = None;
            self.bump_cursor_rev();
            self.history.clear();
            self.recompute_histogram();
            self.status_message = Some(format!("Switched to demo frame: {name}"));
            tx.set_represented_file(None);
            tx.set_title(format!("{name} — Darkrune"));
            self.sync_window_state(tx);
            crate::browser::reveal_active_photo_tx(self, tx);
            return;
        }

        let path = entry.path;
        let decode_mode = Self::raw_decode_mode_for_recipe(&entry.meta.recipe);
        let cached = self.take_prefetched_image(&path, decode_mode);
        let decoded_res = match cached {
            Some(img) => Ok((img, None)),
            None => load_file_with_options_info(&path, Some(WORKING_DECODE_MAX_EDGE), decode_mode)
                .map(|info| {
                    (
                        Arc::new(info.image),
                        Some(([info.native_width, info.native_height], info.was_downscaled)),
                    )
                }),
        };
        match decoded_res {
            Ok((decoded, decoded_meta)) => {
                let name = decoded.display_name.clone();
                self.cancel_pending_fullres_promotion();
                self.demo_display_name = None;
                if let Some((native_dims, was_downscaled)) = decoded_meta {
                    self.active_image_native_dims = Some(native_dims);
                    self.active_image_is_working_proxy = was_downscaled;
                } else {
                    self.record_decoded_resolution_metadata(&path, &decoded);
                }
                let [disp_w, disp_h] = self.active_display_dims();
                let dims = format!("{disp_w}×{disp_h}");
                let prev = std::mem::replace(&mut self.image, decoded);
                crate::drop_off_ui::drop_off_ui(prev);
                self.image_generation = self.image_generation.wrapping_add(1);
                self.active_raw_decode_mode = decode_mode;
                self.recipe = entry.meta.recipe.clone();
                self.saved_recipe = entry.meta.recipe;
                self.rehydrate_studio_for_photo_switch();
                self.refresh_user_profiles();
                self.clear_transient_interactions();
                self.reset_ai_select_for_photo_switch();
                crate::metadata_view::on_photo_switch(self);
                self.history.clear();
                self.reset_zoom_to_fit();
                self.clear_all_pickers();
                self.camera.view_color_range = -1;
                self.cursor_readout = None;
                self.bump_cursor_rev();
                self.recompute_histogram();
                self.status_message = Some(format!("Loaded {name} ({dims})"));
                tx.set_represented_file(Some(path));
                tx.set_title(format!("{name} — Darkrune"));
                self.sync_window_state(tx);
                crate::browser::reveal_active_photo_tx(self, tx);
                self.spawn_prefetch_neighbors();
            }
            Err(err) => {
                self.status_message = Some(format!("Failed to load photo: {err}"));
            }
        }
    }

    pub fn set_filter_tx(&mut self, filter: CullFilter, tx: &mut Tx) {
        self.catalog.update_active_recipe(self.recipe.clone());
        let prev = self.catalog.active_index;
        self.catalog.set_filter(filter);
        if self.catalog.active_index != prev && self.catalog.active_index.is_some() {
            if let Some(prev_idx) = prev {
                self.autosave_dirty_entry_sidecar(prev_idx);
            }
            self.load_active_catalog_photo_tx(tx);
        }
    }

    pub fn set_color_tag_filter_tx(&mut self, tag: Option<ColorTag>, tx: &mut Tx) {
        self.catalog.update_active_recipe(self.recipe.clone());
        let prev = self.catalog.active_index;
        self.catalog.set_color_tag_filter(tag);
        if self.catalog.active_index != prev && self.catalog.active_index.is_some() {
            if let Some(prev_idx) = prev {
                self.autosave_dirty_entry_sidecar(prev_idx);
            }
            self.load_active_catalog_photo_tx(tx);
        }
    }

    pub fn set_browser_search_tx(&mut self, query: String, tx: &mut Tx) {
        self.catalog.update_active_recipe(self.recipe.clone());
        let prev = self.catalog.active_index;
        self.catalog.set_search_query(query);
        if self.catalog.active_index != prev && self.catalog.active_index.is_some() {
            if let Some(prev_idx) = prev {
                self.autosave_dirty_entry_sidecar(prev_idx);
            }
            self.load_active_catalog_photo_tx(tx);
        }
    }

    fn advance_if_auto_tx(&mut self, tx: &mut Tx) {
        if self.auto_advance {
            self.select_next_photo_tx(tx);
        }
    }

    pub fn set_entry_color_tag(&mut self, index: usize, tag: ColorTag) -> bool {
        if self.catalog.set_color_tag(index, tag) {
            if !self.demo_mode {
                let _ = self.catalog.save_entry_sidecar_mut(index);
            }
            if self.catalog.active_index == Some(index) {
                self.sync_mcp_canvas_snapshot();
            }
            let msg = if tag == ColorTag::None {
                "Cleared color tag".to_owned()
            } else {
                format!("Tagged {}", tag.label())
            };
            self.status_message = Some(msg);
            true
        } else {
            false
        }
    }

    pub fn set_entry_color_tag_tx(&mut self, index: usize, tag: ColorTag, tx: &mut Tx) {
        let was_active = self.catalog.active_index == Some(index);
        if self.set_entry_color_tag(index, tag) {
            self.sync_window_state(tx);
            if was_active {
                self.advance_if_auto_tx(tx);
            }
        }
    }

    pub fn set_active_color_tag_tx(&mut self, tag: ColorTag, tx: &mut Tx) {
        if let Some(idx) = self.catalog.active_index {
            self.set_entry_color_tag_tx(idx, tag, tx);
        }
    }

    pub fn set_entry_rating_tx(&mut self, index: usize, rating: u8, tx: &mut Tx) {
        let was_active = self.catalog.active_index == Some(index);
        if self.catalog.set_rating(index, rating) {
            if !self.demo_mode {
                let _ = self.catalog.save_entry_sidecar_mut(index);
            }
            let stars = if rating == 0 {
                "Cleared rating".to_owned()
            } else {
                format!("Rated {rating}★")
            };
            self.status_message = Some(stars.clone());
            self.sync_window_state(tx);
            tx.announce(stars, LiveRegion::Polite);
            if was_active {
                self.advance_if_auto_tx(tx);
            }
        }
    }

    pub fn set_active_rating_tx(&mut self, rating: u8, tx: &mut Tx) {
        if let Some(idx) = self.catalog.active_index {
            self.set_entry_rating_tx(idx, rating, tx);
        }
    }

    pub fn toggle_active_flag_tx(&mut self, flag: CullFlag, tx: &mut Tx) {
        if let Some(next_flag) = self.catalog.toggle_active_flag(flag) {
            if !self.demo_mode
                && let Some(idx) = self.catalog.active_index
            {
                let _ = self.catalog.save_entry_sidecar_mut(idx);
            }
            let msg = match next_flag {
                CullFlag::Pick => "Flagged as Pick",
                CullFlag::Reject => "Flagged as Reject",
                CullFlag::None => "Cleared culling flag",
            };
            self.status_message = Some(msg.to_owned());
            self.sync_window_state(tx);
            tx.announce(msg, LiveRegion::Polite);
            self.advance_if_auto_tx(tx);
        }
    }

    pub fn export_to_path_tx(&mut self, dest: PathBuf, tx: &mut Tx) {
        if is_raw_extension(&dest) {
            let msg = format!("Refusing to overwrite RAW/camera file '{}'", dest.display());
            self.status_message = Some(format!("Export blocked: {msg}"));
            self.push_toast("Export blocked", Some(msg), ToastTone::Error, None);
            self.schedule_toast_wakeup(tx);
            return;
        }
        if let Some(src) = self.image.source_path.as_deref()
            && let Err(err) = guard_not_source(src, &dest)
        {
            let msg = err.to_string();
            self.status_message = Some(format!("Export blocked: {msg}"));
            self.push_toast("Export blocked", Some(msg), ToastTone::Error, None);
            self.schedule_toast_wakeup(tx);
            return;
        }
        let ext = dest
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let (fmt, label) = match ext.as_str() {
            "png" => (ExportFormat::Png16, "16-bit PNG"),
            "tif" | "tiff" => (ExportFormat::Tiff16, "16-bit TIFF"),
            "webp" => (ExportFormat::WebP, "WebP"),
            "psd" => (ExportFormat::Psd16, "16-bit PSD"),
            _ => (ExportFormat::Jpeg { quality: 92 }, "JPEG (92%)"),
        };
        let mut options = ExportOptions {
            format: fmt,
            respect_crop: true,
            strip_metadata: self.export_strip_metadata,
            color_space: self.export_color_space,
            watermark: TextWatermark {
                enabled: self.export_watermark_enabled,
                text: self.export_watermark_edit.text.clone(),
                opacity: self.export_watermark_opacity,
                scale: 1.0,
                position: self.export_watermark_position,
            },
            ..ExportOptions::default()
        };
        match self.export_output.resolve() {
            Ok(overrides) => overrides.apply(&mut options),
            Err(err) => {
                self.status_message = Some(format!("Export output settings: {err}"));
                self.push_toast("Export settings error", Some(err), ToastTone::Error, None);
                self.schedule_toast_wakeup(tx);
                self.bump_status_rev();
                return;
            }
        }
        let _ = self.apply_fullres_promotion_if_ready();
        let needs_fullres = self.active_image_is_working_proxy && self.image.source_path.is_some();
        if let Some(handle) = self.app_handle.clone() {
            let image = Arc::clone(&self.image);
            let is_proxy = self.active_image_is_working_proxy;
            let decode_mode = self.active_raw_decode_mode;
            let recipe = self.recipe.clone();
            let label_owned = label.to_owned();
            let toast_title = if needs_fullres {
                "Decoding full resolution for export…"
            } else {
                "Exporting photo…"
            };
            self.status_message = Some(toast_title.to_owned());
            self.push_toast(
                toast_title,
                Some(label_owned.clone()),
                ToastTone::Info,
                None,
            );
            self.schedule_toast_wakeup(tx);
            self.bump_status_rev();
            let _ = std::thread::Builder::new()
                .name("darkrune-export-single".to_owned())
                .spawn(move || {
                    let result =
                        Self::resolve_fullres_image_for_export_from(&image, is_proxy, decode_mode)
                            .and_then(|export_img| {
                                export_image_with_options(&export_img, &recipe, &dest, &options)
                                    .map_err(|e| e.to_string())
                            });
                    handle.update_if(move |s, tx| {
                        match result {
                            Ok(()) => {
                                let name = dest
                                    .file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_else(|| dest.display().to_string());
                                let msg = format!("Exported {name} ({label_owned})");
                                s.status_message = Some(msg.clone());
                                s.push_toast(
                                    format!("Exported {name}"),
                                    Some(label_owned),
                                    ToastTone::Success,
                                    Some((
                                        "Reveal in Finder".to_owned(),
                                        ToastAction::RevealPath(dest),
                                    )),
                                );
                                s.schedule_toast_wakeup(tx);
                                s.bump_status_rev();
                                tx.announce(msg, LiveRegion::Polite);
                            }
                            Err(err_str) => {
                                s.status_message = Some(format!("Export failed: {err_str}"));
                                s.push_toast(
                                    "Export failed",
                                    Some(err_str),
                                    ToastTone::Error,
                                    None,
                                );
                                s.schedule_toast_wakeup(tx);
                                s.bump_status_rev();
                            }
                        }
                        true
                    });
                });
            return;
        }
        let export_img = match self.resolve_fullres_image_for_export() {
            Ok(img) => img,
            Err(err) => {
                self.status_message = Some(format!("Export decode failed: {err}"));
                self.push_toast("Export failed", Some(err), ToastTone::Error, None);
                self.schedule_toast_wakeup(tx);
                self.bump_status_rev();
                return;
            }
        };
        match export_image_with_options(&export_img, &self.recipe, &dest, &options) {
            Ok(()) => {
                let name = dest
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| dest.display().to_string());
                let msg = format!("Exported {name} ({label})");
                self.status_message = Some(msg.clone());
                self.push_toast(
                    format!("Exported {name}"),
                    Some(label.to_owned()),
                    ToastTone::Success,
                    Some(("Reveal in Finder".to_owned(), ToastAction::RevealPath(dest))),
                );
                self.schedule_toast_wakeup(tx);
                self.bump_status_rev();
                tx.announce(msg, LiveRegion::Polite);
            }
            Err(err) => {
                let err_str = err.to_string();
                self.status_message = Some(format!("Export failed: {err_str}"));
                self.push_toast("Export failed", Some(err_str), ToastTone::Error, None);
                self.schedule_toast_wakeup(tx);
                self.bump_status_rev();
            }
        }
    }

    /// Generates thumbnails for up to `limit` catalog entries that don't have one cached yet,
    /// enforcing the bounded LRU cap (`MAX_THUMBNAIL_CACHE_ENTRIES`).
    fn populate_visible_thumbnails(&mut self, limit: usize) {
        let mut loaded = 0usize;
        let paths: Vec<PathBuf> = self
            .catalog
            .entries
            .iter()
            .map(|e| e.path.clone())
            .collect();
        for path in paths {
            if loaded >= limit {
                break;
            }
            if self.thumbnails.contains_key(&path) {
                continue;
            }
            if let Ok(thumb) = load_thumbnail(&path, 220) {
                self.insert_thumbnail_bounded(path, thumbnail_to_pixels(thumb));
                loaded += 1;
            }
        }
    }

    /// Prefetches adjacent catalog images on a **single serialized background worker**
    /// (`mpsc` latest-request channel + `AtomicU64` generation token) at working resolution
    /// (`WORKING_DECODE_MAX_EDGE`), honoring each neighbor's `RawDecodeMode` and bounding
    /// cached memory to `MAX_PREFETCH_CACHE_BYTES` (`192 MiB`, max `2` entries).
    fn spawn_prefetch_neighbors(&self) {
        if self.demo_mode {
            return;
        }
        let keep_paths = self.catalog.neighbor_paths();
        if keep_paths.is_empty() {
            return;
        }
        let active_path = self.image.source_path.clone();
        let neighbors: Vec<(PathBuf, RawDecodeMode)> = keep_paths
            .iter()
            .filter(|p| active_path.as_ref() != Some(*p))
            .map(|path| {
                let mode = self
                    .catalog
                    .entries
                    .iter()
                    .find(|e| &e.path == path)
                    .map(|e| Self::raw_decode_mode_for_recipe(&e.meta.recipe))
                    .unwrap_or(self.active_raw_decode_mode);
                (path.clone(), mode)
            })
            .collect();
        if neighbors.is_empty() {
            return;
        }

        let generation = self.prefetch_gen.fetch_add(1, Ordering::AcqRel) + 1;
        let job = PrefetchJob {
            generation,
            neighbors,
            keep_paths,
            active_path,
        };

        let Ok(mut tx_guard) = self.prefetch_worker_tx.lock() else {
            return;
        };
        if let Some(tx) = tx_guard.as_ref()
            && tx.send(job).is_ok()
        {
            return;
        }

        // Lazily spawn the single serialized prefetch worker thread.
        let (tx, rx) = mpsc::channel::<PrefetchJob>();
        let cache = Arc::clone(&self.prefetch_cache);
        let modes = Arc::clone(&self.prefetch_modes);
        let in_flight = Arc::clone(&self.prefetch_in_flight);
        let gen_counter = Arc::clone(&self.prefetch_gen);
        if std::thread::Builder::new()
            .name("darkrune-prefetch".to_owned())
            .spawn(move || {
                while let Ok(mut job) = rx.recv() {
                    // Collapse bursts of rapid `←`/`→` keypresses into the latest request.
                    while let Ok(newer) = rx.try_recv() {
                        job = newer;
                    }
                    if job.generation != gen_counter.load(Ordering::Acquire) {
                        continue;
                    }
                    for (path, mode) in &job.neighbors {
                        if job.generation != gen_counter.load(Ordering::Acquire) {
                            break;
                        }
                        if job.active_path.as_ref() == Some(path) {
                            continue;
                        }
                        let already_cached =
                            cache
                                .lock()
                                .ok()
                                .zip(modes.lock().ok())
                                .is_some_and(|(c, m)| {
                                    c.contains_key(path)
                                        && (!is_raw_extension(path) || m.get(path) == Some(mode))
                                });
                        if already_cached {
                            continue;
                        }
                        if let Ok(mut set) = in_flight.lock() {
                            set.insert(path.clone());
                        }
                        let decoded =
                            load_file_proxy_with_mode(path, Some(WORKING_DECODE_MAX_EDGE), *mode);
                        if let Ok(mut set) = in_flight.lock() {
                            set.remove(path);
                        }
                        if job.generation != gen_counter.load(Ordering::Acquire) {
                            // Superseded while decoding: drop buffer immediately.
                            break;
                        }
                        if let Ok(img) = decoded
                            && let Ok(mut guard) = cache.lock()
                        {
                            if let Some(active) = job.active_path.as_deref()
                                && let Some(removed) = guard.remove(active)
                            {
                                crate::drop_off_ui::drop_off_ui(removed);
                            }
                            let inserted = insert_prefetch_bounded(
                                &mut guard,
                                path.clone(),
                                Arc::new(img),
                                &job.keep_paths,
                            );
                            if let Ok(mut m_guard) = modes.lock() {
                                m_guard.retain(|k, _| guard.contains_key(k));
                                if inserted {
                                    m_guard.insert(path.clone(), *mode);
                                }
                            }
                        }
                    }
                }
            })
            .is_ok()
        {
            // Re-build a fresh job for the newly spawned worker (first send failed only if worker
            // was not started yet or had exited).
            let neighbors: Vec<(PathBuf, RawDecodeMode)> = self
                .catalog
                .neighbor_paths()
                .iter()
                .filter(|p| self.image.source_path.as_ref() != Some(*p))
                .map(|path| {
                    let mode = self
                        .catalog
                        .entries
                        .iter()
                        .find(|e| &e.path == path)
                        .map(|e| Self::raw_decode_mode_for_recipe(&e.meta.recipe))
                        .unwrap_or(self.active_raw_decode_mode);
                    (path.clone(), mode)
                })
                .collect();
            let retry_job = PrefetchJob {
                generation,
                neighbors,
                keep_paths: self.catalog.neighbor_paths(),
                active_path: self.image.source_path.clone(),
            };
            let _ = tx.send(retry_job);
            *tx_guard = Some(tx);
        }
    }
}

/// Hashes full editable state of a `TextEdit` (text, caret/selection, focus, IME preedit)
/// so `region_with` keys never go stale while typing or moving the cursor.
pub(crate) fn hash_text_edit(edit: &TextEdit, h: &mut impl Hasher) {
    edit.text.hash(h);
    edit.anchor.hash(h);
    edit.focus.hash(h);
    edit.focused.hash(h);
    edit.preedit().hash(h);
}

/// Hashes every parameter of a [`darkrune_core::CreativeLayerKind`] without heap
/// allocation so MCP / CLI `kind` updates immediately invalidate the Selected Layer Inspector.
pub(crate) fn hash_creative_layer_kind(
    kind: &darkrune_core::CreativeLayerKind,
    h: &mut impl Hasher,
) {
    use darkrune_core::{CreativeLayerKind, TextureStackMode};
    std::mem::discriminant(kind).hash(h);
    match kind {
        CreativeLayerKind::Halation {
            amount,
            threshold,
            radius,
            scatter,
            red_shift,
            tint,
        } => {
            for v in [
                *amount, *threshold, *radius, *scatter, *red_shift, tint[0], tint[1], tint[2],
            ] {
                v.to_bits().hash(h);
            }
        }
        CreativeLayerKind::Bloom {
            amount,
            threshold,
            radius,
            warmth,
            contrast_preserve,
        } => {
            for v in [*amount, *threshold, *radius, *warmth, *contrast_preserve] {
                v.to_bits().hash(h);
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
            for v in [
                *amount,
                focus_center[0],
                focus_center[1],
                *focus_radius,
                *feather,
                *tilt_deg,
            ] {
                v.to_bits().hash(h);
            }
            linear_band.hash(h);
        }
        CreativeLayerKind::ChromaticDispersion {
            amount,
            radial_falloff,
            angle_deg,
            cyan_red_balance,
        } => {
            for v in [*amount, *radial_falloff, *angle_deg, *cyan_red_balance] {
                v.to_bits().hash(h);
            }
        }
        CreativeLayerKind::TonalHeadroom {
            shadow_lift,
            shadow_range_lo,
            shadow_range_hi,
            highlight_pull,
            highlight_range_lo,
            highlight_range_hi,
        } => {
            for v in [
                *shadow_lift,
                *shadow_range_lo,
                *shadow_range_hi,
                *highlight_pull,
                *highlight_range_lo,
                *highlight_range_hi,
            ] {
                v.to_bits().hash(h);
            }
        }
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
            grain_texture_id.hash(h);
            halftone_texture_id.hash(h);
            paper_texture_id.hash(h);
            for v in [*grain_opacity, *halftone_opacity, *paper_opacity, *scale] {
                v.to_bits().hash(h);
            }
            orthogonal_weave.hash(h);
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
            texture_id.hash(h);
            secondary_texture_id.hash(h);
            std::mem::discriminant(mode).hash(h);
            if let TextureStackMode::Custom { passes } = mode {
                passes.len().hash(h);
                for p in passes {
                    p.texture_id.hash(h);
                    p.blend_mode.hash(h);
                    p.opacity.to_bits().hash(h);
                    p.fill_opacity.to_bits().hash(h);
                    p.scale.to_bits().hash(h);
                    p.rotation_deg.to_bits().hash(h);
                    p.flip_x.hash(h);
                    p.flip_y.hash(h);
                    p.invert.hash(h);
                    p.contrast.to_bits().hash(h);
                    p.exposure_bias.to_bits().hash(h);
                }
            }
            pass_count.hash(h);
            randomize_passes.hash(h);
            for v in [*scale, *contrast, tint[0], tint[1], tint[2], *tint_strength] {
                v.to_bits().hash(h);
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
            for v in [
                *amount,
                *size,
                *roughness,
                *color_chroma,
                *shadow_weight,
                *highlight_rolloff,
            ] {
                v.to_bits().hash(h);
            }
        }
        CreativeLayerKind::DustAndScratches {
            dust_density,
            hair_density,
            scratch_density,
            brightness,
            size,
            contrast,
        } => {
            for v in [
                *dust_density,
                *hair_density,
                *scratch_density,
                *brightness,
                *size,
                *contrast,
            ] {
                v.to_bits().hash(h);
            }
        }
        CreativeLayerKind::LightLeak {
            style,
            amount,
            position,
            angle_deg,
            spread,
            color_a,
            color_b,
        } => {
            std::mem::discriminant(style).hash(h);
            for v in [
                *amount,
                position[0],
                position[1],
                *angle_deg,
                *spread,
                color_a[0],
                color_a[1],
                color_a[2],
                color_b[0],
                color_b[1],
                color_b[2],
            ] {
                v.to_bits().hash(h);
            }
        }
        CreativeLayerKind::FilmLut {
            profile_id,
            strength,
            shadow_toe_crush,
            matte_white_cap,
            dither,
        } => {
            profile_id.hash(h);
            for v in [*strength, *shadow_toe_crush, *matte_white_cap, *dither] {
                v.to_bits().hash(h);
            }
        }
        CreativeLayerKind::GradientMap {
            stops,
            preserve_luma,
        } => {
            stops.len().hash(h);
            for st in stops {
                st.pos.to_bits().hash(h);
                for c in st.color {
                    c.to_bits().hash(h);
                }
            }
            preserve_luma.to_bits().hash(h);
        }
        CreativeLayerKind::Halftone {
            pattern,
            frequency,
            angle_deg,
            contrast,
            dot_gain,
            ink_color,
            paper_color,
            color_mix,
        } => {
            std::mem::discriminant(pattern).hash(h);
            for v in [
                *frequency,
                *angle_deg,
                *contrast,
                *dot_gain,
                ink_color[0],
                ink_color[1],
                ink_color[2],
                paper_color[0],
                paper_color[1],
                paper_color[2],
                *color_mix,
            ] {
                v.to_bits().hash(h);
            }
        }
        CreativeLayerKind::BorderFrame {
            style,
            width,
            aspect_inner,
            roughness,
            corner_radius,
            color,
            inner_shadow,
        } => {
            std::mem::discriminant(style).hash(h);
            for v in [
                *width,
                *aspect_inner,
                *roughness,
                *corner_radius,
                color[0],
                color[1],
                color[2],
                *inner_shadow,
            ] {
                v.to_bits().hash(h);
            }
        }
    }
}

/// Hashes a [`LayerMaskItem`] (metadata + shape parameters + fast bounded raster fingerprint)
/// so MCP / CLI mask mutations immediately refresh creative stack badges & inspectors.
pub(crate) fn hash_layer_mask_item(mask: &LayerMaskItem, h: &mut impl Hasher) {
    mask.enabled.hash(h);
    std::mem::discriminant(&mask.op).hash(h);
    mask.inverted.hash(h);
    mask.feather.to_bits().hash(h);
    std::mem::discriminant(&mask.shape).hash(h);
    match &mask.shape {
        MaskShape::Filled => {}
        MaskShape::LinearGradient {
            start,
            end,
            feather,
        } => {
            for v in [start[0], start[1], end[0], end[1], *feather] {
                v.to_bits().hash(h);
            }
        }
        MaskShape::RadialGradient {
            center,
            radius,
            angle_deg,
            feather,
        } => {
            for v in [
                center[0], center[1], radius[0], radius[1], *angle_deg, *feather,
            ] {
                v.to_bits().hash(h);
            }
        }
        MaskShape::LumaRange {
            low,
            high,
            low_falloff,
            high_falloff,
        } => {
            for v in [*low, *high, *low_falloff, *high_falloff] {
                v.to_bits().hash(h);
            }
        }
        MaskShape::BrushStrokes { strokes } => {
            strokes.len().hash(h);
            for dab in strokes.iter().take(64) {
                for v in [dab.x, dab.y, dab.radius, dab.hardness, dab.opacity] {
                    v.to_bits().hash(h);
                }
                dab.erase.hash(h);
            }
            if let Some(last) = strokes.last() {
                for v in [last.x, last.y, last.radius, last.opacity] {
                    v.to_bits().hash(h);
                }
            }
        }
        MaskShape::RasterMask {
            width,
            height,
            data_b64,
        } => {
            width.hash(h);
            height.hash(h);
            let bytes = data_b64.as_bytes();
            bytes.len().hash(h);
            if bytes.len() <= 4096 {
                bytes.hash(h);
            } else {
                // Fast O(1) strided fingerprint across large base64 raster payloads
                bytes[..256].hash(h);
                bytes[bytes.len() - 256..].hash(h);
                let stride = (bytes.len() / 64).max(1);
                let mut pos = 0usize;
                while pos < bytes.len() {
                    let end = (pos + 16).min(bytes.len());
                    bytes[pos..end].hash(h);
                    pos += stride;
                }
            }
        }
    }
}

/// Returns the pixel-buffer memory footprint (`rgba16f`) of a [`LinearImage`] in bytes.
#[inline]
pub(crate) fn linear_image_bytes(img: &LinearImage) -> usize {
    img.rgba16f.len().saturating_mul(2)
}

/// Inserts `img` into `cache`, evicting stale non-neighbor entries so at most
/// `MAX_PREFETCH_CACHE_ENTRIES` buffers AND at most `MAX_PREFETCH_CACHE_BYTES`
/// of `rgba16f` pixel memory stay resident. Returns `true` if `img` was stored.
pub(crate) fn insert_prefetch_bounded(
    cache: &mut HashMap<PathBuf, Arc<LinearImage>>,
    path: PathBuf,
    img: Arc<LinearImage>,
    keep_paths: &[PathBuf],
) -> bool {
    let incoming_bytes = linear_image_bytes(&img);
    if incoming_bytes > MAX_PREFETCH_CACHE_BYTES {
        if let Some(removed) = cache.remove(&path) {
            crate::drop_off_ui::drop_off_ui(removed);
        }
        crate::drop_off_ui::drop_off_ui(img);
        return false;
    }
    let mut evicted: Vec<Arc<LinearImage>> = Vec::new();
    if let Some(removed) = cache.remove(&path) {
        evicted.push(removed);
    }
    let mut total_bytes: usize = cache.values().map(|v| linear_image_bytes(v)).sum();
    while cache.len() >= MAX_PREFETCH_CACHE_ENTRIES
        || (total_bytes.saturating_add(incoming_bytes) > MAX_PREFETCH_CACHE_BYTES
            && !cache.is_empty())
    {
        let victim = cache
            .keys()
            .find(|k| !keep_paths.contains(*k))
            .or_else(|| cache.keys().next())
            .cloned();
        if let Some(k) = victim {
            if let Some(removed) = cache.remove(&k) {
                total_bytes = total_bytes.saturating_sub(linear_image_bytes(&removed));
                evicted.push(removed);
            }
        } else {
            break;
        }
    }
    cache.insert(path, img);
    if !evicted.is_empty() {
        crate::drop_off_ui::drop_off_ui(evicted);
    }
    true
}

fn thumbnail_to_pixels(thumb: ThumbnailRgba8) -> Pixels {
    let px = Pixels::new();
    px.set(thumb.width, thumb.height, thumb.rgba);
    px
}

/// Renders a graded sRGB RGBA8 thumbnail for a demo filmstrip frame so every card
/// shows a genuine photographic preview of its look.
fn render_graded_demo_pixels(img: &LinearImage, recipe: &DevelopRecipe, max_edge: u32) -> Pixels {
    if recipe.is_neutral() {
        return thumbnail_to_pixels(generate_demo_thumbnail(img, max_edge));
    }
    let aspect = img.width as f32 / img.height.max(1) as f32;
    let (dw, dh) = if aspect >= 1.0 {
        (max_edge, ((max_edge as f32 / aspect).round() as u32).max(1))
    } else {
        (((max_edge as f32 * aspect).round() as u32).max(1), max_edge)
    };
    let compiled = CompiledRecipe::from_recipe(recipe);
    let sw = img.width as usize;
    let sh = img.height as usize;
    let mut rgba = vec![0u8; (dw as usize) * (dh as usize) * 4];
    for dy in 0..dh as usize {
        let sy = (dy * sh / dh as usize).min(sh - 1);
        for dx in 0..dw as usize {
            let sx = (dx * sw / dw as usize).min(sw - 1);
            let s_idx = (sy * sw + sx) * 4;
            let lin = [
                img.rgba16f[s_idx].to_f32(),
                img.rgba16f[s_idx + 1].to_f32(),
                img.rgba16f[s_idx + 2].to_f32(),
            ];
            let graded = compiled.evaluate_pixel_linear(lin);
            let d_idx = (dy * dw as usize + dx) * 4;
            rgba[d_idx] = (linear_to_srgb(graded[0]) * 255.0).round() as u8;
            rgba[d_idx + 1] = (linear_to_srgb(graded[1]) * 255.0).round() as u8;
            rgba[d_idx + 2] = (linear_to_srgb(graded[2]) * 255.0).round() as u8;
            rgba[d_idx + 3] = 255;
        }
    }
    let px = Pixels::new();
    px.set(dw, dh, rgba);
    px
}

fn build_demo_session(
    image: &LinearImage,
    presets: &[StylePreset],
) -> (SessionCatalog, HashMap<PathBuf, Pixels>) {
    let find_recipe = |id: &str| {
        presets
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.recipe.clone())
            .unwrap_or_default()
    };

    let frames: [(&str, &str, u8, CullFlag, ColorTag, &str, &str); 5] = [
        (
            "Editorial_Portrait.jpg",
            "neutral",
            5,
            CullFlag::Pick,
            ColorTag::Green,
            "Leica Q3",
            "Summilux 28mm f/1.7",
        ),
        (
            "Morning_Coffee_Warm.jpg",
            "warm_film",
            4,
            CullFlag::Pick,
            ColorTag::Orange,
            "Leica Q3",
            "Summilux 28mm f/1.7",
        ),
        (
            "Classic_Chrome_Film.jpg",
            "classic_chrome",
            4,
            CullFlag::None,
            ColorTag::Blue,
            "Fujifilm GFX100 II",
            "GF 55mm f/1.7",
        ),
        (
            "Editorial_Mono.jpg",
            "editorial_bw",
            3,
            CullFlag::None,
            ColorTag::Purple,
            "Leica M11 Monochrom",
            "APO-Summicron 50mm",
        ),
        (
            "Soft_Dusk_Tone.jpg",
            "moody_dusk",
            2,
            CullFlag::Reject,
            ColorTag::Red,
            "Sony A7R V",
            "FE 35mm f/1.4 GM",
        ),
    ];

    let mut entries = Vec::with_capacity(frames.len());
    let mut thumbs = HashMap::with_capacity(frames.len());
    for (name, preset_id, rating, flag, color_tag, cam, lens) in frames {
        let path = PathBuf::from(format!("demo/{name}"));
        let recipe = find_recipe(preset_id);
        let px = render_graded_demo_pixels(image, &recipe, 240);
        thumbs.insert(path.clone(), px);
        let meta = PhotoMeta {
            rating,
            flag,
            color_tag,
            recipe,
            ..PhotoMeta::default()
        };
        let mut entry = SessionEntry::new(path, meta);
        entry.camera_label = Some(cam.to_owned());
        entry.lens_label = Some(lens.to_owned());
        entries.push(entry);
    }

    let catalog = SessionCatalog {
        folder: None,
        entries,
        active_index: Some(0),
        filter: CullFilter::All,
        color_tag_filter: None,
        search_query: String::new(),
        clipboard: None,
        album_filter: None,
    };

    (catalog, thumbs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_edit_keys_do_not_conflict_with_ratings_or_panels() {
        for reserved in ["0", "1", "2", "3", "4", "5", "p", "x", "f", "i", "c", "\\"] {
            assert_eq!(SpeedEditParam::from_key(reserved), None);
        }
        assert_eq!(
            SpeedEditParam::from_key("q"),
            Some(SpeedEditParam::Exposure)
        );
        assert_eq!(
            SpeedEditParam::from_key("Q"),
            Some(SpeedEditParam::Exposure)
        );
        assert_eq!(
            SpeedEditParam::from_key("t"),
            Some(SpeedEditParam::Temperature)
        );
        assert_eq!(SpeedEditParam::from_key("y"), Some(SpeedEditParam::Tint));
    }

    #[test]
    fn speed_edit_scrub_clamps_and_produces_single_undo_snapshot() {
        let mut s = AppState::default();
        s.begin_speed_edit(SpeedEditParam::Exposure);
        assert!(s.scrub_speed_edit(0.25));
        assert!(s.scrub_speed_edit(0.25));
        assert!(s.recipe.exposure > 1.0);
        // Repeated scrubs before release must keep ONE baseline snapshot and NOT flood history.
        assert!(!s.history.can_undo());
        assert!(s.speed_edit_snapshot.is_some());

        // Extreme scrub clamps safely to registry +/-5.0 EV without NaN/Inf.
        s.scrub_speed_edit(100.0);
        assert_eq!(s.recipe.exposure, 5.0);
        s.scrub_speed_edit(-100.0);
        assert_eq!(s.recipe.exposure, -5.0);
        assert!(!s.scrub_speed_edit(f32::NAN));
    }

    #[test]
    fn apply_preset_preserves_geometry() {
        let mut s = AppState::default();
        s.recipe.geometry.crop = [0.1, 0.15, 0.75, 0.7];
        s.recipe.geometry.straighten_deg = 3.25;
        s.recipe.geometry.rotate_90 = 1;
        s.recipe.geometry.flip_h = true;
        s.recipe.geometry.aspect_preset = CropAspect::FourFive;
        let expected_geo = s.recipe.geometry;

        s.apply_preset("warm_film");

        assert_eq!(s.recipe.geometry, expected_geo);
        assert_eq!(s.recipe.preset_name.as_deref(), Some("Warm Film"));
        assert!(s.recipe.temperature > 0.0);
    }

    #[test]
    fn exposure_bounds_match_core_registry() {
        let spec = darkrune_core::find_scalar_param("exposure")
            .expect("exposure must be registered in SCALAR_PARAMS");
        assert_eq!(exposure_bounds(), (spec.min, spec.max));
        assert_eq!(exposure_bounds(), (-5.0, 5.0));
    }

    #[test]
    fn prefetch_cache_is_bounded_to_two_entries() {
        let mut cache: HashMap<PathBuf, Arc<LinearImage>> = HashMap::new();
        let img = Arc::new(generate_demo_hdr_scene(16, 16));
        let keep = vec![PathBuf::from("d.arw"), PathBuf::from("e.arw")];
        for name in ["a.arw", "b.arw", "c.arw", "d.arw", "e.arw"] {
            insert_prefetch_bounded(&mut cache, PathBuf::from(name), Arc::clone(&img), &keep);
            assert!(cache.len() <= MAX_PREFETCH_CACHE_ENTRIES);
        }
        assert_eq!(cache.len(), 2);
        assert!(cache.contains_key(&PathBuf::from("d.arw")));
        assert!(cache.contains_key(&PathBuf::from("e.arw")));
    }

    #[test]
    fn cursor_readout_samples_rgb_hsl_lab_without_touching_history() {
        let mut s = AppState {
            viewport_rect_pts: [800.0, 600.0],
            viewport_scale: 2.0,
            ..AppState::default()
        };
        let hist_before = s.histogram.clone();
        assert!(s.update_cursor_readout_changed(400.0, 300.0));
        let probe = s.cursor_readout.expect("center pixel should sample");
        assert!(probe.hsl[0].is_finite() && probe.lab[0].is_finite());
        assert_eq!(s.histogram.luma, hist_before.luma);
        // Outside photo frame clears readout cleanly
        assert!(s.update_cursor_readout_changed(2.0, 2.0));
        assert!(s.cursor_readout.is_none());
    }

    #[test]
    fn crop_drag_respects_bounds_and_aspect_ratio() {
        let mut s = AppState {
            viewport_rect_pts: [800.0, 600.0],
            viewport_scale: 1.0,
            ..AppState::default()
        };
        s.camera.crop_mode = true;
        s.recipe
            .geometry
            .apply_aspect_preset(CropAspect::Square, s.image.width, s.image.height);
        let before = s.recipe.geometry.crop;
        // Drag top-left corner inward
        s.crop_drag = Some((CropDragHandle::TopLeft, [before[0], before[1]], before));
        s.update_crop_drag(420.0, 320.0, 800.0, 600.0);
        let [x, y, w, h] = s.recipe.geometry.crop;
        assert!(x >= 0.0 && y >= 0.0 && x + w <= 1.0001 && y + h <= 1.0001);
        let [out_w, out_h] = s
            .recipe
            .geometry
            .cropped_output_size(s.image.width, s.image.height);
        assert!((out_w as i32 - out_h as i32).abs() <= 2);
    }

    #[test]
    fn all_gui_scalar_bounds_match_core_registry() {
        let gui_ids = [
            "profile_strength",
            "exposure",
            "contrast",
            "brightness",
            "highlights",
            "highlight_recovery",
            "shadows",
            "whites",
            "blacks",
            "temperature",
            "tint",
            "vibrance",
            "saturation",
            "clarity",
            "structure",
            "dehaze",
            "sharpen",
            "sharpen_radius",
            "sharpen_threshold",
            "sharpen_halo",
            "noise_reduction",
            "nr_color",
            "nr_details",
            "nr_single_pixel",
            "moire_amount",
            "moire_pattern",
            "vignette",
            "grain",
            "grain_size",
        ];
        assert_eq!(gui_ids.len(), darkrune_core::SCALAR_PARAMS.len());
        for id in gui_ids {
            let spec = find_scalar_param(id)
                .unwrap_or_else(|| panic!("missing `{id}` in core SCALAR_PARAMS"));
            assert_eq!(scalar_bounds(id), (spec.min, spec.max));
            assert_eq!(scalar_range(id), spec.min..=spec.max);
            assert_eq!(scalar_default(id), spec.default);
        }
    }

    #[test]
    fn phase1_state_mutations_record_undo_and_sync_mcp_snapshot() {
        let mut s = AppState::default();
        s.recipe.preset_name = Some("Warm Film".to_owned());

        // Film curve
        s.set_film_curve(FilmCurve::FilmExtraShadow);
        assert_eq!(s.recipe.film_curve, FilmCurve::FilmExtraShadow);
        assert!(s.recipe.preset_name.is_none());
        assert!(s.history.can_undo());
        assert_eq!(
            s.mcp_shared_canvas.lock().unwrap().recipe.film_curve,
            FilmCurve::FilmExtraShadow
        );

        // WB Preset
        s.apply_wb_preset(WbPreset::Cloudy);
        assert_eq!(s.recipe.wb_preset, WbPreset::Cloudy);
        assert!(temperature_to_kelvin(s.recipe.temperature) >= 6400);
        assert_eq!(
            s.mcp_shared_canvas.lock().unwrap().recipe.wb_preset,
            WbPreset::Cloudy
        );

        // Clarity method
        s.set_clarity_method(ClarityMethod::Punch);
        assert_eq!(s.recipe.clarity_method, ClarityMethod::Punch);
        assert_eq!(
            s.mcp_shared_canvas.lock().unwrap().recipe.clarity_method,
            ClarityMethod::Punch
        );

        // Grain type
        s.set_grain_type(GrainType::SilverRich);
        assert_eq!(s.recipe.grain_type, GrainType::SilverRich);
        assert_eq!(
            s.mcp_shared_canvas.lock().unwrap().recipe.grain_type,
            GrainType::SilverRich
        );

        // Undo unwinds each change cleanly and updates MCP snapshot
        s.undo();
        assert_eq!(s.recipe.grain_type, GrainType::Fine);
        assert_eq!(
            s.mcp_shared_canvas.lock().unwrap().recipe.grain_type,
            GrainType::Fine
        );
        s.undo();
        assert_eq!(s.recipe.clarity_method, ClarityMethod::Natural);
        s.undo();
        assert_eq!(s.recipe.wb_preset, WbPreset::AsShot);
        s.undo();
        assert_eq!(s.recipe.film_curve, FilmCurve::FilmStandard);
    }

    #[test]
    fn five_tab_tone_curve_and_per_channel_levels_helpers() {
        assert_eq!(CurveChannel::ALL.len(), 5);
        assert_eq!(CurveChannel::ALL[0], CurveChannel::Rgb);

        let mut curves = ToneCurves::default();
        CurveChannel::Rgb
            .points_mut(&mut curves)
            .insert(1, [0.5, 0.62]);
        assert_eq!(curves.rgb.len(), 3);
        assert_eq!(CurveChannel::Rgb.points(&curves).len(), 3);

        let probe = CursorColorReadout {
            rgb8: [200, 120, 40],
            hsl: [30.0, 67.0, 47.0],
            lab: [58.0, 24.0, 52.0],
        };
        for ch in CurveChannel::ALL {
            let t = ch.probe_tone(&probe);
            assert!((0.0..=1.0).contains(&t));
        }
        assert!(CurveChannel::Red.probe_tone(&probe) > CurveChannel::Blue.probe_tone(&probe));

        let mut lv = LevelsParams::default();
        assert!(!LevelsChannel::Red.is_modified(&lv));
        LevelsChannel::Red.set_in_black(&mut lv, 0.12);
        LevelsChannel::Red.set_in_mid(&mut lv, 0.25);
        LevelsChannel::Red.set_in_white(&mut lv, 0.90);
        assert!(LevelsChannel::Red.is_modified(&lv));
        assert!(!LevelsChannel::Green.is_modified(&lv));
        assert!(!LevelsChannel::Rgb.is_modified(&lv));
        lv.red = ChannelLevels::default();
        assert!(!LevelsChannel::Red.is_modified(&lv));
    }

    #[test]
    fn phase2_descriptor_bounds_match_core_registry() {
        let phase2_ids = [
            "advanced_color.0.hue_range",
            "advanced_color.0.sat_range",
            "advanced_color.0.smoothness",
            "advanced_color.0.uniformity",
            "advanced_color.0.hue_shift",
            "advanced_color.0.saturation",
            "advanced_color.0.lightness",
            "skin_tone.smoothness",
            "skin_tone.uniformity_hue",
            "skin_tone.uniformity_sat",
            "skin_tone.uniformity_lightness",
            "skin_tone.amount_hue",
            "skin_tone.amount_sat",
            "skin_tone.amount_lightness",
            "lens.distortion",
            "lens.chromatic_aberration",
            "lens.purple_fringing",
            "lens.light_falloff",
            "geometry.keystone_vertical",
            "geometry.keystone_horizontal",
            "geometry.keystone_aspect",
            "geometry.keystone_amount",
        ];
        let descriptors = all_param_descriptors();
        for id in phase2_ids {
            let desc = descriptors
                .iter()
                .find(|d| d.id == id)
                .unwrap_or_else(|| panic!("missing `{id}` in core param descriptors"));
            assert_eq!(
                descriptor_bounds(id),
                (desc.min.unwrap(), desc.max.unwrap())
            );
            assert_eq!(descriptor_range(id), desc.min.unwrap()..=desc.max.unwrap());
            let expected_def = desc
                .default
                .as_ref()
                .and_then(|v| v.as_f64())
                .expect("descriptor default must be numeric") as f32;
            assert!((descriptor_default(id) - expected_def).abs() < 1e-5);
        }
        assert!((descriptor_default("geometry.keystone_amount") - 0.8).abs() < 1e-5);
    }

    #[test]
    fn phase2_pickers_vignette_method_undo_and_mcp_sync() {
        let mut s = AppState {
            viewport_rect_pts: [800.0, 600.0],
            viewport_scale: 1.0,
            ..AppState::default()
        };
        s.recipe.preset_name = Some("Warm Film".to_owned());

        // Vignette method records undo & syncs MCP snapshot
        s.set_vignette_method(VignetteMethod::CircularOnCrop);
        assert_eq!(s.recipe.vignette_method, VignetteMethod::CircularOnCrop);
        assert!(s.recipe.preset_name.is_none());
        assert!(s.history.can_undo());
        assert_eq!(
            s.mcp_shared_canvas.lock().unwrap().recipe.vignette_method,
            VignetteMethod::CircularOnCrop
        );

        // Pick Advanced Color Slice from photo center
        s.selected_color_slice = 1;
        s.color_slice_picker_active = true;
        assert!(s.pick_color_slice_at_viewport(400.0, 300.0));
        assert!(!s.color_slice_picker_active);
        assert!(s.recipe.advanced_color[1].enabled);
        assert!(s.mcp_shared_canvas.lock().unwrap().recipe.advanced_color[1].enabled);

        // Pick Skin Tone from photo center
        s.skin_picker_active = true;
        assert!(s.pick_skin_tone_at_viewport(400.0, 300.0));
        assert!(!s.skin_picker_active);
        assert!(s.recipe.skin_tone.enabled);
        assert!(s.mcp_shared_canvas.lock().unwrap().recipe.skin_tone.enabled);

        // View Selected Color Range tracks slice switches and clears on mode/tab change
        s.set_active_tab(InspectorTab::Color);
        s.set_color_editor_mode(ColorEditorMode::Advanced);
        s.toggle_view_color_range(1);
        assert_eq!(s.camera.view_color_range, 1);
        s.set_selected_color_slice(2);
        assert_eq!(s.camera.view_color_range, 2);
        s.set_color_editor_mode(ColorEditorMode::Basic);
        assert_eq!(s.camera.view_color_range, -1);

        s.set_color_editor_mode(ColorEditorMode::SkinTone);
        s.toggle_view_color_range(4);
        assert_eq!(s.camera.view_color_range, 4);
        s.set_active_tab(InspectorTab::Light);
        assert_eq!(s.camera.view_color_range, -1);

        // Undo unwinds Skin Tone -> Color Slice -> Vignette Method cleanly
        s.undo();
        assert!(!s.recipe.skin_tone.enabled);
        s.undo();
        assert!(!s.recipe.advanced_color[1].enabled);
        s.undo();
        assert_eq!(s.recipe.vignette_method, VignetteMethod::EllipticOnCrop);
        assert_eq!(
            s.mcp_shared_canvas.lock().unwrap().recipe.vignette_method,
            VignetteMethod::EllipticOnCrop
        );

        // Eyedroppers respect Stage 1..=8 WB/Exposure grade and lens distortion UV warp
        s.recipe.exposure = 1.25;
        s.recipe.temperature = -0.45;
        s.recompute_histogram();
        assert!(s.pick_skin_tone_at_viewport(400.0, 300.0));
        let shifted_hue = s.recipe.skin_tone.target_hue;
        let shifted_lum = s.recipe.skin_tone.target_lightness;

        s.recipe.exposure = 0.0;
        s.recipe.temperature = 0.0;
        s.recompute_histogram();
        assert!(s.pick_skin_tone_at_viewport(400.0, 300.0));
        assert!(
            (shifted_hue - s.recipe.skin_tone.target_hue).abs() > 1.0
                || (shifted_lum - s.recipe.skin_tone.target_lightness).abs() > 0.05
        );

        // Lens distortion shifts off-center viewport UV mapping
        let uv_flat = s.viewport_local_to_source_uv(280.0, 180.0).unwrap();
        s.recipe.lens.distortion = -0.45;
        let uv_distorted = s.viewport_local_to_source_uv(280.0, 180.0).unwrap();
        assert!(
            (uv_flat[0] - uv_distorted[0]).abs() > 1e-3
                || (uv_flat[1] - uv_distorted[1]).abs() > 1e-3
        );
    }

    #[test]
    fn phase3_color_tags_variants_compare_and_auto_advance() {
        let mut s = AppState::default();

        // Color tag assignment + faceted filtering + live MCP snapshot sync
        assert!(s.set_entry_color_tag(0, ColorTag::Pink));
        assert_eq!(s.catalog.entries[0].effective_color_tag(), ColorTag::Pink);
        assert_eq!(
            s.mcp_shared_canvas.lock().unwrap().color_tag,
            ColorTag::Pink
        );
        s.catalog.set_color_tag_filter(Some(ColorTag::Pink));
        assert_eq!(s.catalog.filtered_indices(), vec![0]);
        s.catalog.set_color_tag_filter(None);

        // Virtual variants: new, clone, select, delete keep saved_recipe & color_tag synced
        s.recipe.exposure = 0.75;
        let v2 = s.clone_variant(Some("Warm Study".to_owned()));
        assert_eq!(v2, 1);
        assert_eq!(s.active_variant_count(), 2);
        assert!((s.recipe.exposure - 0.75).abs() < 1e-5);
        assert!(!s.is_dirty());
        assert_eq!(s.catalog.entries[0].effective_color_tag(), ColorTag::Pink);
        s.recipe.exposure = -0.5;
        assert!(s.is_dirty());
        let v3 = s.new_variant(Some("Fresh Neutral".to_owned()));
        assert_eq!(v3, 2);
        assert_eq!(s.recipe.exposure, 0.0);
        assert!(!s.is_dirty());
        assert_eq!(s.catalog.entries[0].effective_color_tag(), ColorTag::None);
        assert_eq!(
            s.mcp_shared_canvas.lock().unwrap().color_tag,
            ColorTag::None
        );
        assert!(s.select_variant(1));
        assert!((s.recipe.exposure - (-0.5)).abs() < 1e-5);
        assert!(!s.is_dirty());
        assert_eq!(s.catalog.entries[0].effective_color_tag(), ColorTag::Pink);
        assert_eq!(
            s.mcp_shared_canvas.lock().unwrap().color_tag,
            ColorTag::Pink
        );

        // Compare Variant pins reference frame
        s.pin_compare_variant();
        let cmp = s
            .compare_reference
            .as_ref()
            .expect("compare reference pinned");
        assert_eq!(cmp.variant_tag, "V2");
        assert!(s.delete_active_variant());
        assert_eq!(s.active_variant_count(), 2);
    }

    #[test]
    fn phase3_selective_clipboard_stacked_styles_loupe_and_readouts() {
        let mut s = AppState {
            viewport_rect_pts: [800.0, 600.0],
            viewport_scale: 1.0,
            ..AppState::default()
        };

        // Selective Adjustments Clipboard + Autoselect Adjusted
        s.recipe.temperature = 0.25;
        s.recipe.exposure = 0.65;
        s.recipe.clarity = 0.30;
        s.autoselect_adjusted_groups();
        assert!(s.clipboard_groups.contains("wb"));
        assert!(s.clipboard_groups.contains("tone"));
        assert!(s.clipboard_groups.contains("detail"));

        s.catalog.copy_adjustments(&s.recipe);
        s.recipe = DevelopRecipe::default();
        s.clipboard_groups.clear();
        s.clipboard_groups.insert("wb".to_owned());
        assert!(s.paste_selected_adjustments());
        assert!((s.recipe.temperature - 0.25).abs() < 1e-5);
        assert_eq!(s.recipe.exposure, 0.0);
        assert!(s.history.can_undo());

        // Stacked Style preserves geometry and blends additively
        s.recipe.geometry.crop = [0.1, 0.1, 0.8, 0.8];
        s.stack_styles = true;
        s.style_strength = 0.5;
        s.apply_preset("warm_film");
        assert_eq!(s.recipe.geometry.crop, [0.1, 0.1, 0.8, 0.8]);

        // Loupe camera UV & Pinned Color Readouts (#1..#4)
        s.camera.loupe_enabled = true;
        assert!(s.update_loupe_uv_changed(600.0, 300.0));
        assert!((s.camera.loupe_uv[0] - 0.75).abs() < 1e-5);
        assert!((s.camera.loupe_uv[1] - 0.5).abs() < 1e-5);

        for i in 0..5 {
            assert!(s.pin_color_readout_at_viewport(360.0 + i as f32 * 10.0, 300.0));
        }
        assert_eq!(s.pinned_readouts.len(), MAX_PINNED_READOUTS);
        let live = s.evaluate_pinned_readout(&s.pinned_readouts[0]);
        assert!(live.lab[0].is_finite());

        // Naming template preview expansion
        let spec = &s.export_recipes[0];
        let preview = s.preview_export_filename(spec);
        assert!(preview.ends_with(".jpg"));
        assert!(preview.contains("Editorial_Portrait"));
    }

    #[test]
    fn phase4_layers_masks_ai_subject_heal_undo_and_mcp_sync() {
        let mut s = AppState {
            viewport_rect_pts: [800.0, 600.0],
            viewport_scale: 1.0,
            ..AppState::default()
        };

        // Add Linear Gradient layer -> updates active_layer_index, camera, history & MCP snapshot
        let l0 = s
            .add_layer_with_shape(
                "Sky Grade".to_owned(),
                Some(MaskShape::LinearGradient {
                    start: [0.5, 0.1],
                    end: [0.5, 0.6],
                    feather: 0.7,
                }),
            )
            .expect("layer 0 added");
        assert_eq!(l0, 0);
        assert_eq!(s.active_layer_index, Some(0));
        assert_eq!(s.camera.active_layer_index, 0);
        assert!(s.history.can_undo());
        assert_eq!(s.mcp_shared_canvas.lock().unwrap().recipe.layers.len(), 1);

        // Combine Masks: add Radial mask and switch combine op to Subtract
        assert!(s.add_mask_to_active_layer(MaskShape::RadialGradient {
            center: [0.5, 0.45],
            radius: [0.25, 0.30],
            angle_deg: 0.0,
            feather: 0.4,
        }));
        assert_eq!(s.recipe.layers[0].masks.len(), 2);
        assert!(s.set_layer_mask_op(0, 1, MaskCombineOp::Subtract));
        assert_eq!(s.recipe.layers[0].masks[1].op, MaskCombineOp::Subtract);

        // Mask overlay shortcuts (M -> Red, ⌥M -> Grayscale, ⌥M -> Off) & Invert
        s.toggle_red_mask_overlay();
        assert_eq!(s.camera.mask_overlay_mode, 1);
        s.toggle_gray_mask_overlay();
        assert_eq!(s.camera.mask_overlay_mode, 2);
        s.toggle_gray_mask_overlay();
        assert_eq!(s.camera.mask_overlay_mode, 0);
        assert!(s.toggle_active_layer_invert());
        assert!(s.recipe.layers[0].inverted);

        // AI Subject mask generation adds a valid 512×512 RasterMask layer
        const MASK_DIM: u32 = darkrune_core::LAYER_MASK_TILE_SIZE as u32;
        let l1 = s
            .add_ai_subject_layer(false)
            .expect("AI subject layer added");
        assert_eq!(l1, 1);
        assert!(matches!(
            s.recipe.layers[1].masks[0].shape,
            MaskShape::RasterMask {
                width: MASK_DIM,
                height: MASK_DIM,
                ..
            }
        ));
        assert!(s.last_ai_mask_status.is_some());
        assert_eq!(s.mcp_shared_canvas.lock().unwrap().recipe.layers.len(), 2);

        // Spot Heal & Clone creation + MCP sync + undo
        let h0 = s
            .add_heal_spot([0.45, 0.35], None, HealMode::Heal)
            .expect("heal spot added");
        assert_eq!(h0, 0);
        assert_eq!(
            s.mcp_shared_canvas.lock().unwrap().recipe.heal_spots.len(),
            1
        );
        s.undo();
        assert!(s.recipe.heal_spots.is_empty());
        assert!(
            s.mcp_shared_canvas
                .lock()
                .unwrap()
                .recipe
                .heal_spots
                .is_empty()
        );

        // Layer deletion keeps active_layer_index & camera valid
        assert!(s.remove_layer(1));
        assert_eq!(s.active_layer_index, Some(0));
        assert_eq!(s.camera.active_layer_index, 0);
        assert!(s.remove_layer(0));
        assert_eq!(s.active_layer_index, None);
        assert_eq!(s.camera.active_layer_index, -1);

        // Vector guide projection roundtrip parity under combined rotation (incl. negative turns) + flip
        for &(rot, fh, fv) in &[
            (1i8, true, false),
            (3i8, false, true),
            (-1i8, true, false),
            (2i8, true, true),
        ] {
            s.recipe.geometry.rotate_90 = rot;
            s.recipe.geometry.flip_h = fh;
            s.recipe.geometry.flip_v = fv;
            let [su, sv] = s.recipe.geometry.oriented_to_source_uv_unclamped(
                0.28,
                0.37,
                s.image.width,
                s.image.height,
            );
            let [lx, ly] = s.source_uv_to_viewport_local([su, sv], 800.0, 600.0);
            let [rt_su, rt_sv] = s
                .viewport_local_to_source_uv(lx, ly)
                .expect("projected guide point must map back inside photo");
            assert!(
                (rt_su - su).abs() < 1e-3 && (rt_sv - sv).abs() < 1e-3,
                "roundtrip mismatch for rot={rot}, fh={fh}, fv={fv}: got ({rt_su},{rt_sv}) vs ({su},{sv})"
            );
        }

        // Brush dab cap is enforced in begin_canvas_tool_drag as well as update_canvas_tool_drag
        s.recipe.geometry = darkrune_core::GeometryParams::default();
        s.add_layer_with_shape(
            "Brush Cap".to_owned(),
            Some(MaskShape::BrushStrokes {
                strokes: vec![BrushDab::default(); MAX_BRUSH_DABS_PER_MASK],
            }),
        );
        s.set_canvas_tool(CanvasTool::Brush);
        s.begin_canvas_tool_drag(400.0, 300.0);
        if let MaskShape::BrushStrokes { strokes } = &s.recipe.layers[0].masks[0].shape {
            assert_eq!(strokes.len(), MAX_BRUSH_DABS_PER_MASK);
        } else {
            panic!("expected BrushStrokes mask");
        }
    }

    #[test]
    fn phase5_film_negative_proof_margin_hot_folder_and_shortcuts() {
        let mut s = AppState {
            viewport_rect_pts: [800.0, 600.0],
            viewport_scale: 1.0,
            ..AppState::default()
        };

        // Film Negative mode + base picker + undo + MCP snapshot sync
        s.set_processing_mode(ProcessingMode::FilmNegative);
        assert_eq!(s.recipe.processing_mode, ProcessingMode::FilmNegative);
        assert_eq!(
            s.mcp_shared_canvas.lock().unwrap().recipe.processing_mode,
            ProcessingMode::FilmNegative
        );
        assert!(s.history.can_undo());

        s.film_base_picker_active = true;
        assert!(s.pick_film_base_at_viewport(400.0, 300.0));
        assert!(!s.film_base_picker_active);
        assert_eq!(s.recipe.processing_mode, ProcessingMode::FilmNegative);
        assert!(s.recipe.film_negative.base_r >= 0.05);
        s.undo();
        assert_eq!(s.recipe.film_negative, FilmNegativeParams::default());

        // Proof Margin cycling (Compact -> Studio -> Exhibition -> Compact)
        s.proof_margin = ProofMargin::Compact;
        s.cycle_proof_margin();
        assert_eq!(s.proof_margin, ProofMargin::Studio);
        s.cycle_proof_margin();
        assert_eq!(s.proof_margin, ProofMargin::Exhibition);
        s.cycle_proof_margin();
        assert_eq!(s.proof_margin, ProofMargin::Compact);

        // Hot Folder watcher initialization & polling on a temp directory
        let tmp_dir =
            std::env::temp_dir().join(format!("darkrune_p5_hotfolder_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();
        assert!(s.start_hot_folder_watch(tmp_dir.clone()).is_ok());
        assert_eq!(s.hot_folder_dir.as_deref(), Some(tmp_dir.as_path()));
        assert_eq!(s.poll_hot_folder(), 0);
        s.stop_hot_folder_watch();
        assert!(s.hot_folder_watcher.is_none());
        let _ = std::fs::remove_dir_all(&tmp_dir);

        // Custom Shortcut persistence & backward-compatible settings.json roundtrip
        let mut persisted = PersistedAppSettings::default();
        persisted.mcp.enabled = true;
        persisted.mcp.port = 37421;
        persisted.proof_margin = ProofMargin::Exhibition;
        persisted.hot_folder_style = Some("warm_film".to_owned());
        assert!(
            persisted
                .shortcuts
                .set_key(ShortcutAction::Loupe, "z")
                .is_ok()
        );
        assert!(
            persisted
                .shortcuts
                .set_key(ShortcutAction::Brush, "3")
                .is_err()
        );

        let json = persisted.to_json_pretty();
        let reloaded = PersistedAppSettings::from_json_str(&json, persisted.mcp.clone());
        assert_eq!(reloaded.proof_margin, ProofMargin::Exhibition);
        assert_eq!(reloaded.hot_folder_style.as_deref(), Some("warm_film"));
        assert_eq!(reloaded.shortcuts.key_for(ShortcutAction::Loupe), "z");
        assert!(reloaded.shortcuts.is_customized(ShortcutAction::Loupe));

        // Legacy settings.json (McpSettings only) loads cleanly with defaults
        let legacy = r#"{"enabled": true, "port": 37420, "allow_live_canvas_edits": false}"#;
        let from_legacy = PersistedAppSettings::from_json_str(legacy, McpSettings::default());
        assert_eq!(from_legacy.proof_margin, ProofMargin::Compact);
        assert!(!from_legacy.shortcuts.is_any_customized());

        // Reset defaults clears overrides
        let mut sc = persisted.shortcuts;
        sc.reset_defaults();
        assert!(!sc.is_any_customized());
        assert_eq!(sc.key_for(ShortcutAction::Loupe), "o");
    }

    #[test]
    fn studio_airy_progressive_disclosure_hovered_info_and_overlays_popover() {
        let mut s = AppState::default();

        // 1. Calmer defaults: primary cards open (<=2 per tab), secondary cards collapsed
        assert!(!s.base_open);
        assert!(s.wb_open);
        assert!(s.tone_open);
        assert!(s.color_balance_open);
        assert!(s.presence_open);
        assert!(s.clarity_open);
        assert!(s.crop_open);
        assert!(s.rotate_open);
        assert!(s.layers_open);
        assert!(s.styles_open);
        assert!(s.iptc_open);

        assert!(!s.levels_open);
        assert!(!s.curve_open);
        assert!(!s.normalize.open);
        assert!(!s.hsl_open);
        assert!(!s.bw_open);
        assert!(!s.sharpen_open);
        assert!(!s.nr_open);
        assert!(!s.grain_open);
        assert!(!s.vignette_open);
        assert!(!s.keystone_open);
        assert!(!s.lens_open);
        assert!(!s.grid_open);
        assert!(!s.masks_open);
        assert!(!s.heal_open);
        assert!(!s.user_styles_open);
        assert!(!s.clipboard_open);
        assert!(!s.variants_open);
        assert!(!s.batch_rename_open);
        assert!(!s.smart_albums_open);
        assert!(!s.studio_scope_open);
        assert!(!s.workspace.config.solo_mode);

        // 2. Tier 1 inline Advanced disclosure defaults collapsed and toggles cleanly
        assert!(!s.tone_advanced_open);
        assert!(!s.levels_advanced_open);
        assert!(!s.sharpen_advanced_open);
        assert!(!s.nr_advanced_open);
        assert!(!s.grain_advanced_open);
        assert!(!s.vignette_advanced_open);
        assert!(!s.keystone_advanced_open);
        assert!(!s.lens_advanced_open);
        assert!(!s.local_adj_advanced_open);
        assert!(!s.film_neg_advanced_open);
        s.tone_advanced_open = true;
        assert!(s.tone_advanced_open);

        // 3. Settings progressive disclosure defaults collapsed and toggles cleanly
        assert!(!s.settings_mcp_tools_open);
        assert!(!s.settings_security_json_open);
        s.settings_mcp_tools_open = true;
        s.settings_security_json_open = true;
        assert!(s.settings_mcp_tools_open);
        assert!(s.settings_security_json_open);

        // 4. Hover `ⓘ` info tip is purely transient (never dirties recipe or pushes undo)
        let tip_a = InfoTip {
            title: "Exposure & Tone",
            shortcut: Some("Q"),
            description: "Scene-referred EV exposure.",
            cli_key: "exposure",
            tier: "Tier 0 · Tone",
        };
        let tip_b = InfoTip {
            title: "White Balance",
            shortcut: Some("T"),
            description: "Kelvin calibration.",
            cli_key: "temperature",
            tier: "Tier 0 · Light",
        };
        assert!(!s.is_dirty());
        assert!(!s.history.can_undo());
        s.set_hovered_info(tip_a);
        assert_eq!(s.hovered_info, Some(tip_a));
        assert!(!s.is_dirty());
        assert!(!s.history.can_undo());
        // Clearing a non-matching title preserves the current hovered tip
        s.clear_hovered_info(tip_b.title);
        assert_eq!(s.hovered_info, Some(tip_a));
        // Clearing the matching title clears hovered_info
        s.clear_hovered_info(tip_a.title);
        assert_eq!(s.hovered_info, None);

        // 5. Concept A titlebar Overlays ▾ popover toggle & active overlay count
        assert!(!s.overlays_popover_open);
        s.set_hovered_info(tip_a);
        s.toggle_overlays_popover();
        assert!(s.overlays_popover_open);
        assert_eq!(s.hovered_info, None);
        s.toggle_overlays_popover();
        assert!(!s.overlays_popover_open);

        assert_eq!(s.active_overlay_count(), 0);
        s.camera.exposure_warning = true;
        s.camera.focus_mask = true;
        s.camera.loupe_enabled = true;
        assert_eq!(s.active_overlay_count(), 3);
    }

    #[test]
    fn phase3_camera_profile_selection_strength_undo_mcp_and_raw_mode() {
        let mut s = AppState::default();

        // 1. Registry bounds for `profile_strength` match SCALAR_PARAMS
        let spec = find_scalar_param("profile_strength")
            .expect("profile_strength must be registered in SCALAR_PARAMS");
        assert_eq!((spec.min, spec.max, spec.default), (0.0, 1.0, 1.0));
        assert_eq!(scalar_bounds("profile_strength"), (0.0, 1.0));
        assert_eq!(scalar_range("profile_strength"), 0.0..=1.0);
        assert!((scalar_default("profile_strength") - 1.0).abs() < 1e-6);

        // 2. RAW decode mode mapping (`apple_raw` -> AppleNativeBoost, default -> Linear)
        assert_eq!(
            AppState::raw_decode_mode_for_recipe(&s.recipe),
            RawDecodeMode::Linear
        );
        let apple_recipe = DevelopRecipe {
            camera_profile: "apple_raw".to_owned(),
            ..DevelopRecipe::default()
        };
        assert_eq!(
            AppState::raw_decode_mode_for_recipe(&apple_recipe),
            RawDecodeMode::AppleNativeBoost
        );

        // 3. Selecting camera profiles records undo snapshots & propagates to MCP snapshot
        s.recipe.preset_name = Some("Warm Film".to_owned());
        s.set_camera_profile("classic_chrome");
        assert_eq!(s.recipe.camera_profile, "classic_chrome");
        assert!(s.recipe.preset_name.is_none());
        assert!(s.compiled_recipe.profile_active);
        assert!(s.history.can_undo());
        assert_eq!(
            s.mcp_shared_canvas.lock().unwrap().recipe.camera_profile,
            "classic_chrome"
        );
        assert_eq!(
            s.active_camera_profile_label(),
            ("Classic Chrome".to_owned(), false)
        );

        // Switching again + scrubbing `profile_strength` pushes clean undo snapshots
        s.set_camera_profile("pro_standard");
        assert_eq!(s.recipe.camera_profile, "pro_standard");
        assert_eq!(
            s.mcp_shared_canvas.lock().unwrap().recipe.camera_profile,
            "pro_standard"
        );

        s.update_slider_inner(false, true, |r| r.profile_strength = 0.72);
        s.update_slider_inner(true, true, |r| r.profile_strength = 0.65);
        assert!((s.recipe.profile_strength - 0.65).abs() < 1e-5);
        assert!((s.mcp_shared_canvas.lock().unwrap().recipe.profile_strength - 0.65).abs() < 1e-5);

        // Undo unwinds profile_strength -> pro_standard -> classic_chrome -> auto cleanly
        s.undo();
        assert!((s.recipe.profile_strength - 1.0).abs() < 1e-5);
        assert_eq!(s.recipe.camera_profile, "pro_standard");
        assert!((s.mcp_shared_canvas.lock().unwrap().recipe.profile_strength - 1.0).abs() < 1e-5);

        s.undo();
        assert_eq!(s.recipe.camera_profile, "classic_chrome");
        assert_eq!(
            s.mcp_shared_canvas.lock().unwrap().recipe.camera_profile,
            "classic_chrome"
        );

        s.undo();
        assert_eq!(s.recipe.camera_profile, "auto");
        assert_eq!(
            s.mcp_shared_canvas.lock().unwrap().recipe.camera_profile,
            "auto"
        );

        // 4. Hermetic external `.cube` profile import into temp dir activates user:<slug>
        let tmp_dir =
            std::env::temp_dir().join(format!("darkrune_p3_profiles_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let cube_src = tmp_dir.join("Studio_Warm.cube");
        let cube_contents = "\
TITLE \"Studio Warm\"
LUT_3D_SIZE 2
0.0 0.0 0.0
1.0 0.0 0.0
0.0 1.0 0.0
1.0 1.0 0.0
0.0 0.0 1.0
1.0 0.0 1.0
0.0 1.0 1.0
1.0 1.0 1.0
";
        std::fs::write(&cube_src, cube_contents).unwrap();
        let store_dir = tmp_dir.join("store");
        let desc = s
            .import_camera_profile_from_dir(&store_dir, &cube_src)
            .expect("hermetic .cube import must succeed");
        assert_eq!(desc.id, "user:studio_warm");
        assert_eq!(s.recipe.camera_profile, "user:studio_warm");
        assert_eq!(
            s.mcp_shared_canvas.lock().unwrap().recipe.camera_profile,
            "user:studio_warm"
        );
        assert!(
            s.user_profiles
                .iter()
                .any(|(d, _)| d.id == "user:studio_warm")
        );
        assert_eq!(s.active_camera_profile_label().0, "Studio Warm");
        let _ = std::fs::remove_dir_all(&tmp_dir);

        // 5. `active_raw_decode_mode` stays synced across reset_recipe, MCP edits, and variants
        s.set_camera_profile("apple_raw");
        assert_eq!(s.active_raw_decode_mode, RawDecodeMode::AppleNativeBoost);

        s.reset_recipe();
        assert_eq!(s.recipe.camera_profile, "auto");
        assert_eq!(s.active_raw_decode_mode, RawDecodeMode::Linear);

        let mcp_apple = DevelopRecipe {
            camera_profile: "apple_raw".to_owned(),
            ..DevelopRecipe::default()
        };
        let (changed, _) = s.apply_external_mcp_recipe(mcp_apple);
        assert!(changed);
        assert_eq!(s.recipe.camera_profile, "apple_raw");
        assert_eq!(s.active_raw_decode_mode, RawDecodeMode::AppleNativeBoost);

        // Variant creation/selection/deletion keeps `active_raw_decode_mode` synced
        let v2 = s.new_variant(Some("Neutral Linear".to_owned()));
        assert_eq!(v2, 1);
        assert_eq!(s.recipe.camera_profile, "auto");
        assert_eq!(s.active_raw_decode_mode, RawDecodeMode::Linear);

        assert!(s.select_variant(0));
        assert_eq!(s.recipe.camera_profile, "apple_raw");
        assert_eq!(s.active_raw_decode_mode, RawDecodeMode::AppleNativeBoost);

        assert!(s.delete_active_variant());
        assert_eq!(s.recipe.camera_profile, "auto");
        assert_eq!(s.active_raw_decode_mode, RawDecodeMode::Linear);
    }

    #[test]
    fn ai_select_tool_points_bbox_invert_and_undo() {
        const MASK_DIM: u32 = darkrune_core::LAYER_MASK_TILE_SIZE as u32;
        let mut s = AppState {
            viewport_rect_pts: [800.0, 600.0],
            viewport_scale: 1.0,
            ..AppState::default()
        };

        // 1. Activating AiSelect switches to Layers tab and advertises shortcut W
        assert_eq!(ShortcutAction::AiSelect.default_key(), "w");
        s.set_canvas_tool(CanvasTool::AiSelect);
        assert_eq!(s.active_tool, CanvasTool::AiSelect);
        assert!(s.active_tool.is_retouch_or_mask());
        assert_eq!(s.active_tool.hud_badge(), "AI SELECT (W)");
        assert_eq!(s.active_tab, InspectorTab::Layers);

        // 2. Positive prompt point creates a 512×512 RasterMask layer, enables mask overlay, pushes undo & syncs MCP
        assert!(s.ai_select_add_point(0.50, 0.45, true));
        assert_eq!(s.ai_select_points.len(), 1);
        assert!(s.ai_select_points[0].positive);
        assert_eq!(s.recipe.layers.len(), 1);
        assert_eq!(s.active_layer_index, Some(0));
        assert_eq!(s.camera.mask_overlay_mode, 1);
        assert!(s.last_ai_mask_status.is_some());
        assert!(s.history.can_undo());
        assert_eq!(s.mcp_shared_canvas.lock().unwrap().recipe.layers.len(), 1);
        assert!(matches!(
            s.recipe.layers[0].masks[0].shape,
            MaskShape::RasterMask {
                width: MASK_DIM,
                height: MASK_DIM,
                ..
            }
        ));

        // 3. Negative prompt point refines the SAME layer rather than spawning a second layer
        assert!(s.ai_select_add_point(0.12, 0.18, false));
        assert_eq!(s.ai_select_points.len(), 2);
        assert!(!s.ai_select_points[1].positive);
        assert_eq!(s.recipe.layers.len(), 1);

        // 4. Shift+Drag produces a live bbox preview before release
        s.current_mods.shift = true;
        s.begin_canvas_tool_drag(260.0, 140.0);
        s.update_canvas_tool_drag(540.0, 460.0);
        assert!(
            s.ai_select_bbox_preview.is_some(),
            "Shift+Drag must populate live bounding-box preview"
        );
        let preview_box = s.ai_select_bbox_preview.unwrap();
        assert!(preview_box.is_valid());
        s.current_mods.shift = false;
        s.layer_drag = None;

        // 5. Committing bbox + toggling Invert updates the 512×512 RasterMask and pushes undo
        assert!(s.ai_select_set_bbox(preview_box));
        assert_eq!(s.ai_select_bbox, Some(preview_box.sanitized()));
        assert!(s.ai_select_bbox_preview.is_none());

        let mask_before_invert = s.recipe.layers[0].masks[0].shape.clone();
        assert!(s.ai_select_toggle_invert());
        assert!(s.ai_select_invert);
        let mask_after_invert = s.recipe.layers[0].masks[0].shape.clone();
        assert_ne!(
            mask_before_invert, mask_after_invert,
            "inverting interactive AI selection must invert the generated RasterMask"
        );

        // 6. Undo restores pre-invert mask cleanly
        s.undo();
        assert_eq!(s.recipe.layers[0].masks[0].shape, mask_before_invert);

        // 7. Clear Points & Done preserve the layer mask while clearing transient prompts and returning to Hand
        s.ai_select_clear_points();
        assert!(s.ai_select_points.is_empty());
        assert!(s.ai_select_bbox.is_none());
        assert!(!s.ai_select_invert);
        assert_eq!(s.recipe.layers.len(), 1);

        s.ai_select_done();
        assert_eq!(s.active_tool, CanvasTool::Hand);
        assert!(s.ai_select_target_layer.is_none());
        assert_eq!(s.recipe.layers.len(), 1);
    }

    #[test]
    fn settings_ai_models_config_license_gate_and_download_job_state() {
        let mut s = AppState::default();

        // 1. All 3 downloadable models are cataloged and effective engine readout is populated
        assert_eq!(s.ai_model_statuses.len(), ModelId::ALL.len());
        let readout = s.ai_effective_engine_readout();
        assert!(
            readout.contains("Subject:") && readout.contains("Interactive:"),
            "unexpected effective engine readout: {readout}"
        );

        // 2. SAM 3 license gate blocks download when unchecked and toggles cleanly across SAM 3 variants
        s.ai_model_config.accepted_licenses.clear();
        s.ai_license_toggles
            .insert(ModelId::Sam3TrackerQ4f16, false);
        s.ai_license_toggles.insert(ModelId::Sam3TrackerFp16, false);
        assert!(!s.is_ai_license_checked(ModelId::Sam3TrackerQ4f16));
        assert!(s.is_ai_license_checked(ModelId::Sam21HieraTinyFp16));
        let err = s
            .start_model_download(ModelId::Sam3TrackerQ4f16)
            .expect_err("SAM 3 download must be blocked until license checkbox is accepted");
        assert!(err.contains("Meta SAM License"));
        let job = s
            .model_download_job(ModelId::Sam3TrackerQ4f16)
            .expect("blocked download records error job state");
        assert!(matches!(job.phase, ModelDownloadPhase::Error(_)));

        s.toggle_ai_license_acceptance(ModelId::Sam3TrackerQ4f16);
        assert!(s.is_ai_license_checked(ModelId::Sam3TrackerQ4f16));
        assert!(s.is_ai_license_checked(ModelId::Sam3TrackerFp16));

        // 3. ModelDownloadJob progress & AtomicBool cancellation lifecycle
        let mut dl_job = ModelDownloadJob::with_phase(ModelDownloadPhase::Completed);
        assert!(!dl_job.is_active());
        assert!(!dl_job.is_cancel_requested());
        dl_job.apply_progress(ModelDownloadProgress {
            model_id: ModelId::Sam21HieraTinyFp16,
            file_index: 1,
            total_files: 4,
            file_name: "vision_encoder_fp16.onnx_data".to_owned(),
            bytes_downloaded: 33_500_000,
            total_bytes: 67_005_504,
            overall_fraction: 0.43,
            status: "Downloading vision_encoder_fp16.onnx_data".to_owned(),
        });
        assert!(dl_job.is_active());
        let shared_job = Arc::new(Mutex::new(dl_job));
        s.ai_download_jobs
            .jobs
            .lock()
            .unwrap()
            .insert(ModelId::Sam21HieraTinyFp16, shared_job);
        assert!(s.cancel_model_download(ModelId::Sam21HieraTinyFp16));
        assert!(
            s.model_download_job(ModelId::Sam21HieraTinyFp16)
                .unwrap()
                .is_cancel_requested()
        );

        // 4. Hermetic AiModelConfig save/load roundtrip into temp file
        let tmp_cfg =
            std::env::temp_dir().join(format!("darkrune_ai_cfg_test_{}.json", std::process::id()));
        let mut cfg = AiModelConfig {
            active_engine: SegmentationEngine::Sam21Tiny,
            ..AiModelConfig::default()
        };
        cfg.accept_license(ModelId::Sam3TrackerQ4f16);
        darkrune_core::save_ai_model_config_to(&tmp_cfg, &cfg).unwrap();
        let reloaded = darkrune_core::load_ai_model_config_from(&tmp_cfg).unwrap();
        assert_eq!(reloaded.active_engine, SegmentationEngine::Sam21Tiny);
        assert!(reloaded.is_license_accepted(ModelId::Sam3TrackerQ4f16));

        // 5. P1 #1 regression: persisting preferred SAM 3 variant reloads disk `accepted_licenses`
        //    so a stale in-memory `ai_model_config` never wipes license acceptance written on disk.
        s.ai_model_config = AiModelConfig::default();
        assert!(
            !s.ai_model_config
                .is_license_accepted(ModelId::Sam3TrackerQ4f16)
        );
        s.persist_preferred_sam3_variant_at(&tmp_cfg, ModelId::Sam3TrackerFp16);
        let after_variant = darkrune_core::load_ai_model_config_from(&tmp_cfg).unwrap();
        assert_eq!(
            after_variant.preferred_sam3_variant,
            ModelId::Sam3TrackerFp16
        );
        assert!(
            after_variant.is_license_accepted(ModelId::Sam3TrackerQ4f16),
            "persisting preferred SAM 3 variant must preserve accepted_licenses from disk"
        );
        let _ = std::fs::remove_file(&tmp_cfg);

        // 6. P1 #4 regression: dropping AppState cancels all active background download jobs.
        let drop_cancel_flag = {
            let doomed = AppState::default();
            let job = ModelDownloadJob::with_phase(ModelDownloadPhase::Downloading {
                fraction: 0.25,
                file_index: 0,
                total_files: 4,
                file_name: "vision_encoder_fp16.onnx_data".to_owned(),
                bytes_downloaded: 10_000_000,
                total_bytes: 67_005_504,
                status: "Downloading".to_owned(),
            });
            let flag = job.cancel.clone();
            doomed
                .ai_download_jobs
                .jobs
                .lock()
                .unwrap()
                .insert(ModelId::Sam21HieraTinyFp16, Arc::new(Mutex::new(job)));
            assert!(!flag.load(Ordering::Relaxed));
            drop(doomed);
            flag
        };
        assert!(
            drop_cancel_flag.load(Ordering::Relaxed),
            "dropping AppState must signal cancel on active download jobs"
        );
    }

    #[test]
    fn ai_select_reversed_bbox_photo_switch_and_layer_stack_invariants() {
        let mut s = AppState {
            viewport_rect_pts: [800.0, 600.0],
            viewport_scale: 1.0,
            ..AppState::default()
        };
        s.set_canvas_tool(CanvasTool::AiSelect);

        // 1. P1 #2 regression: reversed Shift+Drag directions (BR->TL, R->L, B->T) commit a valid
        //    sanitized PromptBox and never fall back to dropping a click point.
        for (start_xy, end_xy) in [
            ((540.0, 460.0), (260.0, 140.0)), // bottom-right -> top-left
            ((540.0, 140.0), (260.0, 460.0)), // top-right -> bottom-left
            ((260.0, 460.0), (540.0, 140.0)), // bottom-left -> top-right
        ] {
            s.ai_select_clear_points();
            s.current_mods.shift = true;
            s.begin_canvas_tool_drag(start_xy.0, start_xy.1);
            s.update_canvas_tool_drag(end_xy.0, end_xy.1);
            let preview = s
                .ai_select_bbox_preview
                .expect("reversed Shift+Drag must produce sanitized preview box");
            assert!(preview.is_valid(), "preview must be valid: {preview:?}");
            s.finish_canvas_tool_drag();
            s.current_mods.shift = false;
            assert!(
                s.ai_select_bbox.is_some_and(|b| b.is_valid()),
                "reversed Shift+Drag must commit a valid PromptBox"
            );
            assert!(
                s.ai_select_points.is_empty(),
                "reversed Shift+Drag must not fall back to adding a click point"
            );
        }

        // 2. P1 #3 regression: layer stack edits (select_layer, move_layer, remove_layer) keep
        //    ai_select_target_layer synchronized and never overwrite the wrong layer.
        assert_eq!(s.recipe.layers.len(), 1);
        assert_eq!(s.ai_select_target_layer, Some(0));
        let l1 = s
            .add_layer_with_shape("Second Layer".to_owned(), Some(MaskShape::Filled))
            .expect("second layer added");
        assert_eq!(l1, 1);
        // Selecting layer 1 clears old prompts and rebinds target to layer 1
        s.ai_select_add_point(0.5, 0.5, true);
        assert_eq!(s.ai_select_target_layer, Some(0));
        s.select_layer(Some(1));
        assert_eq!(s.ai_select_target_layer, Some(1));
        assert!(s.ai_select_points.is_empty());
        assert!(s.ai_select_bbox.is_none());

        // Moving layer 1 down to index 0 updates ai_select_target_layer 1 -> 0
        assert!(s.move_layer(1, -1));
        assert_eq!(s.ai_select_target_layer, Some(0));

        // Removing layer 0 clears ai_select_target_layer & prompts
        s.ai_select_points.push(PromptPoint::new(0.4, 0.4, true));
        assert!(s.remove_layer(0));
        assert_eq!(s.ai_select_target_layer, None);
        assert!(s.ai_select_points.is_empty());

        // Removing a lower-index layer decrements ai_select_target_layer
        let l_top = s
            .add_layer_with_shape("Top Layer".to_owned(), Some(MaskShape::Filled))
            .unwrap();
        assert_eq!(l_top, 1);
        s.select_layer(Some(1));
        assert_eq!(s.ai_select_target_layer, Some(1));
        assert!(s.remove_layer(0));
        assert_eq!(s.ai_select_target_layer, Some(0));

        // 3. P1 #3 regression: photo switch clears points, bbox, invert, target layer, and telemetry
        s.ai_select_add_point(0.5, 0.45, true);
        s.ai_select_invert = true;
        assert!(!s.ai_select_points.is_empty());
        assert!(s.last_ai_mask_status.is_some());
        s.reset_ai_select_for_photo_switch();
        assert!(s.ai_select_points.is_empty());
        assert!(s.ai_select_bbox.is_none());
        assert!(s.ai_select_bbox_preview.is_none());
        assert!(!s.ai_select_invert);
        assert!(s.ai_select_target_layer.is_none());
        assert!(s.last_ai_mask_status.is_none());
    }

    #[test]
    fn prefetch_cache_enforces_byte_budget_and_evicts_active_on_take() {
        // Create two images whose combined rgba16f exceeds MAX_PREFETCH_CACHE_BYTES (192 MiB)
        // by crafting lightweight Vec<f16> of 120 MiB each (60M f16s = 120 MiB).
        let half_120m = 60 * 1024 * 1024;
        let big_a = Arc::new(LinearImage {
            width: 3840,
            height: 2560,
            rgba16f: vec![half::f16::ZERO; half_120m],
            histogram_proxy: Vec::new(),
            display_name: "a.arw".to_owned(),
            source_path: Some(PathBuf::from("a.arw")),
            format_label: "ARW".to_owned(),
            exif: None,
            camera_calibration: None,
        });
        let big_b = Arc::new(LinearImage {
            width: 3840,
            height: 2560,
            rgba16f: vec![half::f16::ZERO; half_120m],
            histogram_proxy: Vec::new(),
            display_name: "b.arw".to_owned(),
            source_path: Some(PathBuf::from("b.arw")),
            format_label: "ARW".to_owned(),
            exif: None,
            camera_calibration: None,
        });
        let keep = vec![PathBuf::from("a.arw"), PathBuf::from("b.arw")];
        let mut cache: HashMap<PathBuf, Arc<LinearImage>> = HashMap::new();
        assert!(insert_prefetch_bounded(
            &mut cache,
            PathBuf::from("a.arw"),
            big_a,
            &keep
        ));
        assert_eq!(cache.len(), 1);
        // Inserting a second 120 MiB image must evict the first so total <= 192 MiB.
        assert!(insert_prefetch_bounded(
            &mut cache,
            PathBuf::from("b.arw"),
            big_b,
            &keep
        ));
        assert_eq!(cache.len(), 1);
        assert!(cache.contains_key(&PathBuf::from("b.arw")));
        let total: usize = cache.values().map(|v| linear_image_bytes(v)).sum();
        assert!(total <= MAX_PREFETCH_CACHE_BYTES);

        // Taking the active photo evicts it from prefetch_cache so active + prefetch never duplicate.
        let s = AppState::default();
        let small = Arc::new(generate_demo_hdr_scene(16, 16));
        {
            let mut guard = s.prefetch_cache.lock().unwrap();
            guard.insert(PathBuf::from("shot.arw"), Arc::clone(&small));
        }
        let taken = s.take_prefetched_image(Path::new("shot.arw"), RawDecodeMode::Linear);
        assert!(taken.is_some());
        assert!(
            !s.prefetch_cache
                .lock()
                .unwrap()
                .contains_key(&PathBuf::from("shot.arw"))
        );
    }

    #[test]
    fn thumbnail_cache_enforces_lru_cap() {
        let mut s = AppState::default();
        s.thumbnails.clear();
        s.thumbnail_lru.clear();
        for i in 0..(MAX_THUMBNAIL_CACHE_ENTRIES + 12) {
            let p = PathBuf::from(format!("/tmp/thumb_{i:04}.dng"));
            s.insert_thumbnail_bounded(p, Pixels::new());
        }
        assert_eq!(s.thumbnails.len(), MAX_THUMBNAIL_CACHE_ENTRIES);
        assert_eq!(s.thumbnail_lru.len(), MAX_THUMBNAIL_CACHE_ENTRIES);
        assert!(
            !s.thumbnails
                .contains_key(&PathBuf::from("/tmp/thumb_0000.dng"))
        );
        assert!(s.thumbnails.contains_key(&PathBuf::from(format!(
            "/tmp/thumb_{:04}.dng",
            MAX_THUMBNAIL_CACHE_ENTRIES + 11
        ))));
    }

    #[test]
    fn working_proxy_export_decodes_full_native_and_promotion_guards_generation() {
        // Write a real 64x48 PNG to disk, then attach a 16x12 working proxy in AppState.
        let tmp = std::env::temp_dir().join(format!(
            "darkrune_working_proxy_export_{}.png",
            std::process::id()
        ));
        let full_src = generate_demo_hdr_scene(64, 48);
        export_image_with_options(
            &full_src,
            &DevelopRecipe::default(),
            &tmp,
            &ExportOptions {
                format: ExportFormat::Png16,
                ..ExportOptions::default()
            },
        )
        .expect("write native test PNG");

        let mut proxy = generate_demo_hdr_scene(16, 12);
        proxy.source_path = Some(tmp.clone());
        let mut s = AppState {
            demo_mode: false,
            image: Arc::new(proxy),
            ..AppState::default()
        };
        s.record_decoded_resolution_metadata(&tmp, &s.image.clone());
        assert!(s.active_image_is_working_proxy);
        assert_eq!(s.active_display_dims(), [64, 48]);

        // Lossless export resolver MUST decode native 64x48 from disk, NOT 16x12 proxy!
        let export_img = s
            .resolve_fullres_image_for_export()
            .expect("fullres export decode");
        assert_eq!((export_img.width, export_img.height), (64, 48));

        // Stale promotion sequence must be discarded silently.
        let current_seq = s.fullres_promo_seq.load(Ordering::Acquire);
        *s.fullres_promo_result.lock().unwrap() = Some(FullResPromotionResult {
            seq: current_seq.wrapping_add(99),
            path: tmp.clone(),
            mode: s.active_raw_decode_mode,
            result: Ok(Arc::clone(&export_img)),
        });
        s.fullres_promo_ready.store(true, Ordering::Release);
        assert!(!s.apply_fullres_promotion_if_ready());
        assert!(s.active_image_is_working_proxy);
        assert_eq!((s.image.width, s.image.height), (16, 12));

        // Failed promotion MUST clear `fullres_promo_in_flight` and report status so retry works.
        s.fullres_promo_in_flight = Some((tmp.clone(), s.active_raw_decode_mode, current_seq));
        *s.fullres_promo_result.lock().unwrap() = Some(FullResPromotionResult {
            seq: current_seq,
            path: tmp.clone(),
            mode: s.active_raw_decode_mode,
            result: Err("simulated I/O error".to_owned()),
        });
        s.fullres_promo_ready.store(true, Ordering::Release);
        assert!(s.apply_fullres_promotion_if_ready());
        assert!(s.fullres_promo_in_flight.is_none());
        assert!(s.active_image_is_working_proxy);
        assert!(
            s.status_message
                .as_deref()
                .is_some_and(|m| m.contains("simulated I/O error"))
        );

        // Current promotion sequence swaps in native full-res smoothly and clears proxy flag.
        *s.fullres_promo_result.lock().unwrap() = Some(FullResPromotionResult {
            seq: current_seq,
            path: tmp.clone(),
            mode: s.active_raw_decode_mode,
            result: Ok(Arc::clone(&export_img)),
        });
        s.fullres_promo_ready.store(true, Ordering::Release);
        assert!(s.apply_fullres_promotion_if_ready());
        assert!(!s.active_image_is_working_proxy);
        assert_eq!((s.image.width, s.image.height), (64, 48));

        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn probe_failure_safety_net_flags_working_edge_decode_as_proxy() {
        let missing = PathBuf::from("/nonexistent/unprobable_raw_frame.dng");
        let mut s = AppState::default();

        // Small image whose header probe fails is NOT flagged as a proxy.
        let small = generate_demo_hdr_scene(64, 48);
        s.record_decoded_resolution_metadata(&missing, &small);
        assert!(!s.active_image_is_working_proxy);

        // Image hitting WORKING_DECODE_MAX_EDGE - 1 when header probe fails IS flagged as proxy
        // so exports always re-decode native full resolution from disk.
        let mut cap_img = generate_demo_hdr_scene(4, 4);
        cap_img.width = WORKING_DECODE_MAX_EDGE - 1;
        cap_img.height = 2560;
        s.record_decoded_resolution_metadata(&missing, &cap_img);
        assert!(s.active_image_is_working_proxy);
    }

    #[test]
    fn on_rest_reclaim_delays_sam_eviction_until_idle_threshold_and_tool_inactive() {
        // Recently used AI Select (10s ago) must NOT be evicted on rest.
        let mut s = AppState {
            active_tool: CanvasTool::Hand,
            last_ai_select_used: Some(Instant::now() - Duration::from_secs(10)),
            ..AppState::default()
        };
        let _ = s.on_rest_reclaim();
        assert!(
            s.last_ai_select_used.is_some(),
            "SAM session must not be evicted after only 10s idle"
        );

        // Even after >= 120s, if AI Select tool is still active, keep SAM warm.
        s.active_tool = CanvasTool::AiSelect;
        s.last_ai_select_used =
            Some(Instant::now() - SAM_IDLE_EVICT_AFTER - Duration::from_secs(5));
        let _ = s.on_rest_reclaim();
        assert!(
            s.last_ai_select_used.is_some(),
            "SAM session must stay warm while AI Select tool is active"
        );

        // Once AI Select is inactive AND >= 120s idle has elapsed, evict and clear timestamp.
        s.active_tool = CanvasTool::Hand;
        let _ = s.on_rest_reclaim();
        assert!(
            s.last_ai_select_used.is_none(),
            "SAM session should evict once inactive and >= 120s idle"
        );
    }

    #[test]
    fn studio_inspector_region_key_is_invariant_to_canvas_hover() {
        let mut s = AppState {
            viewport_rect_pts: [800.0, 600.0],
            viewport_scale: 1.0,
            ..AppState::default()
        };
        s.set_workspace_mode(WorkspaceMode::Studio);
        assert!(s.is_studio_mode());
        let ctrl_before = s.inspector_controls_region_key();
        let insp_before = s.inspector_region_key_with(ctrl_before);
        assert!(s.update_cursor_readout_changed(400.0, 300.0));
        let ctrl_after = s.inspector_controls_region_key();
        let insp_after = s.inspector_region_key_with(ctrl_after);
        assert_eq!(ctrl_before, ctrl_after);
        assert_eq!(
            insp_before, insp_after,
            "Studio mode inspector key must not rebuild on 120Hz canvas hover"
        );
    }

    #[test]
    fn cursor_tracking_and_fallback_anchors_for_keyboard_and_toolbar() {
        let mut s = AppState {
            viewport_rect_pts: [1000.0, 800.0],
            viewport_scale: 2.0,
            ..AppState::default()
        };

        // Initially outside viewport -> falls back cleanly to viewport center [0.5, 0.5].
        assert_eq!(s.active_zoom_anchor_uv(), [0.5, 0.5]);
        assert_eq!(s.toolbar_zoom_anchor_uv(), [0.5, 0.5]);

        // Pointer moves inside viewport -> live and toolbar anchors track normalized UV.
        s.update_viewport_cursor(750.0, 200.0);
        assert_eq!(s.active_zoom_anchor_uv(), [0.75, 0.25]);
        assert_eq!(s.toolbar_zoom_anchor_uv(), [0.75, 0.25]);

        // Pointer leaves viewport -> keyboard zoom falls back to center, while toolbar click
        // immediately afterward still remembers the recent viewport cursor.
        s.clear_viewport_cursor_hover();
        assert_eq!(s.active_zoom_anchor_uv(), [0.5, 0.5]);
        assert_eq!(s.toolbar_zoom_anchor_uv(), [0.75, 0.25]);

        // Once the recent cursor ages past RECENT_VIEWPORT_CURSOR_WINDOW, toolbar falls back too.
        s.last_viewport_cursor_uv = Some((
            [0.75, 0.25],
            Instant::now() - RECENT_VIEWPORT_CURSOR_WINDOW - Duration::from_secs(1),
        ));
        assert_eq!(s.toolbar_zoom_anchor_uv(), [0.5, 0.5]);

        // Out-of-bounds local coordinates fall back cleanly to center.
        assert_eq!(s.viewport_local_to_uv(-10.0, 400.0), [0.5, 0.5]);
        assert_eq!(s.viewport_local_to_uv(1200.0, 400.0), [0.5, 0.5]);
    }

    #[test]
    fn app_continuous_zoom_magnetic_detents_and_double_click_toggle() {
        let mut s = AppState {
            viewport_rect_pts: [1000.0, 800.0],
            viewport_scale: 2.0,
            ..AppState::default()
        };
        let anchor = s.viewport_local_to_uv(700.0, 300.0);
        let slot_px = [2000.0, 1600.0];
        let src_sz = [s.image.width, s.image.height];
        let before_ori = s
            .recipe
            .geometry
            .viewport_to_oriented_uv(anchor, slot_px, src_sz, &s.camera);

        // Continuous pinch from Fit -> past 200%: snaps once at 150%, once at 200%, and keeps
        // the exact pixel under `anchor` stationary throughout.
        let mut detents_entered = Vec::new();
        let (_, e0) = s.apply_continuous_zoom_at(1.02, anchor, GesturePhase::Began, false);
        if let Some(d) = e0 {
            detents_entered.push(d);
        }
        for _ in 0..95 {
            let (_, entered) =
                s.apply_continuous_zoom_at(1.015, anchor, GesturePhase::Moved, false);
            if let Some(d) = entered {
                detents_entered.push(d);
            }
            let cur_ori = s
                .recipe
                .geometry
                .viewport_to_oriented_uv(anchor, slot_px, src_sz, &s.camera);
            assert!(
                (cur_ori[0] - before_ori[0]).abs() < 1e-4
                    && (cur_ori[1] - before_ori[1]).abs() < 1e-4,
                "cursor anchor drifted at zoom {}: before={before_ori:?} cur={cur_ori:?}",
                s.camera.zoom
            );
        }
        s.apply_continuous_zoom_at(1.0, anchor, GesturePhase::Ended, false);
        assert_eq!(detents_entered, vec![1.5, 2.0]);

        // Double-click while zoomed resets cleanly to Fit with pan = [0, 0].
        s.toggle_double_click_zoom_at(anchor);
        assert_eq!(s.camera.zoom, 1.0);
        assert_eq!(s.camera.pan, [0.0, 0.0]);

        // Double-click from Fit zooms to 200% anchored at cursor.
        s.toggle_double_click_zoom_at(anchor);
        assert_eq!(s.camera.zoom, 2.0);
        let after_dc = s
            .recipe
            .geometry
            .viewport_to_oriented_uv(anchor, slot_px, src_sz, &s.camera);
        assert!(
            (after_dc[0] - before_ori[0]).abs() < 1e-4
                && (after_dc[1] - before_ori[1]).abs() < 1e-4
        );
    }

    #[test]
    fn native_menu_builds_with_zoom_in_and_out_shortcuts() {
        let s = AppState::default();
        let items = crate::menu::build_menu_items(&s);
        assert!(!items.is_empty());
    }
}
