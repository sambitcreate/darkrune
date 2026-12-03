//! Customizable workspace layout schema and atomic `settings.json` persistence.
//!
//! Strictly app-level UI layout preferences (`~/.config/darkrune/settings.json`
//! under the top-level `"workspace"` key). Never touches `DevelopRecipe` or `.darkrune-edit.json`.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const fn default_true() -> bool {
    true
}

/// Horizontal dock edge for the darkroom develop inspector panel.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum InspectorSide {
    #[default]
    Left,
    Right,
}

impl InspectorSide {
    pub const ALL: [Self; 2] = [Self::Left, Self::Right];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
        }
    }

    pub fn from_slug(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Right => "Right",
        }
    }
}

/// Curated set of 16 studio vector icons for custom panels and custom action buttons.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceIconId {
    #[default]
    Sparkles,
    Sun,
    Sliders,
    Palette,
    Wand,
    Crop,
    Layers,
    Camera,
    Eye,
    Aperture,
    Bookmark,
    Bolt,
    Heart,
    Grid,
    Tag,
    Download,
}

impl WorkspaceIconId {
    pub const ALL: [Self; 16] = [
        Self::Sparkles,
        Self::Sun,
        Self::Sliders,
        Self::Palette,
        Self::Wand,
        Self::Crop,
        Self::Layers,
        Self::Camera,
        Self::Eye,
        Self::Aperture,
        Self::Bookmark,
        Self::Bolt,
        Self::Heart,
        Self::Grid,
        Self::Tag,
        Self::Download,
    ];

    const fn meta(self) -> (&'static str, &'static str) {
        match self {
            Self::Sparkles => ("sparkles", "Sparkles"),
            Self::Sun => ("sun", "Light"),
            Self::Sliders => ("sliders", "Sliders"),
            Self::Palette => ("palette", "Palette"),
            Self::Wand => ("wand", "Magic Wand"),
            Self::Crop => ("crop", "Crop"),
            Self::Layers => ("layers", "Layers"),
            Self::Camera => ("camera", "Camera"),
            Self::Eye => ("eye", "Eye"),
            Self::Aperture => ("aperture", "Aperture"),
            Self::Bookmark => ("bookmark", "Bookmark"),
            Self::Bolt => ("bolt", "Quick Action"),
            Self::Heart => ("heart", "Favorites"),
            Self::Grid => ("grid", "Grid"),
            Self::Tag => ("tag", "Tag"),
            Self::Download => ("download", "Export"),
        }
    }

    pub const fn slug(self) -> &'static str {
        self.meta().0
    }

    pub const fn label(self) -> &'static str {
        self.meta().1
    }
}

/// The 8 built-in darkroom inspector tabs (`Studio` creativity-first default + 7 `Develop` tabs).
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum BuiltInTabId {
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

impl BuiltInTabId {
    pub const ALL: [Self; 8] = [
        Self::Studio,
        Self::Light,
        Self::Color,
        Self::Detail,
        Self::Crop,
        Self::Layers,
        Self::Presets,
        Self::Metadata,
    ];

    /// The 7 precision Develop darkroom tabs shown when switched to Develop mode.
    pub const DEVELOP_TABS: [Self; 7] = [
        Self::Light,
        Self::Color,
        Self::Detail,
        Self::Crop,
        Self::Layers,
        Self::Presets,
        Self::Metadata,
    ];

    const fn meta(self) -> (&'static str, &'static str) {
        match self {
            Self::Studio => ("studio", "Studio"),
            Self::Light => ("light", "Light"),
            Self::Color => ("color", "Color"),
            Self::Detail => ("detail", "Detail"),
            Self::Crop => ("crop", "Crop"),
            Self::Layers => ("layers", "Layers"),
            Self::Presets => ("presets", "Style"),
            Self::Metadata => ("metadata", "Info"),
        }
    }

    pub const fn is_studio(self) -> bool {
        matches!(self, Self::Studio)
    }

    pub const fn slug(self) -> &'static str {
        self.meta().0
    }

    pub const fn label(self) -> &'static str {
        self.meta().1
    }
}

/// Stable identifier for all 37 darkroom inspector tool cards (4 Studio + 33 Develop).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolCardId {
    LookDna,
    CreativeStack,
    LookGallery,
    QuickTune,
    Histogram,
    BaseCharacteristics,
    FilmNegative,
    WhiteBalance,
    ExposureTone,
    Levels,
    ToneCurve,
    ColorBalance,
    Normalize,
    Presence,
    BlackAndWhite,
    ColorEditor,
    Clarity,
    Sharpening,
    NoiseReduction,
    FilmGrain,
    Vignetting,
    Crop,
    Rotate,
    Keystone,
    LensCorrection,
    CompositionGrid,
    LayersStack,
    CombineMasks,
    LocalAdjustments,
    HealClone,
    BuiltInStyles,
    VirtualVariants,
    UserStyles,
    AdjustmentsClipboard,
    IptcMetadata,
    BatchRename,
    SmartAlbums,
}

impl ToolCardId {
    pub const ALL: [Self; 37] = [
        Self::LookDna,
        Self::CreativeStack,
        Self::LookGallery,
        Self::QuickTune,
        Self::Histogram,
        Self::BaseCharacteristics,
        Self::FilmNegative,
        Self::WhiteBalance,
        Self::ExposureTone,
        Self::Levels,
        Self::ToneCurve,
        Self::ColorBalance,
        Self::Normalize,
        Self::Presence,
        Self::BlackAndWhite,
        Self::ColorEditor,
        Self::Clarity,
        Self::Sharpening,
        Self::NoiseReduction,
        Self::FilmGrain,
        Self::Vignetting,
        Self::Crop,
        Self::Rotate,
        Self::Keystone,
        Self::LensCorrection,
        Self::CompositionGrid,
        Self::LayersStack,
        Self::CombineMasks,
        Self::LocalAdjustments,
        Self::HealClone,
        Self::BuiltInStyles,
        Self::VirtualVariants,
        Self::UserStyles,
        Self::AdjustmentsClipboard,
        Self::IptcMetadata,
        Self::BatchRename,
        Self::SmartAlbums,
    ];

    const fn meta(self) -> (&'static str, &'static str, BuiltInTabId) {
        use BuiltInTabId as T;
        match self {
            Self::LookDna => ("look_dna", "Active Look", T::Studio),
            Self::CreativeStack => ("creative_stack", "Effect Layers", T::Studio),
            Self::LookGallery => ("look_gallery", "Looks", T::Studio),
            Self::QuickTune => ("quick_tune", "Quick Adjust", T::Studio),
            Self::Histogram => ("histogram", "Histogram & Color Probe", T::Light),
            Self::BaseCharacteristics => ("base_characteristics", "Base Characteristics", T::Light),
            Self::FilmNegative => ("film_negative", "Film Negative", T::Light),
            Self::WhiteBalance => ("white_balance", "White Balance", T::Light),
            Self::ExposureTone => ("exposure_tone", "Exposure & Tone", T::Light),
            Self::Levels => ("levels", "Levels", T::Light),
            Self::ToneCurve => ("tone_curve", "Tone Curve", T::Light),
            Self::ColorBalance => ("color_balance", "Color Balance", T::Color),
            Self::Normalize => ("normalize", "Normalize", T::Color),
            Self::Presence => ("presence", "Presence", T::Color),
            Self::BlackAndWhite => ("black_and_white", "Black & White", T::Color),
            Self::ColorEditor => ("color_editor", "Color Editor", T::Color),
            Self::Clarity => ("clarity", "Clarity & Dehaze", T::Detail),
            Self::Sharpening => ("sharpening", "Sharpening", T::Detail),
            Self::NoiseReduction => ("noise_reduction", "Noise Reduction", T::Detail),
            Self::FilmGrain => ("film_grain", "Film Grain", T::Detail),
            Self::Vignetting => ("vignetting", "Vignetting", T::Detail),
            Self::Crop => ("crop", "Crop", T::Crop),
            Self::Rotate => ("rotate", "Rotate & Flip", T::Crop),
            Self::Keystone => ("keystone", "Keystone", T::Crop),
            Self::LensCorrection => ("lens_correction", "Lens Correction", T::Crop),
            Self::CompositionGrid => ("composition_grid", "Composition Grid", T::Crop),
            Self::LayersStack => ("layers_stack", "Layers Stack", T::Layers),
            Self::CombineMasks => ("combine_masks", "Combine Masks", T::Layers),
            Self::LocalAdjustments => ("local_adjustments", "Local Adjustments", T::Layers),
            Self::HealClone => ("heal_clone", "Heal & Clone", T::Layers),
            Self::BuiltInStyles => ("built_in_styles", "Styles & Presets", T::Presets),
            Self::VirtualVariants => ("virtual_variants", "Virtual Variants", T::Presets),
            Self::UserStyles => ("user_styles", "User Styles", T::Presets),
            Self::AdjustmentsClipboard => {
                ("adjustments_clipboard", "Adjustments Clipboard", T::Presets)
            }
            Self::IptcMetadata => ("iptc_metadata", "IPTC Metadata", T::Metadata),
            Self::BatchRename => ("batch_rename", "Batch Rename", T::Metadata),
            Self::SmartAlbums => ("smart_albums", "Smart Albums", T::Metadata),
        }
    }

    pub const fn slug(self) -> &'static str {
        self.meta().0
    }

    pub const fn label(self) -> &'static str {
        self.meta().1
    }

    pub const fn category(self) -> BuiltInTabId {
        self.meta().2
    }

    /// Canonical default card order for each built-in darkroom tab.
    pub fn default_cards_for_tab(tab: BuiltInTabId) -> Vec<Self> {
        match tab {
            BuiltInTabId::Studio => vec![
                Self::LookDna,
                Self::LookGallery,
                Self::CreativeStack,
                Self::QuickTune,
            ],
            BuiltInTabId::Light => vec![
                Self::BaseCharacteristics,
                Self::FilmNegative,
                Self::WhiteBalance,
                Self::ExposureTone,
                Self::Levels,
                Self::ToneCurve,
            ],
            BuiltInTabId::Color => vec![
                Self::ColorBalance,
                Self::Normalize,
                Self::Presence,
                Self::BlackAndWhite,
                Self::ColorEditor,
            ],
            BuiltInTabId::Detail => vec![
                Self::Clarity,
                Self::Sharpening,
                Self::NoiseReduction,
                Self::FilmGrain,
                Self::Vignetting,
            ],
            BuiltInTabId::Crop => vec![
                Self::Crop,
                Self::Rotate,
                Self::Keystone,
                Self::LensCorrection,
                Self::CompositionGrid,
            ],
            BuiltInTabId::Layers => vec![
                Self::LayersStack,
                Self::CombineMasks,
                Self::LocalAdjustments,
                Self::HealClone,
            ],
            BuiltInTabId::Presets => vec![
                Self::BuiltInStyles,
                Self::VirtualVariants,
                Self::UserStyles,
                Self::AdjustmentsClipboard,
            ],
            BuiltInTabId::Metadata => {
                vec![Self::IptcMetadata, Self::BatchRename, Self::SmartAlbums]
            }
        }
    }
}

/// Built-in or preset action executable from a custom panel button or custom toolbar button.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CustomButtonAction {
    AutoTone,
    AutoWb,
    AutoLevels,
    AutoAdjust,
    CompareSplit,
    CompareVariant,
    CropMode,
    Loupe,
    ClippingWarning,
    FocusMask,
    SoftProof,
    CycleProofMargin,
    AiSubject,
    AiBackground,
    AiSky,
    AiSelectTool,
    ToggleFilmstrip,
    ToggleGridBrowser,
    ResetAll,
    Export,
    SaveSidecar,
    ToggleLightDark,
    ApplyPreset { preset_id: String },
}

impl CustomButtonAction {
    pub fn slug(&self) -> String {
        match self {
            Self::AutoTone => "auto_tone".to_owned(),
            Self::AutoWb => "auto_wb".to_owned(),
            Self::AutoLevels => "auto_levels".to_owned(),
            Self::AutoAdjust => "auto_adjust".to_owned(),
            Self::CompareSplit => "compare_split".to_owned(),
            Self::CompareVariant => "compare_variant".to_owned(),
            Self::CropMode => "crop_mode".to_owned(),
            Self::Loupe => "loupe".to_owned(),
            Self::ClippingWarning => "clipping_warning".to_owned(),
            Self::FocusMask => "focus_mask".to_owned(),
            Self::SoftProof => "soft_proof".to_owned(),
            Self::CycleProofMargin => "cycle_proof_margin".to_owned(),
            Self::AiSubject => "ai_subject".to_owned(),
            Self::AiBackground => "ai_background".to_owned(),
            Self::AiSky => "ai_sky".to_owned(),
            Self::AiSelectTool => "ai_select_tool".to_owned(),
            Self::ToggleFilmstrip => "toggle_filmstrip".to_owned(),
            Self::ToggleGridBrowser => "toggle_grid_browser".to_owned(),
            Self::ResetAll => "reset_all".to_owned(),
            Self::Export => "export".to_owned(),
            Self::SaveSidecar => "save_sidecar".to_owned(),
            Self::ToggleLightDark => "toggle_light_dark".to_owned(),
            Self::ApplyPreset { preset_id } => format!("preset:{preset_id}"),
        }
    }
}

/// Specification for a user-placed custom action button inside a custom panel or the top toolbar.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CustomButtonSpec {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<WorkspaceIconId>,
    pub action: CustomButtonAction,
}

/// An ordered item hosted inside a user [`CustomPanelSpec`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CustomPanelItem {
    Tool { card: ToolCardId },
    Action { button: CustomButtonSpec },
}

impl CustomPanelItem {
    pub fn item_key(&self) -> String {
        match self {
            Self::Tool { card } => format!("tool:{}", card.slug()),
            Self::Action { button } => format!("action:{}", button.id),
        }
    }
}

/// User-created custom inspector panel shown alongside the 7 built-in tabs.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CustomPanelSpec {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub icon: WorkspaceIconId,
    #[serde(default)]
    pub items: Vec<CustomPanelItem>,
}

/// An ordered item in the customizable top toolbar center or right cluster.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ToolbarItemId {
    ZoomControl,
    CompareSplit,
    ThemeToggle,
    OverlaysMenu,
    GridBrowser,
    /// Legacy serialized toolbar entry; stripped by `WorkspaceLayoutConfig::sanitized`
    /// because Settings now lives on the top-left Darkrune brand button.
    Settings,
    Export,
    CustomAction {
        button: CustomButtonSpec,
    },
}

impl ToolbarItemId {
    pub fn all_builtins() -> [Self; 6] {
        [
            Self::ZoomControl,
            Self::CompareSplit,
            Self::ThemeToggle,
            Self::OverlaysMenu,
            Self::GridBrowser,
            Self::Export,
        ]
    }

    pub fn default_center() -> Vec<Self> {
        vec![Self::ZoomControl, Self::CompareSplit]
    }

    pub fn default_right() -> Vec<Self> {
        vec![Self::OverlaysMenu, Self::GridBrowser, Self::Export]
    }

    pub fn is_builtin(&self) -> bool {
        !matches!(self, Self::CustomAction { .. })
    }

    pub fn builtin_label(&self) -> Option<&'static str> {
        match self {
            Self::ZoomControl => Some("Zoom Control"),
            Self::CompareSplit => Some("Compare Split"),
            Self::ThemeToggle => Some("Theme Toggle"),
            Self::OverlaysMenu => Some("Overlays Menu"),
            Self::GridBrowser => Some("Grid Browser"),
            Self::Settings => Some("Settings"),
            Self::Export => Some("Export"),
            Self::CustomAction { .. } => None,
        }
    }

    pub fn item_key(&self) -> String {
        match self {
            Self::ZoomControl => "tb:zoom".to_owned(),
            Self::CompareSplit => "tb:compare".to_owned(),
            Self::ThemeToggle => "tb:theme".to_owned(),
            Self::OverlaysMenu => "tb:overlays".to_owned(),
            Self::GridBrowser => "tb:grid".to_owned(),
            Self::Settings => "tb:settings".to_owned(),
            Self::Export => "tb:export".to_owned(),
            Self::CustomAction { button } => format!("tb:action:{}", button.id),
        }
    }
}

/// Complete persisted darkroom workspace layout configuration (`settings.json -> "workspace"`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WorkspaceLayoutConfig {
    #[serde(default)]
    pub inspector_side: InspectorSide,
    #[serde(default = "default_true")]
    pub pin_histogram: bool,
    #[serde(default)]
    pub solo_mode: bool,
    #[serde(default)]
    pub tab_cards: BTreeMap<BuiltInTabId, Vec<ToolCardId>>,
    #[serde(default)]
    pub custom_panels: Vec<CustomPanelSpec>,
    #[serde(default = "ToolbarItemId::default_center")]
    pub toolbar_center: Vec<ToolbarItemId>,
    #[serde(default = "ToolbarItemId::default_right")]
    pub toolbar_right: Vec<ToolbarItemId>,
}

impl Default for WorkspaceLayoutConfig {
    fn default() -> Self {
        Self {
            inspector_side: InspectorSide::Left,
            pin_histogram: true,
            solo_mode: false,
            tab_cards: BTreeMap::new(),
            custom_panels: Vec::new(),
            toolbar_center: ToolbarItemId::default_center(),
            toolbar_right: ToolbarItemId::default_right(),
        }
    }
}

fn ensure_unique_id(seen: &mut HashSet<String>, raw: &str, fallback: String) -> String {
    let base = if raw.trim().is_empty() {
        fallback
    } else {
        raw.trim().to_owned()
    };
    let mut candidate = base.clone();
    let mut n = 2usize;
    while !seen.insert(candidate.clone()) {
        candidate = format!("{base}-{n}");
        n += 1;
    }
    candidate
}

impl WorkspaceLayoutConfig {
    pub const SETTINGS_KEY: &'static str = "workspace";

    pub fn config_path() -> Option<PathBuf> {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .filter(|v| !v.is_empty())?;
        Some(
            PathBuf::from(home)
                .join(".config")
                .join("darkrune")
                .join("settings.json"),
        )
    }

    pub fn cards_for_tab(&self, tab: BuiltInTabId) -> Vec<ToolCardId> {
        self.tab_cards
            .get(&tab)
            .cloned()
            .unwrap_or_else(|| ToolCardId::default_cards_for_tab(tab))
    }

    pub fn is_tab_customized(&self, tab: BuiltInTabId) -> bool {
        self.tab_cards.contains_key(&tab)
    }

    /// Deduplicates cards, panel IDs, button IDs, and toolbar items.
    pub fn sanitized(mut self) -> Self {
        for cards in self.tab_cards.values_mut() {
            let mut seen = HashSet::new();
            cards.retain(|c| seen.insert(*c));
        }

        let mut panel_ids = HashSet::new();
        for (idx, panel) in self.custom_panels.iter_mut().enumerate() {
            panel.id = ensure_unique_id(&mut panel_ids, &panel.id, format!("panel-{}", idx + 1));
            let trimmed = panel.name.trim();
            panel.name = if trimmed.is_empty() {
                "Custom Panel".to_owned()
            } else {
                trimmed.chars().take(40).collect()
            };
            let (mut seen_tools, mut seen_btns) = (HashSet::new(), HashSet::new());
            let mut clean = Vec::with_capacity(panel.items.len());
            for (i, item) in std::mem::take(&mut panel.items).into_iter().enumerate() {
                match item {
                    CustomPanelItem::Tool { card } if seen_tools.insert(card) => {
                        clean.push(CustomPanelItem::Tool { card });
                    }
                    CustomPanelItem::Action { mut button } => {
                        button.id = ensure_unique_id(
                            &mut seen_btns,
                            &button.id,
                            format!("btn-{}-{}", panel.id, i + 1),
                        );
                        button.label = button
                            .label
                            .map(|s| s.trim().chars().take(36).collect::<String>())
                            .filter(|s| !s.is_empty());
                        clean.push(CustomPanelItem::Action { button });
                    }
                    _ => {}
                }
            }
            panel.items = clean;
        }

        let mut seen_tb = HashSet::new();
        let mut seen_tb_ids = HashSet::new();
        let mut clean_tb = |items: Vec<ToolbarItemId>, prefix: &str| {
            let mut out = Vec::with_capacity(items.len());
            for (i, item) in items.into_iter().enumerate() {
                match item {
                    // Settings now lives on the top-left Darkrune brand button; drop legacy right-cluster entries.
                    ToolbarItemId::Settings => {}
                    ToolbarItemId::CustomAction { mut button } => {
                        button.id = ensure_unique_id(
                            &mut seen_tb_ids,
                            &button.id,
                            format!("{prefix}-{}", i + 1),
                        );
                        button.label = button
                            .label
                            .map(|s| s.trim().chars().take(32).collect::<String>())
                            .filter(|s| !s.is_empty());
                        out.push(ToolbarItemId::CustomAction { button });
                    }
                    b if seen_tb.insert(b.item_key()) => out.push(b),
                    _ => {}
                }
            }
            out
        };
        self.toolbar_center = clean_tb(self.toolbar_center, "center");
        self.toolbar_right = clean_tb(self.toolbar_right, "right");
        self
    }

    pub fn from_settings_json(text: &str) -> Self {
        let Some(ws_val) = serde_json::from_str::<serde_json::Value>(text)
            .ok()
            .and_then(|root| root.get(Self::SETTINGS_KEY).cloned())
        else {
            return Self::default();
        };
        if let Ok(full) = serde_json::from_value::<Self>(ws_val.clone()) {
            return full.sanitized();
        }
        // Resilient field-by-field fallback so one unknown/corrupt entry never wipes the workspace.
        let Some(obj) = ws_val.as_object() else {
            return Self::default();
        };
        let mut cfg = Self::default();
        if let Some(side) = obj
            .get("inspector_side")
            .and_then(|v| serde_json::from_value::<InspectorSide>(v.clone()).ok())
        {
            cfg.inspector_side = side;
        }
        if let Some(pin) = obj.get("pin_histogram").and_then(|v| v.as_bool()) {
            cfg.pin_histogram = pin;
        }
        if let Some(solo) = obj.get("solo_mode").and_then(|v| v.as_bool()) {
            cfg.solo_mode = solo;
        }
        if let Some(map) = obj.get("tab_cards").and_then(|v| v.as_object()) {
            for (k, v) in map {
                if let (Ok(tab), Some(arr)) = (
                    serde_json::from_value::<BuiltInTabId>(serde_json::Value::String(k.clone())),
                    v.as_array(),
                ) {
                    let cards: Vec<ToolCardId> = arr
                        .iter()
                        .filter_map(|item| serde_json::from_value::<ToolCardId>(item.clone()).ok())
                        .collect();
                    cfg.tab_cards.insert(tab, cards);
                }
            }
        }
        if let Some(arr) = obj.get("custom_panels").and_then(|v| v.as_array()) {
            cfg.custom_panels = arr
                .iter()
                .filter_map(|v| serde_json::from_value::<CustomPanelSpec>(v.clone()).ok())
                .collect();
        }
        if let Some(arr) = obj.get("toolbar_center").and_then(|v| v.as_array()) {
            cfg.toolbar_center = arr
                .iter()
                .filter_map(|v| serde_json::from_value::<ToolbarItemId>(v.clone()).ok())
                .collect();
        }
        if let Some(arr) = obj.get("toolbar_right").and_then(|v| v.as_array()) {
            cfg.toolbar_right = arr
                .iter()
                .filter_map(|v| serde_json::from_value::<ToolbarItemId>(v.clone()).ok())
                .collect();
        }
        cfg.sanitized()
    }

    pub fn to_json_value(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_else(|_| serde_json::json!({}))
    }

    pub fn to_json_pretty_indented(&self, base_indent: usize) -> String {
        let pretty = serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".to_owned());
        if base_indent == 0 {
            return pretty;
        }
        let pad = " ".repeat(base_indent);
        pretty.replace('\n', &format!("\n{pad}"))
    }

    pub fn load() -> Self {
        Self::config_path()
            .map(|p| Self::load_from(&p))
            .unwrap_or_default()
    }

    pub fn load_from(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .map(|s| Self::from_settings_json(&s))
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<PathBuf, String> {
        let path = Self::config_path()
            .ok_or_else(|| "Could not determine HOME directory for settings".to_owned())?;
        self.save_to(&path)?;
        Ok(path)
    }

    /// Atomically merges ONLY `"workspace"` into `path`, preserving all sibling keys.
    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut root = std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        root.insert(Self::SETTINGS_KEY.to_owned(), self.to_json_value());
        let mut encoded = serde_json::to_string_pretty(&serde_json::Value::Object(root))
            .map_err(|e| e.to_string())?;
        encoded.push('\n');
        crate::session::atomic_write_bytes(path, encoded.as_bytes()).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_cover_all_37_tool_cards_and_sanitize() {
        let cfg = WorkspaceLayoutConfig::default();
        assert_eq!(BuiltInTabId::default(), BuiltInTabId::Studio);
        assert_eq!(BuiltInTabId::ALL.len(), 8);
        assert_eq!(BuiltInTabId::DEVELOP_TABS.len(), 7);
        assert_eq!(cfg.inspector_side, InspectorSide::Left);
        assert!(cfg.pin_histogram);
        assert!(!cfg.solo_mode);
        assert_eq!(ToolCardId::ALL.len(), 37);
        let slugs: HashSet<_> = ToolCardId::ALL.iter().map(|c| c.slug()).collect();
        assert_eq!(slugs.len(), 37);

        let mut seen = HashSet::new();
        for tab in BuiltInTabId::ALL {
            for card in ToolCardId::default_cards_for_tab(tab) {
                assert!(seen.insert(card));
            }
        }
        assert_eq!(seen.len(), 36);
        assert_eq!(
            ToolCardId::default_cards_for_tab(BuiltInTabId::Studio),
            vec![
                ToolCardId::LookDna,
                ToolCardId::LookGallery,
                ToolCardId::CreativeStack,
                ToolCardId::QuickTune,
            ]
        );
        assert!(
            !ToolbarItemId::default_right().contains(&ToolbarItemId::ThemeToggle),
            "ThemeToggle moves to Overlays popover by default"
        );
        assert!(
            ToolbarItemId::all_builtins().contains(&ToolbarItemId::ThemeToggle),
            "ThemeToggle stays available in Edit Mode"
        );
        assert!(
            !ToolbarItemId::default_right().contains(&ToolbarItemId::Settings),
            "Settings now lives on the top-left Darkrune brand button"
        );
        assert!(
            !ToolbarItemId::all_builtins().contains(&ToolbarItemId::Settings),
            "Legacy ToolbarItemId::Settings must not appear in Edit Mode restore catalog"
        );
        let legacy_json = r#"{"workspace":{"toolbar_right":[{"kind":"overlays_menu"},{"kind":"settings"},{"kind":"export"}]}}"#;
        let migrated = WorkspaceLayoutConfig::from_settings_json(legacy_json);
        assert_eq!(
            migrated.toolbar_right,
            vec![ToolbarItemId::OverlaysMenu, ToolbarItemId::Export],
            "Legacy persisted ToolbarItemId::Settings must be stripped cleanly on load"
        );

        let mut dirty = WorkspaceLayoutConfig::default();
        dirty.tab_cards.insert(
            BuiltInTabId::Light,
            vec![ToolCardId::ExposureTone, ToolCardId::ExposureTone],
        );
        dirty.custom_panels = vec![
            CustomPanelSpec {
                id: "p".into(),
                name: "  ".into(),
                icon: WorkspaceIconId::Sparkles,
                items: vec![
                    CustomPanelItem::Tool {
                        card: ToolCardId::Levels,
                    },
                    CustomPanelItem::Tool {
                        card: ToolCardId::Levels,
                    },
                ],
            },
            CustomPanelSpec {
                id: "p".into(),
                name: "Second".into(),
                icon: WorkspaceIconId::Sun,
                items: vec![],
            },
        ];
        dirty.toolbar_center.push(ToolbarItemId::ZoomControl);
        let clean = dirty.sanitized();
        assert_eq!(
            clean.cards_for_tab(BuiltInTabId::Light),
            vec![ToolCardId::ExposureTone]
        );
        assert_eq!(clean.custom_panels[0].name, "Custom Panel");
        assert_ne!(clean.custom_panels[0].id, clean.custom_panels[1].id);
        assert_eq!(clean.custom_panels[0].items.len(), 1);
        assert_eq!(clean.toolbar_center.len(), 2);
    }

    #[test]
    fn atomic_save_to_preserves_sibling_keys_and_roundtrips() {
        let dir = std::env::temp_dir().join(format!("rune_ws_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(
            &path,
            r#"{"enabled": true, "port": 37421, "appearance": {"accent": "cobalt"}}"#,
        )
        .unwrap();

        let mut cfg = WorkspaceLayoutConfig {
            inspector_side: InspectorSide::Right,
            pin_histogram: false,
            solo_mode: true,
            ..Default::default()
        };
        cfg.tab_cards
            .insert(BuiltInTabId::Color, vec![ToolCardId::Presence]);
        cfg.custom_panels.push(CustomPanelSpec {
            id: "portrait".into(),
            name: "Portrait".into(),
            icon: WorkspaceIconId::Heart,
            items: vec![CustomPanelItem::Action {
                button: CustomButtonSpec {
                    id: "warm".into(),
                    label: Some("Warm Film".into()),
                    icon: Some(WorkspaceIconId::Sparkles),
                    action: CustomButtonAction::ApplyPreset {
                        preset_id: "warm_film".into(),
                    },
                },
            }],
        });
        cfg.save_to(&path).unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        let doc: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(doc["enabled"], true);
        assert_eq!(doc["port"], 37421);
        assert_eq!(doc["appearance"]["accent"], "cobalt");
        assert_eq!(WorkspaceLayoutConfig::load_from(&path), cfg);
        // Resilient fallback parser preserves solo_mode even when a sibling field is malformed.
        let fallback = WorkspaceLayoutConfig::from_settings_json(
            r#"{"workspace": {"solo_mode": true, "inspector_side": "invalid_side"}}"#,
        );
        assert!(fallback.solo_mode);
        assert_eq!(fallback.inspector_side, InspectorSide::Left);
        assert_eq!(
            WorkspaceLayoutConfig::from_settings_json("invalid"),
            WorkspaceLayoutConfig::default()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
