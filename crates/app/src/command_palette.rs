//! `⌘K` Darkroom Command Palette modal (`DialogSize::Large` 680×600).
//!
//! Provides instant fuzzy search across every Develop tab & tool card, bundled & user Style
//! Presets, Camera Profiles, and core Darkroom actions with keyboard `↑`/`↓`/`⏎`/`Esc`
//! navigation, `.truncate_fade()` labels, and shortcut keycap pills.

use darkrune_core::{ToolCardId, builtin_camera_profiles};
use rune::{Color, Cursor, El, Key, KeyEvent, Transition, Tx, col, icon, row, text, text_input};
use rune_kit::Kit;
use rune_theme_opencode::icons;

use crate::scroller::darkroom_vscroll;
use crate::state::{AppState, CanvasTool, InspectorTab, SettingsSection};
use crate::tokens::{self, DialogSize, border, size, space, ty};
use crate::ui::{StudioBadge, StudioBadgeTone, StudioKeycap, StudioTheme};

/// Maximum number of ranked results rendered and navigable inside the Command Palette list.
pub const MAX_VISIBLE_RESULTS: usize = 60;

/// Returns `true` when `ev` is the `⌘K` / `Ctrl+K` Command Palette toggle chord.
pub fn is_toggle_shortcut(ev: &KeyEvent) -> bool {
    if ev.mods.alt || ev.mods.shift {
        return false;
    }
    ev.is_command('k')
        || ((ev.mods.cmd || ev.mods.ctrl)
            && matches!(&ev.key, Key::Text(ch) if ch.eq_ignore_ascii_case("k")))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandCategory {
    Tool,
    Style,
    Profile,
    Action,
}

impl CommandCategory {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Tool => "Tool",
            Self::Style => "Style",
            Self::Profile => "Profile",
            Self::Action => "Action",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandItem {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub category: CommandCategory,
    pub shortcut: Option<&'static [&'static str]>,
    pub keywords: String,
}

impl CommandItem {
    fn tool(id: &str, title: &str, subtitle: &str, keywords: &str) -> Self {
        Self {
            id: format!("tool:{id}"),
            title: title.to_owned(),
            subtitle: subtitle.to_owned(),
            category: CommandCategory::Tool,
            shortcut: None,
            keywords: keywords.to_owned(),
        }
    }

    fn action(
        id: &str,
        title: &str,
        subtitle: &str,
        shortcut: Option<&'static [&'static str]>,
        keywords: &str,
    ) -> Self {
        Self {
            id: format!("action:{id}"),
            title: title.to_owned(),
            subtitle: subtitle.to_owned(),
            category: CommandCategory::Action,
            shortcut,
            keywords: keywords.to_owned(),
        }
    }
}

/// Builds the live searchable catalog of Develop tools, Styles, Camera Profiles, and Actions.
pub fn all_commands(s: &AppState) -> Vec<CommandItem> {
    let mut items = Vec::with_capacity(96);

    // 1. Develop Tabs & Tool Cards
    items.extend([
        CommandItem::tool(
            "camera_profile",
            "Camera Profile",
            "Light → Base Characteristics",
            "lut 3d film simulation base characteristics",
        ),
        CommandItem::tool(
            "wb",
            "White Balance",
            "Light → Kelvin & Tint",
            "temperature tint kelvin eyedropper",
        ),
        CommandItem::tool(
            "exposure",
            "Exposure & Tone",
            "Light → Exposure, Contrast, Highlights, Shadows",
            "ev brightness whites blacks highlights shadows",
        ),
        CommandItem::tool(
            "levels",
            "Levels",
            "Light → RGB / R / G / B Input & Output Levels",
            "histogram black point white point midtones",
        ),
        CommandItem::tool(
            "tone_curve",
            "Tone Curve",
            "Light → 5-Channel Spline Curve",
            "rgb luma red green blue curve",
        ),
        CommandItem::tool(
            "film_negative",
            "Film Negative",
            "Light → C-41 Orange Mask Conversion",
            "scan negative invert analog",
        ),
        CommandItem::tool(
            "color_balance",
            "Color Balance",
            "Color → 3-Way & Master Color Wheels",
            "shadows midtones highlights grade wheels",
        ),
        CommandItem::tool(
            "presence",
            "Presence & Saturation",
            "Color → Vibrance, Saturation & Dehaze",
            "vibrance saturation dehaze",
        ),
        CommandItem::tool(
            "color_editor",
            "Color Editor & HSL",
            "Color → Basic, Advanced Slices & Skin Tone",
            "hsl skin tone uniformity hue saturation lightness",
        ),
        CommandItem::tool(
            "bw",
            "Black & White",
            "Color → 6-Channel Mixer & Split Tones",
            "monochrome bw monochrome split toning",
        ),
        CommandItem::tool(
            "clarity",
            "Clarity & Structure",
            "Detail → Clarity Method, Structure & Dehaze",
            "punch natural microcontrast local contrast",
        ),
        CommandItem::tool(
            "sharpening",
            "Sharpening",
            "Detail → Amount, Radius, Threshold & Halo",
            "unsharp mask crisp edges",
        ),
        CommandItem::tool(
            "noise_reduction",
            "Noise Reduction",
            "Detail → Luminance, Color & Moiré",
            "denoise iso chroma luminance",
        ),
        CommandItem::tool(
            "film_grain",
            "Film Grain",
            "Detail → Silver Rich, Fine & Soft Grain",
            "texture analog grain",
        ),
        CommandItem::tool(
            "vignette",
            "Vignetting",
            "Detail → Crop-Aware Lens Vignette",
            "falloff edge darkening",
        ),
        CommandItem::tool(
            "crop",
            "Crop & Aspect Ratio",
            "Lens → Interactive Crop Frame",
            "aspect ratio square 4:5 16:9",
        ),
        CommandItem::tool(
            "rotate",
            "Rotate & Straighten",
            "Lens → Horizon Straighten, 90° & Flip",
            "horizon level angle mirror",
        ),
        CommandItem::tool(
            "keystone",
            "Keystone",
            "Lens → Perspective Homography Correction",
            "vertical horizontal perspective architecture",
        ),
        CommandItem::tool(
            "lens_correction",
            "Lens Correction",
            "Lens → Distortion, Chromatic Aberration & Falloff",
            "barrel pincushion ca purple fringing",
        ),
        CommandItem::tool(
            "layers",
            "Layers & Masks",
            "Layers → Adjustment Layers & Composable Masks",
            "local adjustments brush gradient luma",
        ),
        CommandItem::tool(
            "ai_select",
            "AI Select",
            "Layers → Interactive Point & Box Segmentation",
            "sam vision subject mask smart selection",
        ),
        CommandItem::tool(
            "heal",
            "Spot Heal & Clone",
            "Layers → Retouch Stamps & Dust Removal",
            "blemish clone stamp dust",
        ),
        CommandItem::tool(
            "styles",
            "Styles & Presets",
            "Style → Built-in Looks, User Styles & Clipboard",
            "presets look stacking",
        ),
        CommandItem::tool(
            "metadata",
            "Metadata & Smart Albums",
            "Info → IPTC, Keywords & EXIF Inspector",
            "exif iptc copyright keywords caption info meta",
        ),
    ]);

    // 2. Core Darkroom Actions
    items.extend([
        CommandItem::action(
            "auto_tone",
            "Auto Tone",
            "Automatically balance Exposure, Contrast, Highlights & Shadows",
            None,
            "auto exposure tone balance",
        ),
        CommandItem::action(
            "auto_wb",
            "Auto White Balance",
            "Neutralize scene white balance temperature & tint",
            None,
            "wb neutral gray kelvin",
        ),
        CommandItem::action(
            "auto_levels",
            "Auto Levels",
            "Stretch RGB input black & white points cleanly",
            None,
            "levels histogram clip",
        ),
        CommandItem::action(
            "ai_subject",
            "AI Subject Mask",
            "Generate a new adjustment layer masked to the main subject",
            None,
            "mask segment vision sam subject",
        ),
        CommandItem::action(
            "ai_background",
            "AI Background Mask",
            "Generate a new adjustment layer masked to the background",
            None,
            "mask segment vision sam background",
        ),
        CommandItem::action(
            "ai_select_tool",
            "AI Select Tool",
            "Activate interactive +Include / −Exclude / ⇧Box segmentation tool",
            Some(&["W"]),
            "smart mask interactive sam",
        ),
        CommandItem::action(
            "new_variant",
            "New Virtual Variant",
            "Create a fresh Neutral virtual variant on the active photo",
            None,
            "variant virtual neutral copy",
        ),
        CommandItem::action(
            "clone_variant",
            "Clone Virtual Variant",
            "Duplicate the current develop recipe into a new variant",
            None,
            "variant clone duplicate",
        ),
        CommandItem::action(
            "toggle_compare",
            "Toggle Compare",
            "Toggle interactive Before / After split comparison",
            Some(&["\\"]),
            "split before after",
        ),
        CommandItem::action(
            "toggle_compare_variant",
            "Toggle Compare Variant",
            "Pin or clear Capture One orange-bordered reference frame",
            Some(&["⌘", "⏎"]),
            "reference side by side",
        ),
        CommandItem::action(
            "toggle_loupe",
            "Toggle Loupe",
            "Toggle 120Hz GPU Loupe magnifier",
            Some(&["O"]),
            "magnifier zoom inspect",
        ),
        CommandItem::action(
            "toggle_clipping",
            "Toggle Clipping",
            "Toggle Exposure Highlight & Shadow clipping warnings",
            Some(&["⌘", "E"]),
            "exposure warning highlights shadows",
        ),
        CommandItem::action(
            "toggle_focus_mask",
            "Toggle Focus Mask",
            "Highlight sharp in-focus edges on the photo canvas",
            Some(&["⌘", "M"]),
            "sharpness focus peaking",
        ),
        CommandItem::action(
            "toggle_grid_browser",
            "Toggle Grid Browser",
            "Switch between Single-Frame Viewer and Session Grid Browser",
            Some(&["G"]),
            "cull gallery grid contact sheet",
        ),
        CommandItem::action(
            "toggle_filmstrip",
            "Toggle Filmstrip",
            "Show or hide the bottom culling filmstrip rail",
            Some(&["F"]),
            "strip bottom panel",
        ),
        CommandItem::action(
            "toggle_inspector",
            "Toggle Inspector",
            "Show or hide the right develop inspector panel",
            Some(&["I"]),
            "sidebar right panel",
        ),
        CommandItem::action(
            "toggle_solo_mode",
            if s.workspace.config.solo_mode {
                "Solo Mode: Disable Auto-Collapse"
            } else {
                "Solo Mode: Auto-Collapse Sibling Panels"
            },
            "Automatically collapse sibling inspector cards when expanding a panel",
            None,
            "solo mode accordion collapse panels workspace",
        ),
        CommandItem::action(
            "export",
            "Export…",
            "Open Multi-Recipe Export & Process Recipe Output",
            Some(&["⌘", "⇧", "E"]),
            "render jpeg png tiff export",
        ),
        CommandItem::action(
            "settings_ai_models",
            "Settings → AI Models",
            "Configure Apple Vision ANE, SAM 2.1, and SAM 3 segmentation models",
            None,
            "onnx download sam models settings",
        ),
        CommandItem::action(
            "settings_mcp",
            "Settings → Local MCP Server",
            "Manage local MCP (2025-11-25) agent bridge and endpoints",
            Some(&["⌘", ","]),
            "agent mcp server preferences",
        ),
        CommandItem::action(
            "save_sidecar",
            "Save Sidecar",
            "Write non-destructive .darkrune-edit.json sidecar atomically",
            Some(&["⌘", "S"]),
            "persist json save",
        ),
        CommandItem::action(
            "undo",
            "Undo",
            "Undo the previous develop adjustment",
            Some(&["⌘", "Z"]),
            "history revert",
        ),
        CommandItem::action(
            "redo",
            "Redo",
            "Redo the previously undone adjustment",
            Some(&["⌘", "⇧", "Z"]),
            "history forward",
        ),
        CommandItem::action(
            "reset_adjustments",
            "Reset Adjustments",
            "Reset all develop sliders and curves to Neutral (undoable)",
            Some(&["⌘", "R"]),
            "neutral clear default",
        ),
    ]);
    items.extend(
        crate::workspace_actions::workspace_palette_entries(s)
            .into_iter()
            .map(|(id, title, sub, _)| CommandItem {
                id: id.to_owned(),
                title: title.to_owned(),
                subtitle: sub.to_owned(),
                category: CommandCategory::Action,
                shortcut: None,
                keywords: format!("workspace {title} {sub}"),
            }),
    );

    // 3. Bundled Style Presets
    for preset in &s.presets {
        items.push(CommandItem {
            id: format!("preset:{}", preset.id),
            title: preset.name.to_owned(),
            subtitle: "Bundled Style Preset".to_owned(),
            category: CommandCategory::Style,
            shortcut: None,
            keywords: format!("style preset {} {}", preset.id, preset.name),
        });
    }

    // 4. User Styles
    for (idx, style) in s.user_styles.iter().enumerate() {
        items.push(CommandItem {
            id: format!("user_style:{idx}"),
            title: style.name.clone(),
            subtitle: "User Style".to_owned(),
            category: CommandCategory::Style,
            shortcut: None,
            keywords: format!("user style {}", style.description),
        });
    }

    // 5. Camera Profiles (Built-in + User)
    for prof in builtin_camera_profiles() {
        items.push(CommandItem {
            id: format!("profile:{}", prof.id),
            title: prof.name.clone(),
            subtitle: format!("Camera Profile · {}", prof.description),
            category: CommandCategory::Profile,
            shortcut: None,
            keywords: format!("camera profile lut {}", prof.id),
        });
    }
    for (prof, exif_matched) in &s.user_profiles {
        items.push(CommandItem {
            id: format!("profile:{}", prof.id),
            title: prof.name.clone(),
            subtitle: if *exif_matched {
                "User Camera Profile · EXIF Matched".to_owned()
            } else {
                "User Camera Profile".to_owned()
            },
            category: CommandCategory::Profile,
            shortcut: None,
            keywords: format!("user camera profile lut {}", prof.id),
        });
    }

    items
}

/// Fuzzy-scores `needle` against `haystack`. Returns `Some(score)` if every query character
/// matches in order, rewarding exact prefix, word-start, and consecutive character runs.
pub fn fuzzy_score(haystack: &str, needle: &str) -> Option<i32> {
    let q = needle.trim().to_ascii_lowercase();
    if q.is_empty() {
        return Some(0);
    }
    let h = haystack.to_ascii_lowercase();
    if h == q {
        return Some(1000);
    }
    if h.starts_with(&q) {
        return Some(850 - (h.len() as i32 - q.len() as i32).min(200));
    }
    if let Some(pos) = h.find(&q) {
        let word_start = pos == 0
            || h.as_bytes()
                .get(pos.saturating_sub(1))
                .is_some_and(|b| !b.is_ascii_alphanumeric());
        let bonus = if word_start { 680 } else { 520 };
        return Some(bonus - (pos as i32).min(200));
    }

    // Subsequence match with consecutive & word-boundary bonuses
    let h_chars: Vec<char> = h.chars().collect();
    let mut hi = 0usize;
    let mut score = 0i32;
    let mut prev_match: Option<usize> = None;
    for qc in q.chars() {
        if qc.is_whitespace() {
            continue;
        }
        let mut found = None;
        while hi < h_chars.len() {
            if h_chars[hi] == qc {
                found = Some(hi);
                hi += 1;
                break;
            }
            hi += 1;
        }
        let idx = found?;
        score += 18;
        if prev_match.is_some_and(|p| p + 1 == idx) {
            score += 24;
        }
        if idx == 0 || !h_chars[idx - 1].is_ascii_alphanumeric() {
            score += 20;
        }
        prev_match = Some(idx);
    }
    Some(score - (h_chars.len() as i32 / 8))
}

/// Filters and ranks `items` by `query`, returning `(item_index, score)` sorted best-first.
pub fn filter_commands(items: &[CommandItem], query: &str) -> Vec<(usize, i32)> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return items.iter().enumerate().map(|(i, _)| (i, 0)).collect();
    }
    let mut scored: Vec<(usize, i32)> = items
        .iter()
        .enumerate()
        .filter_map(|(idx, item)| {
            let title_score = fuzzy_score(&item.title, trimmed).map(|s| s + 200);
            let sub_score = fuzzy_score(&item.subtitle, trimmed).map(|s| s + 50);
            let kw_score = fuzzy_score(&item.keywords, trimmed);
            let combined = format!("{} {} {}", item.title, item.subtitle, item.keywords);
            let combo_score = fuzzy_score(&combined, trimmed);
            let best = [title_score, sub_score, kw_score, combo_score]
                .into_iter()
                .flatten()
                .max()?;
            Some((idx, best))
        })
        .collect();
    scored.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    scored
}

fn reveal_canvas(s: &mut AppState) {
    s.show_settings = false;
    s.show_export = false;
    s.show_grid_browser = false;
}

fn reveal_tool_tab(s: &mut AppState, tab: InspectorTab) {
    reveal_canvas(s);
    s.show_inspector = true;
    s.set_active_tab(tab);
}

/// Executes a command palette entry by its canonical ID. Returns `true` if recognized.
pub fn execute_command(s: &mut AppState, id: &str, tx: Option<&mut Tx>) -> bool {
    if id.starts_with("ws:") {
        return crate::workspace_actions::execute_workspace_palette_action_opt(s, id, tx);
    }
    if let Some(tool_id) = id.strip_prefix("tool:") {
        match tool_id {
            "camera_profile" => {
                reveal_tool_tab(s, InspectorTab::Light);
                s.open_tool_card(ToolCardId::BaseCharacteristics);
                s.profile_picker_open = true;
                s.refresh_user_profiles();
            }
            "wb" => {
                reveal_tool_tab(s, InspectorTab::Light);
                s.open_tool_card(ToolCardId::WhiteBalance);
            }
            "exposure" => {
                reveal_tool_tab(s, InspectorTab::Light);
                s.open_tool_card(ToolCardId::ExposureTone);
            }
            "levels" => {
                reveal_tool_tab(s, InspectorTab::Light);
                s.open_tool_card(ToolCardId::Levels);
            }
            "tone_curve" => {
                reveal_tool_tab(s, InspectorTab::Light);
                s.open_tool_card(ToolCardId::ToneCurve);
            }
            "film_negative" => {
                reveal_tool_tab(s, InspectorTab::Light);
                s.open_tool_card(ToolCardId::FilmNegative);
            }
            "color_balance" => {
                reveal_tool_tab(s, InspectorTab::Color);
                s.open_tool_card(ToolCardId::ColorBalance);
            }
            "presence" => {
                reveal_tool_tab(s, InspectorTab::Color);
                s.open_tool_card(ToolCardId::Presence);
            }
            "color_editor" => {
                reveal_tool_tab(s, InspectorTab::Color);
                s.open_tool_card(ToolCardId::ColorEditor);
            }
            "bw" => {
                reveal_tool_tab(s, InspectorTab::Color);
                s.open_tool_card(ToolCardId::BlackAndWhite);
            }
            "clarity" => {
                reveal_tool_tab(s, InspectorTab::Detail);
                s.open_tool_card(ToolCardId::Clarity);
            }
            "sharpening" => {
                reveal_tool_tab(s, InspectorTab::Detail);
                s.open_tool_card(ToolCardId::Sharpening);
            }
            "noise_reduction" => {
                reveal_tool_tab(s, InspectorTab::Detail);
                s.open_tool_card(ToolCardId::NoiseReduction);
            }
            "film_grain" => {
                reveal_tool_tab(s, InspectorTab::Detail);
                s.open_tool_card(ToolCardId::FilmGrain);
            }
            "vignette" => {
                reveal_tool_tab(s, InspectorTab::Detail);
                s.open_tool_card(ToolCardId::Vignetting);
            }
            "crop" => {
                reveal_tool_tab(s, InspectorTab::Crop);
                s.open_tool_card(ToolCardId::Crop);
            }
            "rotate" => {
                reveal_tool_tab(s, InspectorTab::Crop);
                s.open_tool_card(ToolCardId::Rotate);
            }
            "keystone" => {
                reveal_tool_tab(s, InspectorTab::Crop);
                s.open_tool_card(ToolCardId::Keystone);
            }
            "lens_correction" => {
                reveal_tool_tab(s, InspectorTab::Crop);
                s.open_tool_card(ToolCardId::LensCorrection);
            }
            "layers" => {
                reveal_tool_tab(s, InspectorTab::Layers);
                s.open_tool_card(ToolCardId::LayersStack);
            }
            "ai_select" => {
                reveal_tool_tab(s, InspectorTab::Layers);
                s.set_canvas_tool(CanvasTool::AiSelect);
            }
            "heal" => {
                reveal_tool_tab(s, InspectorTab::Layers);
                s.open_tool_card(ToolCardId::HealClone);
                s.set_canvas_tool(CanvasTool::Heal);
            }
            "styles" => {
                reveal_tool_tab(s, InspectorTab::Presets);
                s.open_tool_card(ToolCardId::BuiltInStyles);
            }
            "metadata" => {
                reveal_tool_tab(s, InspectorTab::Metadata);
                s.open_tool_card(ToolCardId::IptcMetadata);
            }
            _ => return false,
        }
        if let Some(t) = tx {
            s.sync_window_state(t);
        }
        return true;
    }

    if let Some(preset_id) = id.strip_prefix("preset:") {
        if let Some(t) = tx {
            s.apply_preset_tx(preset_id, t);
        } else {
            s.apply_preset(preset_id);
        }
        return true;
    }

    if let Some(idx_str) = id.strip_prefix("user_style:")
        && let Ok(idx) = idx_str.parse::<usize>()
    {
        if let Some(t) = tx {
            s.apply_user_style_tx(idx, t);
        } else {
            s.apply_user_style(idx);
        }
        return true;
    }

    if let Some(profile_id) = id.strip_prefix("profile:") {
        if let Some(t) = tx {
            s.set_camera_profile_tx(profile_id, t);
        } else {
            s.set_camera_profile(profile_id);
        }
        return true;
    }

    if let Some(action_id) = id.strip_prefix("action:") {
        match action_id {
            "auto_tone" => {
                if let Some(t) = tx {
                    s.auto_tone_tx(t);
                } else {
                    let (exp, con, hi, sh) =
                        darkrune_core::auto_exposure_and_tone(&s.image.histogram_proxy);
                    let mut next = s.recipe.clone();
                    next.exposure = exp;
                    next.contrast = con;
                    next.highlights = hi;
                    next.shadows = sh;
                    next.preset_name = None;
                    s.commit_recipe_change(next, "Auto Tone");
                }
            }
            "auto_wb" => {
                if let Some(t) = tx {
                    s.auto_white_balance_tx(t);
                } else {
                    let (temp, tint) = darkrune_core::auto_white_balance(&s.image.histogram_proxy);
                    let mut next = s.recipe.clone();
                    next.temperature = temp;
                    next.tint = tint;
                    next.wb_preset = darkrune_core::WbPreset::Custom;
                    next.preset_name = None;
                    s.commit_recipe_change(next, "Auto White Balance");
                }
            }
            "auto_levels" => {
                if let Some(t) = tx {
                    s.auto_levels_tx(t);
                } else {
                    let levels = darkrune_core::color_science::auto_levels_with_clip(
                        &s.image.histogram_proxy,
                        s.smart.auto_settings.levels_clip_fraction(),
                    );
                    let mut next = s.recipe.clone();
                    next.levels = levels;
                    next.preset_name = None;
                    s.commit_recipe_change(next, "Auto Levels");
                }
            }
            "ai_subject" => {
                reveal_tool_tab(s, InspectorTab::Layers);
                if let Some(t) = tx {
                    s.add_ai_subject_layer_tx(false, t);
                } else {
                    s.add_ai_subject_layer(false);
                }
            }
            "ai_background" => {
                reveal_tool_tab(s, InspectorTab::Layers);
                if let Some(t) = tx {
                    s.add_ai_subject_layer_tx(true, t);
                } else {
                    s.add_ai_subject_layer(true);
                }
            }
            "ai_select_tool" => {
                reveal_canvas(s);
                if let Some(t) = tx {
                    s.set_canvas_tool_tx(CanvasTool::AiSelect, t);
                } else {
                    s.set_canvas_tool(CanvasTool::AiSelect);
                }
            }
            "new_variant" => {
                reveal_canvas(s);
                if let Some(t) = tx {
                    s.new_variant_tx(None, t);
                } else {
                    s.new_variant(None);
                }
            }
            "clone_variant" => {
                reveal_canvas(s);
                if let Some(t) = tx {
                    s.clone_variant_tx(None, t);
                } else {
                    s.clone_variant(None);
                }
            }
            "toggle_compare" => {
                reveal_canvas(s);
                s.camera.split_compare = !s.camera.split_compare;
                if let Some(t) = tx {
                    s.sync_window_state(t);
                }
            }
            "toggle_compare_variant" => {
                reveal_canvas(s);
                if let Some(t) = tx {
                    s.toggle_compare_variant_tx(t);
                } else if s.compare_reference.is_some() {
                    s.compare_reference = None;
                } else {
                    s.pin_compare_variant();
                }
            }
            "toggle_loupe" => {
                reveal_canvas(s);
                if let Some(t) = tx {
                    s.toggle_loupe_tx(t);
                } else {
                    s.camera.loupe_enabled = !s.camera.loupe_enabled;
                }
            }
            "toggle_clipping" => {
                reveal_canvas(s);
                if let Some(t) = tx {
                    s.toggle_exposure_warning_tx(t);
                } else {
                    s.camera.exposure_warning = !s.camera.exposure_warning;
                }
            }
            "toggle_focus_mask" => {
                reveal_canvas(s);
                if let Some(t) = tx {
                    s.toggle_focus_mask_tx(t);
                } else {
                    s.camera.focus_mask = !s.camera.focus_mask;
                }
            }
            "toggle_grid_browser" => {
                s.show_settings = false;
                s.show_export = false;
                if let Some(t) = tx {
                    s.toggle_grid_browser_tx(t);
                } else {
                    s.show_grid_browser = !s.show_grid_browser;
                }
            }
            "toggle_filmstrip" => {
                reveal_canvas(s);
                s.show_filmstrip = !s.show_filmstrip;
                if let Some(t) = tx {
                    s.sync_window_state(t);
                }
            }
            "toggle_inspector" => {
                s.show_settings = false;
                s.show_export = false;
                s.toggle_inspector();
                if let Some(t) = tx {
                    s.sync_window_state(t);
                }
            }
            "toggle_solo_mode" => {
                let next = !s.workspace.config.solo_mode;
                if let Some(t) = tx {
                    s.set_solo_mode_tx(next, t);
                } else {
                    s.set_solo_mode(next);
                }
            }
            "export" => {
                if let Some(t) = tx {
                    s.set_show_export_tx(true, t);
                } else {
                    s.show_export = true;
                    s.show_settings = false;
                }
            }
            "settings_ai_models" => {
                if let Some(t) = tx {
                    s.open_ai_models_settings_tx(t);
                } else {
                    s.settings_section = SettingsSection::AiModels;
                    s.show_settings = true;
                    s.show_export = false;
                    s.refresh_ai_models();
                }
            }
            "settings_mcp" => {
                s.settings_section = SettingsSection::AgentMcp;
                if let Some(t) = tx {
                    s.set_show_settings_tx(true, t);
                } else {
                    s.show_settings = true;
                    s.show_export = false;
                }
            }
            "save_sidecar" => {
                if let Some(t) = tx {
                    s.save_sidecar_tx(t);
                }
            }
            "undo" => {
                if let Some(t) = tx {
                    s.undo_tx(t);
                } else {
                    s.undo();
                }
            }
            "redo" => {
                if let Some(t) = tx {
                    s.redo_tx(t);
                } else {
                    s.redo();
                }
            }
            "reset_adjustments" => {
                if let Some(t) = tx {
                    s.reset_recipe_tx(t);
                } else {
                    s.reset_recipe();
                }
            }
            "reset_layout" => {
                s.reset_workspace_layout();
                if let Some(t) = tx {
                    s.sync_window_state(t);
                }
            }
            _ => return false,
        }
        return true;
    }

    false
}

/// Handles `⌘K`/`Ctrl+K`, `Up`, `Down`, `Enter`, and `Escape` while the Command Palette is open.
pub fn handle_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if !s.command_palette.open || s.show_about || s.confirm_close {
        return false;
    }
    if is_toggle_shortcut(ev) {
        s.close_command_palette();
        tx.instant();
        return true;
    }
    match &ev.key {
        Key::Escape => {
            s.close_command_palette();
            tx.instant();
            true
        }
        Key::Up | Key::Down | Key::Enter => {
            let items = all_commands(s);
            let matches = filter_commands(&items, &s.command_palette.query_edit.text);
            let visible_len = matches.len().min(MAX_VISIBLE_RESULTS);
            match &ev.key {
                Key::Up => {
                    if visible_len > 0 {
                        let clamped = s.command_palette.selected.min(visible_len - 1);
                        s.command_palette.selected = if clamped == 0 {
                            visible_len - 1
                        } else {
                            clamped - 1
                        };
                    } else {
                        s.command_palette.selected = 0;
                    }
                    tx.instant();
                    true
                }
                Key::Down => {
                    if visible_len > 0 {
                        let clamped = s.command_palette.selected.min(visible_len - 1);
                        s.command_palette.selected = (clamped + 1) % visible_len;
                    } else {
                        s.command_palette.selected = 0;
                    }
                    tx.instant();
                    true
                }
                Key::Enter => {
                    if visible_len > 0 {
                        let clamped = s.command_palette.selected.min(visible_len - 1);
                        if let Some(&(item_idx, _)) = matches.get(clamped)
                            && let Some(item) = items.get(item_idx)
                        {
                            let id = item.id.clone();
                            s.execute_command_palette_item(&id, Some(tx));
                        } else {
                            s.close_command_palette();
                        }
                    } else {
                        s.close_command_palette();
                    }
                    true
                }
                _ => unreachable!(),
            }
        }
        _ => false,
    }
}

/// Computes UTF-8 byte-offset `ColorSpan`s highlighting query matches in `title`.
fn query_match_color_spans(
    title: &str,
    query: &str,
    accent: Color,
) -> Option<std::rc::Rc<[rune::ColorSpan]>> {
    if query.is_empty() || title.is_empty() {
        return None;
    }
    let q_chars: Vec<char> = query.chars().flat_map(|c| c.to_lowercase()).collect();
    if q_chars.is_empty() {
        return None;
    }
    let t_chars: Vec<(u32, u32, char)> = title
        .char_indices()
        .filter_map(|(i, c)| {
            let start = u32::try_from(i).ok()?;
            let end = u32::try_from(i + c.len_utf8()).ok()?;
            Some((start, end, c.to_lowercase().next().unwrap_or(c)))
        })
        .collect();
    if q_chars.len() <= t_chars.len() {
        for win in t_chars.windows(q_chars.len()) {
            if win.iter().zip(&q_chars).all(|(t, q)| t.2 == *q) {
                let start = win[0].0;
                let end = win[win.len() - 1].1;
                return Some(std::rc::Rc::from([rune::ColorSpan::new(
                    start, end, accent,
                )]));
            }
        }
    }
    let mut spans: Vec<rune::ColorSpan> = Vec::new();
    let mut qi = 0;
    for &(start, end, ch) in &t_chars {
        if qi < q_chars.len() && ch == q_chars[qi] {
            if let Some(last) = spans.last_mut()
                && last.end == start
            {
                last.end = end;
            } else {
                spans.push(rune::ColorSpan::new(start, end, accent));
            }
            qi += 1;
        }
    }
    (qi == q_chars.len() && !spans.is_empty()).then(|| std::rc::Rc::from(spans))
}

/// Renders the `⌘K` Command Palette modal overlay (`DialogSize::Large` 680×600, top-anchored).
pub fn overlay(s: &AppState, k: &Kit, win_size: (f32, f32)) -> Option<El> {
    if !s.command_palette.open {
        return None;
    }

    let items = all_commands(s);
    let matches = filter_commands(&items, &s.command_palette.query_edit.text);
    let visible_len = matches.len().min(MAX_VISIBLE_RESULTS);
    let selected_idx = s
        .command_palette
        .selected
        .min(visible_len.saturating_sub(1));

    let dialog_w = DialogSize::Large.width(win_size.0).max(320.0);
    let dialog_h = DialogSize::Large.height(win_size.1).max(260.0);
    let top_inset = DialogSize::Large.top(win_size.1).min(88.0);

    let theme = tokens::active_theme();
    let query_trimmed = s.command_palette.query_edit.text.trim();
    let mut search_input = text_input(&s.command_palette.query_edit, ty::command_input(k))
        .key("command-palette-input")
        .role("combobox")
        .has_popup(rune::HasPopup::Listbox)
        .auto_complete(rune::AutoComplete::List)
        .label("Search commands, tools, styles, and profiles")
        .single_line()
        .truncate_fade()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .color(theme.ink)
        .placeholder(
            "Jump to tool, apply style or profile, or run an action…",
            theme.ink_faint,
        )
        .caret(theme.ink, theme.accent_ring)
        .on_edit(|s: &mut AppState| &mut s.command_palette.query_edit)
        .on_input_change(|s: &mut AppState, _tx| {
            s.command_palette.selected = 0;
        })
        .on_input_key(handle_key);
    if visible_len > 0 {
        search_input = search_input.active_descendant(format!("cmd-row-{selected_idx}"));
    }

    let search_bar = row()
        .key("command-palette-search")
        .w_full()
        .h(46.0)
        .px(space::XXL)
        .gap(space::LG)
        .items_center()
        .border_sides(
            [border::NONE, border::NONE, border::REGULAR, border::NONE],
            theme.divider,
        )
        .child(
            icon(&icons::MAGNIFYING_GLASS, size::ICON_LG)
                .color(theme.ink_muted)
                .a11y_hidden(),
        )
        .child(search_input)
        .child(StudioKeycap::new("Esc").compact(true).build(theme));

    let mut list_col = col()
        .key("command-palette-list")
        .role("listbox")
        .label("Command results")
        .w_full()
        .padding(space::SM)
        .gap(space::XXS);

    if matches.is_empty() {
        list_col = list_col.child(
            row().w_full().h(84.0).center().child(
                text("No matching tools, styles, profiles, or actions")
                    .font(ty::control_label(k))
                    .color(theme.ink_muted),
            ),
        );
    } else {
        for (pos, &(item_idx, _)) in matches.iter().take(MAX_VISIBLE_RESULTS).enumerate() {
            let item = &items[item_idx];
            let active = pos == selected_idx;
            let cmd_id = item.id.clone();

            let mut title_el = text(item.title.clone())
                .font(if active {
                    ty::control_label_medium(k)
                } else {
                    ty::control_label(k)
                })
                .color(if active { theme.ink } else { theme.ink_muted })
                .shrink()
                .truncate_fade();
            if let Some(spans) = query_match_color_spans(&item.title, query_trimmed, theme.accent) {
                title_el = title_el.color_spans_shared(spans);
            }

            let mut row_el = row()
                .key(format!("cmd-row-{pos}"))
                .role("option")
                .label(item.title.clone())
                .description(item.subtitle.clone())
                .checked(active)
                .focus_selected(active)
                .position_in_set(pos + 1, visible_len)
                .preserve_focus_on_press(true)
                .cursor(Cursor::Default)
                .w_full()
                .h(38.0)
                .px(space::LG)
                .gap(space::MD)
                .items_center()
                .justify_between()
                .radius(theme.pill_radius)
                .continuous_corners()
                .fill(if active {
                    theme.accent_soft
                } else {
                    Color::TRANSPARENT
                })
                .hover(theme.recessed_hover)
                .on_hover_change(move |s: &mut AppState, inside, tx| {
                    if inside {
                        if s.command_palette.selected != pos {
                            s.command_palette.selected = pos;
                            tx.instant();
                        } else {
                            tx.live_only();
                        }
                    } else {
                        tx.live_only();
                    }
                })
                .on_press(move |s: &mut AppState, tx: &mut rune::Tx| {
                    s.execute_command_palette_item(&cmd_id, Some(tx));
                })
                .child(
                    row()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .items_center()
                        .gap(space::MD)
                        .child(
                            StudioBadge::new(item.category.label())
                                .tone(if active {
                                    StudioBadgeTone::Accent
                                } else {
                                    StudioBadgeTone::Neutral
                                })
                                .build(theme),
                        )
                        .child(title_el)
                        .child(
                            text(item.subtitle.clone())
                                .font(ty::caption(k))
                                .color(theme.ink_faint)
                                .shrink()
                                .truncate_fade(),
                        ),
                );

            if let Some(keys) = item.shortcut {
                row_el = row_el.child(
                    StudioKeycap::new(keys.join(""))
                        .compact(true)
                        .accent(active)
                        .build(theme),
                );
            }

            list_col = list_col.child(row_el);
        }
    }

    let footer = row()
        .key("command-palette-footer")
        .w_full()
        .h(32.0)
        .px(space::XXL)
        .items_center()
        .justify_between()
        .border_sides(
            [border::REGULAR, border::NONE, border::NONE, border::NONE],
            theme.divider,
        )
        .child(
            text(format!("{} command(s)", matches.len()))
                .font(ty::mono_micro(k))
                .color(theme.ink_faint),
        )
        .child(
            row()
                .items_center()
                .gap(space::LG)
                .child(
                    row()
                        .items_center()
                        .gap(space::XS)
                        .child(StudioKeycap::new("↑↓").compact(true).build(theme))
                        .child(text("Navigate").font(ty::caption(k)).color(theme.ink_faint)),
                )
                .child(
                    row()
                        .items_center()
                        .gap(space::XS)
                        .child(StudioKeycap::new("⏎").compact(true).build(theme))
                        .child(text("Run").font(ty::caption(k)).color(theme.ink_faint)),
                ),
        );

    let card = StudioTheme::apply_shadows(
        col()
            .key("command-palette-dialog")
            .role("dialog")
            .label("Command Palette")
            .w(dialog_w)
            .h(dialog_h)
            .radius(theme.card_radius)
            .continuous_corners()
            .fill(theme.card_bg)
            .transition(Transition::scale(0.98))
            .motion(tokens::PANEL_SPRING)
            .modal_tx(true, |s: &mut AppState, tx| {
                s.close_command_palette();
                tx.instant();
            })
            .on_key_preview(handle_key)
            .on_press(|_: &mut AppState| {})
            .child(search_bar)
            .child(darkroom_vscroll("command-palette-scroll", k, list_col))
            .child(footer),
        &theme.card_shadows,
    );

    Some(
        col()
            .key("command-palette-scrim")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .pt(top_inset)
            .items_center()
            .fill(k.c.scrim)
            .raise()
            .child(card),
    )
}
