//! Creativity-First Studio Mode: `StudioUiState`, Look DNA pinned card, Quick Tune
//! pre-conditioning card, and unified `AppState` mutations for Looks, Macros, Remixing,
//! deterministic seed rerolling, and Creative Stack editing.
//!
//! Every recipe mutation pushes to unified `⌘Z` undo history and routes through
//! `AppState::sync_window_state(tx)` so GUI ↔ CLI ↔ MCP stay 1:1.

use std::collections::hash_map::DefaultHasher;
use std::hash::Hash;

use rune::{Color, Cursor, El, Haptic, Icon, TextEdit, Tx, col, el, icon, row, text};
use rune_editor_core::{
    CreativeLayer, CreativeLayerKind, CreativeLayerOp, CreativeLook, DevelopRecipe,
    LookMacroTarget, LookSuggestion, TextureDescriptor, VariationMode, analyze_linear_proxy,
    apply_creative_ops, apply_look_to_recipe, builtin_looks, default_textures_dir,
    extract_look_from_recipe, find_scalar_param, list_user_looks, list_user_textures_in_dir,
    randomize_look_variation, remix_looks, sanitize_look_slug, save_user_look,
    suggest_looks_for_analysis, temperature_to_kelvin,
};
use rune_kit::{Kit, TextInput};
use rune_theme_opencode::icons;

use crate::state::{AppState, InfoTip, ToastTone, WorkspaceMode};
use crate::tokens::{self, border, radius, size, space, ty};
use crate::ui::{
    StudioBadge, StudioBadgeTone, StudioButton, StudioButtonVariant, StudioSlider, StudioTheme,
    collapsible_studio_card, studio_card, studio_hairline,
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
    pub active_look_def: Option<CreativeLook>,
    /// Live macro slider values: `[slot0, slot1, slot2, slot3]`.
    pub macro_values: [f32; 4],
    /// Baseline creative layers captured when a Look is applied so macros scale cleanly
    /// without destructive drift.
    pub macro_base_layers: Vec<CreativeLayer>,
    pub last_remix_index: usize,
    pub reroll_counter: u64,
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
            creative_stack_open: true,
            look_gallery_open: true,
            quick_tune_open: false,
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
            macro_values: [1.0, 1.0, 0.5, 0.0],
            macro_base_layers: Vec::new(),
            last_remix_index: 0,
            reroll_counter: 1,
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
        for v in self.macro_values {
            v.to_bits().hash(h);
        }
        self.reroll_counter.hash(h);
    }
}

/// Resolves the currently selected creative layer index, falling back to the first layer.
pub fn selected_creative_layer_index(s: &AppState) -> Option<usize> {
    if s.recipe.creative_layers.is_empty() {
        return None;
    }
    if let Some(ref sel_id) = s.studio.selected_creative_layer_id
        && let Some(idx) = s
            .recipe
            .creative_layers
            .iter()
            .position(|l| l.id == *sel_id)
    {
        return Some(idx);
    }
    Some(0)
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
enum MacroAction {
    LookIntensity,
    LookTarget(LookMacroTarget),
    FallbackAtmosphere,
    FallbackWarmth,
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
            label: "Look Intensity".to_owned(),
            min: 0.0,
            max: 1.0,
            default_val: 1.0,
            value: intensity.clamp(0.0, 1.0),
            action: MacroAction::LookIntensity,
        });
        for (i, m) in look.macros.iter().take(3).enumerate() {
            let slot_idx = i + 1;
            let val = s
                .studio
                .macro_values
                .get(slot_idx)
                .copied()
                .unwrap_or(m.default_value)
                .clamp(m.min, m.max);
            slots.push(ResolvedMacroSlot {
                id: m.id.clone(),
                label: m.label.clone(),
                min: m.min,
                max: m.max,
                default_val: m.default_value,
                value: val,
                action: MacroAction::LookTarget(m.target),
            });
        }
        return slots;
    }

    // Fallback macros when crafting a custom analog stack or starting from Neutral Raw.
    let intensity = s
        .recipe
        .active_look
        .as_ref()
        .map_or(s.studio.macro_values[0], |m| m.intensity);
    vec![
        ResolvedMacroSlot {
            id: "fallback_intensity".to_owned(),
            label: "Look Intensity".to_owned(),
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
            value: s.studio.macro_values[1].clamp(0.0, 1.5),
            action: MacroAction::LookTarget(LookMacroTarget::TextureStrength),
        },
        ResolvedMacroSlot {
            id: "fallback_atmosphere".to_owned(),
            label: "Atmosphere / Glow".to_owned(),
            min: 0.0,
            max: 1.5,
            default_val: 0.5,
            value: s.studio.macro_values[2].clamp(0.0, 1.5),
            action: MacroAction::FallbackAtmosphere,
        },
        ResolvedMacroSlot {
            id: "fallback_warmth".to_owned(),
            label: "Film Warmth".to_owned(),
            min: -0.5,
            max: 0.5,
            default_val: 0.0,
            value: s.recipe.temperature.clamp(-0.5, 0.5),
            action: MacroAction::FallbackWarmth,
        },
    ]
}

fn format_macro_value(slot: &ResolvedMacroSlot) -> String {
    match slot.action {
        MacroAction::FallbackWarmth => {
            let pct = (slot.value * 100.0).round() as i32;
            format!("{pct:+}%")
        }
        MacroAction::LookIntensity => format!("{:.0}%", slot.value * 100.0),
        _ => format!("{:.0}%", slot.value * 100.0),
    }
}

fn scale_layers_for_target(
    layers: &mut [CreativeLayer],
    baseline: &[CreativeLayer],
    target: LookMacroTarget,
    scale: f32,
) {
    for (idx, layer) in layers.iter_mut().enumerate() {
        let base_layer = baseline
            .iter()
            .find(|b| b.id == layer.id)
            .or_else(|| baseline.get(idx));
        match target {
            LookMacroTarget::TextureStrength => match &mut layer.kind {
                CreativeLayerKind::TextureStack { .. } => {
                    let base_op = base_layer.map_or(0.55, |b| b.opacity);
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
                _ => {}
            },
            LookMacroTarget::MatteLift => match &mut layer.kind {
                CreativeLayerKind::TonalHeadroom { shadow_lift, .. } => {
                    let base_lift = match base_layer.map(|b| &b.kind) {
                        Some(CreativeLayerKind::TonalHeadroom {
                            shadow_lift: bs, ..
                        }) => *bs,
                        _ => 0.22,
                    };
                    *shadow_lift = (base_lift * scale).clamp(0.0, 1.0);
                }
                CreativeLayerKind::FilmLut {
                    shadow_toe_crush,
                    matte_white_cap,
                    ..
                } => {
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
                _ => {}
            },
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
                    let base_op = base_layer.map_or(0.8, |b| b.opacity);
                    layer.opacity = (base_op * scale).clamp(0.0, 1.0);
                }
            }
        }
    }
}

impl AppState {
    fn studio_photo_key(&self) -> String {
        self.image
            .source_path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.image.display_name.clone())
    }

    /// Applies a [`CreativeLook`] cleanly to `self.recipe`, updating Studio macro baseline,
    /// undo history, histogram, and live MCP sync.
    pub fn apply_creative_look_tx(&mut self, look: &CreativeLook, intensity: f32, tx: &mut Tx) {
        let photo_key = self.studio_photo_key();
        let mut next = self.recipe.clone();
        if let Err(err) = apply_look_to_recipe(&mut next, look, intensity, Some(&photo_key), false)
        {
            self.push_toast(
                "Look Apply Failed",
                Some(err.to_string()),
                ToastTone::Error,
                None,
            );
            return;
        }
        self.studio.active_look_def = Some(look.sanitized());
        self.studio.macro_base_layers = next.creative_layers.clone();
        self.studio.macro_values[0] = intensity.clamp(0.0, 1.0);
        for (i, m) in look.macros.iter().take(3).enumerate() {
            self.studio.macro_values[i + 1] = m.default_value;
        }
        self.studio.selected_creative_layer_id = next.creative_layers.first().map(|l| l.id.clone());
        self.studio.blend_mode_picker_layer_id = None;
        self.studio.texture_picker_open = false;
        self.studio.add_layer_picker_open = false;
        self.commit_recipe_change(next, format!("Look: {}", look.name));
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

        let mut base = self.studio.active_look_def.clone().unwrap_or_else(|| {
            extract_look_from_recipe("custom_stack", "Custom Analog Stack", "", &self.recipe)
                .unwrap_or_else(|_| builtin_looks()[0].clone())
        });
        base.creative_layers = self.recipe.creative_layers.clone();

        let varied = randomize_look_variation(&base, VariationMode::SeedOnly, seed_in);
        let mut next = self.recipe.clone();
        next.look_seed = match varied.seed_policy {
            rune_editor_core::SeedPolicy::Locked { seed } => seed,
            rune_editor_core::SeedPolicy::PerPhotoDeterministic { salt } => salt,
        };
        next.creative_layers = varied.creative_layers.clone();
        self.studio.macro_base_layers = next.creative_layers.clone();
        if let Some(ref mut def) = self.studio.active_look_def {
            def.seed_policy = varied.seed_policy;
            def.creative_layers = varied.creative_layers;
        }
        let short_hex = format!("{:04X}", next.look_seed & 0xFFFF);
        self.commit_recipe_change(next, format!("Rerolled Analog Seed #{short_hex}"));
        self.bump_all_ui_revs();
        self.sync_window_state(tx);
    }

    /// 50/50 remixes the current Look / creative stack with `other` using `remix_looks`.
    pub fn remix_with_look_tx(&mut self, other: &CreativeLook, tx: &mut Tx) {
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
        let mut current = self.studio.active_look_def.clone().unwrap_or_else(|| {
            extract_look_from_recipe(current_id, current_name, "", &self.recipe)
                .unwrap_or_else(|_| builtin_looks()[0].clone())
        });
        current.creative_layers = self.recipe.creative_layers.clone();

        let remixed = if self.recipe.creative_layers.is_empty() && self.recipe.active_look.is_none()
        {
            // Remixing from neutral pairs the chosen Look with Portra 400 Cotton Print.
            let builtins = builtin_looks();
            let partner = builtins
                .iter()
                .find(|l| l.id != other.id)
                .unwrap_or(&builtins[0]);
            remix_looks(partner, other, 0.5, None, None)
        } else {
            remix_looks(&current, other, 0.5, None, None)
        };

        self.apply_creative_look_tx(&remixed, 1.0, tx);
        self.status_message = Some(format!("Remixed 50/50 · {}", remixed.name));
        self.sync_window_state(tx);
    }

    /// Remixes the active Look 50/50 with the next contrasting built-in Look.
    pub fn remix_active_look_tx(&mut self, tx: &mut Tx) {
        let builtins = builtin_looks();
        if builtins.is_empty() {
            return;
        }
        let active_id = self.recipe.active_look.as_ref().map(|m| m.id.as_str());
        for step in 1..=builtins.len() {
            let idx = (self.studio.last_remix_index + step) % builtins.len();
            if active_id != Some(builtins[idx].id.as_str()) {
                self.studio.last_remix_index = idx;
                let chosen = builtins[idx].clone();
                self.remix_with_look_tx(&chosen, tx);
                return;
            }
        }
        let chosen = builtins[0].clone();
        self.remix_with_look_tx(&chosen, tx);
    }

    /// Atomically saves the current Studio recipe + creative stack as a repeatable `.rlook.json`.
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

        let slug = sanitize_look_slug(&typed)
            .unwrap_or_else(|_| format!("studio_look_{}", self.studio.user_looks.len() + 1));

        let Ok(mut look) = extract_look_from_recipe(
            &slug,
            &typed,
            "Saved from Rune Darkroom Studio",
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
            self.studio.user_looks.retain(|l| l.id != look.id);
            self.studio.user_looks.push(look.clone());
        }

        self.studio.save_look_open = false;
        self.studio.save_look_name_edit = TextEdit::new("");
        self.studio.active_look_def = Some(look.clone());
        self.recipe.active_look = Some(rune_editor_core::ActiveLookMeta {
            id: look.id.clone(),
            name: look.name.clone(),
            intensity: 1.0,
            remixed_from: look.dna.parent_looks.clone(),
        });
        self.status_message = Some(format!("Saved Look · {}.rlook.json", look.id));
        self.push_toast(
            format!("Saved Look \"{}\"", look.name),
            Some(format!("{}.rlook.json", look.id)),
            ToastTone::Success,
            None,
        );
        self.bump_all_ui_revs();
        self.sync_window_state(tx);
    }

    /// Clears the active creative stack & look back to Neutral Raw (preserving crop/geometry).
    pub fn reset_studio_look_tx(&mut self, tx: &mut Tx) {
        let mut next = DevelopRecipe {
            geometry: self.recipe.geometry,
            ..DevelopRecipe::default()
        };
        next.creative_layers.clear();
        next.active_look = None;
        next.look_seed = 0;

        self.studio.active_look_def = None;
        self.studio.macro_base_layers.clear();
        self.studio.macro_values = [1.0, 1.0, 0.5, 0.0];
        self.studio.selected_creative_layer_id = None;
        self.studio.blend_mode_picker_layer_id = None;
        self.studio.texture_picker_open = false;
        self.studio.add_layer_picker_open = false;
        self.studio.save_look_open = false;

        self.commit_recipe_change(next, "Studio Reset · Neutral Raw");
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
        self.studio.macro_base_layers = next.creative_layers.clone();
        if let Some(ref sel) = self.studio.selected_creative_layer_id
            && !next.creative_layers.iter().any(|l| l.id == *sel)
        {
            self.studio.selected_creative_layer_id =
                next.creative_layers.first().map(|l| l.id.clone());
        } else if self.studio.selected_creative_layer_id.is_none() {
            self.studio.selected_creative_layer_id =
                next.creative_layers.first().map(|l| l.id.clone());
        }
        self.commit_recipe_change(next, status);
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
            }
        });
        if done {
            self.studio.macro_base_layers = self.recipe.creative_layers.clone();
        }
    }

    /// Updates a Studio Look DNA macro capsule smoothly (with coalesced undo on release).
    fn update_studio_macro_tx(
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
                    self.update_slider_tx(done, tx, |r| {
                        let _ = apply_look_to_recipe(r, &look, val, Some(&photo_key), false);
                    });
                    if done {
                        self.studio.macro_base_layers = self.recipe.creative_layers.clone();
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
                    scale_layers_for_target(&mut r.creative_layers, &base, target, val);
                });
            }
            MacroAction::FallbackAtmosphere => {
                let base = self.studio.macro_base_layers.clone();
                self.update_slider_tx(done, tx, |r| {
                    let has_optics = r.creative_layers.iter().any(|l| {
                        matches!(
                            l.kind,
                            CreativeLayerKind::Halation { .. } | CreativeLayerKind::Bloom { .. }
                        )
                    });
                    if has_optics {
                        scale_layers_for_target(
                            &mut r.creative_layers,
                            &base,
                            LookMacroTarget::HalationBloom,
                            val,
                        );
                    } else {
                        // Gentle clarity/bloom softening when no optical layer is present yet
                        r.clarity = ((0.5 - val) * 0.4).clamp(-0.6, 0.4);
                    }
                });
            }
            MacroAction::FallbackWarmth => {
                self.update_slider_tx(done, tx, |r| {
                    r.temperature = val.clamp(-1.0, 1.0);
                });
            }
        }
    }

    /// Runs live perceptual image analysis (`analyze_linear_proxy`) + `suggest_looks_for_analysis`
    /// and opens the Creative Knowledge recommendations panel.
    pub fn suggest_looks_for_current_photo_tx(&mut self, tx: &mut Tx) {
        let analysis = analyze_linear_proxy(&self.image.histogram_proxy, &self.recipe, None);
        self.studio.suggestions = suggest_looks_for_analysis(&analysis);
        self.studio.knowledge_open = true;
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

/// Card 1 — `LOOK DNA` (Pinned Top in Studio Mode).
pub fn look_dna_card(s: &AppState, k: &Kit) -> El {
    let theme = tokens::active_theme();
    let w = active_card_inner_w();

    let (title_str, subtitle_str, badge_label, is_modified) =
        if let Some(ref meta) = s.recipe.active_look {
            let family = s
                .studio
                .active_look_def
                .as_ref()
                .map(|l| l.dna.aesthetic_family.as_str())
                .filter(|f| !f.is_empty())
                .unwrap_or("Creative Look");
            let lineage = if !meta.remixed_from.is_empty() {
                format!("Remixed · {} layers", s.recipe.creative_layers.len())
            } else if let Some(ref def) = s.studio.active_look_def {
                match (def.dna.stock_id.as_deref(), def.dna.substrate_id.as_deref()) {
                    (Some(st), Some(sub)) => {
                        format!("{} · {}", st.replace('_', " "), sub.replace('_', " "))
                    }
                    (Some(st), None) => st.replace('_', " "),
                    (None, Some(sub)) => sub.replace('_', " "),
                    (None, None) => format!("{} layers", s.recipe.creative_layers.len()),
                }
            } else {
                format!("{} layers", s.recipe.creative_layers.len())
            };
            (meta.name.clone(), lineage, family.to_owned(), true)
        } else if !s.recipe.creative_layers.is_empty() {
            (
                "Custom Analog Stack".to_owned(),
                format!(
                    "{} layer{} · Seed #{:04X}",
                    s.recipe.creative_layers.len(),
                    if s.recipe.creative_layers.len() == 1 {
                        ""
                    } else {
                        "s"
                    },
                    s.recipe.look_seed & 0xFFFF
                ),
                "Custom".to_owned(),
                true,
            )
        } else {
            (
                "Neutral Raw".to_owned(),
                "Pick a Look below or add analog layers".to_owned(),
                "Base".to_owned(),
                false,
            )
        };

    let dna_tip = InfoTip {
        title: "Look DNA & Macros",
        shortcut: Some("⌘1"),
        description: "Displays the active Creative Look lineage, deterministic seed reroll, 50/50 look remixing, atomic .rlook.json saving, and tactile macro controls.",
        cli_key: "rd look apply / remix / randomize  ·  MCP: rune_looks",
        tier: "Studio · Pinned",
    };

    let header_row = row()
        .w_full()
        .items_center()
        .justify_between()
        .gap(space::SM)
        .child(
            row()
                .items_center()
                .gap(space::SM)
                .child(
                    icon(&ICON_STUDIO_SPARK, size::ICON_SM)
                        .color(if is_modified {
                            theme.accent
                        } else {
                            theme.ink_muted
                        })
                        .a11y_hidden(),
                )
                .child(
                    text("LOOK DNA")
                        .font(ty::section_header(k))
                        .color(if is_modified {
                            theme.ink
                        } else {
                            theme.ink_muted
                        }),
                )
                .child(info_badge(
                    k,
                    dna_tip,
                    s.hovered_info.is_some_and(|h| h.title == dna_tip.title),
                )),
        )
        .child(
            StudioBadge::new(badge_label)
                .tone(if is_modified {
                    StudioBadgeTone::Accent
                } else {
                    StudioBadgeTone::Neutral
                })
                .build(theme),
        );

    let seed_tag = if s.recipe.look_seed != 0 {
        Some(
            StudioBadge::new(format!("#{:04X}", s.recipe.look_seed & 0xFFFF))
                .mono(true)
                .tone(StudioBadgeTone::Neutral)
                .build(theme),
        )
    } else {
        None
    };

    let mut title_line = row()
        .w_full()
        .items_center()
        .justify_between()
        .gap(space::SM)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(
                    text(title_str)
                        .font(ty::brand_title(k))
                        .color(theme.ink)
                        .truncate_fade(),
                )
                .child(
                    text(subtitle_str)
                        .font(ty::caption(k))
                        .color(theme.ink_muted)
                        .truncate_fade(),
                ),
        );
    if let Some(tag) = seed_tag {
        title_line = title_line.child(tag);
    }

    // Tactile 4-button action strip: Reroll Seed · Remix · Save Look · Reset
    let strip_btn = |key: &'static str,
                     label: &'static str,
                     ic: &'static Icon,
                     help: &'static str,
                     active: bool,
                     danger: bool,
                     on_press: fn(&mut AppState, &mut Tx)| {
        let fg = if danger {
            theme.danger
        } else if active {
            theme.accent
        } else {
            theme.ink
        };
        let bg = if danger {
            theme.danger_bg
        } else if active {
            theme.accent_soft
        } else {
            theme.elevated_bg
        };
        let border_c = if danger {
            theme.danger.alpha(0.35)
        } else if active {
            theme.accent.alpha(0.45)
        } else {
            theme.border
        };
        row()
            .key(key)
            .role("button")
            .label(label)
            .help(help)
            .focusable(true)
            .cursor(Cursor::Default)
            .press_scale(0.97)
            .grow(1.0)
            .min_w(0.0)
            .h(size::PILL_COMPACT_H)
            .px(space::XS)
            .center()
            .gap(space::XS)
            .radius(theme.pill_radius)
            .continuous_corners()
            .fill(bg)
            .hover(if danger {
                theme.danger.alpha(0.22)
            } else {
                theme.recessed_hover
            })
            .border(border::HAIRLINE, border_c)
            .child(icon(ic, size::ICON_SM).color(fg).a11y_hidden())
            .child(
                text(label)
                    .font(ty::mono_compact(k))
                    .color(fg)
                    .truncate_fade(),
            )
            .on_press_tx(on_press)
    };

    let action_strip = row()
        .key("studio-dna-actions")
        .w_full()
        .gap(space::XS)
        .child(strip_btn(
            "btn-studio-reroll",
            "Reroll",
            &ICON_REROLL_SEED,
            "Reroll Seed — Instant deterministic texture, dust & light leak re-scatter",
            false,
            false,
            |s, tx| s.reroll_look_seed_tx(tx),
        ))
        .child(strip_btn(
            "btn-studio-remix",
            "Remix",
            &ICON_REMIX_BLEND,
            "Remix — 50/50 blend current Look with a contrasting analog Look",
            false,
            false,
            |s, tx| s.remix_active_look_tx(tx),
        ))
        .child(strip_btn(
            "btn-studio-save-look",
            "Save",
            &ICON_SAVE_LOOK,
            "Save Look — Save repeatable .rlook.json to user Looks directory",
            s.studio.save_look_open,
            false,
            |s, tx| {
                s.studio.save_look_open = !s.studio.save_look_open;
                if s.studio.save_look_open && s.studio.save_look_name_edit.text.trim().is_empty() {
                    let suggested = s
                        .recipe
                        .active_look
                        .as_ref()
                        .map(|m| format!("{} Custom", m.name))
                        .unwrap_or_else(|| "My Analog Look".to_owned());
                    s.studio.save_look_name_edit = TextEdit::new(&suggested);
                    s.studio.save_look_name_edit.focused = true;
                    tx.focus("studio-save-look-input", false);
                } else {
                    s.studio.save_look_name_edit.focused = false;
                }
                s.bump_inspector_rev();
            },
        ))
        .child(strip_btn(
            "btn-studio-reset",
            "Reset",
            &icons::CLOSE,
            "Reset — Clear creative stack & active Look back to Neutral Raw",
            false,
            is_modified,
            |s, tx| s.reset_studio_look_tx(tx),
        ));

    let mut card = studio_card(theme, "card-look-dna")
        .gap(space::ROW_GAP)
        .child(header_row)
        .child(title_line)
        .child(action_strip);

    // Inline Save Look name drawer
    if s.studio.save_look_open {
        let save_row = row()
            .key("studio-save-look-row")
            .w_full()
            .items_center()
            .gap(space::XS)
            .child(
                el().grow(1.0).min_w(0.0).child(
                    TextInput::new(&s.studio.save_look_name_edit)
                        .placeholder("Look name…")
                        .width(None)
                        .on_edit(|s: &mut AppState| &mut s.studio.save_look_name_edit)
                        .on_submit(|s: &mut AppState, tx| {
                            let name = s.studio.save_look_name_edit.text.clone();
                            s.save_current_look_tx(Some(&name), tx);
                        })
                        .build(k)
                        .key("studio-save-look-input"),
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

    // 3–4 tactile 32pt scrubbable macro capsules
    let macros = resolve_macro_slots(s);
    let mut macro_col = col().key("studio-dna-macros").w_full().gap(space::ROW_GAP);
    for (idx, slot) in macros.into_iter().enumerate() {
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
        .width(w)
        .capsule_height(size::CAPSULE_SLIDER_H)
        .coalesce_recipe_undo(true)
        .on_change(move |s: &mut AppState, v, done, tx| {
            s.update_studio_macro_tx(idx, action, v, done, tx);
        })
        .build(theme);
        macro_col = macro_col.child(slider);
    }

    card.child(studio_hairline(theme)).child(macro_col)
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
        cli_key: "rd edit --set exposure=0.2 temperature=0.1",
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
                    r.wb_preset = rune_editor_core::WbPreset::Custom;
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
            .h(20.0)
            .center()
            .radius(radius::circle(20.0))
            .hover(theme.recessed_hover)
            .child(
                text("Develop ▸")
                    .font(ty::mono_probe(k))
                    .color(theme.accent),
            )
            .on_press_tx(|s: &mut AppState, tx| {
                if s.appearance.haptics {
                    tx.haptic(Haptic::Selection);
                }
                s.set_workspace_mode_tx(WorkspaceMode::Develop, tx);
            }),
    );

    collapsible_studio_card(
        theme,
        "card-quick-tune",
        "QUICK TUNE",
        s.studio.quick_tune_open,
        modified,
        |s: &mut AppState| {
            s.studio.quick_tune_open = !s.studio.quick_tune_open;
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
        .key(key)
        .role("button")
        .label(lbl.clone())
        .checked(active)
        .cursor(Cursor::Default)
        .focusable(true)
        .press_scale(0.97)
        .h(24.0)
        .px(space::SM)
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
                theme.accent.alpha(0.45)
            } else {
                theme.border
            },
        )
        .child(
            text(lbl)
                .font(ty::mono_compact(k))
                .color(if active {
                    theme.accent
                } else {
                    theme.ink_muted
                })
                .truncate_fade(),
        )
        .on_press_tx(on_press)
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
        .key(key)
        .role("button")
        .label(label)
        .help(label)
        .cursor(if disabled {
            Cursor::NotAllowed
        } else {
            Cursor::Default
        })
        .size(20.0, 20.0)
        .center()
        .radius(theme.thumb_radius)
        .continuous_corners()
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
            .on_press_tx(on_press);
    }
    btn
}
