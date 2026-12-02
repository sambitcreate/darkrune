//! Persistent UI Appearance & Style Lab configuration for Darkrune.
//!
//! Stored exclusively inside `~/.config/darkrune/settings.json` under the top-level
//! `"appearance"` key via atomic read-merge-write (`temp dotfile -> sync_all -> rename`),
//! preserving all sibling keys (`enabled`, `port`, `allow_live_canvas_edits`, `mcp`,
//! `proof_margin`, `hot_folder_style`, `auto_adjust`, `ai_models`, `shortcuts`).
//!
//! Strictly app-level UI preferences — never touches `DevelopRecipe` or `.darkrune-edit.json`.

use std::path::{Path, PathBuf};

use rune::ColorScheme;

use crate::app_icon::AppIconVariant;

/// Window & UI color appearance mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub const fn slug(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn from_slug(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "system" => Some(Self::System),
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

    #[inline]
    pub const fn resolve_dark(self, system_dark: bool) -> bool {
        match self {
            Self::System => system_dark,
            Self::Light => false,
            Self::Dark => true,
        }
    }

    #[inline]
    pub const fn window_color_scheme(self) -> ColorScheme {
        match self {
            Self::System => ColorScheme::System,
            Self::Light => ColorScheme::Light,
            Self::Dark => ColorScheme::Dark,
        }
    }
}

/// Interactive accent preset in Style Lab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AccentPreset {
    Cobalt,
    Vermilion,
    #[default]
    Graphite,
}

impl AccentPreset {
    pub const ALL: [Self; 3] = [Self::Cobalt, Self::Vermilion, Self::Graphite];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Cobalt => "cobalt",
            Self::Vermilion => "vermilion",
            Self::Graphite => "graphite",
        }
    }

    pub fn from_slug(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "cobalt" | "blue" => Some(Self::Cobalt),
            "vermilion" | "coral" => Some(Self::Vermilion),
            "graphite" | "neutral" => Some(Self::Graphite),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Cobalt => "Cobalt",
            Self::Vermilion => "Vermilion",
            Self::Graphite => "Graphite",
        }
    }
}

/// Global corner roundness scale (applied with `.continuous_corners()`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CornerRoundness {
    Sharp,
    Slight,
    #[default]
    Round,
}

impl CornerRoundness {
    #[cfg(test)]
    pub const ALL: [Self; 3] = [Self::Sharp, Self::Slight, Self::Round];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Sharp => "sharp",
            Self::Slight => "slight",
            Self::Round => "round",
        }
    }

    pub fn from_slug(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "sharp" => Some(Self::Sharp),
            "slight" | "slightly" => Some(Self::Slight),
            "round" => Some(Self::Round),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Sharp => "Sharp",
            Self::Slight => "Slight",
            Self::Round => "Round",
        }
    }
}

/// Studio card surface treatment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CardSurface {
    Filled,
    Outline,
    #[default]
    Shadow,
}

impl CardSurface {
    #[cfg(test)]
    pub const ALL: [Self; 3] = [Self::Filled, Self::Outline, Self::Shadow];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Filled => "filled",
            Self::Outline => "outline",
            Self::Shadow => "shadow",
        }
    }

    pub fn from_slug(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "filled" => Some(Self::Filled),
            "outline" => Some(Self::Outline),
            "shadow" | "shadowed" => Some(Self::Shadow),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Filled => "Filled",
            Self::Outline => "Outline",
            Self::Shadow => "Shadow",
        }
    }
}

/// Develop slider visual archetype.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SliderStyle {
    Paddle,
    ThinRing,
    #[default]
    Capsule,
}

impl SliderStyle {
    #[cfg(test)]
    pub const ALL: [Self; 3] = [Self::Paddle, Self::ThinRing, Self::Capsule];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Paddle => "paddle",
            Self::ThinRing => "thin_ring",
            Self::Capsule => "capsule",
        }
    }

    pub fn from_slug(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "paddle" => Some(Self::Paddle),
            "thin_ring" | "thin-ring" | "thinring" | "precision" => Some(Self::ThinRing),
            "capsule" => Some(Self::Capsule),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Paddle => "Paddle",
            Self::ThinRing => "Thin Ring",
            Self::Capsule => "Capsule",
        }
    }
}

/// Color-accurate photo canvas surround mat behind the GPU viewport.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CanvasMat {
    Dark,
    Neutral18,
    #[default]
    MatchUi,
}

impl CanvasMat {
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Neutral18 => "neutral_18",
            Self::MatchUi => "match_ui",
        }
    }

    pub fn from_slug(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "dark" => Some(Self::Dark),
            "neutral_18" | "neutral18" | "mid" | "18" => Some(Self::Neutral18),
            "match_ui" | "matchui" | "match" => Some(Self::MatchUi),
            _ => None,
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Neutral18 => "18% Gray",
            Self::MatchUi => "Match UI",
        }
    }
}

/// Right-inspector navigation layout style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum InspectorNavStyle {
    #[default]
    Rail,
    Tabs,
}

impl InspectorNavStyle {
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Rail => "rail",
            Self::Tabs => "tabs",
        }
    }

    pub fn from_slug(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "rail" | "icon_rail" => Some(Self::Rail),
            "tabs" | "top_tabs" => Some(Self::Tabs),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Rail => "Icon Rail",
            Self::Tabs => "Top Tabs",
        }
    }
}

/// Real-time image-emitting ambient UI lighting (`rune-light` 2D Radiance Cascades GI +
/// directional bevel highlights & contact-hardening shadows).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AmbientLightingMode {
    /// Disabled — flat UI chrome with zero extra lighting GPU passes.
    Off,
    /// Museum-subtle tactile rim highlights and soft neutral bounce for color-critical grading.
    Subtle,
    /// Balanced real-time photo emission, colored GI bounce, and responsive directional shadows.
    #[default]
    Balanced,
    /// Dramatic darkroom studio lighting with deeper contrast, vivid specular rims, and rich spill.
    Studio,
}

impl AmbientLightingMode {
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Subtle => "subtle",
            Self::Balanced => "balanced",
            Self::Studio => "studio",
        }
    }

    pub fn from_slug(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "off" | "none" | "disabled" => Some(Self::Off),
            "subtle" | "low" | "soft" => Some(Self::Subtle),
            "balanced" | "medium" | "default" | "on" => Some(Self::Balanced),
            "studio" | "high" | "dramatic" | "vivid" => Some(Self::Studio),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Subtle => "Subtle",
            Self::Balanced => "Balanced",
            Self::Studio => "Studio",
        }
    }

    #[inline]
    pub const fn is_enabled(self) -> bool {
        !matches!(self, Self::Off)
    }
}

/// Independent shadow depth for Ambient Image Lighting (`rune-light` contact AO and cast shadows),
/// cleanly decoupled from photo glow & directional specular bevel rims.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AmbientShadowMode {
    /// Pure photo glow & specular bevel rims with zero cast-shadow smog or contact AO darkening.
    Off,
    /// Airy, calibrated soft shadows (default — keeps Light Mode crisp and Dark Mode clean).
    #[default]
    Soft,
    /// Full sculptural darkroom cast shadows and deeper contact-hardening occlusion.
    Deep,
}

impl AmbientShadowMode {
    #[cfg(test)]
    pub const ALL: [Self; 3] = [Self::Off, Self::Soft, Self::Deep];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Soft => "soft",
            Self::Deep => "deep",
        }
    }

    pub fn from_slug(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "off" | "none" | "disabled" => Some(Self::Off),
            "soft" | "subtle" | "light" | "default" => Some(Self::Soft),
            "deep" | "full" | "strong" | "studio" => Some(Self::Deep),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Soft => "Soft",
            Self::Deep => "Deep",
        }
    }
}

/// Complete persisted UI appearance & Style Lab configuration.
///
/// Locked defaults:
/// - `theme_mode`: `System`
/// - `accent`: `Graphite`
/// - `roundness`: `Round`
/// - `card_surface`: `Shadow`
/// - `slider_style`: `Capsule`
/// - `canvas_mat`: `MatchUi`
/// - `inspector_nav`: `Rail`
/// - `ambient_lighting`: `Balanced`
/// - `ambient_shadows`: `Soft`
/// - `haptics`: `true`
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct UiAppearanceConfig {
    pub theme_mode: ThemeMode,
    pub accent: AccentPreset,
    pub app_icon: AppIconVariant,
    pub roundness: CornerRoundness,
    pub card_surface: CardSurface,
    pub slider_style: SliderStyle,
    pub canvas_mat: CanvasMat,
    pub inspector_nav: InspectorNavStyle,
    pub ambient_lighting: AmbientLightingMode,
    pub ambient_shadows: AmbientShadowMode,
    pub haptics: bool,
}

impl Default for UiAppearanceConfig {
    fn default() -> Self {
        Self {
            theme_mode: ThemeMode::System,
            accent: AccentPreset::Graphite,
            app_icon: AppIconVariant::CobaltOchre,
            roundness: CornerRoundness::Round,
            card_surface: CardSurface::Shadow,
            slider_style: SliderStyle::Capsule,
            canvas_mat: CanvasMat::MatchUi,
            inspector_nav: InspectorNavStyle::Rail,
            ambient_lighting: AmbientLightingMode::Balanced,
            ambient_shadows: AmbientShadowMode::Soft,
            haptics: true,
        }
    }
}

impl UiAppearanceConfig {
    /// Top-level JSON key inside `~/.config/darkrune/settings.json`.
    pub const SETTINGS_KEY: &'static str = "appearance";

    /// Resolves `~/.config/darkrune/settings.json`.
    pub fn config_path() -> Option<PathBuf> {
        darkrune_mcp::McpSettings::config_path()
    }

    /// Resolves whether the UI renders in dark mode given the OS appearance.
    #[inline]
    pub const fn resolve_dark(self, system_dark: bool) -> bool {
        self.theme_mode.resolve_dark(system_dark)
    }

    /// Maps `theme_mode` to Rune's native macOS window `ColorScheme`.
    #[inline]
    pub const fn window_color_scheme(self) -> ColorScheme {
        self.theme_mode.window_color_scheme()
    }

    /// Compact Style Lab summary string, e.g. `"Graphite · Round · Shadow · Capsule"`.
    pub fn preset_summary(self) -> String {
        format!(
            "{} · {} · {} · {}",
            self.accent.label(),
            self.roundness.label(),
            self.card_surface.label(),
            self.slider_style.label()
        )
    }

    /// Formats this config as a standalone pretty JSON object indented by `base_indent` spaces.
    pub fn to_json_object_indented(self, base_indent: usize) -> String {
        let pad = " ".repeat(base_indent);
        let inner = " ".repeat(base_indent + 2);
        format!(
            "{{\n\
             {inner}\"theme_mode\": \"{}\",\n\
             {inner}\"accent\": \"{}\",\n\
             {inner}\"app_icon\": \"{}\",\n\
             {inner}\"roundness\": \"{}\",\n\
             {inner}\"card_surface\": \"{}\",\n\
             {inner}\"slider_style\": \"{}\",\n\
             {inner}\"canvas_mat\": \"{}\",\n\
             {inner}\"inspector_nav\": \"{}\",\n\
             {inner}\"ambient_lighting\": \"{}\",\n\
             {inner}\"ambient_shadows\": \"{}\",\n\
             {inner}\"haptics\": {}\n\
             {pad}}}",
            self.theme_mode.slug(),
            self.accent.slug(),
            self.app_icon.slug(),
            self.roundness.slug(),
            self.card_surface.slug(),
            self.slider_style.slug(),
            self.canvas_mat.slug(),
            self.inspector_nav.slug(),
            self.ambient_lighting.slug(),
            self.ambient_shadows.slug(),
            self.haptics,
        )
    }

    /// Formats this config as a standalone JSON object with 0 base indent.
    pub fn to_json_object(self) -> String {
        self.to_json_object_indented(0)
    }

    /// Parses the top-level `"appearance"` object from a full `settings.json` document.
    /// Missing or invalid fields gracefully fall back to locked defaults.
    pub fn from_settings_json(text: &str) -> Self {
        let Some((val_start, val_end)) = find_top_level_key_value_span(text, Self::SETTINGS_KEY)
        else {
            return Self::default();
        };
        Self::from_object_str(&text[val_start..val_end])
    }

    /// Parses fields from an individual JSON object string `{ ... }`.
    pub fn from_object_str(obj: &str) -> Self {
        let mut cfg = Self::default();
        let trimmed = obj.trim();
        if !trimmed.starts_with('{') || !trimmed.ends_with('}') {
            return cfg;
        }
        if let Some(s) = extract_top_level_string(trimmed, "theme_mode")
            && let Some(v) = ThemeMode::from_slug(&s)
        {
            cfg.theme_mode = v;
        }
        if let Some(s) = extract_top_level_string(trimmed, "accent")
            && let Some(v) = AccentPreset::from_slug(&s)
        {
            cfg.accent = v;
        }
        if let Some(s) = extract_top_level_string(trimmed, "app_icon")
            && let Some(v) = AppIconVariant::from_slug(&s)
        {
            cfg.app_icon = v;
        }
        if let Some(s) = extract_top_level_string(trimmed, "roundness")
            && let Some(v) = CornerRoundness::from_slug(&s)
        {
            cfg.roundness = v;
        }
        if let Some(s) = extract_top_level_string(trimmed, "card_surface")
            && let Some(v) = CardSurface::from_slug(&s)
        {
            cfg.card_surface = v;
        }
        if let Some(s) = extract_top_level_string(trimmed, "slider_style")
            && let Some(v) = SliderStyle::from_slug(&s)
        {
            cfg.slider_style = v;
        }
        if let Some(s) = extract_top_level_string(trimmed, "canvas_mat")
            && let Some(v) = CanvasMat::from_slug(&s)
        {
            cfg.canvas_mat = v;
        }
        if let Some(s) = extract_top_level_string(trimmed, "inspector_nav")
            && let Some(v) = InspectorNavStyle::from_slug(&s)
        {
            cfg.inspector_nav = v;
        }
        if let Some(s) = extract_top_level_string(trimmed, "ambient_lighting")
            && let Some(v) = AmbientLightingMode::from_slug(&s)
        {
            cfg.ambient_lighting = v;
        }
        if let Some(s) = extract_top_level_string(trimmed, "ambient_shadows")
            && let Some(v) = AmbientShadowMode::from_slug(&s)
        {
            cfg.ambient_shadows = v;
        }
        if let Some(b) = extract_top_level_bool(trimmed, "haptics") {
            cfg.haptics = b;
        }
        cfg
    }

    /// Loads persisted appearance from an explicit settings JSON path.
    #[cfg(test)]
    pub fn load_from(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        Self::from_settings_json(&text)
    }

    /// Atomically merges ONLY the `"appearance"` key into `~/.config/darkrune/settings.json`,
    /// preserving all sibling keys untouched.
    pub fn save(self) -> Result<PathBuf, String> {
        let path = Self::config_path()
            .ok_or_else(|| "Could not determine HOME directory for settings".to_owned())?;
        self.save_to(&path)?;
        Ok(path)
    }

    /// Atomically merges ONLY the `"appearance"` key into `path` using sibling temp dotfile
    /// -> `sync_all` -> `rename`, leaving all sibling keys intact.
    pub fn save_to(self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let existing = std::fs::read_to_string(path).unwrap_or_default();
        let merged = merge_appearance_into_json(&existing, self);
        darkrune_core::session::atomic_write_bytes(path, merged.as_bytes())
            .map_err(|e| e.to_string())
    }
}

/// Merges `"appearance": { ... }` into an existing JSON document without modifying sibling keys.
pub fn merge_appearance_into_json(existing: &str, cfg: UiAppearanceConfig) -> String {
    let formatted = cfg.to_json_object_indented(2);
    if let Some((val_start, val_end)) =
        find_top_level_key_value_span(existing, UiAppearanceConfig::SETTINGS_KEY)
    {
        let mut out = String::with_capacity(existing.len() + formatted.len());
        out.push_str(&existing[..val_start]);
        out.push_str(&formatted);
        out.push_str(&existing[val_end..]);
        return out;
    }

    // No top-level "appearance" key yet — insert cleanly before the closing `}` of a valid object.
    if let Some((open_idx, close_idx)) = find_root_object_bounds(existing) {
        let inner = &existing[open_idx + 1..close_idx];
        let trimmed_inner = inner.trim();
        let mut out = String::with_capacity(existing.len() + formatted.len() + 32);
        if trimmed_inner.is_empty() {
            out.push_str("{\n  \"appearance\": ");
            out.push_str(&formatted);
            out.push_str("\n}\n");
        } else {
            let trimmed_end = inner.trim_end();
            let prefix_len = open_idx + 1 + trimmed_end.len();
            out.push_str(&existing[..prefix_len]);
            if !trimmed_end.ends_with(',') {
                out.push(',');
            }
            out.push_str("\n  \"appearance\": ");
            out.push_str(&formatted);
            out.push('\n');
            out.push_str(&existing[close_idx..]);
            if !out.ends_with('\n') {
                out.push('\n');
            }
        }
        return out;
    }

    format!("{{\n  \"appearance\": {formatted}\n}}\n")
}

// ---------------------------------------------------------------------------
// Minimal, strict top-level JSON scanner (zero extra crate dependencies)
// ---------------------------------------------------------------------------

fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

/// Parses a JSON string literal starting at `bytes[start] == b'"'`.
/// Returns `(decoded_string, index_after_closing_quote)`.
fn scan_json_string(src: &str, start: usize) -> Option<(String, usize)> {
    let bytes = src.as_bytes();
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut out = String::new();
    let mut i = start + 1;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' {
            i += 1;
            let esc = *bytes.get(i)?;
            match esc {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'/' => out.push('/'),
                b'b' => out.push('\u{0008}'),
                b'f' => out.push('\u{000C}'),
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'u' => {
                    let hex = src.get(i + 1..i + 5)?;
                    let code = u32::from_str_radix(hex, 16).ok()?;
                    if let Some(ch) = char::from_u32(code) {
                        out.push(ch);
                    }
                    i += 4;
                }
                other => out.push(other as char),
            }
            i += 1;
        } else if b == b'"' {
            return Some((out, i + 1));
        } else {
            let ch = src[i..].chars().next()?;
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    None
}

/// Advances past one complete JSON value starting at `start` (already trimmed of leading whitespace).
/// Returns the byte index immediately after the value.
fn scan_json_value_end(src: &str, start: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    let first = *bytes.get(start)?;
    match first {
        b'"' => scan_json_string(src, start).map(|(_, end)| end),
        b'{' | b'[' => {
            let mut i = start;
            let mut depth = 0usize;
            while i < bytes.len() {
                match bytes[i] {
                    b'"' => {
                        let (_, end) = scan_json_string(src, i)?;
                        i = end;
                    }
                    b'{' | b'[' => {
                        depth += 1;
                        i += 1;
                    }
                    b'}' | b']' => {
                        depth = depth.checked_sub(1)?;
                        i += 1;
                        if depth == 0 {
                            return Some(i);
                        }
                    }
                    _ => i += 1,
                }
            }
            None
        }
        _ => {
            // Primitive (number, true, false, null)
            let mut i = start;
            while i < bytes.len()
                && !bytes[i].is_ascii_whitespace()
                && !matches!(bytes[i], b',' | b'}' | b']')
            {
                i += 1;
            }
            (i > start).then_some(i)
        }
    }
}

/// Finds `(open_brace_idx, close_brace_idx)` of a root JSON object if the entire string is a valid
/// top-level object wrapper.
fn find_root_object_bounds(src: &str) -> Option<(usize, usize)> {
    let bytes = src.as_bytes();
    let open = skip_ws(bytes, 0);
    if bytes.get(open) != Some(&b'{') {
        return None;
    }
    let end = scan_json_value_end(src, open)?;
    let close = end.checked_sub(1)?;
    if bytes.get(close) != Some(&b'}') {
        return None;
    }
    let trailing = skip_ws(bytes, end);
    if trailing != bytes.len() {
        return None;
    }
    Some((open, close))
}

/// Finds the `(value_start, value_end)` byte span of a direct top-level member named `target_key`.
/// Nested keys inside child objects/arrays are strictly ignored.
pub(crate) fn find_top_level_key_value_span(src: &str, target_key: &str) -> Option<(usize, usize)> {
    let bytes = src.as_bytes();
    let (open, close) = find_root_object_bounds(src)?;
    let mut i = skip_ws(bytes, open + 1);
    while i < close {
        if bytes[i] == b',' {
            i = skip_ws(bytes, i + 1);
            continue;
        }
        let (key, after_key) = scan_json_string(src, i)?;
        let colon = skip_ws(bytes, after_key);
        if bytes.get(colon) != Some(&b':') {
            return None;
        }
        let val_start = skip_ws(bytes, colon + 1);
        let val_end = scan_json_value_end(src, val_start)?;
        if key == target_key {
            return Some((val_start, val_end));
        }
        i = skip_ws(bytes, val_end);
        if i < close {
            if bytes[i] == b',' {
                i = skip_ws(bytes, i + 1);
            } else {
                break;
            }
        }
    }
    None
}

pub(crate) fn extract_top_level_string(obj: &str, key: &str) -> Option<String> {
    let (start, _end) = find_top_level_key_value_span(obj, key)?;
    scan_json_string(obj, start).map(|(s, _)| s)
}

fn extract_top_level_bool(obj: &str, key: &str) -> Option<bool> {
    let (start, end) = find_top_level_key_value_span(obj, key)?;
    match obj[start..end].trim() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
#[path = "appearance_tests.rs"]
mod tests;
