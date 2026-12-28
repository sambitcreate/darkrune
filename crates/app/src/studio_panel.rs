//! Creativity-First Studio Mode: `StudioUiState`, Look DNA pinned card, Quick Tune
//! pre-conditioning card, and unified `AppState` mutations for Looks, Macros, Remixing,
//! deterministic seed rerolling, and Creative Stack editing.
//!
//! Every recipe mutation pushes to unified `⌘Z` undo history and routes through
//! `AppState::sync_window_state(tx)` so GUI ↔ CLI ↔ MCP stay 1:1.

use std::collections::hash_map::DefaultHasher;
use std::f32::consts::FRAC_PI_2;
use std::hash::Hash;
use std::sync::Arc;

use darkrune_core::looks::builtin_looks_ref;
use darkrune_core::{
    ActiveLookMeta, CreativeLayer, CreativeLayerKind, CreativeLayerOp, CreativeLook, DevelopRecipe,
    LookMacro, LookMacroTarget, LookSuggestion, MAX_CREATIVE_LAYERS, SeedOverride,
    TextureDescriptor, VariationMode, analyze_linear_proxy, apply_creative_ops, apply_look_macro,
    apply_look_with_seed, compute_macro_value_from_layers, default_looks_dir, default_textures_dir,
    extract_look_from_recipe, find_scalar_param, is_builtin_look_id, list_user_looks,
    list_user_textures_in_dir, photo_seed_key, randomize_look_variation, remix_looks,
    reset_creative_look, resolve_look, sanitize_look_slug, save_user_look,
    suggest_looks_for_analysis, temperature_to_kelvin, unique_user_look_id_in_dir,
};
use rune::{
    Color, Cursor, El, Haptic, Icon, Key, KeyEvent, Spring, TextEdit, Tx, col, el, icon, row, text,
    text_input,
};
use rune_kit::Kit;
use rune_theme_opencode::icons;

use crate::state::{AppState, InfoTip, ToastTone, WorkspaceMode};
use crate::tokens::{self, border, radius, size, space, ty};
use crate::ui::lighting::{MARK_CONTROL, MARK_FLAT, MARK_PILL};
use crate::ui::{
    StudioBadge, StudioBadgeTone, StudioButton, StudioButtonVariant, StudioIconButton,
    StudioSlider, StudioTheme, collapsible_studio_card, studio_card, studio_hairline,
    studio_text_field_compact,
};
use crate::widgets::{active_card_inner_w, info_badge};

/// Sparkles / creative star icon for Studio Mode & Remix actions.
pub static ICON_STUDIO_SPARK: Icon = Icon {
    name: "studio-spark",
    view: 16.0,
    body: r#"<path d="M8 1.8 9.5 6.2 14 7.8 9.5 9.4 8 13.8 6.5 9.4 2 7.8 6.5 6.2 8 1.8Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" fill="none"/>"#,
};

/// Dice / reroll seed icon for deterministic analog texture/dust/leak re-scatter.
pub static ICON_REROLL_SEED: Icon = Icon {
    name: "studio-reroll",
    view: 16.0,
    body: r#"<path d="M3 7a5 5 0 0 1 8.8-3.2L13 5M13 2.5V5h-2.5M13 9a5 5 0 0 1-8.8 3.2L3 11M3 13.5V11h2.5" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

/// Remix blend icon (two overlapping circles).
pub static ICON_REMIX_BLEND: Icon = Icon {
    name: "studio-remix",
    view: 16.0,
    body: r#"<circle cx="6.2" cy="8" r="3.6" stroke="currentColor" stroke-width="1.35" fill="none"/><circle cx="9.8" cy="8" r="3.6" stroke="currentColor" stroke-width="1.35" fill="none"/>"#,
};

/// Bookmark / Save Look icon.
pub static ICON_SAVE_LOOK: Icon = Icon {
    name: "studio-save-look",
    view: 16.0,
    body: r#"<path d="M4.2 2.4h7.6a.8.8 0 0 1 .8.8v10.4l-4.6-2.8-4.6 2.8V3.2a.8.8 0 0 1 .8-.8Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" fill="none"/>"#,
};

/// Capture One-style horizontal overflow ellipsis (`…`) icon.
pub static ICON_MORE_HORIZONTAL: Icon = Icon {
    name: "studio-more-horizontal",
    view: 16.0,
    body: r#"<circle cx="3.5" cy="8" r="1.25" fill="currentColor"/><circle cx="8" cy="8" r="1.25" fill="currentColor"/><circle cx="12.5" cy="8" r="1.25" fill="currentColor"/>"#,
};

/// Open book icon for the Film & Paper Guide.
pub static ICON_GUIDE_BOOK: Icon = Icon {
    name: "studio-guide-book",
    view: 16.0,
    body: r#"<path d="M2.5 3.6c1.8-.6 3.7-.4 5.5.8 1.8-1.2 3.7-1.4 5.5-.8v8.8c-1.8-.6-3.7-.4-5.5.8-1.8-1.2-3.7-1.4-5.5-.8V3.6Z" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" fill="none"/><path d="M8 4.4v8.8" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/>"#,
};

/// Category filter for the `LOOKS & KNOWLEDGE` gallery card.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LookGalleryFilter {
    #[default]
    All,
    Film,
    Print,
    Moody,
    Bw,
    Saved,
}

impl LookGalleryFilter {
    pub const ALL: [Self; 6] = [
        Self::All,
        Self::Film,
        Self::Print,
        Self::Moody,
        Self::Bw,
        Self::Saved,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Film => "Film",
            Self::Print => "Print",
            Self::Moody => "Moody",
            Self::Bw => "B&W",
            Self::Saved => "Saved",
        }
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Film => "film",
            Self::Print => "print",
            Self::Moody => "moody",
            Self::Bw => "bw",
            Self::Saved => "saved",
        }
    }
}

/// Active tab inside the collapsible Creative Knowledge drawer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum KnowledgeDrawerTab {
    #[default]
    Stocks,
    Substrates,
    Rules,
}

/// Runtime UI state for Creativity-First Studio Mode embedded inside [`AppState`].
pub struct StudioUiState {
    pub creative_stack_open: bool,
    pub look_gallery_open: bool,
    pub quick_tune_open: bool,
    pub show_look_macros: bool,
    pub show_look_actions_menu: bool,
    pub layer_blend_open: bool,
    pub layer_advanced_open: bool,
    pub selected_creative_layer_id: Option<String>,
    pub add_layer_picker_open: bool,
    pub blend_mode_picker_layer_id: Option<String>,
    pub texture_picker_open: bool,
    pub blend_if_open: bool,
    pub save_look_open: bool,
    pub save_look_name_edit: TextEdit,
    pub look_filter: LookGalleryFilter,
    pub knowledge_open: bool,
    pub knowledge_tab: KnowledgeDrawerTab,
    pub suggestions: Vec<LookSuggestion>,
    pub user_looks: Vec<CreativeLook>,
    pub user_textures: Vec<TextureDescriptor>,
    pub active_look_def: Option<Arc<CreativeLook>>,
    /// Pre-look develop recipe snapshot captured when applying a Look so Look Intensity drags
    /// never compound frame-to-frame and Studio Reset preserves base develop corrections.
    pub look_base_recipe: Option<Arc<DevelopRecipe>>,
    /// Unscaled parent definitions `(parent_a, parent_b)` for the active remix so repeated
    /// Remix clicks always blend clean parents without halving opacity or compounding IDs.
    pub remix_parents: Option<(CreativeLook, CreativeLook)>,
    /// Live macro slider values: `[intensity, slot1, slot2, slot3]`.
    pub macro_values: [f32; 4],
    /// Baseline creative layers at the current Look Intensity so macros scale cleanly
    /// without destructive drift.
    pub macro_base_layers: Vec<CreativeLayer>,
    pub last_remix_index: usize,
    pub reroll_counter: u64,
    pub(crate) suppress_commit_rehydrate: bool,
}

impl Default for StudioUiState {
    fn default() -> Self {
        let user_looks = if cfg!(test) {
            Vec::new()
        } else {
            list_user_looks().unwrap_or_default()
        };
        let user_textures = if cfg!(test) {
            Vec::new()
        } else {
            list_user_textures_in_dir(&default_textures_dir()).unwrap_or_default()
        };
        Self {
            creative_stack_open: false,
            look_gallery_open: true,
            quick_tune_open: false,
            show_look_macros: false,
            show_look_actions_menu: false,
            layer_blend_open: false,
            layer_advanced_open: false,
            selected_creative_layer_id: None,
            add_layer_picker_open: false,
            blend_mode_picker_layer_id: None,
            texture_picker_open: false,
            blend_if_open: false,
            save_look_open: false,
            save_look_name_edit: TextEdit::new(""),
            look_filter: LookGalleryFilter::All,
            knowledge_open: false,
            knowledge_tab: KnowledgeDrawerTab::Stocks,
            suggestions: Vec::new(),
            user_looks,
            user_textures,
            active_look_def: None,
            look_base_recipe: None,
            remix_parents: None,
            macro_values: [1.0, 1.0, 1.0, 1.0],
            macro_base_layers: Vec::new(),
            last_remix_index: 0,
            reroll_counter: 1,
            suppress_commit_rehydrate: false,
        }
    }
}

impl StudioUiState {
    pub fn any_text_focused(&self) -> bool {
        self.save_look_open && self.save_look_name_edit.focused
    }

    pub fn hash_ui_state(&self, h: &mut DefaultHasher) {
        self.creative_stack_open.hash(h);
        self.look_gallery_open.hash(h);
        self.quick_tune_open.hash(h);
        self.show_look_macros.hash(h);
        self.show_look_actions_menu.hash(h);
        self.layer_blend_open.hash(h);
        self.layer_advanced_open.hash(h);
        self.selected_creative_layer_id.hash(h);
        self.add_layer_picker_open.hash(h);
        self.blend_mode_picker_layer_id.hash(h);
        self.texture_picker_open.hash(h);
        self.blend_if_open.hash(h);
        self.save_look_open.hash(h);
        self.save_look_name_edit.text.hash(h);
        self.save_look_name_edit.focused.hash(h);
        self.look_filter.hash(h);
        self.knowledge_open.hash(h);
        self.knowledge_tab.hash(h);
        self.suggestions.len().hash(h);
        for sug in &self.suggestions {
            sug.look_id.hash(h);
        }
        self.user_looks.len().hash(h);
        for l in &self.user_looks {
            l.id.hash(h);
            l.name.hash(h);
        }
        self.user_textures.len().hash(h);
        self.active_look_def.as_ref().map(|l| &l.id).hash(h);
        self.look_base_recipe.is_some().hash(h);
        self.remix_parents
            .as_ref()
            .map(|(a, b)| (&a.id, &b.id))
            .hash(h);
        for v in self.macro_values {
            v.to_bits().hash(h);
        }
        self.reroll_counter.hash(h);
    }
}

/// Resolves the explicitly selected creative layer index (`None` when no layer is expanded).
pub fn selected_creative_layer_index(s: &AppState) -> Option<usize> {
    let sel_id = s.studio.selected_creative_layer_id.as_deref()?;
    s.recipe.creative_layers.iter().position(|l| l.id == sel_id)
}

/// Descriptor for a single macro capsule rendered inside the pinned `LOOK DNA` card.
#[derive(Clone, Debug)]
struct ResolvedMacroSlot {
    id: String,
    label: String,
    min: f32,
    max: f32,
    default_val: f32,
    value: f32,
    action: MacroAction,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum MacroAction {
    LookIntensity,
    LookTarget(LookMacroTarget),
}

/// Scales a [`CreativeLook`]'s layers by `intensity` identically to [`apply_look_with_seed`]
/// so macro baselines always align 1:1 with the core look engine.
pub(crate) fn scaled_look_baseline_layers(
    look: &CreativeLook,
    intensity: f32,
) -> Vec<CreativeLayer> {
    let s = if intensity.is_finite() {
        intensity.clamp(0.0, 1.0)
    } else {
        1.0
    };
    look.sanitized()
        .creative_layers
        .into_iter()
        .take(MAX_CREATIVE_LAYERS)
        .map(|mut scaled| {
            if !matches!(scaled.kind, CreativeLayerKind::BorderFrame { .. }) {
                scaled.opacity = (scaled.opacity * s).clamp(0.0, 1.0);
            } else if s <= 1e-4 {
                scaled.opacity = 0.0;
            }
            scaled
        })
        .collect()
}

/// Derives the displayed value for a Look macro directly from the live creative layers
/// (`compute_macro_value_from_layers`) with fallback to persisted `ActiveLookMeta::macro_values`
/// when `intensity <= 1e-3`, so sliders never show stale global defaults.
fn derive_macro_slot_value(
    recipe: &DevelopRecipe,
    baseline: &[CreativeLayer],
    m: &LookMacro,
) -> f32 {
    let clean = m.sanitized();
    let intensity = recipe
        .active_look
        .as_ref()
        .map_or(1.0, |meta| meta.intensity);
    let persisted = recipe.active_look.as_ref().and_then(|meta| {
        meta.macro_values
            .iter()
            .find(|(k, _)| k == clean.target.cli_slug() || k == &clean.id)
            .map(|(_, v)| *v)
    });
    if intensity <= 1e-3 {
        return persisted
            .unwrap_or(clean.default_value)
            .clamp(clean.min, clean.max);
    }
    if baseline.is_empty() || recipe.creative_layers.is_empty() {
        return persisted
            .unwrap_or(clean.default_value)
            .clamp(clean.min, clean.max);
    }
    let from_layers =
        compute_macro_value_from_layers(&recipe.creative_layers, baseline, clean.target);
    from_layers.clamp(clean.min, clean.max)
}

fn resolve_macro_slots(s: &AppState) -> Vec<ResolvedMacroSlot> {
    if let Some(ref look) = s.studio.active_look_def
        && !look.macros.is_empty()
    {
        let intensity = s
            .recipe
            .active_look
            .as_ref()
            .map_or(s.studio.macro_values[0], |m| m.intensity);
        let mut slots = Vec::with_capacity(4);
        slots.push(ResolvedMacroSlot {
            id: "look_intensity".to_owned(),
            label: "Intensity".to_owned(),
            min: 0.0,
            max: 1.0,
            default_val: 1.0,
            value: intensity.clamp(0.0, 1.0),
            action: MacroAction::LookIntensity,
        });
        for m in look.macros.iter().take(3) {
            let clean = m.sanitized();
            let val = derive_macro_slot_value(&s.recipe, &s.studio.macro_base_layers, &clean);
            slots.push(ResolvedMacroSlot {
                id: clean.id,
                label: clean.label,
                min: clean.min,
                max: clean.max,
                default_val: clean.default_value,
                value: val,
                action: MacroAction::LookTarget(clean.target),
            });
        }
        return slots;
    }

    // Fallback macros when crafting a custom analog stack or starting from Neutral Raw.
    // These strictly drive creative stack layers via `crates/core::apply_look_macro` and
    // NEVER clobber base develop fields (`clarity`, `temperature`, etc.).
    let intensity = s
        .recipe
        .active_look
        .as_ref()
        .map_or(s.studio.macro_values[0], |m| m.intensity);
    let fallback_val = |target: LookMacroTarget, slot_idx: usize| -> f32 {
        if !s.recipe.creative_layers.is_empty() && !s.studio.macro_base_layers.is_empty() {
            compute_macro_value_from_layers(
                &s.recipe.creative_layers,
                &s.studio.macro_base_layers,
                target,
            )
            .clamp(0.0, 1.5)
        } else {
            s.studio
                .macro_values
                .get(slot_idx)
                .copied()
                .unwrap_or(1.0)
                .clamp(0.0, 1.5)
        }
    };
    vec![
        ResolvedMacroSlot {
            id: "fallback_intensity".to_owned(),
            label: "Intensity".to_owned(),
            min: 0.0,
            max: 1.0,
            default_val: 1.0,
            value: intensity.clamp(0.0, 1.0),
            action: MacroAction::LookIntensity,
        },
        ResolvedMacroSlot {
            id: "fallback_texture".to_owned(),
            label: "Texture & Paper".to_owned(),
            min: 0.0,
            max: 1.5,
            default_val: 1.0,
            value: fallback_val(LookMacroTarget::TextureStrength, 1),
            action: MacroAction::LookTarget(LookMacroTarget::TextureStrength),
        },
        ResolvedMacroSlot {
            id: "fallback_grain".to_owned(),
            label: "Analog Grain".to_owned(),
            min: 0.0,
            max: 1.5,
            default_val: 1.0,
            value: fallback_val(LookMacroTarget::GrainAmount, 2),
            action: MacroAction::LookTarget(LookMacroTarget::GrainAmount),
        },
        ResolvedMacroSlot {
            id: "fallback_optics".to_owned(),
            label: "Halation / Glow".to_owned(),
            min: 0.0,
            max: 1.5,
            default_val: 1.0,
            value: fallback_val(LookMacroTarget::HalationBloom, 3),
            action: MacroAction::LookTarget(LookMacroTarget::HalationBloom),
        },
    ]
}

fn format_macro_value(slot: &ResolvedMacroSlot) -> String {
    format!("{:.0}%", slot.value * 100.0)
}

impl AppState {
    /// Canonical, path-independent photo seed key shared 1:1 with `dr` CLI & MCP.
    pub(crate) fn studio_photo_key(&self) -> String {
        if let Some(ref p) = self.image.source_path {
            photo_seed_key(p)
        } else {
            photo_seed_key(std::path::Path::new(self.active_display_name()))
        }
    }

    /// Commits a recipe change initiated by Studio itself without clearing freshly captured
    /// `look_base_recipe` / `remix_parents` via the generic `commit_recipe_change` hook.
    pub(crate) fn commit_studio_recipe_change(
        &mut self,
        next: DevelopRecipe,
        status: impl Into<String>,
    ) {
        self.studio.suppress_commit_rehydrate = true;
        self.commit_recipe_change(next, status);
        self.studio.suppress_commit_rehydrate = false;
    }

    /// Resolves a Look definition from in-memory user looks, built-ins, or the user looks dir.
    fn resolve_studio_look_def(&self, id_or_name: &str) -> Option<CreativeLook> {
        let trimmed = id_or_name.trim();
        if trimmed.is_empty() {
            return None;
        }
        let slug = sanitize_look_slug(trimmed).unwrap_or_default();
        if let Some(found) = self.studio.user_looks.iter().find(|l| {
            l.id == slug
                || l.id.eq_ignore_ascii_case(trimmed)
                || l.name.eq_ignore_ascii_case(trimmed)
        }) {
            return Some(found.sanitized());
        }
        if let Some(found) = builtin_looks_ref().iter().find(|l| {
            l.id == slug
                || l.id.eq_ignore_ascii_case(trimmed)
                || l.name.eq_ignore_ascii_case(trimmed)
        }) {
            return Some(found.sanitized());
        }
        if !cfg!(test)
            && let Ok(found) = resolve_look(trimmed, None)
        {
            return Some(found.sanitized());
        }
        None
    }

    /// Rehydrates all Studio runtime state (`active_look_def`, `macro_base_layers`,
    /// `macro_values`, `selected_creative_layer_id`) from `self.recipe`.
    ///
    /// Called on every photo load/switch, sidecar load, `undo()`/`redo()`, external
    /// `commit_recipe_change`, and live MCP edit sync so Studio state NEVER leaks across
    /// photos or drifts from the live recipe.
    pub fn rehydrate_studio_from_recipe(&mut self) {
        self.studio.blend_mode_picker_layer_id = None;
        self.studio.texture_picker_open = false;
        self.studio.add_layer_picker_open = false;

        if let Some(meta) = self.recipe.active_look.clone() {
            let already_matches =
                self.studio.active_look_def.as_ref().is_some_and(|def| {
                    def.id == meta.id && def.dna.parent_looks == meta.remixed_from
                });
            if !already_matches {
                if let Some(resolved) = self.resolve_studio_look_def(&meta.id) {
                    self.studio.active_look_def = Some(Arc::new(resolved));
                    self.studio.remix_parents = None;
                } else if meta.remixed_from.len() >= 2 {
                    if let (Some(pa), Some(pb)) = (
                        self.resolve_studio_look_def(&meta.remixed_from[0]),
                        self.resolve_studio_look_def(&meta.remixed_from[1]),
                    ) {
                        let remixed = remix_looks(&pa, &pb, 0.5, Some(&meta.id), Some(&meta.name));
                        self.studio.active_look_def = Some(Arc::new(remixed));
                        self.studio.remix_parents = Some((pa, pb));
                    } else {
                        self.studio.active_look_def = None;
                        self.studio.remix_parents = None;
                    }
                } else {
                    self.studio.active_look_def = None;
                    self.studio.remix_parents = None;
                }
            }

            let intensity = meta.intensity.clamp(0.0, 1.0);
            self.studio.macro_values = [intensity, 1.0, 1.0, 1.0];

            if let Some(def) = self.studio.active_look_def.clone() {
                let baseline = scaled_look_baseline_layers(&def, intensity);
                self.studio.macro_base_layers = baseline;
                for (i, m) in def.macros.iter().take(3).enumerate() {
                    let clean = m.sanitized();
                    self.studio.macro_values[i + 1] = derive_macro_slot_value(
                        &self.recipe,
                        &self.studio.macro_base_layers,
                        &clean,
                    );
                }
            } else {
                self.studio.macro_base_layers = self.recipe.creative_layers.clone();
            }
        } else {
            self.studio.active_look_def = None;
            self.studio.look_base_recipe = None;
            self.studio.remix_parents = None;
            self.studio.macro_base_layers = self.recipe.creative_layers.clone();
            self.studio.macro_values = [1.0, 1.0, 1.0, 1.0];
        }

        if let Some(ref sel) = self.studio.selected_creative_layer_id
            && !self.recipe.creative_layers.iter().any(|l| l.id == *sel)
        {
            self.studio.selected_creative_layer_id = None;
            self.studio.layer_blend_open = false;
            self.studio.layer_advanced_open = false;
        }
    }

    /// Clears photo-scoped Studio snapshots (`look_base_recipe`, `active_look_def`,
    /// `remix_parents`, `suggestions`) on photo or variant switch, then rehydrates cleanly
    /// from the newly loaded photo's `self.recipe`.
    pub fn rehydrate_studio_for_photo_switch(&mut self) {
        self.studio.look_base_recipe = None;
        self.studio.active_look_def = None;
        self.studio.remix_parents = None;
        self.studio.suggestions.clear();
        self.studio.save_look_open = false;
        self.studio.save_look_name_edit = TextEdit::new("");
        self.studio.show_look_actions_menu = false;
        self.studio.layer_blend_open = false;
        self.studio.layer_advanced_open = false;
        self.studio.selected_creative_layer_id = None;
        self.rehydrate_studio_from_recipe();
    }

    /// Applies a [`CreativeLook`] cleanly OVER the photographer's base develop corrections
    /// (preserving WB by default, plus exposure/detail/lens/geometry/heal/local masks),
    /// capturing `look_base_recipe` so Look Intensity drags and Reset never compound or wipe edits.
    pub fn apply_creative_look_tx(&mut self, look: &CreativeLook, intensity: f32, tx: &mut Tx) {
        self.apply_creative_look_internal_tx(look, intensity, None, tx);
    }

    /// Resolves a Look by ID (user or built-in) and applies it without cloning full Look structs
    /// into every UI tile closure.
    pub fn apply_creative_look_by_id_tx(&mut self, look_id: &str, intensity: f32, tx: &mut Tx) {
        if let Some(look) = self.resolve_studio_look_def(look_id) {
            self.apply_creative_look_tx(&look, intensity, tx);
        }
    }

    /// Resolves a Look by ID (user or built-in) and 50/50 remixes it with the active Look.
    pub fn remix_with_look_id_tx(&mut self, look_id: &str, tx: &mut Tx) {
        if let Some(look) = self.resolve_studio_look_def(look_id) {
            self.remix_with_look_tx(&look, tx);
        }
    }

    fn apply_creative_look_internal_tx(
        &mut self,
        look: &CreativeLook,
        intensity: f32,
        remix_parents: Option<(CreativeLook, CreativeLook)>,
        tx: &mut Tx,
    ) {
        let photo_key = self.studio_photo_key();
        // Build the clean pre-look base recipe:
        // - If a Look was already active with a captured `look_base_recipe`, undo only the
        //   previous Look's creative grade delta while keeping any post-look exposure/crop/
        //   detail/heal/local-mask edits made by the photographer.
        // - If no Look was active yet, capture `self.recipe` directly as `look_base_recipe`.
        let mut base = self.recipe.clone();
        if self.studio.look_base_recipe.is_some() || self.recipe.active_look.is_some() {
            reset_creative_look(&mut base, self.studio.look_base_recipe.as_deref());
        }
        let mut next = base.clone();
        if let Err(err) = apply_look_with_seed(
            &mut next,
            look,
            intensity,
            Some(&photo_key),
            true,
            SeedOverride::UsePolicy,
        ) {
            self.push_toast(
                "Look Apply Failed",
                Some(err.to_string()),
                ToastTone::Error,
                None,
            );
            return;
        }
        let clean_look = look.sanitized();
        let look_name = clean_look.name.clone();
        self.studio.look_base_recipe = Some(Arc::new(base));
        self.studio.remix_parents = remix_parents;
        self.studio.macro_base_layers = next.creative_layers.clone();
        self.studio.macro_values = [intensity.clamp(0.0, 1.0), 1.0, 1.0, 1.0];
        for (i, m) in clean_look.macros.iter().take(3).enumerate() {
            let cm = m.sanitized();
            self.studio.macro_values[i + 1] =
                derive_macro_slot_value(&next, &self.studio.macro_base_layers, &cm);
        }
        self.studio.active_look_def = Some(Arc::new(clean_look));
        self.studio.selected_creative_layer_id = None;
        self.studio.show_look_actions_menu = false;
        self.studio.layer_blend_open = false;
        self.studio.layer_advanced_open = false;
        self.studio.blend_mode_picker_layer_id = None;
        self.studio.texture_picker_open = false;
        self.studio.add_layer_picker_open = false;
        self.commit_studio_recipe_change(next, format!("Look: {look_name}"));
        self.bump_all_ui_revs();
        self.sync_window_state(tx);
    }

    /// Deterministically rerolls analog texture/dust/leak seeds via `randomize_look_variation(..., SeedOnly)`.
    pub fn reroll_look_seed_tx(&mut self, tx: &mut Tx) {
        self.studio.reroll_counter = self.studio.reroll_counter.wrapping_add(1);
        let seed_in = self.recipe.look_seed.wrapping_add(
            self.studio
                .reroll_counter
                .wrapping_mul(0x9E37_79B9_7F4A_7C15),
        ) ^ 0x517C_C1B7_2722_0A95;

        let mut base = self
            .studio
            .active_look_def
            .as_deref()
            .cloned()
            .unwrap_or_else(|| {
                extract_look_from_recipe("custom_stack", "Custom Analog Stack", "", &self.recipe)
                    .unwrap_or_else(|_| builtin_looks_ref()[0].clone())
            });
        base.creative_layers = self.recipe.creative_layers.clone();

        let varied = randomize_look_variation(&base, VariationMode::SeedOnly, seed_in);
        let mut next = self.recipe.clone();
        next.look_seed = match varied.seed_policy {
            darkrune_core::SeedPolicy::Locked { seed } => seed,
            darkrune_core::SeedPolicy::PerPhotoDeterministic { salt } => salt,
        };
        next.creative_layers = varied.creative_layers.clone();
        // Update layer seeds in `macro_base_layers` & `active_look_def` without overwriting
        // their unscaled opacity baselines.
        for (idx, vl) in varied.creative_layers.iter().enumerate() {
            let base_pos = self
                .studio
                .macro_base_layers
                .iter()
                .position(|l| l.id == vl.id)
                .or_else(|| (idx < self.studio.macro_base_layers.len()).then_some(idx));
            if let Some(pos) = base_pos {
                self.studio.macro_base_layers[pos].seed = vl.seed;
            }
            if let Some(ref mut def_arc) = self.studio.active_look_def {
                let def = Arc::make_mut(def_arc);
                if let Some(dl) = def.creative_layers.iter_mut().find(|l| l.id == vl.id) {
                    dl.seed = vl.seed;
                }
            }
        }
        if let Some(ref mut def_arc) = self.studio.active_look_def {
            Arc::make_mut(def_arc).seed_policy = varied.seed_policy;
        }
        let short_hex = format!("{:04X}", next.look_seed & 0xFFFF);
        self.commit_studio_recipe_change(next, format!("Rerolled Analog Seed #{short_hex}"));
        self.bump_all_ui_revs();
        self.sync_window_state(tx);
    }

    /// 50/50 remixes the active Look's clean parent definition with `other` using `remix_looks`,
    /// never compounding previously scaled remixes or halving opacity on repeated clicks.
    pub fn remix_with_look_tx(&mut self, other: &CreativeLook, tx: &mut Tx) {
        let parent_b = other.sanitized();
        let parent_a = if let Some((ref orig_a, _)) = self.studio.remix_parents {
            orig_a.clone()
        } else if let Some(ref active_def) = self.studio.active_look_def {
            if let Some(first_parent_id) = active_def.dna.parent_looks.first()
                && let Some(resolved_a) = self.resolve_studio_look_def(first_parent_id)
            {
                resolved_a
            } else {
                active_def.sanitized()
            }
        } else if self.recipe.creative_layers.is_empty() && self.recipe.active_look.is_none() {
            let builtins = builtin_looks_ref();
            builtins
                .iter()
                .find(|l| l.id != parent_b.id)
                .unwrap_or(&builtins[0])
                .sanitized()
        } else {
            let current_name = self
                .recipe
                .active_look
                .as_ref()
                .map(|m| m.name.as_str())
                .unwrap_or("Custom");
            let current_id = self
                .recipe
                .active_look
                .as_ref()
                .map(|m| m.id.as_str())
                .unwrap_or("custom");
            extract_look_from_recipe(current_id, current_name, "", &self.recipe)
                .unwrap_or_else(|_| builtin_looks_ref()[0].clone())
                .sanitized()
        };

        let remixed = remix_looks(&parent_a, &parent_b, 0.5, None, None);
        let remix_label = remixed.name.clone();
        self.apply_creative_look_internal_tx(&remixed, 1.0, Some((parent_a, parent_b)), tx);
        self.status_message = Some(format!("Remixed 50/50 · {remix_label}"));
        self.sync_window_state(tx);
    }

    /// Remixes the active Look 50/50 with the next contrasting built-in Look.
    pub fn remix_active_look_tx(&mut self, tx: &mut Tx) {
        let builtins = builtin_looks_ref();
        if builtins.is_empty() {
            return;
        }
        let anchor_id = self
            .studio
            .remix_parents
            .as_ref()
            .map(|(a, _)| a.id.as_str())
            .or_else(|| self.recipe.active_look.as_ref().map(|m| m.id.as_str()));
        for step in 1..=builtins.len() {
            let idx = (self.studio.last_remix_index + step) % builtins.len();
            if anchor_id != Some(builtins[idx].id.as_str()) {
                self.studio.last_remix_index = idx;
                let chosen = &builtins[idx];
                self.remix_with_look_tx(chosen, tx);
                return;
            }
        }
        self.remix_with_look_tx(&builtins[0], tx);
    }

    /// Atomically saves the current Studio recipe + creative stack as a repeatable `.drlook.json`
    /// with collision-safe ID generation (`unique_user_look_id_in_dir`) and full `⌘Z` undo.
    pub fn save_current_look_tx(&mut self, raw_name: Option<&str>, tx: &mut Tx) {
        let typed = raw_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| {
                let base = self
                    .recipe
                    .active_look
                    .as_ref()
                    .map(|m| m.name.as_str())
                    .unwrap_or("Studio Look");
                let n = self.studio.user_looks.len() + 1;
                format!("{base} {n:02}")
            });

        let base_slug = sanitize_look_slug(&typed)
            .unwrap_or_else(|_| format!("studio_look_{}", self.studio.user_looks.len() + 1));

        let unique_id = if !cfg!(test) && !self.ephemeral_scene {
            match unique_user_look_id_in_dir(&default_looks_dir(), &base_slug) {
                Ok(id) => id,
                Err(err) => {
                    self.push_toast(
                        "Save Look Failed",
                        Some(err.to_string()),
                        ToastTone::Error,
                        None,
                    );
                    return;
                }
            }
        } else {
            let mut candidate = if is_builtin_look_id(&base_slug) {
                format!("{base_slug}_custom")
            } else {
                base_slug.clone()
            };
            let mut suffix = 2u32;
            while is_builtin_look_id(&candidate)
                || self.studio.user_looks.iter().any(|l| l.id == candidate)
            {
                candidate = format!("{base_slug}_{suffix}");
                suffix += 1;
            }
            candidate
        };

        let Ok(mut look) = extract_look_from_recipe(
            &unique_id,
            &typed,
            "Saved from Darkrune Studio",
            &self.recipe,
        ) else {
            self.push_toast(
                "Save Look Failed",
                Some("Invalid look name".to_owned()),
                ToastTone::Error,
                None,
            );
            return;
        };

        if let Some(ref active_def) = self.studio.active_look_def {
            look.dna.stock_id = active_def.dna.stock_id.clone();
            look.dna.substrate_id = active_def.dna.substrate_id.clone();
            look.dna.process_ids = active_def.dna.process_ids.clone();
            if !active_def.macros.is_empty() {
                look.macros = active_def.macros.clone();
            }
        }
        look = look.sanitized();

        if !cfg!(test) && !self.ephemeral_scene {
            match save_user_look(&look) {
                Ok(_) => {
                    self.studio.user_looks = list_user_looks().unwrap_or_default();
                }
                Err(err) => {
                    self.push_toast(
                        "Save Look Failed",
                        Some(err.to_string()),
                        ToastTone::Error,
                        None,
                    );
                    return;
                }
            }
        } else {
            self.studio.user_looks.push(look.clone());
        }

        self.studio.save_look_open = false;
        self.studio.save_look_name_edit = TextEdit::new("");
        self.studio.active_look_def = Some(Arc::new(look.clone()));
        self.studio.remix_parents = None;
        self.studio.macro_base_layers = self.recipe.creative_layers.clone();
        self.studio.macro_values = [1.0, 1.0, 1.0, 1.0];

        let mut next = self.recipe.clone();
        let mut meta = ActiveLookMeta::new(
            look.id.clone(),
            look.name.clone(),
            1.0,
            look.dna.parent_looks.clone(),
        );
        meta.macro_values = look
            .macros
            .iter()
            .map(|m| (m.target.cli_slug().to_owned(), m.default_value))
            .collect();
        next.active_look = Some(meta);

        self.commit_studio_recipe_change(next, format!("Saved Look · {}.drlook.json", look.id));
        self.push_toast(
            format!("Saved Look \"{}\"", look.name),
            Some(format!("{}.drlook.json", look.id)),
            ToastTone::Success,
            None,
        );
        self.bump_all_ui_revs();
        self.sync_window_state(tx);
    }

    /// Clears ONLY creative state (`creative_layers`, `look_seed`, `active_look`) and reverts
    /// the Look's creative grade delta against `look_base_recipe` — NEVER wiping base develop
    /// exposure, crop, detail, heal spots, or local masks.
    pub fn reset_studio_look_tx(&mut self, tx: &mut Tx) {
        let mut next = self.recipe.clone();
        reset_creative_look(&mut next, self.studio.look_base_recipe.as_deref());

        self.studio.active_look_def = None;
        self.studio.look_base_recipe = None;
        self.studio.remix_parents = None;
        self.studio.macro_base_layers.clear();
        self.studio.macro_values = [1.0, 1.0, 1.0, 1.0];
        self.studio.selected_creative_layer_id = None;
        self.studio.show_look_actions_menu = false;
        self.studio.show_look_macros = false;
        self.studio.layer_blend_open = false;
        self.studio.layer_advanced_open = false;
        self.studio.blend_mode_picker_layer_id = None;
        self.studio.texture_picker_open = false;
        self.studio.add_layer_picker_open = false;
        self.studio.save_look_open = false;

        self.commit_studio_recipe_change(next, "Studio Reset · Cleared Creative Look");
        self.bump_all_ui_revs();
        self.sync_window_state(tx);
    }

    /// Applies an ordered list of [`CreativeLayerOp`]s to `self.recipe` with unified undo & MCP sync.
    pub fn apply_creative_layer_ops_tx(
        &mut self,
        ops: &[CreativeLayerOp],
        status: impl Into<String>,
        tx: &mut Tx,
    ) {
        let mut next = self.recipe.clone();
        if let Err(err) = apply_creative_ops(&mut next.creative_layers, &mut next.look_seed, ops) {
            self.push_toast(
                "Creative Stack",
                Some(err.to_string()),
                ToastTone::Error,
                None,
            );
            return;
        }
        if let Some(ref mut meta) = next.active_look {
            meta.edited = true;
        }
        self.studio.macro_base_layers = next.creative_layers.clone();
        if let Some(ref sel) = self.studio.selected_creative_layer_id
            && !next.creative_layers.iter().any(|l| l.id == *sel)
        {
            self.studio.selected_creative_layer_id = None;
            self.studio.layer_blend_open = false;
            self.studio.layer_advanced_open = false;
        }
        self.commit_studio_recipe_change(next, status);
        self.bump_all_ui_revs();
        self.sync_window_state(tx);
    }

    /// Mutates a single creative layer discretely (e.g. texture pick, mode toggle, LUT profile)
    /// while marking `active_look.edited = true`, updating `macro_base_layers`, and preserving
    /// `look_base_recipe` + `⌘Z` undo.
    pub fn mutate_creative_layer_tx(
        &mut self,
        layer_id: &str,
        status: impl Into<String>,
        tx: &mut Tx,
        mutate: impl FnOnce(&mut CreativeLayer),
    ) {
        let mut next = self.recipe.clone();
        if let Some(l) = next.creative_layers.iter_mut().find(|l| l.id == layer_id) {
            mutate(l);
            *l = l.sanitized();
        } else {
            return;
        }
        if let Some(ref mut meta) = next.active_look {
            meta.edited = true;
        }
        self.studio.macro_base_layers = next.creative_layers.clone();
        self.commit_studio_recipe_change(next, status);
        self.bump_all_ui_revs();
        self.sync_window_state(tx);
    }

    /// Mutates a single creative layer during continuous slider drag (120Hz zero-lag + coalesced undo).
    pub fn update_creative_layer_slider_tx(
        &mut self,
        layer_id: &str,
        done: bool,
        tx: &mut Tx,
        mutate: impl FnOnce(&mut CreativeLayer),
    ) {
        let id = layer_id.to_owned();
        self.update_slider_tx(done, tx, |r| {
            if let Some(layer) = r.creative_layers.iter_mut().find(|l| l.id == id) {
                mutate(layer);
                *layer = layer.sanitized();
                if let Some(ref mut meta) = r.active_look {
                    meta.edited = true;
                }
            }
        });
        if done {
            self.studio.macro_base_layers = self.recipe.creative_layers.clone();
        }
    }

    /// Updates a Studio Look DNA macro capsule smoothly (with coalesced undo on release).
    ///
    /// - `LookIntensity` ALWAYS recomputes from `look_base_recipe` (never compounding on the
    ///   live recipe) and re-applies current macro scales so `100% -> 50% -> 100%` round-trips
    ///   cleanly and never wipes macro tweaks.
    /// - `LookTarget` routes strictly through `crates/core::apply_look_macro` and marks
    ///   `active_look.edited = true` once moved away from neutral.
    pub(crate) fn update_studio_macro_tx(
        &mut self,
        slot_idx: usize,
        action: MacroAction,
        val: f32,
        done: bool,
        tx: &mut Tx,
    ) {
        if slot_idx < self.studio.macro_values.len() {
            self.studio.macro_values[slot_idx] = val;
        }
        match action {
            MacroAction::LookIntensity => {
                if let Some(look) = self.studio.active_look_def.clone() {
                    let photo_key = self.studio_photo_key();
                    let saved_macros: Vec<(LookMacroTarget, f32)> = look
                        .macros
                        .iter()
                        .take(3)
                        .enumerate()
                        .map(|(i, m)| {
                            let clean = m.sanitized();
                            let v = self
                                .recipe
                                .active_look
                                .as_ref()
                                .and_then(|meta| {
                                    meta.macro_values
                                        .iter()
                                        .find(|(k, _)| {
                                            k == clean.target.cli_slug() || k == &clean.id
                                        })
                                        .map(|(_, mv)| *mv)
                                })
                                .unwrap_or_else(|| {
                                    self.studio
                                        .macro_values
                                        .get(i + 1)
                                        .copied()
                                        .unwrap_or(clean.default_value)
                                })
                                .clamp(clean.min, clean.max);
                            (clean.target, v)
                        })
                        .collect();
                    let was_edited = self.recipe.active_look.as_ref().is_some_and(|m| m.edited);
                    let preserved_seed = self.recipe.look_seed;
                    let seed_override = if preserved_seed != 0 {
                        SeedOverride::Locked(preserved_seed)
                    } else {
                        SeedOverride::UsePolicy
                    };
                    let base_recipe_opt = self.studio.look_base_recipe.clone();
                    let mut new_baseline = Vec::new();
                    self.update_slider_tx(done, tx, |r| {
                        // Detach heavy local masks & heal spots while evaluating the creative
                        // look delta so 120Hz drags never deep-clone RasterMask payloads.
                        let saved_layers = std::mem::take(&mut r.layers);
                        let saved_heal_spots = std::mem::take(&mut r.heal_spots);
                        let mut next = r.clone();
                        reset_creative_look(&mut next, base_recipe_opt.as_deref());
                        if apply_look_with_seed(
                            &mut next,
                            &look,
                            val,
                            Some(&photo_key),
                            true,
                            seed_override,
                        )
                        .is_ok()
                        {
                            new_baseline = next.creative_layers.clone();
                            for &(target, mval) in &saved_macros {
                                apply_look_macro(&mut next, &new_baseline, target, mval);
                            }
                            if let Some(ref mut meta) = next.active_look {
                                meta.edited = was_edited;
                            }
                            next.layers = saved_layers;
                            next.heal_spots = saved_heal_spots;
                            *r = next;
                        } else {
                            r.layers = saved_layers;
                            r.heal_spots = saved_heal_spots;
                        }
                    });
                    if !new_baseline.is_empty() || val <= 1e-4 {
                        self.studio.macro_base_layers = new_baseline;
                    }
                } else {
                    if self.studio.macro_base_layers.is_empty()
                        && !self.recipe.creative_layers.is_empty()
                    {
                        self.studio.macro_base_layers = self.recipe.creative_layers.clone();
                    }
                    let base = self.studio.macro_base_layers.clone();
                    self.update_slider_tx(done, tx, |r| {
                        for (idx, layer) in r.creative_layers.iter_mut().enumerate() {
                            if !matches!(layer.kind, CreativeLayerKind::BorderFrame { .. }) {
                                let b = base
                                    .iter()
                                    .find(|bl| bl.id == layer.id)
                                    .or_else(|| base.get(idx))
                                    .map_or(1.0, |bl| bl.opacity);
                                layer.opacity = (b * val).clamp(0.0, 1.0);
                            }
                        }
                        if let Some(ref mut meta) = r.active_look {
                            meta.intensity = val.clamp(0.0, 1.0);
                        }
                    });
                }
            }
            MacroAction::LookTarget(target) => {
                if self.studio.macro_base_layers.is_empty()
                    && !self.recipe.creative_layers.is_empty()
                {
                    self.studio.macro_base_layers = self.recipe.creative_layers.clone();
                }
                let base = self.studio.macro_base_layers.clone();
                self.update_slider_tx(done, tx, |r| {
                    apply_look_macro(r, &base, target, val);
                    if let Some(ref mut meta) = r.active_look
                        && (val - 1.0).abs() > 1e-3
                    {
                        meta.edited = true;
                    }
                });
            }
        }
    }

    /// Runs live perceptual image analysis (`analyze_linear_proxy`) + `suggest_looks_for_analysis`
    /// and surfaces recommendations inline at the top of the Looks gallery.
    pub fn suggest_looks_for_current_photo_tx(&mut self, tx: &mut Tx) {
        let analysis = analyze_linear_proxy(&self.image.histogram_proxy, &self.recipe, None);
        self.studio.suggestions = suggest_looks_for_analysis(&analysis);
        self.studio.look_gallery_open = true;
        self.status_message = Some(format!(
            "Suggested {} Looks for {} ({:.1} stops DR)",
            self.studio.suggestions.len(),
            analysis.tone.key,
            analysis.tone.dynamic_range_stops_p01_p99
        ));
        self.bump_all_ui_revs();
        self.sync_window_state(tx);
    }
}

/// Formats a snake_case stock or substrate DNA ID into clean Title Case (e.g. `Portra 400`, `Cotton Rag`).
fn pretty_dna_label(raw: &str) -> String {
    match raw.trim() {
        "portra_400" => "Portra 400".to_owned(),
        "cinestill_800t" => "CineStill 800T".to_owned(),
        "hp5_plus_400" => "HP5+ 400".to_owned(),
        "trix_400" => "Tri-X 400".to_owned(),
        "gold_200" => "Kodak Gold 200".to_owned(),
        "velvia_50" => "Velvia 50".to_owned(),
        "polaroid_sx70" => "Polaroid SX-70".to_owned(),
        "kodachrome_64" => "Kodachrome 64".to_owned(),
        "pro_400h" => "Pro 400H".to_owned(),
        "delta_3200" => "Delta 3200".to_owned(),
        "ortho_80_bw" => "Ortho 80 B&W".to_owned(),
        "superia_400" => "Superia 400".to_owned(),
        "cine_green_noir" => "Cine Green Noir".to_owned(),
        "warm_editorial_print" => "Editorial Print".to_owned(),
        "cotton_rag_fine_art" => "Cotton Rag".to_owned(),
        "high_iso_negative_base" => "High-ISO Negative".to_owned(),
        "silver_gelatin_baryta" => "Silver-Gelatin Baryta".to_owned(),
        "xerox_toner_zine" => "Xerox Zine".to_owned(),
        "fine_35mm_emulsion" => "Fine 35mm".to_owned(),
        "velvet_matte_haze" => "Velvet Matte".to_owned(),
        "handmade_mottled_pulp" => "Handmade Pulp".to_owned(),
        "archival_laid_roller" => "Archival Laid".to_owned(),
        "brushed_scanner_fiber" => "Brushed Fiber".to_owned(),
        "distressed_contact_sheet" => "Contact Sheet".to_owned(),
        "micro_ribbed_fleck" => "Micro-Ribbed Film".to_owned(),
        other => other
            .split(['_', '-'])
            .filter(|w| !w.is_empty())
            .map(|word| match word.to_ascii_lowercase().as_str() {
                "bw" => "B&W".to_owned(),
                "iso" => "ISO".to_owned(),
                "35mm" => "35mm".to_owned(),
                "800t" => "800T".to_owned(),
                "400h" => "400H".to_owned(),
                "sx70" => "SX-70".to_owned(),
                _ => {
                    let mut chars = word.chars();
                    match chars.next() {
                        Some(first) => {
                            let mut s = first.to_uppercase().to_string();
                            s.push_str(chars.as_str());
                            s
                        }
                        None => String::new(),
                    }
                }
            })
            .collect::<Vec<_>>()
            .join(" "),
    }
}

/// Formats a concise display name for a Look when paired in a `"Short A × Short B"` remix title
/// so long parent names never clip on the Active Look title line.
fn concise_look_short_name(full_name: &str) -> String {
    let trimmed = full_name.trim();
    match trimmed {
        "Portra 400 Cotton Print" => "Portra 400".to_owned(),
        "CineStill 800T Halation" => "CineStill 800T".to_owned(),
        "Ilford HP5 Baryta Print" | "HP5+ Silver Baryta" => "HP5+ Baryta".to_owned(),
        "Tri-X 400 Xerox Zine" | "Tri-X Xerox Zine" => "Tri-X 400".to_owned(),
        "Velvia 50 Slide Chrome" => "Velvia 50".to_owned(),
        "Classic Chrome Editorial" | "Classic Chrome Laid Print" => "Classic Chrome".to_owned(),
        "Dreamy Pro-Mist Pastel" | "Pro-Mist Pastel Astia" => "Pro-Mist Pastel".to_owned(),
        "Polaroid SX-70 Instant" => "Polaroid SX-70".to_owned(),
        "Prussian Blue Cyanotype" => "Cyanotype".to_owned(),
        "Risograph Duotone Print" | "Risograph 2-Ink Print" => "Risograph".to_owned(),
        "Expired Fog 35mm" | "Expired 1998 35mm Fog" => "Expired 35mm".to_owned(),
        "Bleached Cine Noir" => "Cine Noir".to_owned(),
        "Kodak Gold Sunburst" => "Kodak Gold".to_owned(),
        "Distressed Darkroom Print" | "Distressed Contact Print" => "Darkroom Print".to_owned(),
        _ => {
            let mut words = trimmed.split_whitespace();
            let w1 = words.next().unwrap_or("");
            let w2 = words.next();
            match w2 {
                Some(second) if w1.len() + 1 + second.len() <= 16 => format!("{w1} {second}"),
                _ => w1.to_owned(),
            }
        }
    }
}

/// Concise 1-word preview label for the collapsed `Fine-Tune ▸` disclosure row.
fn concise_macro_preview_label(label: &str) -> &str {
    match label {
        "Matte Finish" => "Matte",
        "Halation & Bloom" | "Halation / Glow" => "Halation",
        "Texture & Paper" => "Texture",
        "Analog Grain" | "High-ISO Grain" | "35mm Grain" | "Velvet Grain" | "Archival Grain"
        | "Emulsion Grain" | "Expired Grain" => "Grain",
        "Border Width" | "Rebate Width" | "Mount Width" | "Deckled Edge" => "Border",
        "Color Strength" | "Tungsten LUT" | "Tungsten Color" | "Chrome LUT" | "Chrome Color"
        | "Golden Print" | "Slide Punch" | "Ink Strength" | "Prussian Ink" => "Color",
        "Cotton Substrate" | "Laid Paper" | "Cotton Paper" | "Paper & Halftone" => "Paper",
        "Bloom & Leak" | "Instant Bloom" | "Pro-Mist Bloom" => "Bloom",
        "Noir Halation" => "Halation",
        "Matte Fade" | "Airy Matte" | "Fogged Matte" | "Silver Toe" | "Silver Matte"
        | "Ink Crush" => "Matte",
        other => other.split_whitespace().next().unwrap_or(other),
    }
}

/// Card 1 — Active Look Hero Card (Pinned Top in Studio Mode).
pub fn look_dna_card(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let w = active_card_inner_w();

    let is_edited = s.recipe.active_look.as_ref().is_some_and(|m| m.edited);

    let (title_str, subtitle_str, badge_label, is_modified) =
        if let Some(ref meta) = s.recipe.active_look {
            let family = s
                .studio
                .active_look_def
                .as_ref()
                .map(|l| l.dna.aesthetic_family.as_str())
                .filter(|f| !f.is_empty())
                .unwrap_or("Creative Look");

            let (title, lineage) = if !meta.remixed_from.is_empty() || meta.name.contains('×') {
                // Concise `"Short A × Short B"` title + full parent names on the subtitle.
                let (full_a, full_b) = if let Some((ref pa, ref pb)) = s.studio.remix_parents {
                    (pa.name.clone(), pb.name.clone())
                } else if let Some((a, b)) = meta.name.split_once('×') {
                    (a.trim().to_owned(), b.trim().to_owned())
                } else if meta.remixed_from.len() >= 2 {
                    let a_name = s
                        .resolve_studio_look_def(&meta.remixed_from[0])
                        .map(|l| l.name)
                        .unwrap_or_else(|| pretty_dna_label(&meta.remixed_from[0]));
                    let b_name = s
                        .resolve_studio_look_def(&meta.remixed_from[1])
                        .map(|l| l.name)
                        .unwrap_or_else(|| pretty_dna_label(&meta.remixed_from[1]));
                    (a_name, b_name)
                } else {
                    (meta.name.clone(), String::new())
                };
                let short_title = if full_b.is_empty() {
                    full_a.clone()
                } else {
                    format!(
                        "{} × {}",
                        concise_look_short_name(&full_a),
                        concise_look_short_name(&full_b)
                    )
                };
                let sub = if full_b.is_empty() {
                    format!("Remixed · {} layers", s.recipe.creative_layers.len())
                } else {
                    format!("{full_a} + {full_b}")
                };
                (short_title, sub)
            } else {
                let sub = if let Some(ref def) = s.studio.active_look_def {
                    match (def.dna.stock_id.as_deref(), def.dna.substrate_id.as_deref()) {
                        (Some(st), Some(sub)) => {
                            format!("{} · {}", pretty_dna_label(st), pretty_dna_label(sub))
                        }
                        (Some(st), None) => pretty_dna_label(st),
                        (None, Some(sub)) => pretty_dna_label(sub),
                        (None, None) => format!("{} layers", s.recipe.creative_layers.len()),
                    }
                } else {
                    format!("{} layers", s.recipe.creative_layers.len())
                };
                (meta.name.clone(), sub)
            };
            (title, lineage, family.to_owned(), true)
        } else if !s.recipe.creative_layers.is_empty() {
            (
                "Custom Analog Stack".to_owned(),
                format!(
                    "{} layer{}",
                    s.recipe.creative_layers.len(),
                    if s.recipe.creative_layers.len() == 1 {
                        ""
                    } else {
                        "s"
                    }
                ),
                "Custom".to_owned(),
                true,
            )
        } else {
            (
                "Neutral Raw".to_owned(),
                "Pick a Look below or add effect layers".to_owned(),
                "Base".to_owned(),
                false,
            )
        };

    let dna_tip = InfoTip {
        title: "Active Look",
        shortcut: Some("⌘1"),
        description: "Controls the active repeatable Look intensity and fine-tune macros. Use the … menu to remix Looks, roll a new analog texture variation, save as a .drlook.json, or reset.",
        cli_key: "dr look apply / remix / randomize  ·  MCP: darkrune_looks",
        tier: "Studio · Active Look",
    };

    // Calm hero header: Look Name + subtle Edited dot + info badge | subtle category tag + `…` menu
    let menu_open = s.studio.show_look_actions_menu;
    let mut title_cluster = row()
        .grow(1.0)
        .min_w(0.0)
        .items_center()
        .gap(space::XS)
        .child(
            text(title_str)
                .font(ty::brand_title(k))
                .color(theme.ink)
                .truncate_fade(),
        );
    if is_edited {
        title_cluster = title_cluster.child(
            el().size(size::MODIFIED_DOT, size::MODIFIED_DOT)
                .radius(radius::circle(size::MODIFIED_DOT))
                .fill(theme.accent)
                .mark(MARK_FLAT)
                .help("Look modified from preset defaults"),
        );
    }
    title_cluster = title_cluster.child(info_badge(
        k,
        dna_tip,
        s.hovered_info.is_some_and(|h| h.title == dna_tip.title),
    ));

    let overflow_btn = StudioIconButton::new(&ICON_MORE_HORIZONTAL, "Look actions")
        .key("btn-studio-look-menu")
        .variant(StudioButtonVariant::Ghost)
        .compact()
        .active(menu_open)
        .help("Remix, New Variation, Save as Look, Guide, or Reset")
        .on_press_tx(|s: &mut AppState, _tx| {
            s.studio.show_look_actions_menu = !s.studio.show_look_actions_menu;
            s.bump_inspector_rev();
        })
        .build(theme)
        .expanded(menu_open);

    let hero_header = col()
        .w_full()
        .gap(2.0)
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(space::XS)
                .child(title_cluster)
                .child(
                    row()
                        .items_center()
                        .gap(space::XS)
                        .child(
                            StudioBadge::new(badge_label)
                                .tone(StudioBadgeTone::Neutral)
                                .build(theme),
                        )
                        .child(overflow_btn),
                ),
        )
        .child(
            text(if is_edited {
                format!("{subtitle_str} · Edited")
            } else {
                subtitle_str
            })
            .font(ty::caption(k))
            .color(theme.ink_muted)
            .truncate_fade(),
        );

    let mut card = studio_card(theme, "card-look-dna")
        .gap(space::ROW_GAP)
        .child(hero_header);

    // Capture One-style `…` overflow action drawer (zero features removed)
    if menu_open {
        let menu_item = |key: &'static str,
                         label: String,
                         ic: &'static Icon,
                         help: &'static str,
                         danger: bool,
                         on_press: fn(&mut AppState, &mut Tx)| {
            let fg = if danger { theme.danger } else { theme.ink };
            let ic_col = if danger {
                theme.danger
            } else {
                theme.ink_muted
            };
            row()
                .key(key)
                .role("button")
                .label(label.clone())
                .help(help)
                .focusable(true)
                .cursor(Cursor::Default)
                .press_scale(0.99)
                .w_full()
                .h(size::PILL_COMPACT_H)
                .px(space::SM)
                .items_center()
                .gap(space::SM)
                .radius(theme.thumb_radius)
                .continuous_corners()
                .hover(if danger {
                    theme.danger_bg
                } else {
                    theme.recessed_hover
                })
                .mark(MARK_CONTROL)
                .child(icon(ic, size::ICON_SM).color(ic_col).a11y_hidden())
                .child(
                    text(label)
                        .font(ty::control_label(k))
                        .color(fg)
                        .truncate_fade(),
                )
                .on_press(on_press)
        };

        let variation_label = if s.recipe.look_seed != 0 {
            format!("New Variation · #{:04X}", s.recipe.look_seed & 0xFFFF)
        } else {
            "New Variation".to_owned()
        };

        let menu_drawer = col()
            .key("studio-look-actions-menu")
            .w_full()
            .padding(space::XS)
            .gap(2.0)
            .radius(theme.control_radius)
            .continuous_corners()
            .fill(theme.recessed_bg)
            .border(border::HAIRLINE, theme.border)
            .mark(MARK_FLAT)
            .child(menu_item(
                "btn-studio-remix",
                "Remix Look".to_owned(),
                &ICON_REMIX_BLEND,
                "50/50 blend active Look with a contrasting analog Look",
                false,
                |s, tx| {
                    s.studio.show_look_actions_menu = false;
                    s.remix_active_look_tx(tx);
                },
            ))
            .child(menu_item(
                "btn-studio-reroll",
                variation_label,
                &ICON_REROLL_SEED,
                "Reroll analog texture, grain, dust & light leak variation seed",
                false,
                |s, tx| {
                    s.reroll_look_seed_tx(tx);
                },
            ))
            .child(menu_item(
                "btn-studio-save-look",
                "Save as Look…".to_owned(),
                &ICON_SAVE_LOOK,
                "Save repeatable .drlook.json to user Looks directory",
                false,
                |s, tx| {
                    s.studio.show_look_actions_menu = false;
                    s.studio.save_look_open = true;
                    if s.studio.save_look_name_edit.text.trim().is_empty() {
                        let suggested = s
                            .recipe
                            .active_look
                            .as_ref()
                            .map(|m| format!("{} Custom", m.name))
                            .unwrap_or_else(|| "My Analog Look".to_owned());
                        s.studio.save_look_name_edit = TextEdit::new(&suggested);
                    }
                    s.studio.save_look_name_edit.focused = true;
                    tx.focus("studio-save-look-input", false);
                    s.bump_inspector_rev();
                },
            ))
            .child(menu_item(
                "btn-studio-open-guide",
                "Film & Paper Guide".to_owned(),
                &ICON_GUIDE_BOOK,
                "Open Film Stocks, Paper Substrates, and Darkroom Rules",
                false,
                |s, _tx| {
                    s.studio.show_look_actions_menu = false;
                    s.studio.look_gallery_open = true;
                    s.studio.knowledge_open = true;
                    s.bump_inspector_rev();
                },
            ))
            .child(studio_hairline(theme))
            .child(menu_item(
                "btn-studio-reset",
                "Reset Look".to_owned(),
                &icons::CLOSE,
                "Clear creative stack & active Look back to Neutral Raw",
                is_modified,
                |s, tx| {
                    s.studio.show_look_actions_menu = false;
                    s.reset_studio_look_tx(tx);
                },
            ));

        card = card.child(menu_drawer);
    }

    // Inline Save Look name drawer
    if s.studio.save_look_open {
        let save_row = row()
            .key("studio-save-look-row")
            .w_full()
            .items_center()
            .gap(space::XS)
            .child(
                el().grow(1.0).min_w(0.0).child(
                    studio_text_field_compact(theme, "studio-save-look-field").child(
                        text_input(&s.studio.save_look_name_edit, ty::control_label(k))
                            .key("studio-save-look-input")
                            .role("textbox")
                            .label("Look name")
                            .single_line()
                            .truncate_fade()
                            .grow(1.0)
                            .shrink()
                            .min_w(0.0)
                            .color(theme.ink)
                            .placeholder("Look name…", theme.ink_faint)
                            .caret(theme.ink, theme.accent_ring)
                            .on_edit(|s: &mut AppState| &mut s.studio.save_look_name_edit)
                            .on_input_key(|s: &mut AppState, ev: &KeyEvent, tx| match ev.key {
                                Key::Enter => {
                                    let name = s.studio.save_look_name_edit.text.clone();
                                    s.save_current_look_tx(Some(&name), tx);
                                    true
                                }
                                _ => false,
                            }),
                    ),
                ),
            )
            .child(
                StudioButton::new("Save")
                    .key("btn-studio-save-confirm")
                    .variant(StudioButtonVariant::PrimaryCta)
                    .compact(true)
                    .on_press_tx(|s: &mut AppState, tx| {
                        let name = s.studio.save_look_name_edit.text.clone();
                        s.save_current_look_tx(Some(&name), tx);
                    })
                    .build(theme),
            );
        card = card.child(save_row);
    }

    // Tier 0: 1 Master `Intensity` slider + Tier 1 `Fine-Tune ▸` disclosure for characteristic macros
    let mut slots = resolve_macro_slots(s).into_iter();
    if let Some(master) = slots.next() {
        let action = master.action;
        let fmt = format_macro_value(&master);
        let intensity_slider = StudioSlider::new(
            format!("studio-macro-0-{}", master.id),
            master.label,
            master.value,
            master.min..=master.max,
            fmt,
        )
        .reset_val(master.default_val)
        .unipolar(true)
        .width(w)
        .capsule_height(size::CAPSULE_SLIDER_H)
        .coalesce_recipe_undo(true)
        .on_change(move |s: &mut AppState, v, done, tx| {
            s.update_studio_macro_tx(0, action, v, done, tx);
        })
        .build(theme);
        card = card.child(intensity_slider);
    }

    let fine_slots: Vec<ResolvedMacroSlot> = slots.collect();
    if !fine_slots.is_empty() {
        let modified_macros = fine_slots
            .iter()
            .filter(|slot| (slot.value - slot.default_val).abs() > 0.015)
            .count();
        let preview_names = fine_slots
            .iter()
            .map(|slot| concise_macro_preview_label(&slot.label))
            .collect::<Vec<_>>()
            .join(" · ");

        let fine_open = s.studio.show_look_macros;
        let chev = icon(&icons::CHEVRON_RIGHT, size::ICON_XS)
            .color(theme.ink_muted)
            .icon_rotation(if fine_open { FRAC_PI_2 } else { 0.0 })
            .motion(Spring::new(0.20, 0.06))
            .a11y_hidden();

        let right_meta = if modified_macros > 0 {
            row()
                .items_center()
                .gap(space::XS)
                .px(space::SM)
                .h(18.0)
                .radius(radius::circle(18.0))
                .fill(theme.accent_soft)
                .border(border::HAIRLINE, theme.accent.alpha(0.32))
                .mark(MARK_FLAT)
                .child(
                    el().size(size::MODIFIED_DOT, size::MODIFIED_DOT)
                        .radius(radius::circle(size::MODIFIED_DOT))
                        .fill(theme.accent)
                        .mark(MARK_FLAT)
                        .a11y_hidden(),
                )
                .child(
                    text(format!("{modified_macros}"))
                        .font(ty::badge_label(k))
                        .color(theme.accent),
                )
        } else {
            row().items_center().child(
                text(preview_names)
                    .font(ty::caption(k))
                    .color(theme.ink_faint)
                    .truncate_fade(),
            )
        };

        let emphasized = fine_open || modified_macros > 0;
        let fine_toggle_base = row()
            .key("studio-fine-tune-toggle")
            .role("button")
            .label("Toggle Fine-Tune")
            .expanded(fine_open)
            .focusable(true)
            .press_scale(0.99)
            .w_full()
            .h(30.0)
            .px(space::LG)
            .items_center()
            .justify_between()
            .gap(space::SM)
            .hover(theme.recessed_hover)
            .child(
                row().items_center().gap(space::SM).child(chev).child(
                    text("Fine-Tune")
                        .font(if emphasized {
                            ty::control_label_medium(k)
                        } else {
                            ty::control_label(k)
                        })
                        .color(if emphasized {
                            theme.ink
                        } else {
                            theme.ink_muted
                        }),
                ),
            )
            .child(right_meta)
            .on_press(|s: &mut AppState, tx: &mut rune::Tx| {
                if s.appearance.haptics {
                    tx.haptic(Haptic::Selection);
                }
                s.studio.show_look_macros = !s.studio.show_look_macros;
                s.bump_inspector_rev();
            });

        card = card.child(
            theme
                .apply_recessed_field(fine_toggle_base)
                .mark(MARK_CONTROL),
        );

        if fine_open {
            let mut macro_col = col().key("studio-dna-macros").w_full().gap(space::ROW_GAP);
            for (offset, slot) in fine_slots.into_iter().enumerate() {
                let idx = offset + 1;
                let action = slot.action;
                let fmt = format_macro_value(&slot);
                let slider = StudioSlider::new(
                    format!("studio-macro-{idx}-{}", slot.id),
                    slot.label,
                    slot.value,
                    slot.min..=slot.max,
                    fmt,
                )
                .reset_val(slot.default_val)
                .unipolar(true)
                .width(w)
                .capsule_height(size::CAPSULE_SLIDER_H)
                .coalesce_recipe_undo(true)
                .on_change(move |s: &mut AppState, v, done, tx| {
                    s.update_studio_macro_tx(idx, action, v, done, tx);
                })
                .build(theme);
                macro_col = macro_col.child(slider);
            }
            card = card.child(macro_col);
        }
    }

    card
}

/// Card 4 — `QUICK TUNE` (Collapsed Default in Studio Mode).
/// Reads all 4 bounds strictly from `find_scalar_param(...)` per `docs/ENGINEERING_GUIDELINES.md` §1.
pub fn quick_tune_card(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let w = active_card_inner_w();

    let exp_spec = find_scalar_param("exposure").expect("exposure in SCALAR_PARAMS");
    let temp_spec = find_scalar_param("temperature").expect("temperature in SCALAR_PARAMS");
    let cont_spec = find_scalar_param("contrast").expect("contrast in SCALAR_PARAMS");
    let sat_spec = find_scalar_param("saturation").expect("saturation in SCALAR_PARAMS");

    let exp_val = (exp_spec.get)(&s.recipe);
    let temp_val = (temp_spec.get)(&s.recipe);
    let cont_val = (cont_spec.get)(&s.recipe);
    let sat_val = (sat_spec.get)(&s.recipe);

    let modified = (exp_val - exp_spec.default).abs() > 0.005
        || (temp_val - temp_spec.default).abs() > 0.005
        || (cont_val - cont_spec.default).abs() > 0.005
        || (sat_val - sat_spec.default).abs() > 0.005;

    let qt_tip = InfoTip {
        title: "Quick Tune",
        shortcut: Some("⌘2"),
        description: "Essential pre-conditioning adjustments (Exposure, Temperature, Contrast, Saturation) using the same Develop recipe parameters. Switch to Develop (⌘2) for curves, color wheels, masks, and lens tools.",
        cli_key: "dr edit --set exposure=0.2 temperature=0.1",
        tier: "Studio · Pre-Condition",
    };

    let kelvin = temperature_to_kelvin(temp_val);
    let body = col()
        .w_full()
        .gap(space::ROW_GAP)
        .child(
            StudioSlider::new(
                "studio-qt-exposure",
                "Exposure",
                exp_val,
                exp_spec.min..=exp_spec.max,
                format!("{exp_val:+.2} EV"),
            )
            .reset_val(exp_spec.default)
            .width(w)
            .capsule_height(size::CAPSULE_SLIDER_H)
            .coalesce_recipe_undo(true)
            .on_change(|s: &mut AppState, v, done, tx| {
                s.update_slider_tx(done, tx, |r| r.exposure = v);
            })
            .build(theme),
        )
        .child(
            StudioSlider::new(
                "studio-qt-temperature",
                "Temperature",
                temp_val,
                temp_spec.min..=temp_spec.max,
                format!("{kelvin} K"),
            )
            .reset_val(temp_spec.default)
            .width(w)
            .capsule_height(size::CAPSULE_SLIDER_H)
            .coalesce_recipe_undo(true)
            .on_change(|s: &mut AppState, v, done, tx| {
                s.update_slider_tx(done, tx, |r| {
                    r.wb_preset = darkrune_core::WbPreset::Custom;
                    r.temperature = v;
                });
            })
            .build(theme),
        )
        .child(
            StudioSlider::new(
                "studio-qt-contrast",
                "Contrast",
                cont_val,
                cont_spec.min..=cont_spec.max,
                format!("{:+.0}", cont_val * 100.0),
            )
            .reset_val(cont_spec.default)
            .width(w)
            .capsule_height(size::CAPSULE_SLIDER_H)
            .coalesce_recipe_undo(true)
            .on_change(|s: &mut AppState, v, done, tx| {
                s.update_slider_tx(done, tx, |r| r.contrast = v);
            })
            .build(theme),
        )
        .child(
            StudioSlider::new(
                "studio-qt-saturation",
                "Saturation",
                sat_val,
                sat_spec.min..=sat_spec.max,
                format!("{:+.0}", sat_val * 100.0),
            )
            .reset_val(sat_spec.default)
            .width(w)
            .capsule_height(size::CAPSULE_SLIDER_H)
            .coalesce_recipe_undo(true)
            .on_change(|s: &mut AppState, v, done, tx| {
                s.update_slider_tx(done, tx, |r| r.saturation = v);
            })
            .build(theme),
        )
        .child(
            StudioButton::new("Open Full Develop ▸")
                .key("btn-studio-open-develop")
                .variant(StudioButtonVariant::Secondary)
                .full_width(true)
                .help("Switch to Precision Develop mode with all 7 darkroom tabs (⌘2)")
                .on_press_tx(|s: &mut AppState, tx| {
                    s.set_workspace_mode_tx(WorkspaceMode::Develop, tx);
                })
                .build(theme),
        );

    let header_action = Some(
        row()
            .key("btn-qt-develop-jump")
            .role("button")
            .label("Open Full Develop")
            .help("Switch to Precision Develop mode (⌘2)")
            .cursor(Cursor::Default)
            .px(space::SM)
            .h(22.0)
            .center()
            .radius(theme.pill_radius)
            .continuous_corners()
            .hover(theme.recessed_hover)
            .mark(MARK_CONTROL)
            .child(
                text("Open Full Develop ▸")
                    .font(ty::button_compact(k))
                    .color(theme.accent),
            )
            .on_press(|s: &mut AppState, tx: &mut rune::Tx| {
                if s.appearance.haptics {
                    tx.haptic(Haptic::Selection);
                }
                s.set_workspace_mode_tx(WorkspaceMode::Develop, tx);
            }),
    );

    collapsible_studio_card(
        theme,
        "card-quick-tune",
        "Quick Tune",
        s.studio.quick_tune_open,
        modified,
        |s: &mut AppState| {
            let next = !s.studio.quick_tune_open;
            s.studio.quick_tune_open = next;
            if next {
                s.studio.creative_stack_open = false;
            }
            s.bump_inspector_rev();
        },
        Some(info_badge(
            k,
            qt_tip,
            s.hovered_info.is_some_and(|h| h.title == qt_tip.title),
        )),
        header_action,
        body,
    )
}

/// Helper to build a tiny color swatch dot used in Look DNA chips & tint pickers.
pub fn tiny_swatch_dot(theme: &StudioTheme, rgb: [f32; 3], diameter: f32) -> El {
    el().size(diameter, diameter)
        .radius(radius::circle(diameter))
        .fill(tokens::srgb(rgb[0], rgb[1], rgb[2]))
        .border(border::HAIRLINE, theme.border_strong)
        .mark(MARK_FLAT)
        .a11y_hidden()
}

/// Compact pill button helper for inline Studio mode selectors.
pub fn studio_chip(
    k: &Kit,
    theme: &StudioTheme,
    key: impl Into<String>,
    label: impl Into<String>,
    active: bool,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let lbl = label.into();
    row()
        .key(Into::<String>::into(key))
        .role("button")
        .label(lbl.clone())
        .checked(active)
        .cursor(Cursor::Default)
        .focusable(true)
        .press_scale(0.97)
        .h(24.0)
        .px(space::MD)
        .center()
        .radius(theme.pill_radius)
        .continuous_corners()
        .fill(if active {
            theme.accent_soft
        } else {
            theme.recessed_bg
        })
        .hover(if active {
            theme.accent.alpha(0.22)
        } else {
            theme.recessed_hover
        })
        .border(
            border::HAIRLINE,
            if active {
                theme.accent.alpha(0.42)
            } else {
                theme.border
            },
        )
        .mark(if active { MARK_PILL } else { MARK_CONTROL })
        .child(
            text(lbl)
                .font(if active {
                    ty::button_compact(k)
                } else {
                    ty::button_compact_rest(k)
                })
                .color(if active {
                    theme.accent
                } else {
                    theme.ink_muted
                })
                .truncate_fade(),
        )
        .on_press(on_press)
}

/// Tiny icon-only action button for layer rows (`↑`, `↓`, `Reroll`, `Eye`, `×`).
pub fn layer_row_icon_btn(
    theme: &StudioTheme,
    key: impl Into<String>,
    ic: &'static Icon,
    label: &'static str,
    fg: Color,
    disabled: bool,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let mut btn = row()
        .key(Into::<String>::into(key))
        .role("button")
        .label(label)
        .help(label)
        .cursor(if disabled {
            Cursor::NotAllowed
        } else {
            Cursor::Default
        })
        .size(18.0, 18.0)
        .center()
        .radius(theme.thumb_radius)
        .continuous_corners()
        .mark(MARK_CONTROL)
        .child(
            icon(ic, size::ICON_XS)
                .color(if disabled {
                    theme.ink_faint.alpha(0.35)
                } else {
                    fg
                })
                .a11y_hidden(),
        );
    if !disabled {
        btn = btn
            .focusable(true)
            .press_scale(0.94)
            .hover(theme.recessed_hover)
            .on_press(on_press);
    }
    btn
}
